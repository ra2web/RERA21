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
        if !self.campaign || self.winner.is_some() || ids.is_empty() {
            return &[];
        }
        self.order_ids.clear();
        for &id in ids {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            let u = self.units[i];
            if u.hp <= 0 || u.kind == KIND_BASE {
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
            if !self.has_weapon(i) && !(a.special.engineer && self.computer_controlled(i)) {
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
            self.begin_hunt(i);
            self.agents[i].worker
        });
        self.order_ids = selected;
        &self.order_ids
    }

    pub fn hunt_after_control(&mut self, id: u32) {
        let Some(i) = self.index_of(id) else { return };
        if !self.computer_controlled(i)
            || self.units[i].hp <= 0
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
        self.agents[i].garrison_target = None;
        self.agents[i].engineer_target = None;
        self.agents[i].sleeping = false;
        self.agents[i].hunting = true;
        self.agents[i].firing_goal = None;
        self.agents[i].retaliate = false;
        self.agents[i].maneuver = Maneuver::None;
        // Engineers visit the same Hunt mission with their capture scanner.
        if self.agents[i].special.engineer || self.timed_hunter(i) {
            self.agents[i].scan.visit = self.tick.saturating_add(1);
            self.agents[i].order = Order::Idle;
            return;
        }
        if let Some(target) = self.hunt_nearest_foe(i) {
            self.agents[i].order = Order::Attack { target };
        } else {
            self.agents[i].order = Order::Idle;
        }
    }

    /// Keep a valid target. Timed missions share the mobile turn with Guard.
    pub(super) fn tick_hunters(&mut self, explored: &dyn Fn(u8, i32, i32) -> bool) {
        if !self.campaign || self.winner.is_some() {
            return;
        }
        for ui in 0..self.units.len() {
            if !self.agents[ui].hunting || self.parachuting_at(ui) {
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
                self.agents[ui].order = Order::Idle;
            }
            if !matches!(self.agents[ui].order, Order::Idle) {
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
            || a.motion.descent.is_some()
            || self.tick < a.scan.visit
            || !matches!(a.order, Order::Attack { .. } | Order::Idle)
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
        } else {
            self.agents[ui].order = Order::Idle;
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
        // A global search measures between object centers in world units.
        // Using cell rings here collapses entire rows of distinct targets.
        let origin = self.object_center_256(ui);
        let mut best = None;
        for (ti, u) in self.units.iter().enumerate() {
            if u.hp <= 0 || !self.combat_may_target(ui, ti) {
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
        best.map(|(_, id)| id)
    }
}

#[cfg(test)]
mod tests;
