//! The absorber releases the most recently boarded passenger on each
//! unload visit. It keeps both the seat and the mission if the exit is blocked.
use super::{Battle, BuildingUse, KIND_INFANTRY, MOBILITY_LAND, Order, PendingEnter};
use crate::battle::{
    CombatVisualKind,
    infantry_scatter::{scatter_delta, scatter_octant},
};

#[derive(Clone, Copy)]
pub(super) struct Unload {
    pub(super) building: u32,
    side: u8,
    pub(super) next: u32,
}

impl Battle {
    pub(super) fn dispatch_absorber(&mut self, ui: usize, ti: usize, entry: PendingEnter) {
        let mut same = self
            .entries
            .pending
            .iter()
            .enumerate()
            .filter(|(_, p)| p.building == entry.building);
        if same.next().is_none()
            && (!entry.kind.single_bed() || self.cargo_count(entry.building) == 0)
        {
            if self.start_facility_ingress(ui, ti) {
                self.entries.pending.push(entry);
            }
            return;
        }
        // The first contact cannot be preempted. Remaining walkers retry in
        // live roster order, even when their commands arrived separately.
        let at = same
            .find(|(_, p)| p.unit > entry.unit)
            .map_or(self.entries.pending.len(), |(i, _)| i);
        self.park_facility_entrant(ui, ti);
        self.entries.pending.insert(at, entry);
    }

    /// Only one approaching passenger holds the building's contact. Other
    /// reservations keep their destination but walk to nearby open ground
    /// under the normal Move mission until the contact becomes available.
    pub(super) fn park_facility_entrant(&mut self, ui: usize, ti: usize) {
        let mode = self.agents[ui].mobility;
        let facts = self.ground_mover_at(self.units[ui].id, mode, Some(ui));
        let center = self.entry_goal(ti);
        let parking = self.nearby_ground_at(ui, Some(center), self.tick, |x, y| {
            self.move_surface_at(x, y, mode, Some((ui, facts)))
                .map(|(_, deck)| deck)
        });
        if let Some((x, y)) = parking {
            self.agents[ui].order = Order::Move { x, y };
            self.start_move_maneuver(ui, true);
        } else {
            self.agents[ui].order = Order::Idle;
        }
    }

    pub fn set_unload_ticks(&mut self, ticks: u32) {
        self.unload_ticks = ticks;
    }

    pub(in crate::battle) fn note_absorber_transfer(
        &mut self,
        carrier: u32,
        boarding: Option<(i32, i32)>,
    ) {
        let Some(i) = self.index_of(carrier) else {
            return;
        };
        if !self.agents[i]
            .quarters
            .as_ref()
            .is_some_and(|q| q.infantry_absorb)
        {
            return;
        }
        let entering = boarding.is_some();
        // Replacing one active layer starts its clock. Additional people in
        // the same state do not restart the animation or the idle lights.
        if self.cargo_count(carrier) == usize::from(entering)
            && let Some(q) = self.agents[i].quarters.as_mut()
        {
            // Boarding precedes the building visit. Its own unload mission
            // runs after that visit. Power always follows the live headcount.
            if entering {
                q.facility_start = Some(self.tick);
                q.empty_layer_at = None;
            } else {
                q.empty_layer_at = Some(self.tick.saturating_add(1));
            }
        }
        let (x, y) = boarding.unwrap_or_else(|| self.entry_goal(i));
        self.emit_visual(i, CombatVisualKind::ReactorTransfer { entering, x, y });
    }

    pub(super) fn begin_absorber_exit(&mut self, ti: usize) -> bool {
        let unit = self.units[ti];
        if !self.facility_structure_ok(ti, BuildingUse::BioReactor)
            || self.cargo_count(unit.id) == 0
        {
            return false;
        }
        if !self.entries.unloading.iter().any(|j| j.building == unit.id) {
            self.entries.unloading.push(Unload {
                building: unit.id,
                side: unit.side,
                next: self.tick,
            });
        }
        true
    }

