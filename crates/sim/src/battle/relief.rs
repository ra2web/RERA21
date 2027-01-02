//! Help for a building under attack in a mission. A computer house calls its soldiers and
//! vehicles when somebody hits one of its unarmed buildings. The host chooses the helpers,
//! because the choice reads the rules of the unit types and the teams of the mission.
//!
//! A helper either goes for the attacker and returns to the base afterwards, or moves to
//! the building and guards the area around it.

use super::{
    Battle, KIND_BASE, KIND_TANK, MoveSource, Order, home_base::HomeBase, maneuvers::Maneuver,
};
use alloc::vec::Vec;

/// A rescuer looks for the next enemy within this share of its guard range, measured from
/// the building, in percent.
const SEARCH_PERCENT: i64 = 150;
/// Steps between two visits of a rescuer without a target, if the host binds no rate.
const VISIT_TICKS: u32 = 14;

/// One hit that can bring help. Two hits of one step stay two calls.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HelpCall {
    pub victim: u32,
    /// The house that owns the victim.
    pub house: u32,
    pub attacker: u32,
    /// Cell of the victim. A building can fall to the hit that it reports.
    cell: (i32, i32),
}

/// What a unit can do about the attacker of a [`HelpCall`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HelpOffer {
    /// The attacker is its target already.
    Engaged,
    /// Distance to the attacker and reach of the primary weapon, in 1/256 cells.
    Free { distance: i32, reach: i32 },
}

/// The task of a helper.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HelpOrder {
    /// Attack the attacker, then other enemies near the building, then return to the base.
    Rescue,
    /// Guard the area around the building.
    Guard,
    /// Leave the route of a team for one firing position near the attacker.
    Detour,
    /// Keep the place that a team assigned. The attacker becomes the target without a chase.
    Hold,
}

/// Part of the mission of a unit, from the call until it is back on guard.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Relief {
    #[default]
    None,
    Rescue {
        building: u32,
    },
    /// Waits for a place in the base.
    Recalled,
    Returning,
    /// The unit follows its team. The attacker stays its target.
    Holding {
        attacker: u32,
    },
}

impl Relief {
    /// The unit is on a rescue or on its way back.
    pub(super) fn is_active(self) -> bool {
        matches!(self, Self::Rescue { .. } | Self::Recalled | Self::Returning)
    }

