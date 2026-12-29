use super::*;
use crate::battle::{
    Ballistics, KIND_TANK, LocomotorKind, Order, SIDE_ENEMY, SIDE_PLAYER, TARGETS_ALL, Unit,
    UnitSpec, houses::CampaignHouse,
};
use alloc::{vec, vec::Vec};

fn unit(id: u32, side: u8, kind: u8, x: i32, y: i32) -> Unit {
    Unit {
        id,
        side,
        kind,
        x,
        y,
        hp: 400,
    }
}

fn spec(range: i32) -> UnitSpec {
    UnitSpec {
        max_hp: 400,
        targets: TARGETS_ALL,
        range_256: range,
        damage: 30,
        rof: 60,
        speed: 6,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    }
}

fn bind_drive(b: &mut Battle, id: u32, spec: UnitSpec) {
    assert!(b.configure(id, spec));
    assert!(b.configure_motion(id, 65));
    assert!(b.configure_locomotor(id, LocomotorKind::Drive));
    assert!(b.configure_drive_accel(id, false, 30));
}

fn water_battery() -> Battle {
    use crate::battle::{MOBILITY_WATER, NavalProfile, ShipRules};
    use crate::map::terrain::{Grid, LandKind};

    let mut b = Battle::new(
        32,
        32,
        vec![
            unit(1, SIDE_PLAYER, KIND_TANK, 4, 13),
            unit(2, SIDE_ENEMY, KIND_BASE, 20, 12),
            unit(3, SIDE_ENEMY, KIND_TANK, 24, 8),
        ],
        vec![false; 32 * 32],
    );
    b.set_campaign(true);
    let mut grid = Grid::default();
    grid.resize(32, 32);
    for tile in grid.cells_mut() {
        tile.land = LandKind::Water;
    }
    assert!(b.bind_terrain(grid));
    b.set_surfaces(vec![true; 32 * 32], vec![false; 32 * 32]);
    assert!(b.set_mobility(1, MOBILITY_WATER));
    assert!(b.set_mobility(3, MOBILITY_WATER));
    bind_drive(&mut b, 1, spec(10 * 256));
    assert!(b.configure_naval(
        1,
        NavalProfile {
            naval: true,
            floats: true,
            ship: Some(ShipRules::new(true, 30_000, 2_000, 500)),
            ..Default::default()
        }
    ));
    assert!(b.configure_ballistics(
        1,
        Ballistics {
            style: 1,
            ..Default::default()
        },
        Ballistics::default()
    ));
    assert!(b.configure_naval(
        2,
        NavalProfile {
            naval: true,
            ..Default::default()
        }
    ));
    assert!(b.reserve_starting_site(2, 4, 4));
    b.ensure_occupancy();
    b
}

#[test]
fn ship_approaches_a_water_structure_from_the_near_side_and_retargets_a_hull() {
    let mut b = water_battery();
    b.attack(&[1], 2);
    assert_eq!(b.agents[0].order, Order::Attack { target: 2 });
    let goal = b.ordered_firing_destination(0, 1).unwrap();
    assert!(goal.0 > 4 && goal.0 < 20 && (12..=15).contains(&goal.1));
    assert!(b.hunt_cell_open(0, goal));
    assert!(b.fires_from_cell(0, 1, goal));
    assert_eq!(b.ordered_firing_destination(0, 1), Some(goal));
    assert_eq!(b.ordered_firing_destination(0, 2), Some((24, 8)));
    assert_eq!(b.agents[0].firing_goal, None);
}

#[test]
fn ship_firing_cell_uses_the_water_below_a_high_bridge_and_rejects_a_low_span() {
    use crate::map::terrain::{BridgeDeck, LandKind};

    let mut b = water_battery();
    let (x, y) = b.ordered_firing_destination(0, 1).unwrap();
    for (span, height) in [(BridgeDeck::High, 4), (BridgeDeck::Low, 0)] {
        assert!(b.set_terrain_bridge(x, y, span, height, Some(LandKind::Road)));
        let next = b.ordered_firing_destination(0, 1).unwrap();
        assert_eq!(next == (x, y), span == BridgeDeck::High);
        assert!(b.hunt_cell_open(0, next));
        assert!(b.fires_from_cell(0, 1, next));
        assert!(!b.hunt_surface(0, next).unwrap().1);
    }
}

