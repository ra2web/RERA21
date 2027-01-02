//! A stationary sentry that cannot answer a wound can still seek cover.
//! A nearby scatter reserves the first footstep during hit resolution.
//! The unit's next mission visit may change its goal without snapping that stride.

use super::{
    Battle, KIND_BASE, KIND_INFANTRY, KIND_TANK, MOBILITY_FLY, Order, RecruitMission,
    abilities::ability_bits, engineers::Errand, infantry_scatter::Scatter, maneuvers::Maneuver,
    motion::loco::LocomotorKind,
};

/// Each mission permits both reactions unless explicitly disabled.
/// Store the exceptions once per battle, not on the unit or weapon.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MissionResponses {
    no_scatter: u16,
    no_retaliation: u16,
}

impl MissionResponses {
    pub fn with(mut self, mission: RecruitMission, scatter: bool, retaliate: bool) -> Self {
        let bit = 1 << mission as u32;
        self.no_scatter = (self.no_scatter & !bit) | if scatter { 0 } else { bit };
        self.no_retaliation = (self.no_retaliation & !bit) | if retaliate { 0 } else { bit };
        self
    }

    pub fn scatter(self, mission: RecruitMission) -> bool {
        self.no_scatter & (1 << mission as u32) == 0
    }

    pub fn retaliate(self, mission: RecruitMission) -> bool {
        self.no_retaliation & (1 << mission as u32) == 0
    }
}

impl Battle {
    fn wound_mission(&self, i: usize) -> RecruitMission {
        if self.agents[i].lift[0] != 0 && self.landed_unload_active(i) {
            RecruitMission::Unload
        } else if self.agents[i].hunting {
            RecruitMission::Hunt
        } else if (self.agents[i].scan.hover_move && !self.is_area_watch(i))
            || (self.centering_guard(i) && self.infantry_flight_leg(i))
            || self.scripted_hover_move(i)
        {
            RecruitMission::Move
        } else {
            self.stationary_mission(i)
        }
    }

    /// A reply order requires a living target, even when the hit itself
    /// was eligible for an armed response.
    pub(super) fn retaliation_source(&self, i: usize, source: u32, owner: u8) -> Option<usize> {
        self.response_source(i, source, owner)
            .filter(|&si| self.units[si].hp > 0)
    }

    fn response_source(&self, i: usize, source: u32, owner: u8) -> Option<usize> {
        let a = &self.agents[i];
        let guarding =
            a.order == Order::Idle || a.maneuver == Maneuver::GuardMove || self.centering_guard(i);
        if guarding
            || self.scripted_hover_move(i)
            || (matches!(a.order, Order::Guard { .. }) && self.holds_hover_post(i))
        {
            let mission = self.wound_mission(i);
            let rules = self.combat_damage_rules();
            if !rules.mission_responses.retaliate(mission)
                || (matches!(mission, RecruitMission::Move | RecruitMission::Sticky)
                    && !rules.player_return_fire
                    && self.units[i].kind != KIND_BASE
                    && self.person_controlled(i))
            {
                return None;
            }
        }
        if !self.units[i].has_combat_position()
            || a.sleeping
            || self
                .abilities
                .rows
                .get(i)
                .is_some_and(|row| row.no_retaliation)
        {
            return None;
        }
        let si = self.index_of(source)?;
        // A self-detonating source still owns its hit during the death
        // callback. A projectile outliving its owner has no such contact.
        ((self.units[si].hp > 0 || self.resolving_death_weapon())
            && !self.units[si].in_parasite_limbo()
            && self.hostile_damage_source(i, si, owner)
            && self.auto_target_visible(i, si)
            && self.answers_from_afar(i, si))
        .then_some(si)
    }

    /// Fire from a distance does not draw a person's unit out of its position.
    /// It answers what it can reach or see. Other houses answer everything.
    fn answers_from_afar(&self, i: usize, si: usize) -> bool {
        let Some(sight) = self.agents[i].search.sight else {
            return true;
        };
        let (u, t) = (self.units[i], self.units[si]);
        !self.person_controlled(i)
            || self.threat_distance(self.object_center_256(i), si) <= i128::from(sight) * 256 + 128
            || self.in_attack_range(i, si, super::chebyshev(u.x, u.y, t.x, t.y))
    }

    /// A named house reacts to damage on its own unless a person commands
    /// it. Alliances and passive economy settings do not grant command.
    fn autonomous_wound_response(&self, i: usize) -> bool {
        if self.campaign && self.controlling_house(i).is_some() {
            !self.person_controlled(i)
        } else {
            self.computer_controlled(i)
        }
    }

    pub(super) fn scatter_on_wound(&mut self, i: usize, source: u32, source_side: u8) {
        let u = self.units[i];
        let a = &self.agents[i];
        // A surviving computer engineer queues Hunt from Guard or Area
        // Guard, even when the weapon has no live shooter or scatter fails.
        // Remember the mission before changing the locomotor destination.
        let hunt = u.hp > 0
            && u.kind == KIND_INFANTRY
            && a.special.engineer
            && !a.sleeping
            && !a.hunting
            && matches!(
                self.wound_mission(i),
                RecruitMission::Guard | RecruitMission::AreaGuard
            )
            && (if a.engineer_target.is_some() {
                a.scan.errand == Errand::Guard
            } else {
                matches!(a.order, Order::Idle | Order::Guard { .. })
                    && matches!(a.maneuver, Maneuver::None | Maneuver::Hold)
                    || a.maneuver == Maneuver::GuardMove
            })
            && self.autonomous_wound_response(i);
        self.scatter_sentry(i, source, source_side);
        if hunt {
            let a = &mut self.agents[i];
            a.hunting = true;
            a.scan.visit = self.tick.saturating_add(1);
        }
    }