    /// Another mission takes over.
    pub(super) fn replace(&mut self) {
        if self.is_active() {
            *self = Self::None;
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct HelpLog {
    /// Hits in simulation order. Hits that the host adds after a step belong to the next one.
    calls: Vec<HelpCall>,
    settled: usize,
    /// Rescuers that need a place in the base of their house.
    recalled: Vec<u32>,
}

impl HelpLog {
    pub(super) fn begin_step(&mut self) {
        self.calls.drain(..self.settled);
        self.settled = 0;
    }

    pub(super) fn finish_step(&mut self) {
        self.settled = self.calls.len();
    }
}

impl Battle {
    /// Calls for help of the last completed step.
    pub fn help_calls(&self) -> &[HelpCall] {
        &self.help.calls[..self.help.settled]
    }

    /// Rescuers without an enemy near the building. The caller sends each one to the base
    /// with [`Self::recall_helper`].
    pub fn take_recalled_helpers(&mut self) -> Vec<u32> {
        core::mem::take(&mut self.help.recalled)
    }

    /// Note a hit on a building, whether or not it does damage. Armed buildings defend
    /// themselves, and a person decides about the own units.
    pub(super) fn call_for_help(&mut self, vi: usize, attacker: u32) {
        if self.campaign && attacker != 0 && self.units[vi].kind == KIND_BASE {
            self.note_help_call(vi, attacker);
        }
    }

    /// A vehicle that its house protects calls for help as well, as long as the damage does
    /// not change its visible condition. The host knows which types are protected.
    pub(super) fn call_for_escort(&mut self, vi: usize, attacker: u32, before: i32) {
        if self.campaign
            && attacker != 0
            && self.units[vi].kind == KIND_TANK
            && self.units[vi].hp > 0
            && self.health_band_of(vi, before) == self.health_band_of(vi, self.units[vi].hp)
        {
            self.note_help_call(vi, attacker);
        }
    }

    fn note_help_call(&mut self, vi: usize, attacker: u32) {
        let Some(house) = self.controlling_house(vi) else {
            return;
        };
        let (side, owner) = (self.units[vi].side, self.agents[vi].house);
        if self.player_controls_owner(side, owner) || self.has_weapon(vi) {
            return;
        }
        // Only soldiers and vehicles bring help. Aircraft, rockets and buildings do not.
        let Some(ai) = self.index_of(attacker) else {
            return;
        };
        if self.units[ai].hp <= 0
            || self.units[ai].in_parasite_limbo()
            || !self.can_watch_area(ai)
            || !self.hostile_contact(vi, ai)
        {
            return;
        }
        self.help.calls.push(HelpCall {
            victim: self.units[vi].id,
            house,
            attacker,
            cell: (self.units[vi].x, self.units[vi].y),
        });
    }

    /// Whether `id` can answer `call`. The caller has checked its house, team and mission.
    pub fn help_offer(&mut self, id: u32, call: HelpCall) -> Option<HelpOffer> {
        let i = self.index_of(id)?;
        let ai = self.index_of(call.attacker)?;
        if self.units[i].hp <= 0
            || self.units[ai].hp <= 0
            || !self.can_watch_area(i)
            || self.agents[i].worker
            || self.is_carried(id)
            || self.bunker_vehicle_link(i).is_some()
            || !self.has_weapon(i)
            || !self.primary_fits(i, ai)
        {
            return None;
        }
        let region = self.search_region(i);
        if region.is_some() && self.island_id(call.cell.0, call.cell.1, false, id) != region {
            return None;
        }
        match self.helper_target(i) {
            Some(target) if target == call.attacker => return Some(HelpOffer::Engaged),
            Some(target)
                if self
                    .index_of(target)
                    .is_some_and(|ti| self.units[ti].hp > 0 && self.has_weapon(ti)) =>
            {
                return None;
            }
            _ => {}
        }
        let (from, to) = (self.object_center_256(i), self.object_center_256(ai));
        let distance = Self::threat_separation(from, to).min(i128::from(i32::MAX)) as i32;
        let reach = self.agents[i].spec.as_ref().map_or(0, |s| s.range_256);
        Some(HelpOffer::Free { distance, reach })
    }

    fn helper_target(&self, i: usize) -> Option<u32> {
        let a = &self.agents[i];
        a.scan.tracking(a.order).or(match a.relief {
            Relief::Holding { attacker } if self.in_script_team(i) => Some(attacker),
            _ => None,
        })
    }

    pub(super) fn in_script_team(&self, i: usize) -> bool {
        self.script_members.binary_search(&self.units[i].id).is_ok()
    }

    /// A secondary weapon does not count, even if the unit could use it here.
    fn primary_fits(&self, i: usize, ai: usize) -> bool {
        let armor = self.agents[ai].spec.map_or(0, |s| s.armor.min(10));
        self.can_engage_target(i, ai)
            && self.agents[i].spec.as_ref().is_none_or(|gun| {
                super::targets_match(gun.targets, self.air_target(ai))
                    && gun.verses[usize::from(armor)] != 0
            })
    }

    /// Give a helper its task. The host has accepted its [`HelpOffer`].
    pub fn send_helper(&mut self, id: u32, call: HelpCall, order: HelpOrder) {
        let Some(i) = self.index_of(id) else { return };
        if !self.campaign || self.winner.is_some() {
            return;
        }
        match order {
            HelpOrder::Rescue => {
                let side = self.units[i].side;
                self.script_attack(side, &[id], call.attacker);
                self.agents[i].relief = Relief::Rescue {
                    building: call.victim,
                };
            }
            HelpOrder::Guard => self.guard_building(i, call),
            HelpOrder::Detour | HelpOrder::Hold => {
                self.agents[i].relief = Relief::Holding {
                    attacker: call.attacker,
                };
                if order == HelpOrder::Detour {
                    self.leave_route_for(i, call.attacker);
                }
            }
        }
    }

    /// The guard starts with the attacker as its contact. Its next visit drops a contact
    /// that is too far from the building, and sends the guard there.
    fn guard_building(&mut self, i: usize, call: HelpCall) {
        let unit = self.units[i];
        let next = self.tick.saturating_add(1);
        let visit = if matches!(self.agents[i].order, Order::Attack { .. }) {
            next
        } else if self.is_area_watch(i) {
            // The mission stays the same, and so does the time of its next visit.
            self.agents[i].scan.visit.max(next)
        } else if self.in_script_team(i) {
            // The line of the team stands for the same mission, but it has no clock. The
            // call can come at any time between two visits.
            next.saturating_add(self.scenario_rng.range(0..=self.area_guard_ticks))
        } else {
            next
        };
        self.order_ids.clear();
        self.order_ids.push(unit.id);
        self.cancel_boarding_for_orders();
        super::turret::cancel_body_turning(&mut self.agents[i].body);
        self.leave_stance(i);
        let post = self
            .place_beside(i, call.victim)
            .unwrap_or((unit.x, unit.y));
        self.scenario_area_guard_at(unit.id, post);
        let target = self.attack_subject(i, call.attacker);
        self.watch_new_contact(i, target);
        let a = &mut self.agents[i];
        a.scan.ordered();
        a.scan.visit = visit;
        a.maneuver = Maneuver::None;
        a.firing_goal = None;
        a.retaliate = false;
        a.order = Order::Guard { target };
    }

    /// The open cell around a building that is nearest to the unit.
    fn place_beside(&mut self, i: usize, building: u32) -> Option<(i32, i32)> {
        let bi = self
            .index_of(building)
            .filter(|&bi| self.units[bi].hp > 0)?;
        let (unit, base) = (self.units[i], self.units[bi]);
        let (w, h) = self.structure_size(building).unwrap_or((1, 1));
        self.ensure_occupancy();
        (base.y - 1..=base.y + h)
            .flat_map(|y| (base.x - 1..=base.x + w).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let inside = (base.x..base.x + w).contains(&x) && (base.y..base.y + h).contains(&y);
                !inside && self.passable_for(x, y, unit.id)
            })
            .min_by_key(|&(x, y)| (x - unit.x).pow(2) + (y - unit.y).pow(2))
    }

    /// The same detour that a hit on a member of a team causes. The route goes on from the
    /// firing position.
    fn leave_route_for(&mut self, i: usize, attacker: u32) {
        let Order::Move { x, y } = self.agents[i].order else {
            return;
        };
        if self.agents[i].maneuver != Maneuver::None {
            return;
        }
        self.stop_ground_track(i);
        self.agents[i].firing_goal = None;
        self.begin_counterattack(i, attacker);
        let a = &mut self.agents[i];
        // Choose the firing position on the next step, before the route can go on.
        a.scan.visit = self.tick.saturating_add(1);
        a.maneuver = Maneuver::WaypointReply {
            x,
            y,
            engage: false,
        };
    }

    /// Run the part of a rescue that has no target. Returns true while it owns the visit.
    pub(super) fn visit_relief(&mut self, i: usize) -> bool {
        let id = self.units[i].id;
        let a = &self.agents[i];
        // Another mission, a team or a new owner has taken over.
        if a.sleeping || a.hunting || self.player_controls_at(i) || self.in_script_team(i) {
            self.agents[i].relief = Relief::None;
            return false;
        }
        let waiting = a.order == Order::Idle && a.maneuver == Maneuver::None;
        match a.relief {
            Relief::Rescue { building } => match a.order {
                Order::Attack { .. } => return false,
                _ if !waiting => self.agents[i].relief = Relief::None,
                _ => {
                    if self.tick >= a.scan.visit {
                        self.seek_near_building(i, building);
                    }
                    return true;
                }
            },
            Relief::Recalled if waiting => return true,
            Relief::Returning if waiting => {
                if a.move_cooldown == 0 && self.tick >= a.scan.visit {
                    self.agents[i].relief = Relief::None;
                    self.scenario_area_guard_at(id, (self.units[i].x, self.units[i].y));
                }
                return true;
            }
            Relief::Returning if matches!(a.order, Order::Move { .. }) => return false,
            _ => self.agents[i].relief = Relief::None,
        }
        false
    }

    /// The best target of the whole map counts only if it is near the building.
    fn seek_near_building(&mut self, i: usize, building: u32) {
        let center = self
            .index_of(building)
            .filter(|&bi| self.units[bi].hp > 0)
            .unwrap_or(i);
        let origin = self.object_center_256(center);
        let near = i64::from(self.watch_radius(i)) * SEARCH_PERCENT / 100;
        let found = self.hunt_foe_from(i, origin).filter(|&target| {
            self.index_of(target)
                .is_some_and(|ti| self.threat_distance(origin, ti) < i128::from(near))
        });
        let rate = self.infantry_attack_ticks.unwrap_or(VISIT_TICKS);
        let delay = self.next_mission_interval(rate);
        if let Some(target) = found {
            self.watch_new_contact(i, target);
            self.assign_explicit_attack(i, target);
        } else {
            self.agents[i].relief = Relief::Recalled;
            self.help.recalled.push(self.units[i].id);
        }
        self.agents[i].scan.visit = self.tick.saturating_add(delay);
    }

    /// Send a rescuer back. It guards the area where it arrives. Without a free place it
    /// stays and guards here.
    pub fn recall_helper(&mut self, id: u32, base: HomeBase) {
        let Some(i) = self.index_of(id) else { return };
        if self.agents[i].relief != Relief::Recalled || self.units[i].hp <= 0 {
            return;
        }
        if let Some((x, y)) = self.draw_post(i, base) {
            let visit = self.agents[i].scan.visit;
            let side = self.units[i].side;
            self.issue_side_move(side, &[id], x, y, MoveSource::Automatic);
            self.agents[i].scan.visit = visit;
        }
        self.agents[i].relief = Relief::Returning;
    }

    /// A rescuer under fire fights for itself from then on, and does not return to the
    /// base. A weaker shooter than its present target does not interest it.
    pub(super) fn end_rescue_for(&mut self, i: usize, attacker: usize) -> bool {
        let origin = self.object_center_256(i);
        let score = |ti| self.threat_score(i, ti, self.threat_distance(origin, ti));
        if let Order::Attack { target } = self.agents[i].order
            && let Some(ti) = self.index_of(target)
            && ti != attacker
            && score(attacker) < score(ti)
        {
            return false;
        }
        self.agents[i].relief = Relief::None;
        true
    }

    /// Every field that decides the next visit of a helper.
    pub(super) fn stamp_relief(&self, i: usize, state: &mut super::SyncStamp) {
        let (kind, subject) = match self.agents[i].relief {
            Relief::None => return,
            Relief::Rescue { building } => (1, building),
            Relief::Recalled => (2, 0),
            Relief::Returning => (3, 0),
            Relief::Holding { attacker } => (4, attacker),
        };
        state.word(self.units[i].id);
        state.word(kind);
        state.word(subject);
    }
}

#[cfg(test)]
mod tests;
