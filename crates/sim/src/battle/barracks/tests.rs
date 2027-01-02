use alloc::vec;

use super::*;
use crate::battle::{
    KIND_INFANTRY, KIND_TANK, LocomotorKind, SIDE_ENEMY, SIDE_PLAYER, Unit, UnitSpec, WeaponSpec,
};

const FOOT: Trainee = Trainee {
    mobility: MOBILITY_LAND,
    speed: None,
};
/// The tagged exit of a 3x2 producer.
const FRONT: BarracksDoor = BarracksDoor {
    exits: [Some((1, 2)), None, None],
    stand: (-64, 64),
};

const RIFLE: UnitSpec = UnitSpec {
    max_hp: 100,
    speed: 4,
    targets: 1,
    damage: 1,
    range_256: 256,
    rof: 10,
    armor: 0,
    verses: [1000; 11],
    secondary: None,
};

fn u(id: u32, side: u8, kind: u8, x: i32, y: i32) -> Unit {
    Unit {
        id,
        side,
        x,
        y,
        hp: 100,
        kind,
    }
}

/// A 3x2 producer at (5, 5), other units, and an open 14x14 field.
fn yard(mut others: Vec<Unit>, blocked: &[(i32, i32)]) -> Battle {
    let mut units = vec![
        u(1, SIDE_PLAYER, KIND_BASE, 5, 5),
        u(2, SIDE_ENEMY, KIND_BASE, 13, 13),
    ];
    units.append(&mut others);
    let mut ground = vec![false; 14 * 14];
    for &(x, y) in blocked {
        ground[(y * 14 + x) as usize] = true;
    }
    let mut b = Battle::new(14, 14, units, ground);
    b.set_campaign(true);
    assert!(b.reserve_structure(1, 3, 2));
    b
}

fn train(b: &mut Battle, id: u32, way: BarracksExit) {
    let (x, y) = way.doorway;
    let side = b.units[b.index_of(1).unwrap()].side;
    assert!(b.spawn_barracks_infantry(u(id, side, KIND_INFANTRY, x, y), 0, 1, way.spot));
    assert!(b.configure(id, RIFLE));
    assert!(b.configure_locomotor(id, LocomotorKind::Foot));
    assert!(b.configure_motion(id, 100));
}

fn cell(b: &Battle, id: u32) -> (i32, i32) {
    let unit = b.units[b.index_of(id).unwrap()];
    (unit.x, unit.y)
}

#[test]
fn exits_run_from_the_front_edge_round_both_sides_to_the_rear() {
    assert_eq!(
        exit_ring(3, 2).collect::<Vec<_>>(),
        [
            (0, 2),
            (1, 2),
            (2, 2),
            (-1, 2),
            (3, 2),
            (-1, 1),
            (3, 1),
            (-1, 0),
            (3, 0),
            (0, -1),
            (1, -1),
            (2, -1),
            (-1, -1),
            (3, -1),
        ]
    );
    assert_eq!(
        exit_ring(2, 2).collect::<Vec<_>>(),
        [
            (0, 2),
            (1, 2),
            (-1, 2),
            (2, 2),
            (-1, 1),
            (2, 1),
            (-1, 0),
            (2, 0),
            (0, -1),
            (1, -1),
            (-1, -1),
            (2, -1),
        ]
    );
    assert_eq!(
        exit_ring(2, 3).collect::<Vec<_>>(),
        [
            (0, 3),
            (1, 3),
            (-1, 3),
            (2, 3),
            (-1, 2),
            (2, 2),
            (-1, 1),
            (2, 1),
            (-1, 0),
            (2, 0),
            (0, -1),
            (1, -1),
            (-1, -1),
            (2, -1),
        ]
    );
}

