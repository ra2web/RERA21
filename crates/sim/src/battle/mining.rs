//! Mineral traffic uses the real work cell for braking and the nearest
//! accessible edge for pathfinding when another ground unit is on that cell.

use super::{Battle, KIND_BASE, Order};

/// Who initiates the ground move determines the center of its vacancy search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BerthRelease {
    /// Refinery supporting an empty harvester at the end of its mission.
    Exhausted(u32),
    /// Conventional harvester entering an occupied berth.
    Requested(u32),
}

impl Battle {
    /// Campaign allies can have their own economy even though they do not
    /// occupy a skirmish combat seat. Passive scenery never runs a mine.
    pub fn mining_side(&self, side: u8) -> bool {
        if self.campaign {
            matches!(
                side,
                super::SIDE_PLAYER | super::SIDE_ENEMY | super::SIDE_ALLY
            )
        } else {
            self.is_combatant(side)
        }
    }

    /// Work orders share automatic pathfinding in both modes. Keep the
    /// skirmish strategy API and the campaign team-script API separate.
    pub fn move_computer_worker(&mut self, side: u8, id: u32, x: i32, y: i32) {
        if side == super::SIDE_PLAYER
            || self.winner.is_some()
            || !self.mining_side(side)
            || self.is_controlled(id)
        {
            return;
        }
        // A harvest revisit is not a new drive. Replacing the same order
        // would also discard the gun's opportunity target and the route.
        if let Some(i) = self.index_of(id) {
            let a = &self.agents[i];
            if a.worker
                && a.outside_source == super::MoveSource::Automatic
                && a.maneuver == super::maneuvers::Maneuver::None
                && a.order == (Order::Move { x, y })
            {
                return;
            }
        }
        self.issue_side_move(side, &[id], x, y, super::MoveSource::Automatic);
    }

    /// Contact is negotiated between object centres, before choosing a
    /// berth. The cell already reserved by a moving worker is not its centre.
    pub fn refinery_in_range(&self, worker: u32, refinery: u32, cells: u32) -> bool {
        let (Some(i), Some(j)) = (self.index_of(worker), self.index_of(refinery)) else {
            return false;
        };
        if self.units[i].hp <= 0 || self.units[j].hp <= 0 || self.units[j].kind != KIND_BASE {
            return false;
        }
        let from = self.object_center_256(i);
        let to = self.object_center_256(j);
        let square = (0..3).fold(0u64, |sum, axis| {
            sum.saturating_add(u64::from(from[axis].abs_diff(to[axis])).pow(2))
        });
        let limit = u64::from(cells) * 256;
        super::range_square(square) < (limit + 1).saturating_pow(2)
    }

    /// A blocked recall can become a ground approach. Only the next
    /// cell of that drive can ask a stationary guard to scatter. Working
    /// harvesters have their own mission and do not participate in traffic.
    pub fn clear_berth_approach(&mut self, driver: u32, blocker: u32) -> bool {
        let (Some(i), Some(j)) = (self.index_of(driver), self.index_of(blocker)) else {
            return false;
        };
        let from = self.units[i];
        let to = self.units[j];
        !self.agents[j].worker
            && self.agents[j].ground_guard.is_some()
            && super::chebyshev(from.x, from.y, to.x, to.y) == 1
            && !self.worker_in_transit(driver)
            && self.declared_ally(j, i)
            && self.friendly_roadblock(i, j)
            && self.displace_guard_vehicle(j)
    }

    /// A returning vehicle requests room at the occupied cell. An exhausted
    /// worker leaving on its own searches around the refinery instead.
    pub fn yield_refinery_cell(&mut self, id: u32, cause: BerthRelease) -> Option<(i32, i32)> {
        let i = self.index_of(id)?;
        let u = self.units[i];
        if u.hp <= 0 || !self.idle_vehicle_can_move(i) || self.in_chrono_transition(id) {
            return None;
        }
        let target = match cause {
            BerthRelease::Exhausted(pad) => {
                let k = self.index_of(pad)?;
                let [x, y, _] = self.object_center_256(k);
                (x / 256, y / 256)
            }
            BerthRelease::Requested(requester) => {
                if !self
                    .index_of(requester)
                    .is_some_and(|j| self.declared_ally(i, j))
                {
                    return None;
                }
                (u.x, u.y)
            }
        };
        let (x, y) = self.vacant_ground_for_vehicle(i, target)?;
        self.guard_move_to(i, x, y).then_some((x, y))
    }

    /// A completed departure enters idle under the current owner's authority.
    /// A remote human seat has the same control over its miners as a local one.
    pub fn worker_auto_harvest_on_arrival(&self, id: u32) -> bool {
        self.index_of(id)
            .is_some_and(|i| self.computer_controlled(i))
    }

    /// Drop only the navigation order. An already committed crossing still
    /// coasts to its own terminal sample before the berth can take over.
    pub fn end_worker_approach(&mut self, id: u32) {
        if self.worker_move_active(id, false)
            && let Some(i) = self.index_of(id)
        {
            self.agents[i].order = Order::Idle;
        }
    }

