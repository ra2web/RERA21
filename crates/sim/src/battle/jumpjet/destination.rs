//! Airships can hover over a roof. Other flyers need a clear column at a
//! landing or firing station even when they remain airborne.
use super::{Battle, KIND_INFANTRY, MOBILITY_LAND, Order};

impl Battle {
    pub(in crate::battle) fn needs_clear_hover(&self, i: usize) -> bool {
        self.agents[i].motion.jet != 0
            && (self.units[i].kind == KIND_INFANTRY || !self.jet_profile(i).balloon_hover)
    }

    /// A clear water cell can still be a hover destination. Touchdown
    /// requires its own surface check. Only an airship may park on a roof.
    pub(in crate::battle) fn hover_ground_open(&self, i: usize, x: i32, y: i32) -> bool {
        self.hover_column_open(i, x, y, false)
    }

    fn hover_column_open(&self, i: usize, x: i32, y: i32, holding: bool) -> bool {
        let Some(cell) = self.cell_index(x, y) else {
            return false;
        };
        // A passing vehicle does not displace a settled attacker.
        let free = |mark: u32| {
            mark == 0
                || mark as usize == i + 1
                || (holding && self.agents[mark as usize - 1].move_cooldown != 0)
        };
        free(self.layer_mark(cell, MOBILITY_LAND))
            && (self.deck_traffic.is_empty() || free(self.deck_mark(cell, true)))
            && !self.occ_covered.contains_key(&cell)
            && !self.apron_cells.contains_key(&cell)
            && !self.has_scenery(x, y)
    }

    /// Another hovering aircraft holds its station. A group fans out as it
    /// arrives without claiming every cell crossed on the way.
    fn can_hold_firing_station(&self, i: usize) -> bool {
        let u = self.units[i];
        let motion = &self.agents[i].motion;
        let holding = motion.jet_leg.turn.is_none() && motion.air_height != 0;
        !self.hover_cell_held(i, u.x, u.y) && self.hover_column_open(i, u.x, u.y, holding)
    }

    /// Drops and drains keep steering over the target after entering range.
    pub(super) fn overhead_station(&self, i: usize, ti: usize, slot: u8) -> Option<[i32; 3]> {
        let gun = &self.agents[i].ballistics[usize::from(slot)];
        if gun.vertical_drop().is_some() && gun.minimum_256 == 0 {
            Some(self.object_center_256(ti))
        } else {
            self.drain_station(i, ti, slot)
        }
    }

    fn follow_airship_target(&self, i: usize, ti: usize) -> bool {
        self.locomotion_active(self.units[ti].id)
            || self
                .select_engage_weapon(i, ti)
                .is_some_and(|(slot, _)| self.overhead_station(i, ti, slot).is_some())
    }

    /// Give the locomotor a legal destination without changing the weapon
    /// target. Retain it while the craft climbs and passes through range.
    pub(super) fn prepare_hover_destination(&mut self, i: usize) {
        let clear = self.needs_clear_hover(i);
        let agent = &self.agents[i];
        // Hunters steer directly at their contact on their own mission clock.
        if !clear && (agent.hunting || !matches!(agent.order, Order::Attack { .. })) {
            return;
        }
        let unit = self.units[i];
        if let Order::Move { x, y } = agent.order {
            if !agent.path_outside
                && !self.hover_ground_open(i, x, y)
                && let Some((x, y)) = self.hunt_nearby(i, (x, y))
            {
                self.agents[i].order = Order::Move { x, y };
            }
            return;
        }
        if !super::has_attack_order(agent.order)
            || self.hover_patrol(i)
            || self.is_braced(i)
            || agent.motion.guard_station.is_some()
            || agent.move_cooldown > 0
            || agent.body.is_none_or(|body| body.scripted)
            || !self.entered_play_area(i)
        {
            return;
        }
        let here = (unit.x, unit.y);
        let previous = agent.firing_goal.filter(|&(x, y)| {
            let cell = (i32::from(x), i32::from(y));
            (cell != here || agent.motion.jet_leg.turn.is_some())
                && !self.hover_cell_held(i, cell.0, cell.1)
                && (!clear || self.hover_ground_open(i, cell.0, cell.1))
        });
        let goal = match agent.order {
            Order::Attack { target } | Order::Guard { target } => {
                let Some(ti) = self.index_of(target) else {
                    self.agents[i].firing_goal = None;
                    return;
                };
                // A different craft may have claimed the roof in flight.
                // Divert before entering its column, even on a direct order.
                if self.drain_station_busy(i, ti) && !self.is_draining(unit.id) {
                    self.leave_drain_station(i, ti);
                    return;
                }
                let t = self.units[ti];
                let d = super::super::chebyshev(unit.x, unit.y, t.x, t.y);
                if !t.has_combat_position()
                    || (!self.combat_may_target(i, ti) && !self.directed_fire(i, ti))
                    || !self.can_engage_target(i, ti)
                    || self.below_weapon_minimum(i, ti, d)
                    || (!clear && self.follow_airship_target(i, ti))
                {
                    None
                } else if previous
                    .is_some_and(|(x, y)| self.fires_from_cell(i, ti, (i32::from(x), i32::from(y))))
                {
                    return;
                } else if self.in_attack_range(i, ti, d)
                    && (!clear || self.can_hold_firing_station(i))
                {
                    None
                } else if matches!(agent.order, Order::Attack { .. }) || self.is_area_watch(i) {
                    self.firing_approach(i, ti, None, self.approach_reset)
                } else {
                    None
                }
            }
            Order::AttackGround { x, y, scenery } => {
                if scenery && !self.has_scenery(x, y) {
                    None
                } else if previous.is_some() {
                    return;
                } else if self.in_ground_range(i, x, y) && self.can_hold_firing_station(i) {
                    None
                } else if let Some((slot, weapon)) = self.ground_weapon(i, x, y) {
                    let gun = agent.ballistics[usize::from(slot)];
                    let range = agent.target_range(weapon.range_256, false);
                    self.seek_ground_firing_cell(i, self.cell_aim_point(x, y), range, gun)
                        .and_then(|(x, y)| Some((x.try_into().ok()?, y.try_into().ok()?)))
                } else {
                    None
                }
            }
            _ => return,
        };
        self.agents[i].firing_goal = goal;
    }
}
