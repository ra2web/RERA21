use crate::battle::{Battle, KIND_TANK, MOBILITY_LAND, Order, SIDE_ENEMY, SIDE_PLAYER, Unit};
use alloc::vec;

fn tank(id: u32, x: i32) -> Unit {
    Unit {
        id,
        side: SIDE_PLAYER,
        kind: KIND_TANK,
        x,
        y: 2,
        hp: 100,
    }
}

fn column() -> Battle {
    let mut b = Battle::new(9, 5, vec![tank(1, 0), tank(2, 2)], vec![false; 45]);
    b.set_campaign(true);
    for id in 3..=5 {
        assert!(b.reinforce_vehicle_member(tank(id, 2), MOBILITY_LAND, 2));
    }
    b
}

fn check(b: &mut Battle, expected: &[u32]) {
    let c = b.cell_index(2, 2).unwrap();
    let mut got = vec![];
    for _ in 0..2 {
        b.collect_ground_at_cell(2, 2, &mut got);
        assert_eq!(got, expected);
        assert_eq!(b.vehicle_columns.contains_key(&c), expected.len() > 1);
        assert_eq!(b.occ_covered.contains_key(&c), expected.len() > 1);
        b.rebuild_occupancy();
    }
}

#[test]
fn compaction_death_and_rebuild_retain_all_other_marks() {
    for deaths in [[1, 2, 3, 4, 5], [3, 5, 1, 4, 2], [5, 2, 4, 1, 3]] {
        let mut b = column();
        let mut expected = vec![2, 3, 4, 5];
        check(&mut b, &expected);
        for id in deaths {
            b.scenario_destroy(&[id]);
            expected.retain(|&u| u != id);
            check(&mut b, &expected);
            assert!(!b.column_drives.contains_key(&id));
        }
    }
}

#[test]
fn arrivals_do_not_grant_unrelated_vehicles_shared_entry() {
    let mut b = column();
    assert!(!b.reinforce_vehicle_member(tank(5, 2), MOBILITY_LAND, 2));
    assert!(b.reinforce_as(tank(6, 2), MOBILITY_LAND));
    assert!(b.reinforce_vehicle_member(
        Unit {
            side: SIDE_ENEMY,
            ..tank(7, 2)
        },
        MOBILITY_LAND,
        2
    ));
    check(&mut b, &[2, 3, 4, 5]);
    let mut other = Battle::new(9, 5, vec![tank(1, 2)], vec![false; 45]);
    assert!(other.reinforce_vehicle_member(tank(2, 2), MOBILITY_LAND, 1));
    assert!(other.column_drives.is_empty());
    check(&mut other, &[1]);
}

#[test]
fn traffic_retry_is_synchronized_and_distinct_from_the_detour_clock() {
    let mut b = column();
    b.set_path_delays(8, 60);
    assert!(b.reinforce_as(tank(6, 3), MOBILITY_LAND));
    let cell = b.cell_index(3, 2).unwrap();
    let dest = (7, 2);
    assert!(!b.wait_for_column_traffic(1, cell, dest));
    b.agents[5].order = Order::Move { x: 8, y: 2 };
    let clear = b.sync_stamp();
    assert!(b.wait_for_column_traffic(1, cell, dest));
    assert_ne!(clear, b.sync_stamp());
    assert!(!b.column_waiting(2, (6, 2)));
    assert_eq!(clear, b.sync_stamp());
    assert!(b.wait_for_column_traffic(1, cell, dest));
    b.tick = 7;
    assert!(b.column_waiting(2, dest));
    b.tick = 8;
    assert!(!b.column_waiting(2, dest));
    assert!(b.wait_for_column_traffic(1, cell, dest));
    b.tick = 59;
    assert!(b.column_may_follow(2));
    b.tick = 60;
    assert!(!b.column_may_follow(2));
    b.reset_column_wait(2);
    assert!(b.column_may_follow(2));
}