    pub(super) fn tick_absorber_exits(&mut self) {
        let mut i = 0;
        while i < self.entries.unloading.len() {
            let job = self.entries.unloading[i];
            if self.tick < job.next {
                i += 1;
                continue;
            }
            let Some(ti) = self.index_of(job.building).filter(|&ti| {
                self.units[ti].side == job.side
                    && self.facility_structure_ok(ti, BuildingUse::BioReactor)
            }) else {
                self.entries.unloading.remove(i);
                continue;
            };
            let Some(rider) = self.cargo_head(job.building) else {
                self.entries.unloading.remove(i);
                continue;
            };
            if rider.kind == KIND_INFANTRY {
                self.try_absorber_exit(ti, rider.id);
            }
            let interval = self.next_mission_interval(self.unload_ticks);
            // The normal movement pass has already run. The released walker
            // still owns a turn after the building: reserve the next spot now
            // and leave the first physical advance to the next clock update.
            if let Some(ui) = self.index_of(rider.id)
                && matches!(self.agents[ui].order, Order::Move { .. })
            {
                self.start_move_maneuver(ui, true);
                if self.agents[ui].maneuver == super::Maneuver::WalkMove {
                    self.agents[ui].walk_visited = false;
                    self.agents[ui].scan.visit = self.tick;
                    self.ensure_occupancy();
                    self.resolve_movers(ui..ui + 1, false);
                }
            }
            if self.cargo_count(job.building) == 0 {
                self.entries.unloading.remove(i);
            } else {
                self.entries.unloading[i].next = self.tick.saturating_add(interval);
                i += 1;
            }
        }
    }

    fn absorber_step_open(&self, id: u32, side: u8, x: i32, y: i32) -> bool {
        let Some(cell) = self.cell_index(x, y) else {
            return false;
        };
        // Both the door and the outbound stride need a real walking spot.
        // The center reserved for map placement is not an extra exit slot.
        self.cell_playable(x, y)
            && self.terrain_passable(x, y, MOBILITY_LAND)
            && self.walk_cell_open(cell, false, id, side)
    }