    /// Resolve a resource click against the ground lease at the command
    /// boundary. A vehicle that just began its crossing in this pass got its
    /// new head cell after the input decision. Aircraft have no ground claim.
    pub fn another_vehicle_on_ore(&self, id: u32, x: i32, y: i32) -> bool {
        let Some(cell) = self.cell_index(x, y) else {
            return false;
        };
        if let Some(mark) = self.layer_mark(cell, super::MOBILITY_LAND).checked_sub(1) {
            let i = mark as usize;
            let Some(u) = self.units.get(i) else {
                return false;
            };
            if !self.agents[i].ground_handoff {
                return u.id != id && u.hp > 0 && u.kind == super::KIND_TANK;
            }
        }
        // A vacated cell may already hold the next vehicle. Use the first
        // departure, ignoring a removed actor or a fresh instance of its ID.
        self.order_bank
            .vacated_ground
            .iter()
            .find(|&&(old, _)| old == cell)
            .is_some_and(|&(_, prior)| {
                prior != id
                    && self.index_of(prior).is_some_and(|i| {
                        self.agents[i].ground_handoff
                            && self.units[i].hp > 0
                            && self.units[i].kind == super::KIND_TANK
                    })
            })
    }

    /// A work order targets the deposit itself. Only the path, never the
    /// command, may substitute an adjacent cell for an occupied deposit.
    pub(super) fn pin_resource_target(&mut self, id: u32, x: i32, y: i32) {
        if let Some(i) = self.index_of(id)
            && self.agents[i].worker
            && matches!(self.agents[i].order, Order::Move { .. })
        {
            self.agents[i].order = Order::Move { x, y };
        }
    }

    /// Called immediately before the simulation step. A replacement order
    /// cancels the approach, even when it names the same destination.
    pub fn prepare_mining_approach(&mut self, id: u32, cell: (i32, i32)) {
        let Some(i) = self.index_of(id) else { return };
        let agent = &mut self.agents[i];
        if agent.worker && matches!(agent.order, Order::Move { x, y } if (x, y) == cell) {
            agent.motion.mining_approach = self.tick.saturating_add(1);
        }
    }

