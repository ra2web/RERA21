use super::*;
use crate::battle::{NavalProfile, SIDE_PLAYER, TARGETS_ALL, Unit, UnitSpec};
use crate::map::terrain::{Grid, LandKind};
use alloc::vec;

fn ship(facing: u8) -> Battle {
    ship_at(facing, 2)
}

fn ship_at(facing: u8, x: i32) -> Battle {
    let vessel = Unit {
        id: 1,
        side: SIDE_PLAYER,
        kind: KIND_TANK,
        x,
        y: 2,
        hp: 100,
    };
    let mut battle = Battle::new(16, 16, vec![vessel], vec![false; 256]);
    battle.set_campaign(true);
    let mut grid = Grid::default();
    grid.resize(16, 16);
    for cell in grid.cells_mut() {
        cell.land = LandKind::Water;
        cell.z = 2;
    }
    assert!(battle.bind_terrain(grid));
    battle.set_surfaces(vec![true; 256], vec![false; 256]);
    assert!(battle.set_mobility(1, MOBILITY_WATER));
    assert!(battle.configure(
        1,
        UnitSpec {
            max_hp: 100,
            targets: TARGETS_ALL,
            range_256: 3 * 256,
            damage: 12,
            rof: 8,
            speed: 6,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(battle.configure_naval(
        1,
        NavalProfile {
            ship: Some(ShipRules::new(true, 30_000, 2_000, 500)),
            wake_period: 8,
            naval: true,
            floats: true,
            ..NavalProfile::default()
        }
    ));
    assert!(battle.configure_locomotor(1, LocomotorKind::Drive));
    assert!(battle.configure_motion(1, 65));
    assert!(battle.configure_body_turn(1, 5 * 45));
    assert!(battle.seed_body_yaw(1, facing));
    battle
}

#[test]
fn approaching_a_guard_contact_uses_its_position_like_an_attack() {
    let own = ship(64).units[0];
    let contact = Unit {
        id: 2,
        side: crate::battle::SIDE_ENEMY,
        x: 9,
        ..own
    };
    let mut b = Battle::new(16, 16, vec![own, contact], vec![false; 256]);
    b.scenario_ground_guard(1, 27);
    b.agents[0].order = Order::Guard { target: 2 };
    assert!(b.ship_in_approach(0, (0, 0), 500));
    b.scenario_area_guard(1);
    assert!(b.set_mobility(1, MOBILITY_WATER));
    b.agents[0].firing_goal = Some((3, 2));
    assert!(b.ship_in_approach(0, (0, 0), 500));
    b.agents[0].firing_goal = None;
    for order in [Order::Guard { target: 2 }, Order::Attack { target: 2 }] {
        b.agents[0].order = order;
        b.units[1].x = 9;
        assert!(!b.ship_in_approach(0, (0, 0), 500));
        b.units[1].x = 4;
        assert!(!b.ship_in_approach(0, (12, 0), 500));
        assert!(b.ship_in_approach(0, (13, 0), 500));
        assert!(!b.ship_in_approach(0, (13, 0), 0));
    }
}

#[test]
fn open_sentry_courses_admit_the_bend_only_at_the_corner() {
    let mut b = ship_at(128, 8);
    b.scenario_area_guard(1);
    b.agents[0].order = Order::Guard { target: 2 };
    b.agents[0].firing_goal = Some((4, 7));
    assert_eq!(b.ground_step((8, 2), (4, 7), 1), Some((8, 3)));
    assert_eq!(b.following_ground_step(), Some((7, 4)));
    b.admit_drive_bend(0, (8, 3));
    assert!(b.agents[0].motion.track.bending());
    b.agents[0].firing_goal = Some((3, 6));
    assert_eq!(b.ground_step((8, 2), (3, 6), 1), Some((7, 3)));
    assert!(b.following_ground_step().is_none());
}

#[test]
fn a_sentry_turns_into_the_open_course_before_committing_a_bend() {
    for heading in [0, 32, 64, 128, 192, 224] {
        let mut b = ship_at(heading, 8);
        b.scenario_area_guard(1);
        b.agents[0].order = Order::Guard { target: 2 };
        b.agents[0].firing_goal = Some((12, 7));
        let first = b.ground_step((8, 2), (12, 7), 1).unwrap();
        assert_eq!(first, (8, 3));
        assert_eq!(b.following_ground_step(), Some((9, 4)));
        b.admit_drive_bend(0, first);
        assert_eq!(b.agents[0].motion.track.bending(), heading == 128);
    }
}

fn displacement(b: &Battle) -> (i32, i32) {
    let ([x, y, _], _) = b.surface_position(1).unwrap();
    (x - 512, y - 512)
}

fn ground_worker() -> Battle {
    ground_worker_at(2, 2)
}

fn ground_worker_at(x: i32, y: i32) -> Battle {
    let unit = Unit {
        id: 1,
        side: SIDE_PLAYER,
        kind: KIND_TANK,
        x,
        y,
        hp: 100,
    };
    let mut b = Battle::new(16, 16, vec![unit], vec![false; 256]);
    b.set_campaign(true);
    b.set_worker(1, true);
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 100,
            targets: TARGETS_ALL,
            range_256: 0,
            damage: 0,
            rof: 0,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(b.configure_naval(
        1,
        NavalProfile {
            ship: Some(ShipRules::new(true, 30_000, 2_000, 500)),
            ..NavalProfile::default()
        }
    ));
    assert!(b.configure_locomotor(1, LocomotorKind::Drive));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_body_turn(1, 5 * 45));
    assert!(b.seed_body_yaw(1, 64));
    assert!(b.is_ship_drive(0));
    assert!(!b.fixed_ground_drive(0));
    b
}

#[test]
fn a_ground_attack_brakes_only_on_approach_to_its_firing_position() {
    let mut b = ground_worker();
    b.set_worker(1, false);
    b.agents[0].order = Order::AttackGround {
        x: 15,
        y: 2,
        scenery: false,
    };
    assert!(!b.ship_in_approach(0, (0, 0), 500));
    b.agents[0].firing_goal = Some((10, 2));
    assert!(!b.ship_in_approach(0, (0, 0), 500));
    b.units[0].x = 8;
    assert!(!b.ship_in_approach(0, (12, 0), 500));
    assert!(b.ship_in_approach(0, (13, 0), 500));
}

#[test]
fn a_high_road_goal_brakes_like_a_level_road() {
    use crate::map::terrain::BridgeDeck;

    for acceleration in [30_000, 10_000] {
        let road = |deck| {
            let mut b = ground_worker();
            b.set_worker(1, false);
            let mut grid = Grid::default();
            grid.resize(16, 16);
            for x in 0..16 {
                if deck {
                    assert!(grid.set_bridge(x, 2, BridgeDeck::High, 4, Some(LandKind::Road)));
                } else {
                    grid.cells_mut()[32 + x as usize].land = LandKind::Road;
                }
            }
            assert!(b.bind_terrain(grid));
            if deck {
                assert!(b.place_on_bridge(1, true));
            }
            b.agents[0].naval.ship = Some(ShipRules::new(true, acceleration, 2_000, 500));
            assert_eq!(b.order_move(&[1], 10, 2, false), 1);
            b
        };
        let mut flat = road(false);
        let mut high = road(true);
        for t in 1..=300 {
            flat.tick();
            high.tick();
            assert_eq!(displacement(&high), displacement(&flat), "tick {t}");
            assert!(high.unit_on_bridge(1));
        }
        assert_eq!(displacement(&high), (8 * 256, 0));
    }
}

#[test]
fn a_ship_approaches_the_water_below_a_high_bridge() {
    use crate::map::terrain::BridgeDeck;

    let mut b = ship(64);
    assert!(b.set_terrain_bridge(3, 2, BridgeDeck::High, 4, Some(LandKind::Road)));
    b.agents[0].order = Order::Move { x: 3, y: 2 };
    assert!(b.ship_in_approach(0, (0, 0), 300));
}

#[test]
fn only_a_paid_crossing_into_a_wall_slows_an_accelerating_crusher() {
    let run = |distance, brake| {
        let mut b = ground_worker();
        let mut grid = Grid::default();
        grid.resize(16, 16);
        assert!(b.bind_terrain(grid));
        assert!(b.configure_loco_flags(1, true, false, false, false, false));
        b.agents[0].naval.ship = b.agents[0].naval.ship.map(|s| s.with_wall_braking(brake));
        let wall = 2 + distance;
        for y in 0..16 {
            assert!(b.set_terrain_wall_with_crushability(wall, y, 100, true));
        }
        assert_eq!(b.order_move(&[1], 15, 2, false), 1);
        let mut slow = 0;
        let mut hit = None;
        for t in 1..=240 {
            b.tick();
            let sail = b.agents[0].motion.sail;
            if sail.climbing_wall && sail.ground_speed(10) == Some(2) {
                slow += 1;
            }
            if !b.terrain_grid().unwrap().get(wall, 2).unwrap().wall {
                let at = *hit.get_or_insert(t);
                if t == at + 30 {
                    assert_eq!(sail.ground_speed(10), Some(10));
                    return (at, slow);
                }
            }
        }
        panic!("wall was never crossed");
    };
    for distance in 2..=9 {
        let (full, _) = run(distance, false);
        let (hit, slow) = run(distance, true);
        if matches!(distance, 4 | 8) {
            // The previous tick's interpolation already put the hull inside.
            assert_eq!((hit, slow), (full, 0));
        } else {
            assert!((31..=34).contains(&(hit - full)), "distance {distance}");
            assert!((38..=42).contains(&slow), "distance {distance}");
        }
    }
}

#[test]
fn the_last_crossing_retains_its_approach_speed_for_aim() {
    let mut b = ground_worker();
    b.move_to(&[1], 3, 2);
    b.tick();
    let mut samples = 0;
    for _ in 0..140 {
        let m = &b.agents[0].motion;
        if m.sail.underway() {
            assert_eq!(m.sail.ground_speed(10), Some(3));
            if m.sail.distance > 0 {
                assert!(b.locomotion_active(1));
            }
            assert!(!m.track_clock);
            samples += 1;
        }
        b.tick();
    }
    assert!(samples > 1);
    assert_eq!(b.agents[0].motion.sail.ground_speed(10), None);
    assert!(!b.locomotion_active(1));
}

#[test]
fn accelerating_drive_keeps_the_surface_fraction_until_payment() {
    use crate::map::terrain::{LandSpeeds, SpeedClass};

    let mut b = ground_worker_at(2, 2);
    let mut grid = Grid::default();
    grid.resize(16, 16);
    let mut rates = LandSpeeds::default();
    rates.set(LandKind::Tiberium, SpeedClass::Track, 700);
    grid.set_land_speeds(rates);
    assert!(b.bind_terrain(grid));
    for x in 3..14 {
        b.set_mineral_present(x, 2, true);
    }
    b.move_to(&[1], 14, 2);
    for _ in 0..100 {
        b.tick();
    }
    let sail = b.agents[0].motion.sail;
    assert_eq!(sail.ground_speed(10), Some(6));
    assert_eq!(sail.ground_speed(20), Some(13));
}

#[test]
fn braking_quantizes_the_product_after_the_per_tick_subtraction() {
    let rules = ShipRules::new(true, 30_000, 2_000, 500);
    let mut s = Sailing {
        limit: DRIVE_FULL,
        throttle: DRIVE_FULL,
        ..Sailing::default()
    };
    for expected in [9, 9, 9, 9, 9, 8, 8, 8, 8, 7] {
        s.balance = 0;
        s.pay(rules, 10, 10, Throttle::Approach, true);
        assert_eq!(s.balance, expected);
    }
    s.limit = (u128::from(u16::MAX) * u128::from(DRIVE_FULL) / 1000) as u64;
    s.balance = 0;
    s.pay(
        ShipRules::new(false, 0, 0, 0),
        255,
        u16::MAX,
        Throttle::Cruise,
        true,
    );
    assert_eq!(s.balance, 65_535_i64.pow(2).div_euclid(1000) as i32);
}

#[test]
fn rolling_drive_retains_the_corridor_and_steers_across_the_reservation() {
    for detailed in [false, true] {
        let mut b = ground_worker_at(5, 2);
        if detailed {
            let mut grid = Grid::default();
            grid.resize(16, 16);
            assert!(b.bind_terrain(grid));
        }
        assert!(b.seed_body_yaw(1, 128));
        b.agents[0].motion.sail.throttle = MIN_APPROACH;
        b.move_to(&[1], 6, 7);
        let mut tick = 0;
        for (at, dx, dy) in [
            (1, 0, 4),
            (26, 0, 268),
            (43, 0, 535),
            (52, 2, 672),
            (57, 23, 743),
            (58, 29, 757),
            (59, 36, 772),
            (63, 64, 823),
            (64, 73, 838),
            (73, 157, 925),
            (86, 247, 1015),
            (87, 248, 1016),
            (88, 256, 1024),
        ] {
            while tick < at {
                b.tick();
                tick += 1;
            }
            let ([x, y, _], _) = b.surface_position(1).unwrap();
            assert_eq!(
                (x - 5 * 256, y - 2 * 256),
                (dx, dy),
                "tick {at}, grid {detailed}"
            );
            if at == 58 {
                assert!(b.agents[0].motion.track.exiting());
                assert_eq!(b.agents[0].body.unwrap().yaw32, 180 * 32 + 12 * 45);
            }
        }
        assert!(!b.agents[0].motion.track.bending());
        for _ in 0..70 {
            b.tick();
        }
        assert_eq!(b.surface_position(1).unwrap().0, [6 * 256, 7 * 256, 0]);
    }
}

#[test]
fn worker_display_follows_the_paid_bend_for_both_route_settings() {
    for enabled in [false, true] {
        let mut b = ground_worker_at(5, 2);
        b.set_campaign(false);
        assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (crate::battle::SIDE_ENEMY, 0)]));
        b.manage_skirmish_end();
        b.set_miner_lane_assist(enabled);
        assert_eq!(b.miner_lane_assist(), enabled);
        assert!(b.seed_body_yaw(1, 128));
        b.agents[0].motion.sail.throttle = MIN_APPROACH;
        b.move_to(&[1], 6, 7);
        let mut legs = [false; 2];
        for _ in 0..160 {
            b.tick();
            let motion = &b.agents[0].motion;
            if let Some(bend) = motion.track.bend
                && motion.sail.underway()
            {
                legs[usize::from(motion.track.exiting())] = true;
                let heading = Some(bend.heading(motion.sail.sample));
                assert_eq!(b.body_yaw32(1), heading);
                assert_eq!(b.render_body_yaw32(1), heading);
            }
        }
        assert_eq!(legs, [true; 2]);
    }
}