    fn try_absorber_exit(&mut self, ti: usize, passenger: u32) {
        self.ensure_occupancy();
        let host = self.units[ti];
        let yaw = self.body_yaw32(host.id).unwrap_or(0);
        let start = (scatter_octant(yaw) + 4) % 8;
        // Start opposite the body's facing, measured from its location cell.
        // The second scan relaxes only the outbound stride. It resumes one
        // direction beyond the first candidate of the strict scan.
        let mut strict = true;
        let mut offset = 0;
        while offset < 8 {
            let (dx, dy) = scatter_delta(start, offset);
            let (x, y) = (host.x + dx, host.y + dy);
            let beyond = (x + dx, y + dy);
            if (strict && !self.absorber_step_open(passenger, host.side, beyond.0, beyond.1))
                || !self.absorber_step_open(passenger, host.side, x, y)
                || self
                    .terrain_grid()
                    .and_then(|g| g.get(x, y))
                    .is_some_and(|cell| cell.has_bridge())
            {
                if strict && offset == 7 {
                    strict = false;
                    offset = 1;
                } else {
                    offset += 1;
                }
                continue;
            }
            let Some(sub) = self.choose_infantry_slot(passenger, (x, y), false, 0, false) else {
                return;
            };
            if !self.exit_passenger_at(host.id, x, y, Some(sub)) {
                return;
            }
            self.place_on_bridge(passenger, false);
            self.face_exiting_infantry(passenger, dx, dy);
            if strict && let Some(ui) = self.index_of(passenger) {
                self.agents[ui].order = Order::Move {
                    x: beyond.0,
                    y: beyond.1,
                };
            }
            self.note_absorber_transfer(host.id, None);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battle::{KIND_BASE, Quarters, SIDE_ENEMY, SIDE_PLAYER, Unit, default_hp};
    use alloc::vec;

    #[test]
    fn occupied_walking_spots_reroute_the_exit_without_random_probes() {
        let unit = |id, side, kind, x, y| Unit {
            id,
            side,
            kind,
            x,
            y,
            hp: default_hp(kind),
        };
        // The first direction has a full door or a full destination. The
        // next direction is open, with the same random budget in both cases.
        for (x, y) in [(2, 4), (1, 5)] {
            let mut b = Battle::new(
                7,
                7,
                vec![
                    unit(1, SIDE_PLAYER, KIND_BASE, 3, 3),
                    unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 3),
                    unit(3, SIDE_ENEMY, KIND_BASE, 6, 6),
                    unit(4, SIDE_PLAYER, KIND_INFANTRY, x, y),
                    unit(5, SIDE_PLAYER, KIND_INFANTRY, x, y),
                    unit(6, SIDE_PLAYER, KIND_INFANTRY, x, y),
                ],
                vec![false; 49],
            );
            b.set_campaign(true);
            assert!(b.reserve_structure(1, 2, 2));
            assert!(b.configure_quarters(
                1,
                Quarters {
                    infantry_absorb: true,
                    ..Default::default()
                }
            ));
            assert!(b.configure_lift(1, 5, 1, 1));
            b.seed_infantry_spots(&[(4, 2), (5, 3), (6, 4)]);
            assert!(b.enter(&[2], 1, BuildingUse::BioReactor));
            assert!(b.exit_building(1));
            let mut expected = b.scenario_rng.clone();
            expected.range(0..=3); // One actual doorway spot.
            expected.range(0..=2); // Unload interval.
            b.tick_entries();
            assert_eq!(b.scenario_rng, expected);
            let i = b.index_of(2).unwrap();
            assert_eq!((b.units[i].x, b.units[i].y), (2, 3));
            assert_eq!(b.agents[i].order, Order::Move { x: 1, y: 3 });
            assert_eq!(b.occ_subs.sub_slots(x, y).unwrap().occupied_count(), 3);
        }
    }

    #[test]
    fn blocked_unload_keeps_its_seat_and_retries_the_single_cell_exit() {
        let unit = |id, side, kind, x, y| Unit {
            id,
            side,
            kind,
            x,
            y,
            hp: default_hp(kind),
        };
        let mut battle = Battle::new(
            7,
            7,
            vec![
                unit(1, SIDE_PLAYER, KIND_BASE, 3, 3),
                unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 3),
                unit(3, SIDE_ENEMY, KIND_BASE, 6, 6),
            ],
            vec![false; 49],
        );
        assert!(battle.configure_quarters(
            1,
            Quarters {
                infantry_absorb: true,
                ..Default::default()
            }
        ));
        assert!(battle.configure_lift(1, 5, 1, 1));
        assert!(battle.enter(&[2], 1, BuildingUse::BioReactor));
        assert!(battle.exit_building(1));
        battle.blocked.fill(true);
        battle.tick_entries();
        assert!(battle.is_carried(2));
        assert_eq!(battle.combat_visuals().len(), 1);
        battle.blocked[3 * 7 + 2] = false;
        let due = battle.entries.unloading[0].next;
        let before = battle.scenario_rng.clone();
        battle.tick = due - 1;
        battle.tick_entries();
        assert!(battle.is_carried(2));
        assert_eq!(battle.scenario_rng, before);
        assert_eq!(battle.combat_visuals().len(), 1);
        battle.tick = due;
        battle.tick_entries();
        let i = battle.index_of(2).unwrap();
        assert_eq!((battle.units[i].x, battle.units[i].y), (2, 3));
        assert!(matches!(battle.agents[i].order, Order::Idle));
        assert_eq!(battle.combat_visuals().len(), 2);
        assert!(battle.entries.unloading.is_empty());
    }
}
