//! Map sleep / wake and campaign hunt missions.

use super::{Battle, KIND_BASE, Order, SIDE_ENEMY, SIDE_PLAYER, maneuvers::Maneuver};
use alloc::vec::Vec;

mod approach;
mod threat;

#[derive(Clone, Debug)]
pub(super) struct GroundHunt {
    rate: u32,
    /// Usually empty. Some maps assign ids in a different order from placement.
    placement: Vec<u32>,
    /// Current roster slots dispatched by the ordered pass. Only reordered
    /// maps need this scratch space. A new unit can reuse a vacated slot.
    pub(super) dispatched: Vec<bool>,
}

/// Idle hunt retries are spaced 15 ticks apart, dispersed by unit id.
const HUNT_RETRY_PERIOD: u32 = 15;

impl Battle {
    /// Reconsider a held approach when the target moves outside this
    /// multiple of the approach radius, independently of a mission clock.
    pub fn set_approach_reset(&mut self, multiplier: u32) {
        self.approach_reset = multiplier;
    }

    /// The Hunt clock is independent of takeoff, hovering and landing.
    pub fn set_rotor_hunt_ticks(&mut self, ticks: u32) {
        self.rotor_hunt_ticks = Some(ticks);
    }

    /// Set the mission rate independently of Guard, Attack and weapon reload.
    pub fn configure_ground_hunt(&mut self, rate: u32, reset: u32, placements: &[(u32, u8)]) {
        // Formation ids reflect placement priority, not mission visitation.
        // Preserve the authored interleaving of vehicles and foot soldiers
        // only if the ordinary id pass would visit them out of order.
        let mobile = placements.iter().map(|&(id, _)| id).filter(|&id| {
            self.index_of(id).is_some_and(|i| {
                self.agents[i].motion.jet != 0
                    || self.is_ground_drive(i)
                    || self.is_walking_infantry(i)
            })
        });
        let placement = if mobile.clone().is_sorted() {
            Vec::new()
        } else {
            mobile.collect()
        };
        self.set_approach_reset(reset);
        self.ground_hunt = Some(GroundHunt {
            rate,
            placement,
            dispatched: Vec::new(),
        });
    }

    pub(super) fn timed_jet_hunter(&self, i: usize) -> bool {
        let a = &self.agents[i];
        a.hunting && a.motion.jet != 0 && self.campaign && self.rotor_hunt_ticks.is_some()
    }

    pub(super) fn timed_hunter(&self, i: usize) -> bool {
        self.timed_ground_hunter(i) || self.timed_jet_hunter(i)
    }

    pub(super) fn timed_ground_hunter(&self, i: usize) -> bool {
        let a = &self.agents[i];
        // Skirmish has no campaign hunt pass. Its mobile units must continue
        // to visit Hunt after berserk clears. Engineers have a capture search.
        a.hunting
            && !a.special.engineer
            && a.mobility != super::MOBILITY_FLY
            && !self.timed_jet_hunter(i)
            && (!self.campaign
                || self.is_berserk(self.units[i].id)
                || (self.ground_hunt.is_some() && a.spec.is_some() && self.is_ground_drive(i)))
    }

    /// The active mission owns the object's turn in the scenario sequence.
    /// Changing from Guard to Capture must not move it behind the other guards.
    fn visit_placed_mobile(&mut self, explored: &dyn Fn(u8, i32, i32) -> bool) {
        let Some(config) = &mut self.ground_hunt else {
            return;
        };
        config.dispatched.clear();
        if config.placement.is_empty() {
            return;
        }
        let mut ids = core::mem::take(&mut config.placement);
        let mut dispatched = core::mem::take(&mut config.dispatched);
        dispatched.resize(self.units.len(), false);
        ids.retain(|&id| {
            let Some(i) = self.index_of(id) else {
                return false;
            };
            if self.units[i].hp <= 0 || dispatched[i] {
                return false;
            }
            if self.agents[i].worker && !self.agents[i].hunting {
                self.visit_placed_miner_guard(i);
            } else {
                self.visit_mobile_mission(i, explored);
            }
            dispatched[i] = true;
            true
        });
        if let Some(config) = &mut self.ground_hunt {
            config.placement = ids;
            config.dispatched = dispatched;
        }
    }

    /// Mark living non-building units as sleeping (suppresses autonomous fire).
    /// In skirmish only map-owned noncombatants may receive this mission.
    pub fn scenario_sleep(&mut self, ids: &[u32]) {
        if self.winner.is_some() {
            return;
        }
        for &id in ids {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            let u = self.units[i];
            if u.hp <= 0 || u.kind == KIND_BASE || (!self.campaign && u.side != super::SIDE_NEUTRAL)
            {
                continue;
            }
            self.agents[i].sleeping = true;
            self.agents[i].retaliate = false;
        }
    }

