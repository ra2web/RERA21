use alloc::vec;
use alloc::vec::Vec;

use super::*;
use crate::battle::{KIND_INFANTRY, MOBILITY_FLY, SIDE_ENEMY, SIDE_PLAYER, default_hp};

fn u(id: u32, side: u8, kind: u8, x: i32, y: i32) -> Unit {
    Unit {
        id,
        side,
        x,
        y,
        hp: default_hp(kind),
        kind,
    }
}

fn open(w: i32, h: i32) -> Vec<bool> {
    vec![false; (w * h) as usize]
}

/// 5×3 war factory at (1,1); exit (3,2) → door (5,2). Map 10×6 keeps borders free.
/// Campaign keeps a one-side setup from auto-winning so ticks advance.
fn factory_battle() -> Battle {
    let mut b = Battle::new(10, 6, vec![u(1, SIDE_PLAYER, KIND_BASE, 1, 1)], open(10, 6));
    assert!(b.reserve_structure(1, 5, 3));
    assert!(b.set_factory_apron(1));
    b.set_campaign(true);
    b
}

/// Same footprint without bib: door is one cell east of the footprint (`x+w`).
fn factory_battle_no_bib() -> Battle {
    let mut b = Battle::new(10, 6, vec![u(1, SIDE_PLAYER, KIND_BASE, 1, 1)], open(10, 6));
    assert!(b.reserve_structure(1, 5, 3));
    b.set_campaign(true);
    b
}