#[test]
fn stopped_drive_discards_queued_cells_but_completes_the_bend() {
    let mut b = ground_worker_at(5, 2);
    assert!(b.seed_body_yaw(1, 128));
    b.agents[0].motion.sail.throttle = MIN_APPROACH;
    b.move_to(&[1], 6, 7);
    for _ in 0..50 {
        b.tick();
    }
    b.stop(&[1]);
    assert!(b.agents[0].motion.track.bending());
    for _ in 0..150 {
        b.tick();
    }
    assert_eq!(b.surface_position(1).unwrap().0, [6 * 256, 6 * 256, 0]);
    assert!(!b.agents[0].motion.track.bending());
    assert!(b.order_idle(1));
}

#[test]
fn replacing_a_rolling_order_finishes_the_committed_curve_only() {
    let mut b = ground_worker_at(5, 2);
    assert!(b.seed_body_yaw(1, 128));
    b.agents[0].motion.sail.throttle = MIN_APPROACH;
    b.move_to(&[1], 6, 7);
    for _ in 0..50 {
        b.tick();
    }
    assert!(b.agents[0].motion.track.bending());
    b.move_to(&[1], 10, 6);
    for _ in 0..150 {
        b.tick();
        assert_ne!(b.units[0].y, 7);
    }
    assert_eq!((b.units[0].x, b.units[0].y), (10, 6));
}