    /// An automatic sidestep may already have reserved a spot. A frightened
    /// walker can redirect its next leg without interrupting the current one.
    fn flee_attacker(&mut self, i: usize, source: u32) {
        let Some(si) = self.index_of(source) else {
            return;
        };
        if si == i || !self.units[si].has_combat_position() {
            return;
        }
        let [x, y, _] = self.surface_position_at(i).0;
        let [sx, sy, _] = self.surface_position_at(si).0;
        let yaw = super::turret::yaw32_from_delta(x - sx, y - sy);
        let start = self.scatter_jitter(super::infantry_scatter::scatter_octant(yaw));
        self.ensure_occupancy();
        if let Some((x, y)) = self.scatter_neighbor(i, None, start) {
            let a = &mut self.agents[i];
            a.order = Order::Move { x, y };
            a.maneuver = Maneuver::GuardMove;
            a.path_outside = false;
        }
    }

    fn scatter_sentry(&mut self, i: usize, source: u32, source_side: u8) {
        let u = self.units[i];
        let a = &self.agents[i];
        let rules = self.combat_damage_rules();
        let flee = source != 0 && a.motion.posture.fraidycat && self.is_walking_infantry(i);
        let redirect = flee
            && a.engineer_target.is_none()
            && a.garrison_target.is_none()
            && a.move_cooldown != 0
            && !self.walking_to_post(i)
            && matches!(
                (a.order, a.maneuver),
                (Order::Idle, Maneuver::None | Maneuver::Hold)
                    | (Order::Move { .. }, Maneuver::GuardMove)
            );
        if u.hp <= 0
            || !matches!(u.kind, KIND_INFANTRY | KIND_TANK)
            || (!redirect
                && (a.order != Order::Idle
                    || !matches!(a.maneuver, Maneuver::None | Maneuver::Hold)
                    || a.move_cooldown != 0))
            || self.guard_unavailable(i)
            || a.sleeping
            || a.hunting
            || a.ground_handoff
            || a.mobility == MOBILITY_FLY
            || a.motion.guard_station.is_some()
            || !self.unit_mobile(i)
        {
            return;
        }
        let mission = self.wound_mission(i);
        // A vehicle cannot leave a fixed post or an unload, even when a
        // mission explicitly permits scattering. Foot traffic can step aside.
        if !rules.mission_responses.scatter(mission)
            || (u.kind == KIND_TANK
                && matches!(mission, RecruitMission::Sticky | RecruitMission::Unload))
        {
            return;
        }
        if !rules.player_scatter
            && !self.autonomous_wound_response(i)
            && !self
                .abilities
                .rows
                .get(i)
                .is_some_and(|row| row.veteran.has_ability(ability_bits::SCATTER))
        {
            return;
        }
        // Opportunity fire keeps the navigation order idle. A sentry with
        // a live firing contact still holds its ground between shots.
        if let Order::Guard { target } = self.weapon_order(i)
            && self.maneuver_target_valid(i, target)
        {
            return;
        }
        // An available counter takes priority over evasion. Existing fire
        // admission decides whether to hold position or pursue the attacker.
        if self.has_weapon(i)
            && let Some(si) = self.response_source(i, source, source_side)
            && self.can_engage_target(i, si)
        {
            let target = self.units[si];
            if target.hp <= 0
                && self.is_ground_drive(i)
                && a.ground_guard.is_some()
                && !a.worker
                && a.maneuver == Maneuver::None
                && self.in_attack_range(i, si, super::chebyshev(u.x, u.y, target.x, target.y))
            {
                self.finish_counterattack_at_visit(i);
            }
            return;
        }
        if self.factory_delivering(i)
            || self.facility_contact(u.id)
            || self.unloading_on_ground(u.id)
            || self.boarding_destination(u.id).is_some()
            || self.unit_order_depth(u.id) != 0
            || self.is_deployed(u.id)
            || self.changing_deployment(i)
            || (a.worker && a.ground_guard.is_none())
        {
            return;
        }
        if redirect {
            self.flee_attacker(i, source);
            return;
        }
        let destination = if u.kind == KIND_INFANTRY {
            self.undirected_scatter(i, None)
        } else {
            if a.motion.kind == LocomotorKind::Chrono as u8
                || a.motion.fixed_route
                || !self.body_turn_idle(u.id)
            {
                return;
            }
            self.ensure_occupancy();
            self.nearby_ground_destination(i, self.tick.saturating_sub(1), |_, _| true)
                .map(|(x, y)| Scatter::Nearby(x, y))
        };
        let (x, y, maneuver) = match destination {
            Some(Scatter::Nearby(x, y)) => (x, y, Maneuver::GuardMove),
            Some(Scatter::Move(x, y)) => (x, y, Maneuver::None),
            None => return,
        };
        let agent = &mut self.agents[i];
        agent.order = Order::Move { x, y };
        agent.maneuver = maneuver;
        agent.path_outside = false;
        if u.kind == KIND_INFANTRY && agent.motion.jet != 0 {
            self.begin_scatter_flight(i);
        } else if maneuver == Maneuver::GuardMove && self.is_walking_infantry(i) {
            // Damage runs after the ordinary movement turn. Reserve the
            // destination now, but do not spend next turn's walking update.
            self.resolve_movers(i..i + 1, false);
            self.invalidate_targeting_index();
            if flee && self.agents[i].move_cooldown != 0 {
                self.flee_attacker(i, source);
            }
        }
    }
}

#[cfg(test)]
mod tests;