    pub(super) fn mining_approach(
        &mut self,
        id: u32,
        from: (i32, i32),
        cell: (i32, i32),
    ) -> Option<(i32, i32)> {
        let i = self.index_of(id)?;
        let a = &self.agents[i];
        if self.tick == 0
            || a.motion.mining_approach != self.tick
            || !a.worker
            || !matches!(a.order, Order::Move { x, y } if (x, y) == cell)
            || self.mineral_occupant(cell.0, cell.1)? == KIND_BASE
        {
            return None;
        }
        if from.0.abs_diff(cell.0).max(from.1.abs_diff(cell.1)) == 1 {
            // This crossing reached its terminal center but the work cell
            // is still occupied. End the drive before the next Harvest visit.
            let a = &mut self.agents[i];
            a.order = Order::Idle;
            a.motion.sail = Default::default();
            return Some(from);
        }
        let mut best = None;
        for y in cell.1 - 1..=cell.1 + 1 {
            for x in cell.0 - 1..=cell.0 + 1 {
                if !self.passable_for(x, y, id) {
                    continue;
                }
                let dx = i64::from(from.0) - i64::from(x);
                let dy = i64::from(from.1) - i64::from(y);
                let key = (dx * dx + dy * dy, y, x);
                if best.is_none_or(|old| key < old) {
                    best = Some(key);
                }
            }
        }
        best.map(|(_, y, x)| (x, y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battle::{KIND_TANK, MOBILITY_LAND, OrderEffect, SIDE_PLAYER, Unit};
    use alloc::vec;

    fn vehicle(id: u32, x: i32) -> Unit {
        Unit {
            id,
            x,
            y: 3,
            hp: 100,
            side: SIDE_PLAYER,
            kind: KIND_TANK,
        }
    }

    #[test]
    fn refinery_range_uses_centre_height_and_inclusive_leptons() {
        let site = Unit {
            kind: KIND_BASE,
            y: 2,
            ..vehicle(2, 2)
        };
        let mut b = Battle::new(12, 12, vec![vehicle(1, 9), site], vec![false; 144]);
        assert!(b.reserve_structure(2, 5, 3));
        assert!(b.refinery_in_range(1, 2, 5));
        assert!(!b.refinery_in_range(1, 2, 4));
        let mut grid = crate::map::terrain::Grid::default();
        grid.resize(12, 12);
        grid.get_mut(9, 3).unwrap().z = 2;
        assert!(b.bind_terrain(grid));
        assert!(!b.refinery_in_range(1, 2, 5));
        assert!(b.refinery_in_range(1, 2, 6));
        assert!(!b.refinery_in_range(1, 200, 100));
    }

    #[test]
    fn command_reads_the_prior_ground_cell_until_the_next_tick() {
        let mut b = Battle::new(10, 8, vec![vehicle(1, 2), vehicle(9, 6)], vec![false; 80]);
        b.set_campaign(true);
        assert!(b.another_vehicle_on_ore(1, 6, 3));
        b.move_to(&[9], 7, 3);
        b.tick();
        assert_eq!(b.mineral_occupant(7, 3), Some(KIND_TANK));
        assert_eq!(b.mineral_occupant(6, 3), None);
        assert!(b.another_vehicle_on_ore(1, 6, 3));
        assert!(!b.another_vehicle_on_ore(9, 6, 3));
        assert!(!b.another_vehicle_on_ore(1, 7, 3));
        b.tick();
        assert!(!b.another_vehicle_on_ore(1, 6, 3));
        assert!(b.another_vehicle_on_ore(1, 7, 3));
        assert!(!b.another_vehicle_on_ore(9, 7, 3));
    }

    #[test]
    fn handoff_survives_roster_compaction_but_not_reuse_of_a_removed_id() {
        let mut b = Battle::new(
            10,
            8,
            vec![vehicle(1, 1), vehicle(2, 2), vehicle(9, 6)],
            vec![false; 80],
        );
        b.set_campaign(true);
        b.move_to(&[9], 7, 3);
        b.tick();
        b.script_delete(SIDE_PLAYER, &[1]);
        assert!(b.another_vehicle_on_ore(2, 6, 3));
        assert!(!b.another_vehicle_on_ore(2, 7, 3));
        b.script_delete(SIDE_PLAYER, &[9]);
        assert!(!b.another_vehicle_on_ore(2, 6, 3));
        assert!(b.reinforce_exact(vehicle(9, 7), MOBILITY_LAND));
        assert!(!b.another_vehicle_on_ore(2, 6, 3));
        assert!(b.another_vehicle_on_ore(2, 7, 3));
    }

    #[test]
    fn a_non_worker_keeps_its_assigned_open_cell() {
        let mut b = Battle::new(10, 8, vec![vehicle(1, 2), vehicle(2, 7)], vec![false; 80]);
        b.set_campaign(true);
        assert_eq!(b.order_gather(&[1], 7, 3, false), 1);
        assert!(matches!(b.agents[0].order, Order::Move { x, y } if (x, y) != (7, 3)));
    }

    #[test]
    fn rejected_gather_preserves_the_previous_move_queue_and_effects() {
        let mut b = Battle::new(10, 8, vec![vehicle(1, 2), vehicle(2, 7)], vec![false; 80]);
        b.set_campaign(true);
        b.set_worker(1, true);
        let mut playable = vec![true; 80];
        playable[3 * 10 + 8] = false;
        assert!(b.set_playable(playable));
        b.move_to(&[1], 5, 3);
        assert_eq!(b.order_move(&[1], 4, 3, true), 1);
        assert_eq!(b.order_gather(&[1], 8, 3, false), 0);
        assert_eq!(b.order_gather(&[1], 8, 3, true), 0);
        b.agents[0].motion.bridge_fall = 1;
        assert_eq!(b.order_gather(&[1], 7, 3, false), 0);
        assert!(matches!(b.agents[0].order, Order::Move { x: 5, y: 3 }));
        assert!(b.order_effects().is_empty());
        assert_eq!(b.unit_order_depth(1), 1);
        b.agents[0].motion.bridge_fall = 0;
        assert_eq!(b.order_gather(&[1], 7, 3, false), 1);
        assert_eq!(b.unit_order_depth(1), 0);
        assert!(matches!(b.agents[0].order, Order::Move { x: 7, y: 3 }));
        assert_eq!(
            b.order_effects(),
            &[OrderEffect::GatherAt {
                unit: 1,
                x: 7,
                y: 3
            }]
        );
    }

    #[test]
    fn mining_approach_only_applies_to_the_requested_motion_pass() {
        let mut b = Battle::new(10, 8, vec![vehicle(1, 2), vehicle(2, 7)], vec![false; 80]);
        b.set_campaign(true);
        b.set_worker(1, true);
        b.agents[0].order = Order::Move { x: 7, y: 3 };
        assert_eq!(b.mining_approach(1, (2, 3), (7, 3)), None);
        b.prepare_mining_approach(1, (7, 3));
        b.tick = 1;
        assert_eq!(b.mining_approach(1, (2, 3), (7, 3)), Some((6, 3)));
        b.tick = 2;
        assert_eq!(b.mining_approach(1, (2, 3), (7, 3)), None);
        b.prepare_mining_approach(1, (7, 3));
        b.stop(&[1]);
        assert!(b.order_idle(1));
        assert_eq!(b.agents[0].motion.mining_approach, 0);
        b.agents[0].order = Order::Move { x: 7, y: 3 };
        b.tick = 3;
        assert_eq!(b.mining_approach(1, (2, 3), (7, 3)), None);
        b.prepare_mining_approach(1, (7, 3));
        b.move_to(&[1], 3, 4);
        assert_eq!(b.agents[0].motion.mining_approach, 0);
    }
}