#[test]
fn ground_worker_keeps_throttle_but_not_track_credit_while_working() {
    let mut b = ground_worker();
    b.move_to(&[1], 4, 2);
    for _ in 0..180 {
        b.tick();
    }
    let stopped = b.agents[0].motion.sail;
    assert_eq!(stopped.phase, Phase::Idle);
    assert_eq!(stopped.throttle, MIN_APPROACH);
    assert_eq!(stopped.balance, 0);
    assert_eq!(displacement(&b), (512, 0));
    b.move_to(&[1], 7, 2);
    b.tick();
    assert_eq!(displacement(&b), (516, 0));

    let mut interrupted = ground_worker();
    interrupted.move_to(&[1], 4, 2);
    for _ in 0..15 {
        interrupted.tick();
    }
    interrupted.stop(&[1]);
    for _ in 0..100 {
        interrupted.tick();
    }
    let coast = interrupted.agents[0].motion.sail;
    assert_eq!(coast.throttle, MIN_APPROACH);
    assert_eq!(coast.phase, Phase::Idle);
    assert_eq!(coast.balance, 0);
    assert_eq!(displacement(&interrupted), (256, 0));
}

#[test]
fn recall_takes_over_after_coasting_and_restarts_from_rest() {
    let mut b = ground_worker();
    b.move_to(&[1], 4, 2);
    for _ in 0..15 {
        b.tick();
    }
    b.stop(&[1]);
    assert!(b.worker_in_transit(1));
    let throttle = b.agents[0].motion.sail.throttle;
    assert!(throttle > 0);
    b.finish_worker_drive_for_recall(1);
    assert_eq!(b.agents[0].motion.sail.throttle, throttle);
    for _ in 0..100 {
        if !b.worker_in_transit(1) {
            break;
        }
        b.tick();
    }
    assert_eq!(displacement(&b), (256, 0));
    assert_eq!(b.agents[0].motion.sail.throttle, MIN_APPROACH);
    b.finish_worker_drive_for_recall(1);
    assert_eq!(b.agents[0].motion.sail.throttle, 0);
    assert!(b.recall_worker(1, 5, 2));
    b.move_to(&[1], 7, 2);
    for x in [768, 768, 768, 769] {
        b.tick();
        assert_eq!(displacement(&b), (x, 0));
    }
}