    /// Clear sleep only on units that are already marked sleeping.
    /// Active (non-sleeping) units are left unchanged.
    pub fn scenario_wake(&mut self, ids: &[u32]) {
        if self.winner.is_some() {
            return;
        }
        for &id in ids {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            let u = self.units[i];
            if u.hp <= 0 || u.kind == KIND_BASE || (!self.campaign && u.side != super::SIDE_NEUTRAL)
            {
                continue;
            }
            if !self.agents[i].sleeping {
                continue;
            }
            self.agents[i].sleeping = false;
        }
    }

    /// Cancel orders / board / garrison / capture and begin map-wide hunt.
    /// Return only the accepted workers so they can release their old jobs.
    /// Drives and jumpjets with a bound mission rate acquire on their
    /// first visit. Other units acquire immediately and stagger idle retries.
    pub fn scenario_hunt(&mut self, ids: &[u32]) -> &[u32] {
        self.scenario_hunt_at(ids, None)
    }

    fn hunt_rally_only(&self, i: usize) -> bool {
        self.abilities.rows[i].stupid_hunt
            || !(self.has_weapon(i)
                || (self.agents[i].special.engineer && self.computer_controlled(i)))
    }

    /// A house-wide Hunt gives noncombatants one trip to the opposing
    /// base. They do not acquire a weapon target or enter the Hunt loop.
    pub fn scenario_hunt_at(&mut self, ids: &[u32], base: Option<(i32, i32)>) -> &[u32] {
        if !self.campaign || self.winner.is_some() || ids.is_empty() {
            return &[];
        }
        let base = base.filter(|&(x, y)| self.in_bounds(x, y));
        self.order_ids.clear();
        for &id in ids {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            let u = self.units[i];
            if !u.has_combat_position() || u.kind == KIND_BASE {
                continue;
            }
            if u.side != SIDE_PLAYER && u.side != SIDE_ENEMY {
                continue;
            }
            // An armed ore truck can leave its route. Other workers include
            // attached aircraft and infantry assigned to a mobile depot.
            let a = &self.agents[i];
            if a.worker
                && (u.kind != super::KIND_TANK
                    || a.mobility == super::MOBILITY_FLY
                    || a.spec.is_none())
            {
                continue;
            }
            if self.hunt_rally_only(i)
                && (base.is_none()
                    || u.side == SIDE_PLAYER
                    || a.mobility == super::MOBILITY_FLY
                    || !self.unit_mobile(i))
            {
                continue;
            }
            self.order_ids.push(id);
        }
        self.order_ids.sort_unstable();
        self.order_ids.dedup();
        if self.order_ids.is_empty() {
            return &[];
        }
        let mut selected = core::mem::take(&mut self.order_ids);
        self.cancel_boarding(&selected);
        self.cancel_garrison(&selected);
        self.cancel_capture(&selected);
        // Switch the entire group, then let the economy release dock claims
        // for workers only. Reuse the selection in its original sorted order.
        selected.retain(|&id| {
            let Some(i) = self.index_of(id) else {
                return false;
            };
            if self.hunt_rally_only(i) {
                self.agents[i].sleeping = false;
                self.order_ids.push(id);
            } else {
                self.begin_hunt(i);
            }
            self.agents[i].worker
        });
        if !self.order_ids.is_empty()
            && let Some((x, y)) = base
        {
            self.commit_side_move(x, y, super::MoveSource::Automatic);
        }
        self.order_ids = selected;
        &self.order_ids
    }

    pub fn hunt_after_control(&mut self, id: u32) {
        let Some(i) = self.index_of(id) else { return };
        if !self.computer_controlled(i)
            || !self.units[i].has_combat_position()
            || self.units[i].kind == KIND_BASE
            || self.agents[i].worker
            || !(self.agents[i].special.engineer || self.has_weapon(i))
        {
            return;
        }
        self.cancel_boarding(&[id]);
        self.cancel_garrison(&[id]);
        self.cancel_capture(&[id]);
        self.cancel_entry(&[id]);
        self.leave_stance(i);
        self.begin_hunt(i);
    }

