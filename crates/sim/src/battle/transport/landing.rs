//! A landed or parked transport owns its unload mission. Scripts and repeated orders
//! only observe the hold, so they cannot accelerate the next passenger's exit.
use super::{Agent, Battle, KIND_INFANTRY, MOBILITY_FLY, Order, Unit};
use crate::battle::{
    infantry_scatter::{scatter_delta, scatter_octant},
    neighbors4,
    turret::{YAW_CIRCLE, yaw32_from_delta},
};

#[derive(Clone, Copy)]
enum Phase {
    Align,
    Turning,
    Release,
    Finish,
}

#[derive(Clone, Copy)]
pub(super) struct Unload {
    carrier: u32,
    side: u8,
    keep_last: bool,
    phase: Phase,
    next: u32,
}

impl Battle {
    /// Vehicles and hovercraft unload on the ground they stand on. Helicopters
    /// have to land first.
    pub(super) fn ground_carrier(&self, i: usize) -> bool {
        let motion = &self.agents[i].motion;
        motion.scale > 0 && motion.jet == 0 && self.agents[i].mobility != MOBILITY_FLY
    }

    fn landed_for_unload(&self, i: usize) -> bool {
        let a = &self.agents[i];
        // An armed car may answer a contact while its riders step out, as long
        // as it stays parked.
        a.mobility != MOBILITY_FLY
            && a.motion.air_height == 0
            && (a.order == Order::Idle || a.motion.jet == 0)
            && self.transport_carrier_idle(i)
    }

    /// A handoff after the last rider preserves the remaining visits.
    /// The new house may recruit this vehicle when Unload finishes.
    pub(in crate::battle) fn transfer_finished_hold(&mut self, i: usize, side: u8) {
        let unit = self.units[i];
        if self.agents[i].lift[0] == 0 || self.cargo_count(unit.id) != 0 {
            return;
        }
        if let Some(job) = self
            .transport
            .unloading
            .iter_mut()
            .find(|job| job.carrier == unit.id && job.side == unit.side)
        {
            job.side = side;
        }
    }

    /// The cabin can already be empty while the carrier still owns Unload.
    /// An order that moves the carrier interrupts that mission even before the
    /// next transport visit. Answering fire does not, as long as a ground
    /// carrier stays parked.
    pub(in crate::battle) fn landed_unload_active(&self, i: usize) -> bool {
        !self.transport.unloading.is_empty()
            && self.landed_for_unload(i)
            && self
                .transport
                .unloading
                .iter()
                .any(|job| job.carrier == self.units[i].id && job.side == self.units[i].side)
    }

    /// Where the player may order a ground carrier to unload. It has to stand on
    /// dry land and clear of high bridges. The pointer follows the same rule.
    pub fn unload_ground_ok(&self, id: u32) -> bool {
        let Some(i) = self.index_of(id).filter(|&i| self.ground_carrier(i)) else {
            return true;
        };
        let u = self.units[i];
        let bridge = |x, y| self.cell_index(x, y).is_some_and(|c| self.high_deck_at(c));
        !self.cell_is_water(u.x, u.y)
            && !bridge(u.x, u.y)
            && !neighbors4(u.x, u.y).into_iter().any(|(x, y)| bridge(x, y))
    }

    /// The player's order replaces what the vehicle is doing. One that is
    /// driving finishes its stride first. A parked one refuses the order if
    /// nobody could get out.
    pub(super) fn order_ground_unload(&mut self, i: usize, keep_last: bool) -> bool {
        let host = self.units[i];
        if self
            .transport
            .unloading
            .iter()
            .any(|job| job.carrier == host.id)
        {
            return true;
        }
        self.ensure_occupancy();
        if !self.unload_ground_ok(host.id)
            || self.transport_carrier_idle(i) && self.unload_heading(host).is_none()
        {
            return false;
        }
        self.order_ids.clear();
        self.order_ids.push(host.id);
        self.cancel_boarding_for_orders();
        let agent = &mut self.agents[i];
        agent.order = Order::Idle;
        agent.retaliate = false;
        agent.path_outside = false;
        self.clear_maneuver(i);
        self.queue_unload(host, keep_last);
        true
    }