#[test]
fn cancelled_drive_accelerates_to_approach_speed_without_skipping_samples() {
    let mut b = ground_worker();
    b.move_to(&[1], 4, 2);
    for _ in 0..3 {
        b.tick();
    }
    b.stop(&[1]);
    for (step, x) in [1, 3, 6, 9, 11, 14].into_iter().enumerate() {
        b.tick();
        assert_eq!(displacement(&b), (x, 0), "coasting step {step}");
    }
    for _ in 9..62 {
        b.tick();
    }
    assert_eq!(displacement(&b), (253, 0));
    b.tick();
    assert_eq!(displacement(&b), (256, 0));
    assert!(b.order_idle(1));
}

#[test]
fn worker_body_clock_counts_paid_crossings_and_turns_but_not_reservations() {
    let mut b = ground_worker();
    b.move_to(&[1], 4, 2);
    for step in 1..=117 {
        b.tick();
        let pose = b.advance_worker_animation(1, 1, 0);
        assert_eq!(pose.is_none(), (4..117).contains(&step), "drive {step}");
        let expected = u32::min(116, step).saturating_sub(3);
        assert_eq!(b.agents[0].motion.rotor_frame, expected, "drive {step}");
    }
    let stopped = b.agents[0].motion.rotor_frame;
    b.move_to(&[1], 5, 1);
    b.tick();
    assert!(!b.body_turn_idle(1));
    assert_eq!(displacement(&b), (512, 0));
    assert!(b.advance_worker_animation(1, 1, 0).is_none());
    assert_eq!(b.agents[0].motion.rotor_frame, stopped + 1);
}