#[test]
fn factory_ramp_preserves_the_held_pose_then_uses_one_synchronized_track() {
    let mut parked = Vec::new();
    for (x, y, rest) in [
        (3, 1, [-128, 96, 15]),
        (2, 2, [0; 3]),
        (3, 3, [0; 3]),
        (5, 2, [0; 3]),
    ] {
        let mut b = factory_battle();
        assert!(b.spawn_factory_vehicle_on_ramp(
            u(2, SIDE_PLAYER, KIND_TANK, x, y),
            MOBILITY_LAND,
            1,
            rest,
            (2, 0),
            None,
        ));
        assert!(b.configure(
            2,
            crate::battle::UnitSpec {
                max_hp: default_hp(KIND_TANK),
                targets: 1,
                range_256: 0,
                damage: 0,
                rof: 10,
                speed: 3,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        b.tick();
        assert!(b.awaiting_factory_exit(2));
        assert_eq!(
            b.surface_position(2).unwrap().0,
            [
                x * 256 + i32::from(rest[0]),
                y * 256 + i32::from(rest[1]),
                i32::from(rest[2]),
            ]
        );
        let stamp = b.sync_stamp();
        b.drive_samples(2);
        assert_eq!(stamp, b.sync_stamp());
        parked.push(b);
    }
    let mut last = None;
    for _ in 0..128 {
        for b in &mut parked {
            b.tick();
        }
        let pos = parked[1].surface_position(2).unwrap().0;
        for (index, b) in parked.iter().enumerate() {
            let z = if index == 0 && last.is_none() { 15 } else { 0 };
            assert_eq!(b.surface_position(2).unwrap().0, [pos[0], pos[1], z]);
        }
        if let Some(x) = last {
            assert!(pos[0] >= x);
        } else {
            assert_eq!(pos, [5 * 256 - 670, 2 * 256 - 68, 0]);
            let [from, to] = parked[0].drive_samples(2).unwrap().offsets;
            assert!(to.0 > from.0);
        }
        if !parked[0].awaiting_factory_exit(2) {
            assert_eq!(pos, [5 * 256, 2 * 256, 0]);
            return;
        }
        last = Some(pos[0]);
    }
    panic!("ramp did not release its vehicle");
}

#[test]
fn factory_ramp_uses_fractional_track_speed_and_handles_blocked_staging() {
    assert_eq!(Ramp::position(15), (-659, -67));
    assert_eq!(Ramp::position(30), (-638, -65));
    let mut b = factory_battle();
    assert!(b.reinforce_exact(u(2, SIDE_PLAYER, KIND_TANK, 5, 1), MOBILITY_LAND));
    assert!(!b.spawn_factory_vehicle_on_ramp(
        u(3, SIDE_PLAYER, KIND_TANK, 5, 1),
        MOBILITY_LAND,
        1,
        [0; 3],
        (1, 0),
        None,
    ));
    assert!(b.index_of(3).is_none());
    assert!(b.factory_delivery(1).is_none());
}

fn contested_ramp(rally: Option<(i32, i32)>) -> Battle {
    let mut b = factory_battle();
    assert!(b.spawn_factory_vehicle_on_ramp(
        u(2, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        [0; 3],
        (0, 0),
        rally,
    ));
    assert!(b.reinforce_exact(u(3, SIDE_ENEMY, KIND_TANK, 6, 2), MOBILITY_LAND));
    b.configure_magnetic_motion(2, [24, 8, 32, 8, 4, 0, 0]);
    b.agents[2].order = Order::Attack { target: 2 };
    b.tick_factory_exits();
    b
}

#[test]
fn magnetic_lift_takes_over_the_ramp_position_and_releases_the_lane() {
    let mut b = contested_ramp(Some((8, 4)));
    let position = b.surface_position(2).unwrap();
    let cell = b.cell_index(b.units[1].x, b.units[1].y).unwrap();
    assert_eq!(b.occ_covered.get(&cell), Some(&1));
    assert!(b.status_magnetic_acquire(2, 1, 5000));
    assert_eq!(b.surface_position(2).unwrap(), position);
    assert_eq!(b.layer_mark(cell, MOBILITY_LAND), 1);
    assert_eq!(b.layer_mark(cell, MOBILITY_FLY), 2);
    for _ in 0..80 {
        b.tick_status();
        b.tick_factory_exits();
        b.finish_factory_arrivals();
    }
    assert_eq!((b.units[1].x, b.units[1].y), (7, 2));
    assert_eq!(b.agents[1].mobility, MOBILITY_LAND);
    assert!(!b.awaiting_factory_exit(2));
    assert!(b.factory_delivery(1).is_none());
    assert!(b.spawn_factory_vehicle(
        u(4, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        0,
        None
    ));
}

#[test]
fn magnetic_lift_cancels_pending_parking_after_the_ramp_ends() {
    let mut b = contested_ramp(None);
    // Keep the apron sealed after the last track sample.
    for (id, x, y) in [(4, 5, 1), (5, 5, 3), (6, 6, 1), (7, 6, 3)] {
        assert!(b.reinforce_exact(u(id, SIDE_ENEMY, KIND_TANK, x, y), MOBILITY_LAND));
    }
    for _ in 0..=Ramp::ALIGN * Ramp::COST {
        b.tick += 1;
        b.tick_factory_exits();
        b.finish_factory_arrivals();
    }
    let exit = b.factory_exit_by_producer(1).unwrap();
    assert!(Ramp::complete(exit.ramp.unwrap().paid));
    assert!(exit.pending_goal.is_some());
    assert!(b.status_magnetic_acquire(2, 1, 5000));
    assert!(!b.awaiting_factory_exit(2));
    assert!(b.factory_delivery(1).is_none());
    b.finish_factory_arrivals();
    assert!(b.order_idle(2));
}

#[test]
fn rejected_magnetic_lift_preserves_the_ramp_and_rally_order() {
    let mut b = contested_ramp(Some((8, 4)));
    let stamp = b.sync_stamp();
    assert!(!b.status_magnetic_acquire(2, 1, 1));
    assert_eq!(b.sync_stamp(), stamp);
    for _ in 0..=Ramp::ALIGN * Ramp::COST {
        b.tick_factory_exits();
        b.finish_factory_arrivals();
    }
    assert_eq!((b.units[1].x, b.units[1].y), (5, 2));
    assert_eq!(b.agents[1].order, Order::Move { x: 8, y: 4 });
    assert!(b.factory_delivery(1).is_none());
}

#[test]
fn unassigned_delivery_uses_the_nearest_ring_beyond_the_bib() {
    // Two production cadences reach the same door at different frames.
    // Keep all previously parked hulls in the occupancy map.
    for arrivals in [
        &[
            (286, (6, 1)),
            (446, (6, 2)),
            (612, (6, 3)),
            (776, (7, 0)),
            (936, (7, 3)),
            (1100, (7, 2)),
            (1261, (3, 0)),
            (1424, (4, 0)),
        ][..],
        &[
            (554, (6, 3)),
            (988, (6, 2)),
            (1419, (6, 1)),
            (1851, (5, 0)),
            (2287, (6, 4)),
            (2719, (3, 4)),
            (3154, (5, 4)),
        ][..],
    ] {
        let mut b = factory_battle();
        for (index, &(tick, destination)) in arrivals.iter().enumerate() {
            let id = index as u32 + 2;
            assert!(b.reinforce(u(id, SIDE_PLAYER, KIND_TANK, 5, 2)));
            let i = b.index_of(id).unwrap();
            b.tick = tick;
            assert_eq!((b.units[i].x, b.units[i].y), (5, 2));
            assert_eq!(
                b.factory_scatter_destination(i),
                Some(destination),
                "tick {tick}"
            );
            (b.units[i].x, b.units[i].y) = destination;
            b.rebuild_occupancy();
        }
    }
}

#[test]
fn automatic_parking_routes_over_the_bib_without_stopping_on_it() {
    let mut b = factory_battle();
    for id in 2..=9 {
        assert!(b.spawn_factory_vehicle(
            u(id, SIDE_PLAYER, KIND_TANK, 3, 2),
            MOBILITY_LAND,
            1,
            5,
            2,
            None,
        ));
        assert!(b.configure_motion(id, 65));
        for _ in 0..320 {
            b.tick();
            if b.factory_delivery(1).is_none() && b.order_idle(id) {
                break;
            }
        }
        let i = b.index_of(id).unwrap();
        let unit = b.units[i];
        assert!(
            b.factory_delivery(1).is_none() && b.order_idle(id),
            "vehicle {id}"
        );
        assert!(!b.is_factory_apron_cell(1, unit.x, unit.y), "vehicle {id}");
        let cell = b.cell_index(unit.x, unit.y).unwrap();
        assert_eq!(b.layer_mark(cell, MOBILITY_LAND), i as u32 + 1);
        assert_eq!(b.player_order_target(id), None);
        if id <= 4 {
            assert_eq!(unit.x, 6);
            assert!((1..=3).contains(&unit.y));
        }
    }
}

#[test]
fn sealed_apron_makes_room_at_the_requested_edge_only() {
    // A diagonal step from the lower bib cell reaches the corner
    // (6,4). A straight path toward (7,3) needs (6,3) instead.
    for (goal, blocker) in [((7, 3), 7), ((7, 4), 8)] {
        let mut b = factory_battle();
        let ring = [
            (4, 0),
            (5, 0),
            (6, 0),
            (6, 1),
            (6, 2),
            (6, 3),
            (6, 4),
            (5, 4),
            (4, 4),
        ];
        for (j, &(x, y)) in ring.iter().enumerate() {
            let id = j as u32 + 2;
            assert!(b.reinforce_exact(u(id, SIDE_PLAYER, KIND_TANK, x, y), MOBILITY_LAND));
            assert!(b.configure_motion(id, 65));
        }
        assert!(b.reinforce_exact(u(11, SIDE_PLAYER, KIND_TANK, 5, 2), MOBILITY_LAND));
        assert!(b.configure_motion(11, 65));
        let vi = b.index_of(11).unwrap();
        // The open side tiles of the ramp are both inside the enclosure.
        assert!(!b.factory_egress_open(vi, 1, goal));
        for id in 2..=10 {
            assert_eq!(
                b.order_idle(id),
                id != blocker,
                "only the closest eligible vehicle should move for {goal:?}"
            );
        }
        let Order::Move { x, y } = b.agents[b.index_of(blocker).unwrap()].order else {
            panic!()
        };
        assert_ne!((x, y), goal, "do not take the product's destination");
        for _ in 0..40 {
            b.tick();
            if b.order_idle(blocker) {
                break;
            }
        }
        assert!(b.factory_egress_open(vi, 1, goal));
        assert!((2..=10).all(|id| b.order_idle(id)));
    }
}

#[test]
fn blocked_bib_scatters_parked_neighbors_without_redirecting_a_mover() {
    let mut b = factory_battle();
    for (id, x, y) in [(2, 5, 2), (3, 6, 2), (4, 6, 3)] {
        assert!(b.reinforce(u(id, SIDE_PLAYER, KIND_TANK, x, y)));
    }
    b.move_to(&[4], 9, 4);
    assert!(!b.spawn_factory_vehicle(
        u(5, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        0,
        None,
    ));
    let mut goals = vec![];
    for id in [2, 3] {
        let i = b.index_of(id).unwrap();
        let Order::Move { x, y } = b.agents[i].order else {
            panic!("parked vehicle {id}")
        };
        assert!(!b.is_factory_apron_cell(1, x, y));
        assert!(!goals.contains(&(x, y)));
        goals.push((x, y));
        assert_eq!(b.player_order_target(id), None);
    }
    assert_eq!(
        b.agents[b.index_of(4).unwrap()].order,
        Order::Move { x: 9, y: 4 }
    );
}

#[test]
fn starting_bib_shares_traffic_without_relaxing_placement() {
    for (kind, x, allowed) in [
        (KIND_TANK, 5, true),
        (KIND_TANK, 4, false),
        (KIND_BASE, 5, false),
    ] {
        let mut b = Battle::new(
            10,
            6,
            vec![
                u(1, SIDE_PLAYER, KIND_BASE, 1, 1),
                u(2, SIDE_PLAYER, kind, x, 2),
            ],
            open(10, 6),
        );
        assert!(!b.reserve_structure(1, 5, 3));
        assert_eq!(b.reserve_starting_factory(1, 5, 3), allowed);
        if allowed {
            assert_eq!(b.structure_size(1), Some((5, 3)));
            assert_eq!(b.layer_mark(b.cell_index(5, 2).unwrap(), MOBILITY_LAND), 2);
            assert_eq!(b.layer_mark(b.cell_index(5, 1).unwrap(), MOBILITY_LAND), 0);
            assert!(!b.can_place(5, 1, 1, 1));
        }
    }
}

#[test]
fn scheduled_factory_checks_the_bib_before_releasing_the_product() {
    for blocked in [false, true] {
        let mut b = factory_battle();
        if blocked {
            assert!(b.reinforce_exact(u(2, SIDE_PLAYER, KIND_TANK, 5, 2), MOBILITY_LAND));
        }
        assert!(b.spawn_factory_vehicle_timed(
            u(3, SIDE_PLAYER, KIND_TANK, 3, 2),
            MOBILITY_LAND,
            1,
            5,
            (39, 14),
            None,
        ));
        let mut first_step = None;
        for tick in 1..=80 {
            b.tick();
            if blocked && tick < 15 {
                assert!(b.order_idle(2));
                assert_eq!(b.units[b.index_of(2).unwrap()].x, 5);
            }
            if b.units[b.index_of(3).unwrap()].x != 3 {
                first_step = Some(tick);
                break;
            }
        }
        let step = first_step.expect("factory must release after the bib clears");
        assert!((43..=49).contains(&step), "release at {step}");
        if blocked {
            let u = b.units[b.index_of(2).unwrap()];
            assert!(!b.is_factory_apron_cell(1, u.x, u.y));
        }
    }
}

#[test]
fn spawn_clears_door_then_orders_rally_move() {
    let mut b = factory_battle();
    assert!(b.spawn_factory_vehicle(
        u(2, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        0,
        Some((8, 4)),
    ));
    for _ in 0..80 {
        b.tick();
        if b.factory_delivery(1).is_none() {
            break;
        }
    }
    assert!(b.factory_delivery(1).is_none(), "delivery finished");
    let vi = b.index_of(2).unwrap();
    assert!(
        matches!(b.agents[vi].order, Order::Move { x: 8, y: 4 }),
        "rally move after door"
    );
}

#[test]
fn computer_product_retains_its_side_on_release() {
    let mut b = Battle::new(
        12,
        7,
        vec![
            u(1, SIDE_ENEMY, KIND_BASE, 1, 1),
            u(2, SIDE_PLAYER, KIND_BASE, 11, 6),
        ],
        open(12, 7),
    );
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
    b.set_base_ai(true);
    assert!(b.reserve_structure(1, 5, 3));
    assert!(b.set_factory_apron(1));
    assert!(b.spawn_factory_vehicle(
        u(3, SIDE_ENEMY, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        0,
        Some((8, 4)),
    ));
    for _ in 0..80 {
        b.tick();
        if b.factory_delivery(1).is_none() {
            break;
        }
    }
    assert!(b.factory_delivery(1).is_none());
    let vi = b.index_of(3).unwrap();
    assert_eq!(b.units[vi].side, SIDE_ENEMY);
    assert_eq!(b.agents[vi].order, Order::Move { x: 8, y: 4 });
}

#[test]
fn congested_exit_clears_the_outer_rank_without_teleporting() {
    let mut blocked = vec![true; 10 * 6];
    for x in 1..=8 {
        blocked[3 * 10 + x] = false;
    }
    blocked[2 * 10 + 2] = false;
    let mut b = Battle::new(
        10,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 2, 2),
            u(2, SIDE_PLAYER, KIND_TANK, 1, 3),
            u(3, SIDE_PLAYER, KIND_TANK, 2, 3),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 3, 3),
            u(5, SIDE_PLAYER, KIND_INFANTRY, 4, 3),
        ],
        blocked,
    );
    b.request_exit_clearance(1, (2, 2));
    assert!(b.order_idle(2) && b.order_idle(3) && b.order_idle(4));
    let ui = b.index_of(5).unwrap();
    assert_eq!(b.units[ui].x, 4);
    assert_eq!(b.agents[ui].order, Order::Move { x: 5, y: 3 });
}

#[test]
fn spawn_waits_delay_then_walks_cells() {
    let mut b = factory_battle();
    let delay = 3u32;
    assert!(b.spawn_factory_vehicle(
        u(2, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        delay,
        None
    ));
    assert_eq!(b.factory_delivery(1), Some((2, 0)));
    assert_eq!(b.units[b.index_of(2).unwrap()].x, 3);

    for _ in 0..delay {
        b.tick();
    }
    // After `delay` tick advances, elapsed == delay and first step may run same tick.
    let vi = b.index_of(2).unwrap();
    assert!(b.units[vi].x >= 3);
    assert!(b.factory_delivery(1).is_some());

    // Drive out: step at most once per tick; allow stride cooldowns.
    for _ in 0..80 {
        if b.factory_delivery(1).is_none() {
            break;
        }
        b.tick();
    }
    assert!(b.factory_delivery(1).is_none(), "delivery clears at door");
    assert_eq!(b.units[b.index_of(2).unwrap()].x, 5);
    assert!(b.agents[b.index_of(2).unwrap()].factory_producer.is_none());
}

#[test]
fn stride_keeps_delivery_until_cooldown_ends() {
    let mut b = factory_battle();
    assert!(b.spawn_factory_vehicle(
        u(2, SIDE_PLAYER, KIND_TANK, 4, 2),
        MOBILITY_LAND,
        1,
        5,
        0,
        None
    ));
    // Force a multi-tick stride after the step onto the door.
    assert!(b.configure(
        2,
        crate::battle::UnitSpec {
            max_hp: 240,
            targets: 1,
            range_256: 0,
            damage: 0,
            rof: 10,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        },
    ));
    assert!(b.configure_motion(2, 65));
    assert!(b.awaiting_factory_exit(2));
    b.tick(); // step 4→5, starts stride
    assert!(b.awaiting_factory_exit(2));
    assert_eq!(b.units[b.index_of(2).unwrap()].x, 5);
    assert!(
        b.factory_delivery(1).is_some(),
        "still delivering during stride"
    );
    for _ in 0..40 {
        if b.factory_delivery(1).is_none() {
            break;
        }
        b.tick();
    }
    assert!(b.factory_delivery(1).is_none());
    assert!(!b.awaiting_factory_exit(2));
}

#[test]
fn layer_restores_when_leaving_interior() {
    let mut b = factory_battle();
    assert!(b.spawn_factory_vehicle(
        u(2, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        0,
        None
    ));
    let start = b.cell_index(3, 2).unwrap();
    let vi = b.index_of(2).unwrap();
    let vmark = (vi as u32).saturating_add(1);
    assert_eq!(b.layer_mark(start, MOBILITY_LAND), vmark);
    assert!(b.occ_covered.contains_key(&start), "factory under vehicle");

    for _ in 0..80 {
        if b.units[b.index_of(2).unwrap()].x > 3 {
            break;
        }
        b.tick();
    }
    let fi = b.index_of(1).unwrap();
    let fmark = (fi as u32).saturating_add(1);
    // Interior (non-apron) cell restores the factory mark after the tank leaves.
    assert_eq!(b.layer_mark(start, MOBILITY_LAND), fmark);
    assert!(!b.occ_covered.contains_key(&start));
}

#[test]
fn a_product_behind_the_door_counts_one_step_ahead_of_other_arrivals() {
    let mut b = factory_battle();
    for _ in 0..4 {
        b.tick();
    }
    let product = u(4, SIDE_PLAYER, KIND_TANK, 3, 2);
    assert!(b.spawn_factory_vehicle(product, MOBILITY_LAND, 1, 5, 0, None));
    assert!(b.reinforce(u(5, SIDE_PLAYER, KIND_TANK, 0, 0)));
    let age = |id| b.placement_age_at(b.index_of(id).unwrap());
    assert_eq!((age(4), age(5)), (Some(2), Some(1)));
}

#[test]
fn blocked_door_yields_idle_ally_and_retries() {
    let mut b = factory_battle();
    // Ally parked on the door (id 3); product must be > max id → 4.
    assert!(b.reinforce(u(3, SIDE_PLAYER, KIND_TANK, 5, 2)));
    // Pin it on the door cell.
    let bi = b.index_of(3).unwrap();
    b.units[bi].x = 5;
    b.units[bi].y = 2;
    b.rebuild_occupancy();
    b.agents[bi].order = Order::Idle;

    assert!(
        !b.spawn_factory_vehicle(
            u(4, SIDE_PLAYER, KIND_TANK, 3, 2),
            MOBILITY_LAND,
            1,
            5,
            0,
            None
        ),
        "blocked door must not spawn"
    );
    let bi = b.index_of(3).unwrap();
    assert!(
        matches!(b.agents[bi].order, Order::Move { .. }),
        "idle ally at door should be ordered aside"
    );
    // Let the blocker walk off, then the same valid product id succeeds.
    for _ in 0..40 {
        b.tick();
        if b.units[b.index_of(3).unwrap()].x != 5 || b.units[b.index_of(3).unwrap()].y != 2 {
            break;
        }
    }
    assert!(b.spawn_factory_vehicle(
        u(4, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        0,
        None
    ));
}

#[test]
fn enemy_at_door_blocks_without_yield() {
    let mut b = factory_battle();
    // Keep both sides alive so the battle does not auto-end.
    b.units.push(u(8, SIDE_ENEMY, KIND_BASE, 8, 4));
    b.agents.push(idle_agent());
    b.rebuild_occupancy();
    // Enemy on door (id 9); product must be > max id → 10.
    assert!(b.reinforce(u(9, SIDE_ENEMY, KIND_TANK, 5, 2)));
    let ei = b.index_of(9).unwrap();
    b.units[ei].x = 5;
    b.units[ei].y = 2;
    b.agents[ei].order = Order::Idle;
    b.rebuild_occupancy();

    let before = b.agents[ei].order;
    assert!(!b.spawn_factory_vehicle(
        u(10, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        0,
        None
    ));
    while !b.tick.wrapping_add(1).is_multiple_of(6) {
        b.tick = b.tick.wrapping_add(1);
    }
    assert!(!b.spawn_factory_vehicle(
        u(10, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        0,
        None
    ));
    assert_eq!(b.agents[b.index_of(9).unwrap()].order, before);

    // Clear the door manually; same valid product id then succeeds.
    let ei = b.index_of(9).unwrap();
    b.units[ei].x = 8;
    b.units[ei].y = 4;
    b.rebuild_occupancy();
    assert!(b.spawn_factory_vehicle(
        u(10, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        0,
        None
    ));
}

#[test]
fn bounds_and_double_delivery_rejected() {
    let mut b = factory_battle();
    assert!(!b.spawn_factory_vehicle(
        u(2, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_FLY,
        1,
        5,
        0,
        None
    ));
    assert!(!b.spawn_factory_vehicle(
        u(2, SIDE_PLAYER, KIND_INFANTRY, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        0,
        None
    ));
    assert!(!b.spawn_factory_vehicle(
        u(2, SIDE_PLAYER, KIND_TANK, 9, 2),
        MOBILITY_LAND,
        1,
        5,
        0,
        None
    ));
    assert!(b.spawn_factory_vehicle(
        u(2, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        5,
        None
    ));
    assert!(
        !b.spawn_factory_vehicle(
            u(3, SIDE_PLAYER, KIND_TANK, 3, 2),
            MOBILITY_LAND,
            1,
            5,
            0,
            None
        ),
        "second delivery on same factory"
    );
}

#[test]
fn no_bib_exits_one_cell_east_and_rejects_wrong_door() {
    let mut b = factory_battle_no_bib();
    // Bib door (east footprint column) is wrong without apron.
    assert!(!b.spawn_factory_vehicle(
        u(2, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        0,
        None
    ));
    // Outside door x+w = 6, y still inside factory band.
    assert!(b.spawn_factory_vehicle(
        u(2, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        6,
        0,
        None
    ));
    for _ in 0..80 {
        if b.factory_delivery(1).is_none() {
            break;
        }
        b.tick();
    }
    assert!(b.factory_delivery(1).is_none());
    assert_eq!(b.units[b.index_of(2).unwrap()].x, 6);
    assert_eq!(b.units[b.index_of(2).unwrap()].y, 2);

    let mut bad = factory_battle();
    assert!(
        !bad.spawn_factory_vehicle(
            u(2, SIDE_PLAYER, KIND_TANK, 3, 2),
            MOBILITY_LAND,
            1,
            6,
            0,
            None
        ),
        "apron factory rejects x+w door"
    );
}

#[test]
fn air_death_over_factory_vehicle_keeps_ground_covered() {
    let mut b = factory_battle();
    assert!(b.spawn_factory_vehicle(
        u(2, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        10,
        None
    ));
    assert!(b.reinforce_as(u(3, SIDE_PLAYER, KIND_TANK, 3, 2), MOBILITY_FLY));
    let cell = b.cell_index(3, 2).unwrap();
    assert_ne!(b.layer_mark(cell, MOBILITY_LAND), 0);
    assert!(
        b.occ_covered.contains_key(&cell),
        "factory under delivering vehicle"
    );
    assert_ne!(b.layer_mark(cell, MOBILITY_FLY), 0);

    let ai = b.index_of(3).unwrap();
    b.units[ai].hp = 0;
    b.cull_dead();

    assert_eq!(b.layer_mark(cell, MOBILITY_FLY), 0);
    assert!(
        b.occ_covered.contains_key(&cell),
        "air clear must not steal ground occ_covered"
    );
    assert_ne!(b.layer_mark(cell, MOBILITY_LAND), 0);
    // Vehicle still on top of factory on the ground layer.
    let vi = b.index_of(2).unwrap();
    let fi = b.index_of(1).unwrap();
    assert_eq!(
        b.layer_mark(cell, MOBILITY_LAND),
        (vi as u32).saturating_add(1)
    );
    assert_eq!(
        b.occ_covered.get(&cell).copied(),
        Some((fi as u32).saturating_add(1))
    );
}

#[test]
fn factory_death_and_vehicle_death_clear_delivery() {
    let mut b = factory_battle();
    assert!(b.spawn_factory_vehicle(
        u(2, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        10,
        None
    ));
    assert!(b.factory_delivery(1).is_some());
    // Vehicle death.
    let vi = b.index_of(2).unwrap();
    b.units[vi].hp = 0;
    b.tick();
    assert!(b.factory_delivery(1).is_none());

    let mut b = factory_battle();
    assert!(b.spawn_factory_vehicle(
        u(2, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        10,
        None
    ));
    let fi = b.index_of(1).unwrap();
    b.units[fi].hp = 0;
    b.tick();
    assert!(b.factory_delivery(1).is_none());
    // Vehicle may still be alive after factory loss.
    assert!(b.index_of(2).is_some());
}

#[test]
fn apron_allows_vehicle_path_but_rejects_place() {
    let b = factory_battle();
    // East column (5,1..=3) is apron: empty in occ, still held for placement.
    let east = b.cell_index(5, 2).unwrap();
    assert_eq!(b.layer_mark(east, MOBILITY_LAND), 0);
    assert!(!b.can_place(5, 2, 1, 1), "apron still blocks buildings");
    assert!(!b.can_place(1, 1, 5, 3), "full footprint still overlaps");

    // Non-apron interior stays painted.
    let mid = b.cell_index(3, 2).unwrap();
    let fi = b.index_of(1).unwrap();
    assert_eq!(
        b.layer_mark(mid, MOBILITY_LAND),
        (fi as u32).saturating_add(1)
    );
}

#[test]
fn player_order_survives_delivery() {
    let mut b = factory_battle();
    assert!(b.spawn_factory_vehicle(
        u(2, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        0,
        Some((9, 1))
    ));
    b.move_to(&[2], 8, 4);
    assert!(matches!(
        b.agents[b.index_of(2).unwrap()].order,
        Order::Move { x: 8, y: 4 }
    ));
    for _ in 0..80 {
        if b.factory_delivery(1).is_none() {
            break;
        }
        b.tick();
    }
    assert!(b.factory_delivery(1).is_none());
    assert!(matches!(
        b.agents[b.index_of(2).unwrap()].order,
        Order::Move { x: 8, y: 4 }
    ));
}

#[test]
fn height_gap_blocks_lane() {
    let mut b = factory_battle();
    let mut levels = vec![2u8; 60];
    levels[b.cell_index(4, 2).unwrap()] = 2;
    levels[b.cell_index(5, 2).unwrap()] = 5; // cliff > 1
    assert!(b.set_ground_levels(levels));
    assert!(!b.spawn_factory_vehicle(
        u(2, SIDE_PLAYER, KIND_TANK, 3, 2),
        MOBILITY_LAND,
        1,
        5,
        0,
        None
    ));
}