#[test]
fn swimming_infantry_approach_an_open_launch_cell_for_a_contact_weapon() {
    use crate::battle::{KIND_INFANTRY, MOBILITY_AMPHIBIOUS, MOBILITY_WATER};
    let mut b = Battle::new(
        16,
        16,
        vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 10, 4),
            unit(2, SIDE_ENEMY, KIND_TANK, 6, 6),
        ],
        vec![false; 256],
    );
    b.set_surfaces(vec![true; 256], vec![false; 256]);
    assert!(b.set_mobility(1, MOBILITY_AMPHIBIOUS));
    assert!(b.set_mobility(2, MOBILITY_WATER));
    assert!(b.configure(1, spec(384)));
    assert!(b.configure(2, spec(0)));
    assert!(b.configure_locomotor(1, LocomotorKind::Foot));
    assert!(b.configure_motion(1, 100));
    b.seed_infantry_spots(&[(1, 2)]);
    b.ensure_occupancy();
    assert_eq!(b.ordered_firing_destination(0, 1), Some((6, 6)));
    let gun = Ballistics {
        cell_rangefinding: true,
        ..Default::default()
    };
    assert!(b.configure_ballistics(1, gun, Ballistics::default()));
    assert_eq!(b.ordered_firing_destination(0, 1), Some((7, 6)));
}

fn scene(guard: u32, hunter: u32) -> Battle {
    let mut b = Battle::new(
        96,
        96,
        vec![
            unit(guard, SIDE_PLAYER, KIND_TANK, 51, 68),
            unit(hunter, SIDE_ENEMY, KIND_TANK, 55, 62),
            unit(3, SIDE_PLAYER, KIND_BASE, 54, 76),
            unit(4, SIDE_ENEMY, KIND_BASE, 65, 20),
        ],
        vec![false; 96 * 96],
    );
    b.set_campaign(true);
    b.set_passive_search(27, None);
    bind_drive(&mut b, guard, spec(5 * 256));
    let mut anti_structure = spec(256);
    anti_structure.verses[0] = 0;
    bind_drive(&mut b, hunter, anti_structure);
    let shell = Ballistics {
        style: 1,
        ..Default::default()
    };
    assert!(b.configure_ballistics(hunter, shell, Ballistics::default()));
    let building = UnitSpec {
        armor: 7,
        speed: 0,
        damage: 0,
        ..spec(0)
    };
    assert!(b.configure(3, building));
    assert!(b.reserve_structure(3, 4, 4));
    b.ensure_occupancy();
    b
}

fn field_pair(source: Cell, target: Cell, repair: bool) -> Battle {
    let side = if repair { SIDE_PLAYER } else { SIDE_ENEMY };
    let mut receiver = unit(2, side, KIND_TANK, target.0, target.1);
    receiver.hp = 200;
    let mut b = Battle::new(
        24,
        24,
        vec![
            unit(1, SIDE_PLAYER, KIND_TANK, source.0, source.1),
            receiver,
            unit(3, SIDE_ENEMY, KIND_TANK, 22, 21),
        ],
        vec![false; 24 * 24],
    );
    b.set_campaign(true);
    let mut weapon = spec(460);
    if repair {
        weapon.damage = -50;
    }
    bind_drive(&mut b, 1, weapon);
    let unarmed = UnitSpec {
        damage: 0,
        ..spec(0)
    };
    assert!(b.configure(2, unarmed));
    assert!(b.configure(3, unarmed));
    b.ensure_occupancy();
    if repair {
        assert_eq!(b.order_repair_target(&[1], 2), &[1]);
    } else {
        b.attack(&[1], 2);
    }
    b
}