#[test]
fn a_closed_front_moves_the_exit_and_its_doorway_to_the_side() {
    let front: Vec<_> = (4..=8).map(|x| (x, 7)).collect();
    let row = |side, kind| -> Vec<Unit> {
        (0..5)
            .map(|i| u(10 + i as u32, side, kind, 4 + i, 7))
            .collect()
    };
    let open = BarracksExit {
        doorway: (6, 6),
        outside: (6, 7),
        spot: 3,
    };
    let west = BarracksExit {
        doorway: (5, 6),
        outside: (4, 6),
        spot: 0,
    };
    assert_eq!(
        yard(vec![], &[]).barracks_exit(1, (3, 2), FRONT, FOOT),
        Ok(open)
    );
    // A cliff, parked vehicles of either side, hostile infantry, buildings.
    assert_eq!(
        yard(vec![], &front).barracks_exit(1, (3, 2), FRONT, FOOT),
        Ok(west)
    );
    for others in [
        row(SIDE_PLAYER, KIND_TANK),
        row(SIDE_ENEMY, KIND_TANK),
        row(SIDE_ENEMY, KIND_INFANTRY),
        row(SIDE_PLAYER, KIND_BASE),
    ] {
        assert_eq!(
            yard(others, &[]).barracks_exit(1, (3, 2), FRONT, FOOT),
            Ok(west)
        );
    }
    // Open water closes the exit for a walker only.
    let mut b = yard(vec![], &[]);
    let mut water = vec![false; 14 * 14];
    for &(x, y) in &front {
        water[(y * 14 + x) as usize] = true;
    }
    b.set_surfaces(water, vec![false; 14 * 14]);
    assert_eq!(b.barracks_exit(1, (3, 2), FRONT, FOOT), Ok(west));
    let diver = Trainee {
        mobility: MOBILITY_AMPHIBIOUS,
        speed: Some(SpeedClass::Amphibious),
    };
    assert_eq!(b.barracks_exit(1, (3, 2), FRONT, diver), Ok(open));
    // The edge of the playable area.
    let mut b = yard(vec![], &[]);
    assert!(b.set_playable((0..14 * 14).map(|i| i / 14 < 7).collect()));
    assert_eq!(b.barracks_exit(1, (3, 2), FRONT, FOOT), Ok(west));
}

#[test]
fn allied_infantry_shares_an_exit_until_its_spots_are_taken() {
    let mut soldiers: Vec<_> = (0..2)
        .map(|i| u(10 + i, SIDE_PLAYER, KIND_INFANTRY, 6, 7))
        .collect();
    let shared = yard(soldiers.clone(), &[])
        .barracks_exit(1, (3, 2), FRONT, FOOT)
        .unwrap();
    assert_eq!(shared.outside, (6, 7));
    soldiers.push(u(12, SIDE_PLAYER, KIND_INFANTRY, 6, 7));
    let next = yard(soldiers, &[])
        .barracks_exit(1, (3, 2), FRONT, FOOT)
        .unwrap();
    assert_eq!(
        next,
        BarracksExit {
            doorway: (5, 6),
            outside: (5, 7),
            spot: 0
        }
    );
}

#[test]
fn the_last_open_neighbour_is_found_and_a_full_ring_refuses() {
    let ring: Vec<_> = exit_ring(3, 2).map(|(dx, dy)| (5 + dx, 5 + dy)).collect();
    for &(x, y) in &ring {
        let closed: Vec<_> = ring.iter().copied().filter(|&c| c != (x, y)).collect();
        let way = yard(vec![], &closed)
            .barracks_exit(1, (3, 2), FRONT, FOOT)
            .unwrap();
        assert_eq!(way.outside, (x, y));
        assert_eq!(way.doorway, (x.clamp(5, 7), y.clamp(5, 6)));
        assert_eq!(way.spot, if (x, y) == (6, 7) { 3 } else { 0 });
    }
    assert_eq!(
        yard(vec![], &ring).barracks_exit(1, (3, 2), FRONT, FOOT),
        Err(ExitRefusal::Sealed)
    );
}

#[test]
fn the_producer_is_busy_until_its_recruit_steps_outside() {
    let front: Vec<_> = (4..=8).map(|x| (x, 7)).collect();
    let [mut b, mut twin] = [0; 2].map(|_| {
        let mut b = yard(vec![], &front);
        let way = b.barracks_exit(1, (3, 2), FRONT, FOOT).unwrap();
        train(&mut b, 20, way);
        b.send_recruit(20, 1, None);
        b
    });
    let mut held = 0;
    while b.barracks_exit(1, (3, 2), FRONT, FOOT) == Err(ExitRefusal::Busy) {
        b.tick();
        twin.tick();
        assert_eq!(b.sync_stamp(), twin.sync_stamp());
        held += 1;
        assert!(held < 100);
    }
    let (x, y) = cell(&b, 20);
    assert!(x == 4 && (5..=6).contains(&y), "west side, got {x},{y}");
    assert!(held > 4 && b.agents[b.index_of(20).unwrap()].move_cooldown == 0);
    assert!(b.barracks_exit(1, (3, 2), FRONT, FOOT).is_ok());
}