    pub(super) fn begin_hunt(&mut self, i: usize) {
        self.agents[i].waiting_harvest = false;
        self.agents[i].garrison_target = None;
        self.agents[i].engineer_target = None;
        self.agents[i].sleeping = false;
        self.agents[i].hunting = true;
        self.agents[i].relief.replace();
        self.agents[i].retaliate = false;
        self.agents[i].maneuver = Maneuver::None;
        // Leaving a team replaces the mission, but not a journey already
        // under way. A successful search will redirect it on the next visit.
        let prior = self.agents[i].order;
        let approach = self.agents[i].firing_goal;
        if matches!(prior, Order::Attack { .. }) {
            self.drop_attack_target(i);
        } else if !self.moving_hunter(i) {
            self.agents[i].order = Order::Idle;
        }
        self.agents[i].firing_goal = None;
        // Engineers visit the same Hunt mission with their capture scanner.
        if self.agents[i].special.engineer || self.timed_hunter(i) {
            self.agents[i].scan.visit = self.tick.saturating_add(1);
            return;
        }
        if let Some(target) = self.hunt_nearest_foe(i) {
            self.watch_new_contact(i, target);
            // A repeated Hunt may arrive mid-stride. Retain the last
            // approach until the walker can recalculate it at footfall.
            if prior == (Order::Attack { target }) && self.moving_hunter(i) {
                self.agents[i].firing_goal = approach;
            }
            self.agents[i].order = Order::Attack { target };
        }
    }

    fn land_hunter(&self, i: usize) -> bool {
        let a = &self.agents[i];
        a.hunting
            && self.campaign
            && !a.special.engineer
            && (self.is_ground_drive(i) || self.is_walking_infantry(i))
            && !self.is_berserk(self.units[i].id)
    }

    fn moving_hunter(&self, i: usize) -> bool {
        matches!(self.agents[i].order, Order::Move { .. }) && self.land_hunter(i)
    }

    /// A lost weapon contact leaves the ground hunter's navigation cell
    /// intact. Keep searching on the same clock while travelling there.
    pub(super) fn drop_attack_target(&mut self, i: usize) {
        if self.agents[i].firing_goal.is_some() && self.land_hunter(i) {
            self.resume_firing_approach(i);
        } else {
            if self.campaign && matches!(self.agents[i].order, Order::Attack { .. }) {
                self.resume_house_guard(i);
            }
            self.agents[i].order = Order::Idle;
        }
    }

    /// A computer vehicle leaving Attack takes the current owner's duty.
    /// A high-IQ house retains an existing post; a new one starts here.
    fn resume_house_guard(&mut self, i: usize) {
        let a = &self.agents[i];
        if !self.is_ground_drive(i)
            || a.hunting
            || a.worker
            || a.sleeping
            || a.relief.is_active()
            || self.is_sticky_watch(i)
            || self.person_controlled(i)
            || self.script_members.binary_search(&self.units[i].id).is_ok()
        {
            return;
        }
        let Some(area) = self.mission_area_duty(i) else {
            return;
        };
        if area || self.abilities.rows[i].guard_area {
            if !self.is_area_watch(i) {
                self.begin_area_watch(i, self.tick.saturating_add(1));
            }
        } else if let Some(rate) = self.infantry_guard_ticks {
            self.leave_sentry_post(i);
            self.scenario_ground_guard(self.units[i].id, rate);
        }
    }

    pub(super) fn finishing_hunt_drive(&self, i: usize) -> bool {
        self.moving_hunter(i) && self.is_ground_drive(i)
    }

    /// Only an actual vehicle arrival ends a targetless Hunt. A foot unit
    /// or a vehicle stalled short of its destination keeps its mission.
    pub(super) fn finish_hunt_drive(&mut self, i: usize) {
        if !self.finishing_hunt_drive(i) {
            return;
        }
        self.agents[i].hunting = false;
        if self.agents[i].ground_guard.is_none()
            && !self.agents[i].worker
            && !self.abilities.rows[i].guard_area
            && let Some(rate) = self.infantry_guard_ticks
        {
            self.scenario_ground_guard(self.units[i].id, rate);
        }
    }

    /// Keep a valid target. Timed missions share the mobile turn with Guard.
    pub(super) fn tick_hunters(&mut self, explored: &dyn Fn(u8, i32, i32) -> bool) {
        if !self.campaign || self.winner.is_some() {
            return;
        }
        for ui in 0..self.units.len() {
            if !self.agents[ui].hunting
                || self.is_draining(self.units[ui].id)
                || self.parachuting_at(ui)
                || self.units[ui].in_parasite_limbo()
            {
                continue;
            }
            let landing = core::mem::take(&mut self.agents[ui].landing_search);
            if self.units[ui].hp <= 0 || self.units[ui].kind == KIND_BASE {
                self.agents[ui].hunting = false;
                continue;
            }
            let side = self.units[ui].side;
            if side != SIDE_PLAYER
                && side != SIDE_ENEMY
                && self.controlling_house(ui).is_none()
                && !self.is_berserk(self.units[ui].id)
            {
                self.agents[ui].hunting = false;
                continue;
            }
            if self.timed_hunter(ui) {
                continue;
            }
            if let Order::Attack { target } = self.agents[ui].order {
                if let Some(ti) = self.index_of(target)
                    && self.units[ti].hp > 0
                    && self.can_engage_target(ui, ti)
                {
                    continue;
                }
                self.drop_attack_target(ui);
            }
            if self.agents[ui].order != Order::Idle && !self.moving_hunter(ui) {
                continue;
            }
            if !self.has_weapon(ui) {
                continue;
            }
            let id = self.units[ui].id;
            if !landing && self.tick % HUNT_RETRY_PERIOD != id % HUNT_RETRY_PERIOD {
                continue;
            }
            if let Some(target) = self.hunt_nearest_foe(ui) {
                self.watch_new_contact(ui, target);
                self.agents[ui].order = Order::Attack { target };
                self.agents[ui].retaliate = false;
                self.agents[ui].maneuver = Maneuver::None;
            }
        }
        self.visit_placed_mobile(explored);
    }