    /// Neither a stop nor a scatter order reaches a vehicle that unloads.
    pub(in crate::battle) fn unloading_on_ground(&self, id: u32) -> bool {
        self.transport.unloading.iter().any(|job| job.carrier == id)
            && self.index_of(id).is_some_and(|i| self.ground_carrier(i))
    }

    /// New orders end the mission. Riders that are still inside stay there.
    pub(in crate::battle) fn cancel_unloading(&mut self, ids: &[u32]) {
        self.transport
            .unloading
            .retain(|job| !ids.contains(&job.carrier));
    }

    fn queue_unload(&mut self, host: Unit, keep_last: bool) {
        self.transport.unloading.push(Unload {
            carrier: host.id,
            side: host.side,
            keep_last,
            phase: Phase::Align,
            next: self.tick,
        });
    }

    pub(super) fn begin_landed_unload(&mut self, i: usize, keep_last: bool) -> bool {
        if !self.landed_for_unload(i) {
            return false;
        }
        let host = self.units[i];
        if let Some(job) = self
            .transport
            .unloading
            .iter_mut()
            .find(|j| j.carrier == host.id)
        {
            if job.side != host.side {
                return false;
            }
            job.keep_last &= keep_last;
            return true;
        }
        self.queue_unload(host, keep_last);
        true
    }

    /// Whether the carrier still belongs to its unload mission.
    fn holds_for_unload(&self, i: usize, job: &Unload) -> bool {
        self.units[i].hp > 0
            && self.units[i].side == job.side
            && (self.landed_for_unload(i) || self.finishing_stride(i, job))
    }

    /// A vehicle that was driving when the order came.
    fn finishing_stride(&self, i: usize, job: &Unload) -> bool {
        matches!(job.phase, Phase::Align)
            && self.ground_carrier(i)
            && self.agents[i].order == Order::Idle
    }

    pub(super) fn tick_landed_unloads(&mut self) {
        let mut slot = 0;
        while slot < self.transport.unloading.len() {
            let mut job = self.transport.unloading[slot];
            // Releasing a passenger can move the carrier in the dense roster.
            let Some(i) = self
                .index_of(job.carrier)
                .filter(|&i| self.holds_for_unload(i, &job))
            else {
                self.transport.unloading.remove(slot);
                continue;
            };
            if self.tick < job.next || !self.landed_for_unload(i) {
                slot += 1;
                continue;
            }
            self.ensure_occupancy();
            match job.phase {
                Phase::Align => {
                    if let Some(yaw) = self.unload_heading(self.units[i]) {
                        if self.ground_carrier(i) {
                            self.turn_parked_hull(i, yaw);
                        } else {
                            self.set_rolling_heading(i, yaw);
                        }
                        job.phase = Phase::Turning;
                    } else if self.ground_carrier(i) {
                        self.transport.unloading.remove(slot);
                        continue;
                    } else {
                        let wait = self.next_mission_interval(self.unload_ticks);
                        job.next = self.tick.saturating_add(wait);
                    }
                }
                Phase::Turning => {
                    // The first rider of a vehicle does not wait for the turn.
                    if self.ground_carrier(i) || !self.agents[i].body.is_some_and(|b| b.turning) {
                        job.phase = Phase::Release;
                    }
                }
                Phase::Release => {
                    // The next visit observes the empty hold. Until the finish
                    // visit, recruitment still uses the Unload mission policy.
                    if self.cargo_count(job.carrier) > usize::from(job.keep_last) {
                        self.release_landed_passenger(self.units[i]);
                    } else {
                        job.phase = Phase::Finish;
                    }
                    let wait = self.next_mission_interval(self.unload_ticks);
                    job.next = self.tick.saturating_add(wait);
                }
                Phase::Finish => {
                    // The final mission visit also consumes its interval draw,
                    // even though the idle carrier can now accept a new team.
                    let _ = self.next_mission_interval(self.unload_ticks);
                    self.transport.unloading.remove(slot);
                    continue;
                }
            }
            self.transport.unloading[slot] = job;
            slot += 1;
        }
    }