#[test]
fn a_recruit_is_born_facing_its_way_out() {
    // Producer size, exit cell and the drawn direction in degrees.
    for (size, outside, degrees) in [
        ((3, 2), (6, 7), 180),
        ((3, 2), (4, 6), 90),
        ((3, 2), (8, 5), 270),
        ((3, 2), (8, 4), 315),
        ((2, 2), (7, 7), 225),
        ((2, 2), (7, 6), 225),
        ((2, 3), (7, 6), 270),
    ] {
        let mut b = yard(vec![], &[]);
        assert!(b.reserve_structure(1, size.0, size.1));
        let way = BarracksExit {
            doorway: (6, 6),
            outside,
            spot: 0,
        };
        train(&mut b, 20, way);
        assert!(b.configure_body_turn(20, 0));
        b.face_recruit(20, 1, way);
        assert_eq!(b.infantry_body_yaw32(20), Some(degrees * 32), "{outside:?}");
    }
}

#[test]
fn a_recruit_caught_inside_leaves_once_its_side_opens() {
    let west: Vec<_> = exit_ring(3, 2)
        .map(|(dx, dy)| (5 + dx, 5 + dy))
        .filter(|&c| c != (4, 6))
        .collect();
    let mut b = yard(vec![], &west);
    let way = b.barracks_exit(1, (3, 2), FRONT, FOOT).unwrap();
    train(&mut b, 20, way);
    // The only exit closes between the birth and the first step.
    assert!(b.reinforce_exact(u(30, SIDE_PLAYER, KIND_TANK, 4, 6), 0));
    b.send_recruit(20, 1, None);
    for _ in 0..40 {
        b.tick();
    }
    assert_eq!(cell(&b, 20), (5, 6));
    assert_eq!(
        b.barracks_exit(1, (3, 2), FRONT, FOOT),
        Err(ExitRefusal::Busy)
    );
    b.move_to(&[30], 1, 6);
    for _ in 0..120 {
        b.tick();
    }
    assert_ne!(cell(&b, 20), (5, 6));
    assert!(b.recruits.is_empty());
}
#[test]
fn a_recruit_ignores_stop_scatter_and_deploy_until_it_is_outside() {
    let mut b = yard(vec![], &[]);
    let way = b.barracks_exit(1, (3, 2), FRONT, FOOT).unwrap();
    train(&mut b, 20, way);
    let i = b.index_of(20).unwrap();
    assert!(b.configure(
        20,
        UnitSpec {
            secondary: Some(WeaponSpec {
                targets: 1,
                range_256: 512,
                damage: 2,
                rof: 10,
                verses: [1000; 11],
            }),
            ..RIFLE
        }
    ));
    assert!(b.configure_stance(20, true));
    b.send_recruit(20, 1, Some(way.outside));
    b.order_move(&[20], 10, 11, true);
    b.tick();
    assert!(b.leaving_producer(20) && b.recruit_inside(20));
    let order = b.agents[i].order;
    assert_ne!(order, Order::Idle);
    b.stop(&[20]);
    b.scatter(&[20]);
    assert!(!b.can_toggle_stance(20) && !b.toggle_stance(20));
    assert_eq!(b.agents[i].order, order);
    // A new destination is accepted at once.
    b.move_to(&[20], 9, 9);
    assert_eq!(b.agents[i].order, Order::Move { x: 9, y: 9 });
    let mut inside = 0;
    while b.leaving_producer(20) {
        inside += u32::from(b.recruit_inside(20));
        b.tick();
    }
    assert!(inside > 1 && !b.recruit_inside(20));
    assert_eq!(cell(&b, 20), way.outside);
    assert!(b.can_toggle_stance(20));
    b.stop(&[20]);
    assert_eq!(b.agents[i].order, Order::Idle);
}

/// The barracks of a computer house with one recruit behind its door.
fn camp() -> Battle {
    let units = vec![
        u(1, SIDE_ENEMY, KIND_BASE, 20, 20),
        u(2, SIDE_PLAYER, KIND_BASE, 38, 2),
    ];
    let mut b = Battle::new(40, 40, units, vec![false; 40 * 40]);
    assert!(b.set_skirmish_seats([(SIDE_PLAYER, 1, false), (SIDE_ENEMY, 2, true)]));
    b.set_base_ai(true);
    assert!(b.reserve_structure(1, 3, 2));
    let way = b.barracks_exit(1, (3, 2), FRONT, FOOT).unwrap();
    train(&mut b, 20, way);
    b
}