#[test]
fn worker_body_rates_use_the_step_that_just_ran() {
    let mut b = ground_worker();
    for (pose, expected) in [(0, 1), (2, 1), (3, 2), (5, 2)] {
        b.tick();
        assert_eq!(b.advance_worker_animation(1, 3, 2), Some(pose));
        assert_eq!(b.agents[0].motion.rotor_frame, expected);
    }
    b.move_to(&[1], 4, 2);
    // The first three visits pay zero. The drive then uses WalkRate
    // on the existing clock without restarting its phase at launch.
    for expected in [3, 3, 4, 4, 4, 5, 5] {
        b.tick();
        let _ = b.advance_worker_animation(1, 3, 2);
        assert_eq!(b.agents[0].motion.rotor_frame, expected);
    }
}

#[test]
fn ground_worker_uses_the_paid_distance_without_a_second_interpolation() {
    let mut b = ground_worker();
    b.move_to(&[1], 4, 2);
    let mut tick = 0;
    for (at, x) in [
        (3, 0),
        (4, 1),
        (5, 3),
        (6, 6),
        (7, 9),
        (8, 11),
        (9, 14),
        (117, 512),
    ] {
        while tick < at {
            b.tick();
            tick += 1;
        }
        assert_eq!(displacement(&b), (x, 0), "tick {at}");
    }
}