    /// Choose the highest-scoring open rear door, preserving compass order
    /// for ties. The facing difference is measured in signed compass bytes.
    fn unload_heading(&self, host: Unit) -> Option<u16> {
        let (rider, agent) = self.next_passenger(host.id)?;
        let circle = i32::from(YAW_CIRCLE);
        let yaw = i32::from(self.body_yaw32(host.id).unwrap_or(0));
        let rear = (circle + circle / 2 - yaw).rem_euclid(circle);
        let rear = ((rear * 256 + circle / 2 - 1) / circle) as i8;
        let mut best = 0;
        let mut heading = None;
        for dir in 0..8 {
            let (dx, dy) = scatter_delta(dir, 0);
            let (x, y) = (host.x + dx, host.y + dy);
            if !self.unload_step_open(rider, agent, x, y) {
                continue;
            }
            // South is disfavored even with a clear door directly aft.
            let angle = (dir * 32) as i8;
            let score = 128 - i32::from(rear.abs_diff(angle)) - if dir == 4 { 100 } else { 0 };
            if score > best {
                best = score;
                heading = Some(yaw32_from_delta(-dx, -dy));
            }
        }
        heading
    }

    /// The door and the stride beyond it both belong to the passenger.
    /// A carrier may sit on a surface that its riders cannot enter.
    fn unload_step_open(&self, rider: Unit, agent: &Agent, x: i32, y: i32) -> bool {
        let Some(cell) = self.cell_index(x, y) else {
            return false;
        };
        let mode = agent.mobility;
        let infantry = rider.kind == KIND_INFANTRY;
        self.cell_playable(x, y)
            && self.terrain_passable_at(cell, mode)
            && self.terrain_grid().is_none_or(|grid| {
                grid.passable_speed(x, y, agent.loco_speed_class(), infantry, false, false) != 0
            })
            && if infantry {
                self.walk_cell_open(cell, false, rider.id, rider.side)
            } else {
                self.exit_layer_free(cell, mode)
            }
    }