#[test]
fn a_computer_recruit_walks_to_its_post_and_guards_the_area_there() {
    let base = HomeBase {
        centre: (12, 24),
        radius: 0x400,
    };
    let mut b = camp();
    let mut probe = b.scenario_rng.clone();
    b.post_recruit(20, 1, Some(base), false);
    let i = b.index_of(20).unwrap();
    let Order::Move { x, y } = b.agents[i].order else {
        panic!("the recruit has a destination in the step of its birth");
    };
    assert!((x - 12).abs() <= 4 && (y - 24).abs() <= 4);
    // One draw for the distance, one for the heading, none for the cell.
    let _ = (probe.range(0..=0x400), probe.next_u32());
    assert_eq!(b.scenario_rng, probe);
    assert!(b.is_area_watch(i));
    for _ in 0..400 {
        b.tick();
    }
    assert_eq!(cell(&b, 20), (x, y));
    assert!(b.is_area_watch(i) && b.order_idle(20));
}

#[test]
fn a_team_can_call_a_recruit_away_before_it_reaches_its_post() {
    let base = HomeBase {
        centre: (12, 24),
        radius: 0x300,
    };
    let mut b = camp();
    b.post_recruit(20, 1, Some(base), false);
    let i = b.index_of(20).unwrap();
    while b.leaving_producer(20) {
        b.tick();
    }
    assert!(!b.order_idle(20) && b.free_for_task(20));
    assert!(b.can_ai_attack_move(SIDE_ENEMY, 20));
    assert_eq!(b.ai_attack_move_for(SIDE_ENEMY, &[20], 34, 34), 1);
    assert!(!b.is_area_watch(i));
    for _ in 0..900 {
        b.tick();
    }
    assert_eq!(cell(&b, 20), (34, 34), "it does not go back to the base");
}

#[test]
fn an_order_given_behind_the_door_outlasts_the_exit() {
    let base = HomeBase {
        centre: (12, 24),
        radius: 0x300,
    };
    for copy in [false, true] {
        let mut b = camp();
        b.post_recruit(20, 1, Some(base), copy);
        let i = b.index_of(20).unwrap();
        assert!(b.is_area_watch(i), "it guards from the step of its birth");
        b.tick();
        assert!(b.leaving_producer(20));
        b.ai_move_for(SIDE_ENEMY, &[20], 34, 34);
        while b.leaving_producer(20) {
            b.tick();
        }
        for _ in 0..3 {
            b.tick();
        }
        assert_eq!(b.agents[i].order, Order::Move { x: 34, y: 34 });
        assert!(!b.is_area_watch(i) && !b.free_for_task(20), "copy {copy}");
    }
}

#[test]
fn a_copy_draws_a_post_but_only_steps_outside() {
    let base = HomeBase {
        centre: (8, 30),
        radius: 0x300,
    };
    let mut b = camp();
    let untouched = b.scenario_rng.clone();
    b.post_recruit(20, 1, Some(base), true);
    assert_ne!(b.scenario_rng, untouched);
    for _ in 0..200 {
        b.tick();
    }
    let (x, y) = cell(&b, 20);
    assert!(
        (19..=23).contains(&x) && (19..=22).contains(&y),
        "at {x},{y}"
    );
    assert!(!b.leaving_producer(20) && b.is_area_watch(b.index_of(20).unwrap()));
    // Without a base there is nothing to draw.
    let mut b = camp();
    let untouched = b.scenario_rng.clone();
    b.post_recruit(20, 1, None, false);
    assert_eq!(b.scenario_rng, untouched);
}

#[test]
fn reinforcement_source_checks_the_whole_foundation_and_the_last_neighbour() {
    let mut b = yard(vec![u(3, SIDE_ENEMY, KIND_BASE, 9, 5)], &[]);
    assert!(b.reserve_structure(3, 1, 1));
    assert_eq!(b.reinforcement_source((7, 6)), Some(1));
    assert_eq!(b.reinforcement_source((8, 7)), Some(1));
    assert_eq!(b.reinforcement_source((8, 5)), Some(1));
    assert_eq!(b.reinforcement_source((10, 6)), Some(3));
    assert_eq!(b.reinforcement_source((3, 5)), None);
    assert_eq!(b.reinforcement_source((0, 0)), None);
}