#[test]
fn water_drive_turns_without_stopping_at_the_last_axial_cell() {
    let mut b = ship_at(192, 10);
    b.move_to(&[1], 6, 1);
    let mut entered = false;
    let mut exited = false;
    for _ in 0..180 {
        b.tick();
        let track = b.agents[0].motion.track;
        entered |= track.bending() && !track.exiting();
        exited |= track.exiting();
        let ([x, y, _], _) = b.surface_position(1).unwrap();
        assert_ne!((x, y), (7 * 256, 2 * 256));
    }
    assert!(entered && exited);
    let ([x, y, _], _) = b.surface_position(1).unwrap();
    assert_eq!((x, y), (6 * 256, 256));
}

#[test]
fn ship_turns_then_pays_acceleration_and_braking_on_the_live_track() {
    let mut b = ship(192);
    b.move_to(&[1], 13, 2);
    let mut tick = 0;
    for (at, x) in [
        (1, 0),
        (25, 0),
        (26, 0),
        (27, 0),
        (28, 1),
        (29, 3),
        (30, 7),
        (37, 45),
        (47, 161),
        (52, 246),
        (53, 265),
        (58, 373),
        (64, 509),
        (65, 538),
        (75, 765),
        (76, 797),
        (97, 1292),
        (140, 2301),
        (141, 2329),
        (142, 2351),
        (154, 2557),
        (160, 2622),
        (183, 2770),
        (191, 2813),
        (192, 2816),
        (200, 2816),
    ] {
        while tick < at {
            b.tick();
            tick += 1;
            b.visit_wakes(|wake| {
                let (pos, _) = b.surface_position(wake.from).unwrap();
                assert_eq!(pos, wake.position);
            });
        }
        assert_eq!(displacement(&b), (x, 0), "tick {at}");
    }
    assert_eq!(b.stride_ticks(1), 0);
    assert_eq!(b.drive_offsets_256(1), None);
    assert!(matches!(b.agents[0].order, Order::Idle));
}