#[test]
fn vehicle_fire_and_repair_choose_the_near_side_and_commit_the_first_bend() {
    for repair in [true, false] {
        for (source, goal, first, raw) in [
            ((15, 9), (11, 10), (14, 10), 160),
            ((5, 11), (9, 10), (6, 10), 32),
            ((9, 5), (10, 9), (10, 6), 96),
            ((11, 15), (10, 11), (10, 14), 224),
        ] {
            let mut b = field_pair(source, (10, 10), repair);
            assert!(b.configure_body_turn(1, 225));
            assert!(b.seed_body_yaw(1, raw));
            let destination = b.ordered_firing_destination(0, 1);
            assert_eq!(destination, Some(goal));
            assert_eq!(b.ground_step(source, goal, 1), Some(first));
            b.admit_drive_bend(0, first);
            assert!(b.agents[0].motion.track.bending());
            // The first legal shooting cell is not the target's cell.
            assert_eq!(
                b.agents[0].firing_goal,
                Some((goal.0 as u16, goal.1 as u16))
            );
            assert_eq!(b.units[1].hp, 200);
        }
    }
}

#[test]
fn occupied_firing_positions_and_redirects_drop_a_held_approach() {
    let mut b = field_pair((15, 9), (10, 10), true);
    let (x, y) = b.ordered_firing_destination(0, 1).unwrap();
    assert_eq!((x, y), (11, 10));
    let c = b.cell_index(x, y).unwrap();
    b.blocked[c] = true;
    let other = b.ordered_firing_destination(0, 1).unwrap();
    assert_ne!(other, (x, y));
    assert_ne!(other, (10, 10));
    assert!(b.hunt_cell_open(0, other));
    b.move_to(&[1], 18, 13);
    assert_eq!(b.agents[0].firing_goal, None);
}

#[test]
fn guard_and_in_range_repair_do_not_start_a_vehicle_approach() {
    let mut guard = field_pair((15, 9), (10, 10), false);
    guard.agents[0].order = Order::Guard { target: 2 };
    guard.tick();
    assert_eq!(guard.agents[0].firing_goal, None);
    assert_eq!((guard.units[0].x, guard.units[0].y), (15, 9));
    let mut repair = field_pair((11, 9), (10, 10), true);
    repair.tick();
    assert_eq!(repair.units[1].hp, 250);
    assert_eq!(repair.agents[0].firing_goal, None);
    assert_eq!((repair.units[0].x, repair.units[0].y), (11, 9));
}

#[test]
fn building_perimeter_uses_the_last_eligible_probe_and_frame() {
    let mut b = scene(1, 2);
    let shell = b.agents[1].ballistics[0];
    let centre = [56 * 256 - 128, 78 * 256 - 128, 0];
    // Pre-visit positions measured from the edge of cell zero.
    for (tick, x, y, goal) in [
        (1, 14208, 16000, (53, 75)),
        (17, 14045, 16163, (53, 77)),
        (32, 13952, 16475, (58, 76)),
        (46, 14064, 16624, (53, 75)),
        (62, 14208, 16941, (53, 77)),
        (76, 14131, 17101, (55, 75)),
        (91, 13954, 17387, (53, 75)),
        (105, 13952, 17710, (57, 75)),
        (120, 14046, 17886, (54, 75)),
        (134, 14206, 18155, (53, 77)),
        (148, 14182, 18330, (57, 80)),
    ] {
        b.tick = tick;
        let before = b.scenario_rng.clone();
        let ray = ([x - 128, y - 128, 0], centre);
        assert_eq!(
            b.seek_hunt_cell(1, Some(2), ray, 768, 256, shell),
            Some(goal),
            "tick {tick}"
        );
        assert_eq!(b.scenario_rng, before);
    }
}

#[test]
fn unplaced_objects_draw_in_creation_order_without_receiving_visits() {
    let mut b = scene(1, 2);
    b.seed_scenario(3);
    let mut expected = b.scenario_rng.clone();
    let rolls = core::array::from_fn::<_, 7, _>(|_| expected.next_u32() as u16);
    b.initialize_map_reports(&[(2, 0), (1, 0), (3, 0)], &[0, 2, 3, 6]);
    for (id, slot) in [(2, 1), (1, 4), (3, 5)] {
        assert_eq!(b.report_index(id, 65536), Some(usize::from(rolls[slot])));
    }
    assert_eq!(b.scenario_rng, expected);
}