#[test]
fn reinforcement_source_and_member_use_different_exit_tests() {
    let ring: Vec<_> = exit_ring(3, 2).map(|(dx, dy)| (5 + dx, 5 + dy)).collect();
    let wp = (4, 5);
    assert_eq!(yard(vec![], &ring).reinforcement_source(wp), None);
    let mut b = yard(vec![], &[]);
    assert!(b.set_playable(vec![false; 14 * 14]));
    assert_eq!(b.reinforcement_source(wp), Some(1));
    assert_eq!(b.reinforcement_exit(1, FRONT, FOOT, wp), None);
    let mut playable = vec![false; 14 * 14];
    playable[5 * 14 + 4] = true;
    assert!(b.reopen_playable(playable));
    let way = b.reinforcement_exit(1, FRONT, FOOT, wp).unwrap();
    assert_eq!((way.doorway, way.outside), ((5, 5), wp));
    assert!(b.reopen_playable(vec![true; 14 * 14]));
    assert_eq!(
        b.reinforcement_exit(1, FRONT, FOOT, wp).unwrap().outside,
        (6, 7)
    );
}

#[test]
fn reinforcement_squad_shares_a_doorway_without_erasing_the_building() {
    let mut b = yard(vec![], &[]);
    let way = b.reinforcement_exit(1, FRONT, FOOT, (4, 5)).unwrap();
    for id in 3..11 {
        let member = u(id, SIDE_PLAYER, KIND_INFANTRY, 4, 5);
        assert!(b.spawn_reinforcement_infantry(member, MOBILITY_LAND, 1, way));
        assert_eq!(cell(&b, id), way.doorway);
        assert!(b.configure(id, RIFLE));
        assert!(b.configure_locomotor(id, LocomotorKind::Foot));
        assert!(b.configure_motion(id, 100));
        b.send_recruit(id, 1, Some(way.outside));
    }
    assert_eq!(b.reinforcement_source(way.doorway), Some(1));
    for _ in 0..120 {
        b.tick();
    }
    assert!(b.structure_on_cell(way.doorway.0, way.doorway.1));
    assert_eq!(b.reinforcement_source(way.doorway), Some(1));
    assert!((3..11).all(|id| !b.recruit_inside(id)));
}

#[test]
fn reinforcement_source_includes_the_passable_apron_and_an_occupied_dock() {
    let mut b = yard(vec![], &[]);
    assert!(b.set_refinery_access(1, true));
    assert!(b.spawn_cell_open(7, 6, MOBILITY_LAND));
    assert_eq!(b.reinforcement_source((8, 7)), Some(1));
    assert!(b.reinforce_exact(u(3, SIDE_PLAYER, KIND_TANK, 7, 6), MOBILITY_LAND));
    assert_eq!(b.reinforcement_source((8, 7)), Some(1));
    assert_eq!(b.reinforcement_source((9, 7)), None);
}

#[test]
fn reinforcement_foot_column_follows_the_first_valid_waypoint() {
    let mut b = yard(vec![], &[(11, 9)]);
    let member = |id| u(id, SIDE_PLAYER, KIND_INFANTRY, 11, 9);
    assert!(b.reinforce_as(member(3), MOBILITY_LAND));
    let start = cell(&b, 3);
    assert_ne!(start, (11, 9));
    for id in 4..13 {
        assert!(b.reinforce_infantry_member(member(id), MOBILITY_LAND, 3));
        assert_eq!(cell(&b, id), start);
    }
    assert!(!b.spawn_cell_open(start.0, start.1, MOBILITY_LAND));
    assert!(b.reinforce_as(member(13), MOBILITY_LAND));
    assert_ne!(cell(&b, 13), start);
}

#[test]
fn reinforcement_lane_uses_the_workshop_start_and_honours_an_active_delivery() {
    let mut b = yard(vec![], &[]);
    let way = b.reinforcement_lane(1, Some((0, 1))).unwrap();
    assert_eq!(way.doorway, (5, 6));
    assert_eq!(b.reinforcement_lane(1, None).unwrap().doorway, (6, 6));
    assert_eq!(b.reinforcement_lane(1, Some((3, 1))), None);
    assert!(b.spawn_factory_vehicle(
        u(3, SIDE_PLAYER, KIND_TANK, 6, 6),
        MOBILITY_LAND,
        1,
        8,
        0,
        None,
    ));
    assert_eq!(b.reinforcement_lane(1, Some((0, 1))), None);
}