#[test]
fn diagonal_midpoint_stays_on_departure_side_and_final_payment_can_leave_debt() {
    let mut s = Sailing {
        phase: Phase::Crossing,
        limit: SEA_FULL,
        ..Sailing::default()
    };
    let fixed = ShipRules::new(false, 0, 0, 0);
    s.pay(fixed, 15, 16 * 7 + 1, Throttle::Cruise, false);
    s.advance_line(true);
    assert_eq!(s.distance, 128);
    assert_eq!(s.sample, 16);
    s.pay(fixed, 15, 16 * 7, Throttle::Cruise, false);
    s.advance_line(true);
    assert_eq!((s.distance, s.balance), (256, -2));
    assert!(!s.underway());
    s.sample = 0;
    s.distance = 0;
    s.pay(fixed, 15, 15, Throttle::Cruise, false);
    s.advance_line(true);
    assert_eq!((s.distance, s.balance), (0, -2));
}

#[test]
fn a_deck_launch_and_formation_use_the_hull_before_the_track_handoff() {
    let mut b = ship(32);
    b.move_to(&[1], 3, 1);
    for _ in 0..60 {
        b.tick();
        if displacement(&b).0 > 0 {
            break;
        }
    }
    let (dx, dy) = displacement(&b);
    assert!(dx > 0 && dx < 128 && dy == -dx);
    let hull = b.units[0];
    assert_eq!((hull.x, hull.y), (3, 1));
    assert!(b.place_deck_flight(Unit { id: 2, ..hull }, 1));
    assert_eq!((b.units[1].x, b.units[1].y), (2, 2));
    assert!(b.bind_sortie(2, 1));
    assert!(b.start_deck_flight(
        2,
        crate::battle::FixedWingProfile {
            landing: Default::default(),
            attitude: Default::default(),
            speed: 12,
            turn_step32: 135,
            flight_level: 1500,
            initial_ammo: 0,
            ammo: 0,
            reload_ticks: 0,
            slowdown_distance: 500,
            attack_rate_ticks: 14,
        }
    ));
    assert_eq!(b.surface_position(2), b.surface_position(1));
    let launch = b.body_yaw32(1).unwrap();
    b.assemble_deck_flight(2);
    for _ in 0..5 {
        b.tick();
        assert_eq!(b.airfield.yaw(2), Some(launch));
    }
}

#[test]
fn retargeting_keeps_the_physical_crossing_and_returns_on_the_water_lane() {
    let mut b = ship(64);
    b.move_to(&[1], 13, 2);
    for _ in 0..22 {
        b.tick();
    }
    let at = displacement(&b);
    assert!(at.0 > 0 && at.0 < 256);
    b.move_to(&[1], 1, 2);
    assert_eq!(displacement(&b), at);
    let mut furthest = at.0;
    for _ in 0..200 {
        let before = displacement(&b);
        b.tick();
        let now = displacement(&b);
        assert_eq!(now.1, 0);
        assert!((now.0 - before.0).abs() <= 34);
        furthest = furthest.max(now.0);
    }
    assert_eq!(furthest, 256);
    assert_eq!(displacement(&b), (-256, 0));
}

#[test]
fn rolling_reversal_preserves_throttle_but_leaves_the_paid_samples_behind() {
    let mut b = ship_at(64, 6);
    b.move_to(&[1], 11, 2);
    let mut elapsed = 0;
    for (at, x) in [
        (12, 45),
        (27, 246),
        (28, 256),
        (29, 256),
        (52, 256),
        (53, 236),
        (54, 216),
        (55, 195),
        (76, -296),
        (118, -911),
        (137, -1021),
        (138, -1024),
    ] {
        while elapsed < at {
            b.tick();
            elapsed += 1;
        }
        assert_eq!(displacement(&b), (1024 + x, 0), "step {at}");
        if at == 12 {
            b.move_to(&[1], 2, 2);
        }
    }
    assert!(b.order_idle(1));
}

#[test]
fn stopping_during_a_rolling_turn_cancels_the_retained_speed() {
    let mut b = ship_at(64, 6);
    b.move_to(&[1], 11, 2);
    for _ in 0..12 {
        b.tick();
    }
    b.move_to(&[1], 2, 2);
    for _ in 0..23 {
        b.tick();
    }
    let sail = b.agents[0].motion.sail;
    assert_eq!(sail.phase, Phase::Turning);
    assert!(sail.throttle > 0);
    assert_eq!(sail.balance, 0);
    b.script_stop(SIDE_PLAYER, &[1]);
    b.move_to(&[1], 11, 2);
    b.tick();
    assert_eq!(b.agents[0].motion.sail.throttle, 0);
    assert_eq!(displacement(&b), (1280, 0));
}