    pub(super) fn visit_hunt(&mut self, ui: usize) {
        let a = &self.agents[ui];
        if a.sleeping
            || self.is_draining(self.units[ui].id)
            || a.motion.descent.is_some()
            || self.tick < a.scan.visit
            || (!matches!(a.order, Order::Attack { .. } | Order::Idle) && !self.moving_hunter(ui))
        {
            return;
        }
        let flying = self.timed_jet_hunter(ui);
        let rate = if flying {
            self.rotor_hunt_ticks
        } else {
            self.ground_hunt.as_ref().map(|config| config.rate)
        }
        .or(self.abilities.globals.hunt_ticks)
        .unwrap_or(HUNT_RETRY_PERIOD);
        // Refresh the search deadline even when retaining a live contact.
        // The next mission interval is drawn only after the approach visit.
        self.agents[ui]
            .scan
            .schedule(self.tick, self.targeting_delay, &mut self.scenario_rng);
        let held = match self.agents[ui].order {
            Order::Attack { target } => self.index_of(target).filter(|&ti| {
                self.units[ti].hp > 0
                    && self.combat_may_target(ui, ti)
                    && self.can_engage_target(ui, ti)
                    && self.auto_target_visible(ui, ti)
            }),
            _ => None,
        };
        let contact = held.or_else(|| self.hunt_nearest_foe(ui).and_then(|id| self.index_of(id)));
        if let Some(ti) = contact {
            let target = self.units[ti].id;
            if held.is_none() {
                self.watch_new_contact(ui, target);
            }
            let previous = held.and(self.agents[ui].firing_goal);
            self.agents[ui].order = Order::Attack { target };
            self.agents[ui].retaliate = false;
            // Flight owns its approach throughout climb and cruise. Only a
            // surface vehicle reserves a firing cell during the mission visit.
            if !flying {
                self.ensure_occupancy();
                self.agents[ui].firing_goal =
                    self.hunt_approach(ui, ti, previous, self.approach_reset);
            }
        } else if !self.moving_hunter(ui) {
            self.drop_attack_target(ui);
            self.agents[ui].firing_goal = None;
        }
        let interval = self.next_mission_interval(rate);
        self.agents[ui].scan.visit = self.tick.saturating_add(interval);
    }

    /// Hunt ranks contacts from the mobile search origin. Berserk units
    /// also consider members of their own side.
    /// Skips targets that fail [`Battle::can_engage_target`] (weapon / captive rules)
    /// or [`Battle::auto_target_visible`] (cloak / disguise), matching auto-acquire.
    pub(super) fn hunt_nearest_foe(&mut self, ui: usize) -> Option<u32> {
        // A global search measures between object centers in world units.
        // Using cell rings here collapses entire rows of distinct targets.
        self.hunt_foe_from(ui, self.object_center_256(ui))
    }

    /// The same search for a unit that looks after another place.
    pub(super) fn hunt_foe_from(&mut self, ui: usize, origin: [i32; 3]) -> Option<u32> {
        if !self.has_weapon(ui) {
            return None;
        }
        if self.control_primary(&self.agents[ui]) && !self.control_can_auto_acquire(ui) {
            return None;
        }
        if self.is_berserk(self.units[ui].id) {
            return self.berserk_hunt_target(ui);
        }
        let region = self.search_region(ui);
        let mut best = None;
        for (ti, u) in self.units.iter().enumerate() {
            if !u.has_combat_position() || !self.combat_may_target(ui, ti) {
                continue;
            }
            if !self.in_search_region(ti, region) {
                continue;
            }
            if !self.acquisition_candidate(ui, ti)
                || !self.can_engage_target(ui, ti)
                || !self.worth_firing_at(ui, ti)
            {
                continue;
            }
            if !self.auto_target_visible(ui, ti) {
                continue;
            }
            let distance = self.threat_distance(origin, ti);
            let key = (-self.threat_score(ui, ti, distance), u.id);
            if best.is_none_or(|old| key < old) {
                best = Some(key);
            }
        }
        best.map(|(_, id)| self.attack_subject(ui, id))
    }
}

#[cfg(test)]
mod tests;