#[test]
fn reinforcement_perimeter_retains_the_foundation_order_without_duplicate_corners() {
    for (w, h) in [(1, 3), (2, 5), (3, 5), (5, 3), (4, 4), (4, 3), (3, 4)] {
        let mut ring: Vec<_> = exit_ring(w, h).collect();
        if (w, h) == (4, 4) {
            assert_eq!(&ring[..3], &[(-1, -1), (0, -1), (1, -1)]);
            assert_eq!(ring[6], (-1, 4));
        } else if w == 4 || h == 4 {
            assert_eq!(ring[0], (0, h));
        } else {
            assert_eq!(ring[0], (-1, -1));
            assert_eq!(ring[w as usize + 2], (-1, 0));
        }
        ring.sort_unstable();
        ring.dedup();
        assert_eq!(ring.len(), (2 * (w + h) + 4) as usize);
    }
}

#[test]
fn reinforcement_workshop_contact_observes_the_producers_current_mission() {
    for (side, started, admits_next) in [
        (SIDE_PLAYER, false, true),
        (SIDE_ENEMY, false, false),
        (SIDE_ENEMY, true, true),
    ] {
        let mut b = yard(vec![], &[]);
        b.units[0].side = side;
        b.units[1].side = if side == SIDE_PLAYER {
            SIDE_ENEMY
        } else {
            SIDE_PLAYER
        };
        if started {
            b.tick();
        }
        let way = b.reinforcement_lane(1, None).unwrap();
        assert!(b.spawn_reinforcement_infantry(
            u(3, side, KIND_INFANTRY, 4, 5),
            MOBILITY_LAND,
            1,
            way,
        ));
        assert_eq!(b.reinforcement_lane(1, None).is_some(), admits_next);
    }
}

#[test]
fn column_spots_are_reserved_before_the_first_displacement() {
    let mut b = yard(vec![], &[]);
    let member = |id| u(id, SIDE_PLAYER, KIND_INFANTRY, 11, 9);
    assert!(b.reinforce_as(member(3), MOBILITY_LAND));
    assert!(b.reinforce_infantry_member(member(4), MOBILITY_LAND, 3));
    assert!(b.configure(4, RIFLE));
    assert!(b.configure_locomotor(4, LocomotorKind::Foot));
    assert!(b.configure_motion(4, 100));
    let i = b.index_of(4).unwrap();
    let prior = b.unit_sub_cell(4).unwrap();
    assert_ne!(b.unit_sub_cell(3), Some(prior));
    assert_ne!(b.walk_samples(i)[0], (0, 0));
    b.begin_column_walk(4);
    assert_eq!(b.unit_sub_cell(4), Some(prior));
    assert_eq!(b.walk_samples(i), [(0, 0); 2]);
    let leg = b.walking_leg(i, (12, 9), false, false).unwrap();
    b.infantry_release_at(4, 11, 9);
    b.units[i].x = 12;
    assert_eq!(
        b.infantry_claim_at(4, 12, 9, Some(leg.spot)),
        Some(leg.spot)
    );
    b.agents[i].move_cooldown = b.commit_walk(i, leg, false, true);
    // Offsets are relative to the newly reserved cell.
    let [start, next] = b.walk_samples(i);
    assert_eq!(start, (-256, 0));
    assert!(next.0 > start.0);
}

#[test]
fn a_flying_squad_shares_its_entrance_without_claiming_the_ground() {
    use crate::battle::MOBILITY_FLY;
    let mut b = yard(vec![], &[]);
    let member = |id, side| u(id, side, KIND_INFANTRY, 11, 9);
    assert!(b.reinforce_as(member(3, SIDE_PLAYER), MOBILITY_FLY));
    for id in [4, 5] {
        assert!(b.reinforce_infantry_member(member(id, SIDE_PLAYER), MOBILITY_FLY, 3));
        assert_eq!(cell(&b, id), (11, 9));
        assert_eq!(b.agents[b.index_of(id).unwrap()].motion.air_height, 0);
    }
    assert!(b.reinforce_infantry_member(member(6, SIDE_ENEMY), MOBILITY_FLY, 3));
    assert_ne!(cell(&b, 6), (11, 9));
    assert!(b.reinforce_exact(member(7, SIDE_PLAYER), MOBILITY_LAND));
    let at = b.cell_index(11, 9).unwrap();
    for (id, x) in [(4, 10), (3, 9), (5, 8)] {
        assert!(!b.spawn_cell_open(11, 9, MOBILITY_FLY));
        let i = b.index_of(id).unwrap();
        assert!(b.move_airframe_column(i, x, 10));
    }
    assert!(b.spawn_cell_open(11, 9, MOBILITY_FLY));
    assert_eq!(
        b.layer_mark(at, MOBILITY_LAND),
        b.index_of(7).unwrap() as u32 + 1
    );
}