#[test]
fn hunting_drive_finishes_its_approach_after_entering_range() {
    let mut b = Battle::new(
        16,
        8,
        vec![
            unit(1, SIDE_ENEMY, KIND_TANK, 3, 3),
            unit(2, SIDE_PLAYER, KIND_BASE, 9, 3),
        ],
        vec![false; 16 * 8],
    );
    b.set_campaign(true);
    bind_drive(&mut b, 1, spec(6 * 256));
    assert!(b.configure(
        2,
        UnitSpec {
            speed: 0,
            ..spec(0)
        }
    ));
    assert!(b.reserve_structure(2, 1, 1));
    b.configure_ground_hunt(14, 1, &[(1, 0)]);
    b.scenario_hunt(&[1]);
    b.ensure_occupancy();
    let goal = Some((4, 3));
    assert!(b.in_attack_range(0, 1, 6));
    assert_eq!(b.hunt_approach(0, 1, None, 1), None);
    assert_eq!(b.hunt_approach(0, 1, goal, 1), goal);
    assert_eq!(b.hunt_approach(0, 1, Some((3, 3)), 1), None);
    assert_eq!(b.hunt_approach(0, 1, Some((2, 3)), 1), None);
    let cell = b.cell_index(4, 3).unwrap();
    b.blocked[cell] = true;
    assert_eq!(b.hunt_approach(0, 1, goal, 1), None);
    b.blocked[cell] = false;

    b.agents[0].firing_goal = goal;
    b.agents[0].order = Order::Attack { target: 2 };
    b.resolve_movers(0..1, false);
    assert_eq!((b.units[0].x, b.units[0].y), (4, 3));
    assert_eq!(b.hunt_approach(0, 1, goal, 1), None);
}

#[test]
fn hunt_and_guard_share_placement_order_through_the_next_visit() {
    for (guard, hunter) in [(1, 2), (2, 1)] {
        let mut b = scene(guard, hunter);
        b.seed_scenario(3);
        let mut houses: Vec<_> = (0..13)
            .map(|i| CampaignHouse::new(&mut b, i != 0, |t| t))
            .collect();
        let placement = [(guard, 192), (hunter, 128), (3, 0), (4, 0)];
        b.initialize_reports(&placement);
        b.configure_ground_hunt(14, 1, &placement);
        b.scenario_hunt(&[hunter]);
        b.scenario_ground_guard(guard, 26);
        let (gi, hi) = (b.index_of(guard).unwrap(), b.index_of(hunter).unwrap());
        assert_eq!(b.agents[hi].order, Order::Idle);
        for frame in 0..17 {
            b.tick();
            assert_eq!(b.agents[gi].scan.visit, 28);
            assert_eq!(b.agents[hi].order, Order::Attack { target: 3 });
            let (due, cell) = if frame < 16 {
                (17, (53, 75))
            } else {
                (32, (53, 77))
            };
            assert_eq!(b.agents[hi].scan.visit, due);
            assert_eq!(b.agents[hi].firing_goal, Some(cell));
            for house in &mut houses {
                house.advance(&mut b, frame, 0, 100, None, [&[]; 3]);
            }
        }
    }
}

#[test]
fn reset_distance_uses_centre_and_rejects_a_newly_blocked_goal() {
    let mut b = scene(1, 2);
    let prior = Some((54, 75));
    b.tick = 1;
    assert_eq!(b.hunt_approach(1, 2, prior, 3), prior);
    assert_eq!(b.hunt_approach(1, 2, prior, 1), Some((53, 75)));
    let idx = b.cell_index(54, 75).unwrap();
    b.blocked[idx] = true;
    assert_eq!(b.hunt_approach(1, 2, prior, 3), Some((53, 75)));
}

#[test]
fn intercept_keeps_to_the_ray_on_the_near_side_of_a_reservation() {
    let mut b = field_pair((15, 10), (10, 10), false);
    let gun = b.agents[0].ballistics[0];
    let ray = ([15 * 256, 10 * 256, 0], [9 * 256, 10 * 256, 0]);
    b.agents[1].move_cooldown = 2;
    assert_eq!(
        b.seek_hunt_cell(0, Some(1), ray, 460, 460, gun),
        Some((11, 10))
    );
    let c = b.cell_index(11, 10).unwrap();
    b.blocked[c] = true;
    let alternate = b.seek_hunt_cell(0, Some(1), ray, 460, 460, gun).unwrap();
    assert_ne!(alternate, (11, 10));
    assert_ne!(alternate, (10, 10));
    assert!(b.hunt_cell_open(0, alternate));
}