#[test]
fn retargeting_before_launch_finishes_both_turns_without_gaining_speed() {
    let mut b = ship_at(192, 6);
    b.move_to(&[1], 11, 2);
    for _ in 0..16 {
        b.tick();
    }
    b.move_to(&[1], 2, 2);
    for _ in 16..52 {
        b.tick();
        assert_eq!(displacement(&b), (1024, 0));
    }
    b.tick();
    assert_eq!(displacement(&b), (1023, 0));
}

fn hover_transport(facing: u8) -> Battle {
    let mut b = ship(facing);
    assert!(b.configure_locomotor(1, LocomotorKind::Hover));
    b.set_hover_suspension(120 << 16, 26214, (36_u64 << 32) - 1, 6);
    b.set_hover_travel((18_u64 << 32) - 1728, (27_u64 << 32) - 2592, 98304);
    b.tick();
    b
}

#[test]
fn hover_waits_for_physical_arrival_and_steers_independently_of_hull() {
    let mut a = hover_transport(128);
    let mut b = hover_transport(0);
    a.move_to(&[1], 5, 5);
    b.move_to(&[1], 5, 5);
    let mut reserved = false;
    for _ in 0..150 {
        a.tick();
        b.tick();
        assert_eq!(displacement(&a), displacement(&b));
        let (x, y) = displacement(&a);
        if a.units[0].x == 5 && x < 3 * 256 - 32 {
            reserved = true;
            assert!(!a.script_move_settled(1));
        }
        if a.script_move_settled(1) {
            assert!(reserved);
            assert!((x - 768).abs() <= 7 && (y - 768).abs() <= 7);
            return;
        }
    }
    panic!("hovercraft did not complete its final crossing");
}

#[test]
fn hover_retarget_does_not_spend_the_current_stride_twice() {
    let mut b = hover_transport(0);
    b.move_to(&[1], 9, 9);
    for _ in 0..30 {
        b.tick();
    }
    let before = displacement(&b);
    b.stop(&[1]);
    assert!(!b.script_move_settled(1));
    b.move_to(&[1], 6, 4);
    assert_eq!(before, displacement(&b));
    let mut last = before;
    for _ in 0..300 {
        b.tick();
        let now = displacement(&b);
        assert!((now.0 - last.0).abs() <= 15 && (now.1 - last.1).abs() <= 15);
        last = now;
        if b.script_move_settled(1) {
            assert_eq!((b.units[0].x, b.units[0].y), (6, 4));
            return;
        }
    }
    panic!("diverted hovercraft did not arrive");
}

#[test]
fn hover_stop_checks_the_hull_even_after_reserving_the_exit() {
    use crate::map::terrain::{BridgeDeck, SpeedClass};
    let mut b = hover_transport(0);
    assert!(b.set_mobility(1, crate::battle::MOBILITY_AMPHIBIOUS));
    assert!(b.configure_speed_class(1, Some(SpeedClass::Hover)));
    for x in 5..=7 {
        assert!(b.set_terrain_bridge(x, 2, BridgeDeck::High, 6, Some(LandKind::Road)));
    }
    assert_eq!(b.order_move(&[1], 10, 2, false), 1);
    let mut leaving = false;
    for _ in 0..240 {
        b.tick();
        let ([x, _, _], deck) = b.surface_position(1).unwrap();
        assert!(!deck);
        if b.units[0].x == 8 && x < 8 * 256 - 128 {
            assert_eq!(b.order_stop(&[1]), 0);
            leaving = true;
        } else if leaving {
            assert_eq!(b.order_stop(&[1]), 1);
            return;
        }
    }
    panic!("missing exit stride");
}