#[test]
fn departing_member_relinquishes_only_its_own_place() {
    for id in [2, 3, 4, 5] {
        let mut b = column();
        let i = b.index_of(id).unwrap();
        b.agents[i].order = Order::Move { x: 7, y: 2 };
        b.resolve_movement();
        let mut expected = vec![2, 3, 4, 5];
        expected.retain(|&u| u != id);
        check(&mut b, &expected);
        assert!(!b.column_drives.contains_key(&id));
    }
}

#[test]
fn approaching_peers_plan_through_a_stride_but_never_share_the_cell() {
    use super::Probe;
    let mut b = Battle::new(9, 5, vec![tank(1, 1), tank(2, 2)], vec![false; 45]);
    b.ensure_occupancy();
    let cell = b.cell_index(2, 2).unwrap();
    b.agents[0].firing_goal = Some((6, 2));
    b.agents[1].firing_goal = Some((6, 2));
    b.agents[1].move_cooldown = 3;
    assert!(b.route_layer_blocked(cell, MOBILITY_LAND, 1));
    b.column_probe = Some(Probe::Firing(0));
    assert!(!b.route_layer_blocked(cell, MOBILITY_LAND, 1));
    assert!(b.firing_traffic(0, 1));
    assert!(!b.passable_for(2, 2, 1));
    b.agents[1].move_cooldown = 0;
    assert!(b.route_layer_blocked(cell, MOBILITY_LAND, 1));
    b.agents[1].move_cooldown = 3;
    b.agents[1].firing_goal = Some((0, 2));
    assert!(b.route_layer_blocked(cell, MOBILITY_LAND, 1));
    b.agents[1].firing_goal = b.agents[0].firing_goal;
    b.units[1].side = SIDE_ENEMY;
    assert!(b.route_layer_blocked(cell, MOBILITY_LAND, 1));
}

#[test]
fn ships_share_only_the_requested_entry_and_keep_all_occupants_registered() {
    use crate::battle::MOBILITY_WATER;

    let mut b = Battle::new(9, 5, vec![tank(1, 0)], vec![false; 45]);
    b.set_campaign(true);
    b.set_surfaces(vec![true; 45], vec![false; 45]);
    assert!(b.reinforce_as(tank(2, 2), MOBILITY_WATER));
    for id in 3..=4 {
        assert!(b.reinforce_vehicle_member(tank(id, 2), MOBILITY_WATER, 2));
    }
    check(&mut b, &[2, 3, 4]);

    // A displaced ship cannot bring another wave into its fallback cell.
    assert!(b.reinforce_vehicle_member(tank(5, 6), MOBILITY_WATER, 2));
    assert_eq!(b.units[b.index_of(5).unwrap()].x, 6);
    assert!(b.reinforce_vehicle_member(
        Unit {
            side: SIDE_ENEMY,
            ..tank(6, 2)
        },
        MOBILITY_WATER,
        2
    ));
    check(&mut b, &[2, 3, 4]);

    b.scenario_destroy(&[2]);
    check(&mut b, &[3, 4]);
    b.scenario_destroy(&[4]);
    check(&mut b, &[3]);
}

#[test]
fn independent_ship_waves_keep_their_launch_order_through_compaction() {
    use crate::battle::MOBILITY_WATER;

    let wave = |split| {
        let mut b = Battle::new(9, 5, vec![tank(1, 0)], vec![false; 45]);
        b.set_campaign(true);
        b.set_surfaces(vec![true; 45], vec![false; 45]);
        assert!(b.reinforce_as(tank(2, 2), MOBILITY_WATER));
        for id in 3..=5 {
            let first = if split && id >= 4 { 4 } else { 2 };
            assert!(b.reinforce_ship_member(tank(id, 2), 2, first));
        }
        b
    };
    let mut a = wave(true);
    let mut b = wave(true);
    assert_ne!(a.sync_stamp(), wave(false).sync_stamp());
    for battle in [&mut a, &mut b] {
        battle.scenario_destroy(&[1]);
        check(battle, &[2, 3, 4, 5]);
        for mark in 1..=4 {
            assert_eq!(battle.column_wave(mark), if mark < 3 { 2 } else { 4 });
        }
    }
    assert_eq!(a.sync_stamp(), b.sync_stamp());
}