#[test]
fn sentry_finishes_an_existing_intercept_only_while_the_contact_moves() {
    let mut b = field_pair((12, 10), (10, 10), false);
    b.scenario_area_guard(1);
    b.agents[0].order = Order::Guard { target: 2 };
    let goal = Some((11, 10));
    assert_eq!(b.pending_hunt_drive(0, 1, goal), None);
    b.agents[1].move_cooldown = 2;
    assert_eq!(b.pending_hunt_drive(0, 1, None), None);
    assert_eq!(b.pending_hunt_drive(0, 1, goal), goal);
    let c = b.cell_index(11, 10).unwrap();
    b.blocked[c] = true;
    assert_eq!(b.pending_hunt_drive(0, 1, goal), None);
}

#[test]
fn drive_waits_to_commit_a_detour_around_a_crossing_vehicle() {
    let mut b = field_pair((6, 10), (8, 10), false);
    bind_drive(&mut b, 2, spec(256));
    assert!(b.configure_body_turn(1, 225));
    assert!(b.seed_body_yaw(1, 64));
    b.agents[0].order = Order::Move { x: 12, y: 10 };
    let step = b.ground_step((6, 10), (12, 10), 1).unwrap();
    assert_eq!(step, (7, 10));
    assert!(b.following_ground_step().is_some());
    b.agents[1].move_cooldown = 3;
    b.admit_drive_bend(0, step);
    assert!(!b.agents[0].motion.track.bending());
    b.agents[1].move_cooldown = 0;
    b.admit_drive_bend(0, step);
    assert!(b.agents[0].motion.track.bending());
}

#[test]
fn a_sentry_detours_without_forgetting_a_temporarily_reserved_goal() {
    let mut b = field_pair((15, 10), (10, 10), false);
    bind_drive(&mut b, 2, spec(256));
    b.scenario_area_guard(1);
    b.agents[0].order = Order::Guard { target: 2 };
    let prior = Some((10, 10));
    b.agents[0].firing_goal = prior;
    b.agents[1].move_cooldown = 2;
    let next = b.ordered_firing_destination(0, 1).unwrap();
    assert_ne!(next, (10, 10));
    assert!(b.hunt_cell_open(0, next));
    assert_eq!(b.agents[0].firing_goal, prior);
    b.agents[1].move_cooldown = 0;
    b.ordered_firing_destination(0, 1);
    assert_ne!(b.agents[0].firing_goal, prior);
}

#[test]
fn a_ready_boarder_keeps_its_launch_bearing_ahead_of_a_detour() {
    let mut b = field_pair((11, 10), (10, 10), false);
    b.scenario_area_guard(1);
    b.agents[0].order = Order::Guard { target: 2 };
    b.agents[1].move_cooldown = 2;
    let goal = Some((9, 10));
    b.agents[0].ballistics[0].limbo_launch = true;
    assert!(b.in_attack_range(0, 1, 1));
    assert_eq!(b.pending_hunt_drive(0, 1, goal), None);
    b.agents[0].cooldown = 1;
    assert_eq!(b.pending_hunt_drive(0, 1, goal), goal);
}

#[test]
fn a_blocked_sentry_retries_by_the_path_clock_and_yields_to_new_orders() {
    let mut b = field_pair((11, 10), (10, 10), false);
    bind_drive(&mut b, 2, spec(256));
    b.scenario_area_guard(1);
    b.agents[0].order = Order::Guard { target: 2 };
    b.agents[0].firing_goal = Some((9, 10));
    b.agents[1].move_cooldown = 2;
    b.tick = 80;
    b.set_path_delays(0, 60);
    b.defer_blocked_approach(0, (9, 10));
    assert!(!b.approach_waiting(0));
    b.set_path_delays(8, 60);
    b.defer_blocked_approach(0, (9, 10));
    b.tick = 87;
    assert!(b.approach_waiting(0));
    b.tick = 88;
    assert!(!b.approach_waiting(0));
    b.defer_blocked_approach(0, (9, 10));
    b.move_to(&[1], 13, 10);
    assert!(!b.approach_waiting(0));
    assert!(b.agents[0].motion.track.retry.is_none());
}