    fn release_landed_passenger(&mut self, host: Unit) {
        let Some((rider, agent)) = self.next_passenger(host.id) else {
            return;
        };
        let rear = (scatter_octant(self.body_yaw32(host.id).unwrap_or(0)) + 4) % 8;
        // Prefer an exit with room for the first outward stride. The second
        // sweep starts one octant past the door and admits an adjacent stop.
        for onward in [true, false] {
            for offset in usize::from(!onward)..8 {
                let (dx, dy) = scatter_delta(rear, offset);
                let (x, y) = (host.x + dx, host.y + dy);
                let (tx, ty) = (x + dx, y + dy);
                if (onward && !self.unload_step_open(rider, agent, tx, ty))
                    || !self.unload_step_open(rider, agent, x, y)
                {
                    continue;
                }
                let sub = if rider.kind == KIND_INFANTRY {
                    let Some(slot) = self.choose_infantry_slot(rider.id, (x, y), false, 0, false)
                    else {
                        return;
                    };
                    Some(slot)
                } else {
                    None
                };
                if !self.exit_passenger_at(host.id, x, y, sub) {
                    return;
                }
                self.place_on_bridge(rider.id, false);
                if let Some(i) = self.index_of(rider.id) {
                    self.set_landed_heading(i, yaw32_from_delta(dx, dy));
                    if onward {
                        self.agents[i].order = Order::Move { x: tx, y: ty };
                    }
                }
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battle::{KIND_TANK, LocomotorKind, SIDE_ENEMY, SIDE_PLAYER, default_hp};
    use crate::map::terrain::{Grid, LandKind, LandSpeeds, SpeedClass};
    use alloc::vec;
    use alloc::vec::Vec;

    const CAR: u32 = 10;

    /// A car of the player with `riders` soldiers inside, on an open field.
    fn loaded_car(riders: u32, facing: u8) -> Battle {
        loaded_car_with(riders, facing, KIND_INFANTRY, None)
    }

    fn loaded_car_with(riders: u32, facing: u8, kind: u8, class: Option<SpeedClass>) -> Battle {
        let unit = |id, side, kind, x, y| Unit {
            id,
            side,
            x,
            y,
            hp: default_hp(kind),
            kind,
        };
        let mut units: Vec<_> = (1..=riders)
            .map(|id| unit(id, SIDE_PLAYER, kind, id as i32, 1))
            .collect();
        units.push(unit(CAR, SIDE_PLAYER, KIND_TANK, 8, 8));
        units.push(unit(99, SIDE_ENEMY, KIND_INFANTRY, 17, 17));
        let mut b = Battle::new(18, 18, units, vec![false; 18 * 18]);
        b.set_campaign(true);
        b.set_unload_ticks(14);
        for id in 1..=riders {
            let (motor, scale) = if kind == KIND_INFANTRY {
                (LocomotorKind::Foot, 100)
            } else {
                (LocomotorKind::Drive, 65)
            };
            assert!(b.configure_locomotor(id, motor));
            assert!(b.configure_motion(id, scale));
            assert!(b.configure_speed_class(id, class));
            assert!(b.configure_lift(id, 0, 1, 1));
        }
        assert!(b.configure_locomotor(CAR, LocomotorKind::Drive));
        assert!(b.configure_motion(CAR, 65));
        assert!(b.configure_body_turn(CAR, 5 * 45));
        assert!(b.seed_body_yaw(CAR, facing));
        assert!(b.configure_lift(CAR, 5, 1, 1));
        let ids: Vec<_> = (1..=riders).chain([CAR]).collect();
        assert!(b.script_load(SIDE_PLAYER, &ids, true));
        assert_eq!(b.cargo_count(CAR), riders as usize);
        b
    }

    /// Run `ticks` steps and collect who got out, when and where. Everyone
    /// starts to walk to the next cell outward.
    fn exits(b: &mut Battle, ticks: u32) -> Vec<(u32, u32, (i32, i32))> {
        let mut out = Vec::new();
        for _ in 0..ticks {
            let inside: Vec<_> = b.passengers().map(|(_, u)| u.id).collect();
            b.tick();
            for id in inside {
                if let Some(i) = b.index_of(id) {
                    let (from, u) = (b.units[b.index_of(CAR).unwrap()], b.units[i]);
                    let (x, y) = (2 * u.x - from.x, 2 * u.y - from.y);
                    assert_eq!(b.agents[i].order, Order::Move { x, y });
                    out.push((id, b.tick_count(), (u.x, u.y)));
                }
            }
        }
        out
    }

    #[test]
    fn riders_of_a_player_car_get_out_one_at_a_time_and_walk_on() {
        let mut b = loaded_car(3, 0);
        assert!(b.unload(CAR));
        assert_eq!(b.cargo_count(CAR), 3, "nobody gets out within the order");
        let mut out = Vec::new();
        for _ in 0..60 {
            // Repeating the order changes nothing.
            assert!(b.cargo_count(CAR) == 0 || b.unload(CAR));
            out.extend(exits(&mut b, 1));
        }
        let ids: Vec<_> = out.iter().map(|e| e.0).collect();
        assert_eq!(ids, [3, 2, 1], "the last one in is the first one out");
        assert_eq!(out[0].1, 3);
        for pair in out.windows(2) {
            assert!((14..=16).contains(&(pair[1].1 - pair[0].1)), "{out:?}");
        }
        exits(&mut b, 80);
        assert!(out.iter().all(|e| b.order_idle(e.0)));
        assert!(!b.unloading_on_ground(CAR));
    }

    #[test]
    fn a_car_turns_its_rear_to_the_door_while_the_first_rider_leaves() {
        // South is the last choice for a door. A car that faces north has to turn.
        let mut b = loaded_car(2, 0);
        let start = b.body_yaw32(CAR);
        assert!(b.unload(CAR));
        let out = exits(&mut b, 24);
        assert_eq!(out[0].2, (8, 9), "straight behind the hull");
        assert_ne!(out[1].2, (8, 9));
        assert_ne!(b.body_yaw32(CAR), start);
        // With the rear to the north nothing has to turn.
        let mut b = loaded_car(2, 128);
        let start = b.body_yaw32(CAR);
        assert!(b.unload(CAR));
        let out = exits(&mut b, 24);
        assert_eq!((out[0].2, out[1].2), ((8, 7), (8, 7)));
        assert_eq!(b.body_yaw32(CAR), start);
    }

    #[test]
    fn move_guard_and_attack_orders_end_the_unloading_but_stop_and_scatter_do_not() {
        type Order = fn(&mut Battle);
        let cases: [(Order, usize); 5] = [
            (|b| b.stop(&[CAR]), 0),
            (|b| b.scatter(&[CAR]), 0),
            (|b| b.guard(&[CAR]), 2),
            (|b| b.move_to(&[CAR], 12, 8), 2),
            (|b| b.attack_move(&[CAR], 12, 8), 2),
        ];
        for (n, (order, left)) in cases.into_iter().enumerate() {
            let mut b = loaded_car(3, 128);
            assert!(b.unload(CAR));
            assert_eq!(exits(&mut b, 6).len(), 1);
            order(&mut b);
            exits(&mut b, 80);
            assert_eq!(b.cargo_count(CAR), left, "case {n}");
            let i = b.index_of(CAR).unwrap();
            assert_eq!((b.units[i].x, b.units[i].y) != (8, 8), n > 2, "case {n}");
        }
    }

    #[test]
    fn changing_owner_after_the_last_rider_preserves_the_final_unload_visits() {
        use crate::battle::{CombatDamage, MissionResponses, RecruitMission};
        let mut b = loaded_car(1, 128);
        b.set_combat_damage(CombatDamage {
            mission_responses: MissionResponses::default().with(
                RecruitMission::Unload,
                false,
                false,
            ),
            ..Default::default()
        });
        assert!(b.configure(
            CAR,
            crate::battle::UnitSpec {
                max_hp: 100,
                targets: 0,
                range_256: 0,
                damage: 0,
                rof: 0,
                speed: 4,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        assert!(!b.script_unload(SIDE_PLAYER, &[CAR]));
        assert_eq!(exits(&mut b, 6).len(), 1);
        assert!(b.script_unload(SIDE_PLAYER, &[CAR]));
        b.scenario_transfer(&[CAR], SIDE_ENEMY);
        assert!(b.recruit_mission(CAR, true) == Some(RecruitMission::Unload));
        let i = b.index_of(CAR).unwrap();
        b.scatter_on_wound(i, 0, SIDE_PLAYER);
        assert_eq!(b.agents[i].order, Order::Idle);
        exits(&mut b, 40);
        assert!(b.recruit_mission(CAR, true) == Some(RecruitMission::Guard));
        b.script_move(SIDE_ENEMY, &[CAR], 4, 4);
        assert_eq!(b.agents[i].order, Order::Move { x: 4, y: 4 });
    }

    #[test]
    fn landing_craft_checks_the_passengers_door_and_first_stride() {
        let mut b = loaded_car(2, 128);
        assert!(b.configure_locomotor(CAR, LocomotorKind::Hover));
        let mut grid = Grid::default();
        grid.resize(18, 18);
        let mut speeds = LandSpeeds::default();
        speeds.set(LandKind::Beach, SpeedClass::Foot, 0);
        grid.set_land_speeds(speeds);
        for cell in grid.cells_mut() {
            cell.land = LandKind::Beach;
        }
        assert!(b.bind_terrain(grid));
        assert!(!b.unload(CAR), "no foot passenger can use the beach");
        assert_eq!(b.cargo_count(CAR), 2);

        // The rear door has room for only one step. Everyone takes the
        // longer dry strip to the west, even before the hull finishes turning.
        for (x, y) in [(8, 7), (7, 8), (6, 8)] {
            b.terrain_grid_mut().unwrap().get_mut(x, y).unwrap().land = LandKind::Rough;
        }
        assert!(!b.script_unload(SIDE_PLAYER, &[CAR]));
        let out = exits(&mut b, 35);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|entry| entry.2 == (7, 8)));
    }

    #[test]
    fn a_script_rechecks_access_for_each_passenger_without_losing_blocked_cargo() {
        let mut b = loaded_car(2, 128);
        b.transport.cargo.rider_mut(2).unwrap().agent.speed_class = Some(SpeedClass::Amphibious);
        let mut grid = Grid::default();
        grid.resize(18, 18);
        let mut speeds = LandSpeeds::default();
        speeds.set(LandKind::Beach, SpeedClass::Foot, 0);
        speeds.set(LandKind::Beach, SpeedClass::Amphibious, 1000);
        grid.set_land_speeds(speeds);
        for c in grid.cells_mut() {
            c.land = LandKind::Beach;
        }
        assert!(b.bind_terrain(grid));
        for _ in 0..40 {
            assert!(!b.script_unload(SIDE_PLAYER, &[CAR]));
            b.tick();
        }
        assert_eq!(b.cargo_count(CAR), 1);
        assert_eq!(b.cargo_head(CAR).unwrap().id, 1);
        for y in [7, 6] {
            b.terrain_grid_mut().unwrap().get_mut(8, y).unwrap().land = LandKind::Rough;
        }
        for _ in 0..20 {
            if b.script_unload(SIDE_PLAYER, &[CAR]) {
                break;
            }
            b.tick();
        }
        assert_eq!(b.cargo_count(CAR), 0);
        assert!(b.script_unload(SIDE_PLAYER, &[CAR]));
    }

    #[test]
    fn a_vehicle_passenger_uses_its_own_speed_class_at_the_door() {
        let mut b = loaded_car_with(1, 128, KIND_TANK, Some(SpeedClass::Wheel));
        let mut grid = Grid::default();
        grid.resize(18, 18);
        let mut speeds = LandSpeeds::default();
        speeds.set(LandKind::Rough, SpeedClass::Wheel, 0);
        grid.set_land_speeds(speeds);
        for cell in grid.cells_mut() {
            cell.land = LandKind::Rough;
        }
        assert!(b.bind_terrain(grid));
        assert!(!b.unload(CAR));
        speeds.set(LandKind::Rough, SpeedClass::Wheel, 500);
        b.terrain_grid_mut().unwrap().set_land_speeds(speeds);
        assert!(b.unload(CAR));
        assert_eq!(exits(&mut b, 5)[0].2, (8, 7));
    }

    #[test]
    fn an_order_without_a_free_door_is_refused() {
        let mut b = loaded_car(1, 0);
        let grid = 18;
        for y in 7..=9 {
            for x in 7..=9 {
                if (x, y) != (8, 8) {
                    b.blocked[(y * grid + x) as usize] = true;
                }
            }
        }
        assert!(!b.unload(CAR));
        assert!(!b.unloading_on_ground(CAR));
        assert!(exits(&mut b, 40).is_empty());
    }

    #[test]
    fn carriers_unload_on_dry_land_away_from_high_bridges() {
        let mut b = loaded_car(1, 0);
        let mut water = vec![false; 18 * 18];
        water[8 * 18 + 8] = true;
        assert!(b.set_mobility(CAR, crate::battle::MOBILITY_AMPHIBIOUS));
        b.set_surfaces(water, vec![]);
        assert!(!b.unload_ground_ok(CAR) && !b.unload(CAR));
        b.set_surfaces(vec![false; 18 * 18], vec![]);
        assert!(b.unload_ground_ok(CAR));
        let mut grid = crate::map::terrain::Grid::default();
        grid.resize(18, 18);
        assert!(b.bind_terrain(grid));
        b.field_seed_bridges(&[(8, 9, 24, 0), (9, 9, 24, 0), (10, 9, 24, 0)], 1573);
        assert!(!b.unload_ground_ok(CAR) && !b.unload(CAR));
        assert_eq!(exits(&mut b, 40).len(), 0);
    }

    #[test]
    fn a_driving_car_stops_before_its_riders_get_out() {
        let mut b = loaded_car(2, 64);
        b.move_to(&[CAR], 15, 8);
        let at = |b: &Battle| b.units[b.index_of(CAR).unwrap()].x;
        while at(&b) < 10 {
            b.tick();
        }
        let moving = at(&b);
        assert!(b.unload(CAR));
        let out = exits(&mut b, 60);
        assert_eq!(out.len(), 2);
        assert!((moving..=moving + 1).contains(&at(&b)));
        assert_eq!(out[0].2, (at(&b) - 1, 8), "behind the car");
    }
}
