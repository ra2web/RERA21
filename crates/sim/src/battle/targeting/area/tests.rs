use super::*;
use crate::battle::{KIND_INFANTRY, LocomotorKind, TARGETS_GROUND, Unit, UnitSpec, WeaponSpec};
use alloc::vec;

fn patrol(distance: i32) -> Battle {
    let unit = |id, side, x| Unit {
        id,
        side,
        kind: KIND_INFANTRY,
        x,
        y: 2,
        hp: 100,
    };
    let mut b = Battle::new(
        20,
        5,
        vec![unit(1, SIDE_PLAYER, 2), unit(2, SIDE_ENEMY, 2 + distance)],
        vec![false; 100],
    );
    b.seed_scenario(3);
    b.set_passive_search(27, None);
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 100,
            targets: TARGETS_GROUND,
            range_256: 384,
            damage: 10,
            rof: 30,
            speed: 6,
            armor: 0,
            verses: [1000; 11],
            secondary: Some(WeaponSpec {
                targets: 0,
                range_256: 1280,
                damage: 99,
                rof: 1,
                verses: [1000; 11]
            }),
        }
    ));
    assert!(b.configure_locomotor(1, LocomotorKind::Foot));
    assert!(b.configure_motion(1, 100));
    b.abilities.rows[0].guard_area = true;
    b.agents[0].ballistics[0].cell_rangefinding = true;
    b.tick = 48;
    b.resume_default_watch(0);
    b
}

fn health(b: &Battle, id: u32) -> i32 {
    b.index_of(id).map_or(0, |i| b.units[i].hp)
}

#[test]
fn a_player_can_post_a_sentry_without_default_area_guard() {
    let mut b = patrol(5);
    b.interrupt_watch(0);
    b.abilities.rows[0].guard_area = false;
    assert!(!b.is_area_watch(0));
    assert_eq!(b.order_guard(&[1], false), 1);
    for _ in 0..160 {
        b.tick();
    }
    assert!(b.units[0].x > 2);
    assert!(health(&b, 2) < 100);
}

#[test]
fn an_area_guard_leaves_enemies_on_other_ground_alone() {
    use crate::map::terrain::{Grid, LandKind};
    for river in [true, false] {
        let mut b = patrol(2);
        // The whole river is within the reach of the weapon.
        let spec = b.agents[0].spec.as_mut().unwrap();
        spec.range_256 = 3 * 256;
        spec.secondary = None;
        let mut grid = Grid::default();
        grid.resize(20, 5);
        if river {
            for y in 0..5 {
                grid.cells_mut()[y * 20 + 3].land = LandKind::Water;
            }
        }
        assert!(b.bind_terrain(grid));
        for _ in 0..90 {
            b.tick();
        }
        assert_eq!(health(&b, 2) == 100, river);
        if river {
            assert_eq!(b.agents[0].order, Order::Idle);
            // The first one to land is a target.
            (b.units[1].x, b.units[1].y) = (1, 3);
            b.rebuild_occupancy();
            for _ in 0..60 {
                b.tick();
            }
            assert!(health(&b, 2) < 100);
        }
    }
}

#[test]
fn an_area_guard_gives_up_a_target_that_offers_no_firing_position() {
    let mut b = patrol(2);
    b.agents[0].spec.as_mut().unwrap().secondary = None;
    let mut units = b.units.clone();
    // Scenery takes every cell from which the weapon reaches the target.
    for n in (0..9).filter(|&n| n != 4) {
        units.push(Unit {
            id: 10 + n as u32,
            side: crate::battle::SIDE_NEUTRAL,
            kind: KIND_BASE,
            x: 3 + n % 3,
            y: 1 + n / 3,
            hp: 100,
        });
    }
    let mut other = Battle::new(20, 5, units, vec![false; 100]);
    other.seed_scenario(3);
    other.set_passive_search(27, None);
    assert!(other.configure(1, b.agents[0].spec.unwrap()));
    assert!(other.configure_locomotor(1, LocomotorKind::Foot));
    assert!(other.configure_motion(1, 100));
    other.abilities.rows[0].guard_area = true;
    other.agents[0].ballistics[0].cell_rangefinding = true;
    let mut b = other;
    let mut released = false;
    for _ in 0..200 {
        b.tick();
        assert!((b.units[0].x - 2).abs() <= 4, "it stays near its post");
        released |= matches!(b.agents[0].order, Order::Move { x, y } if (x, y) != (2, 2))
            && b.walking_to_post(0);
    }
    assert_eq!(health(&b, 2), 100);
    assert!(released);
}

#[test]
fn a_mission_unit_without_a_placed_guard_watches_its_surroundings() {
    for (guards, scripted, found) in [
        (true, false, true),
        (false, false, false),
        (true, true, false),
    ] {
        let mut b = patrol(1);
        b.set_campaign(true);
        assert!(b.configure(
            2,
            UnitSpec {
                damage: 0,
                targets: 0,
                secondary: None,
                ..b.agents[0].spec.unwrap()
            }
        ));
        b.abilities.rows[0].guard_area = false;
        b.agents[0].ground_guard = None;
        if guards {
            b.set_infantry_guard_ticks(26, 40, 5, 36);
        }
        if scripted {
            b.set_script_members(&[1]);
        }
        for _ in 0..60 {
            b.tick();
        }
        assert_eq!(b.units[1].hp < 100, found, "{guards} {scripted}");
    }
}

#[test]
fn scanner_discovers_without_extending_fire_or_overriding_guard_range() {
    for (distance, override_range, found) in
        [(9, 0, true), (10, 0, false), (3, 2, true), (4, 2, false)]
    {
        let mut b = patrol(distance);
        assert!(b.configure_guard(1, override_range, false));
        b.visit_ground_guard(0);
        assert_eq!(
            b.agents[0].order == Order::Guard { target: 2 },
            found,
            "{distance}"
        );
        assert!(!b.in_attack_range(0, 1, distance));
        assert_eq!(b.select_engage_weapon(0, 1).unwrap().0, 0);
    }
}

#[test]
fn stowed_gun_extends_search_only_and_respects_explicit_range() {
    for (distance, alternate, override_range, found) in [
        (8, 5, 0, true),
        (9, 5, 0, true),
        (10, 5, 0, false),
        (12, 8, 0, true),
        (8, 5, 4, false),
        (7, 2, 0, true),
        (8, 2, 0, false),
    ] {
        let mut b = patrol(distance);
        let spec = b.agents[0].spec.as_mut().unwrap();
        spec.range_256 = 4 * 256;
        spec.secondary.as_mut().unwrap().range_256 = alternate * 256;
        assert!(b.configure_stance(1, true));
        assert!(b.configure_guard(1, override_range, false));
        b.visit_ground_guard(0);
        assert_eq!(b.agents[0].order == Order::Guard { target: 2 }, found);
        assert!(!b.in_attack_range(0, 1, distance));
        assert_eq!(b.select_engage_weapon(0, 1).unwrap().0, 0);
    }
}

fn chasing_sentry() -> Battle {
    let mut b = patrol(7);
    b.interrupt_watch(0);
    b.abilities.rows[0].guard_area = false;
    assert!(b.configure_stance(1, true));
    assert_eq!(b.order_guard(&[1], false), 1);
    for _ in 0..80 {
        b.tick();
        if b.agents[0].order == (Order::Guard { target: 2 }) {
            return b;
        }
    }
    panic!("sentry did not find a contact");
}

#[test]
fn a_successful_search_revisits_before_scheduling_the_next_patrol() {
    let mut b = patrol(4);
    b.visit_ground_guard(0);
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
    let search = b.agents[0].scan.next;
    assert_eq!(b.agents[0].scan.visit, b.tick + 1);
    assert!(b.agents[0].walk_visited);
    b.tick += 1;
    b.visit_ground_guard(0);
    assert_eq!(b.agents[0].scan.next, search);
    assert!(b.agents[0].scan.visit > b.tick);
    let mut empty = patrol(10);
    empty.visit_ground_guard(0);
    assert_eq!(empty.agents[0].order, Order::Idle);
    assert!(!empty.agents[0].walk_visited);
}

#[test]
fn stop_drops_contact_but_preserves_post_and_next_search() {
    let mut b = chasing_sentry();
    let next = b.agents[0].scan.next;
    assert!(next > b.tick);
    b.stop(&[1]);
    assert!(b.is_area_watch(0));
    assert_eq!(b.agents[0].order, Order::Idle);
    assert_eq!(b.agents[0].scan.next, next);
    for _ in 0..80 {
        b.tick();
        if b.agents[0].order == (Order::Guard { target: 2 }) {
            assert!(b.tick >= next);
            return;
        }
    }
    panic!("sentry did not resume its search");
}

#[test]
fn moving_gun_does_not_consume_the_post_search_during_a_stopped_crossing() {
    let mut b = patrol(7);
    b.agents[0].opportunity_fire = true;
    b.agents[0].move_cooldown = 2;
    b.agents[0].scan.next = b.tick;
    b.agents[0].scan.visit = b.tick + 1;
    let rng = b.scenario_rng.clone();
    b.visit_opportunity(0);
    assert_eq!(b.scenario_rng, rng);
    assert_eq!(b.agents[0].scan.next, b.tick);
    b.tick();
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
}

#[test]
fn stopped_walker_returns_at_footfall_and_keeps_the_watch_on_a_second_stop() {
    let mut b = patrol(7);
    b.interrupt_watch(0);
    b.abilities.rows[0].guard_area = false;
    b.set_infantry_guard_ticks(26, 35, 26, 36);
    assert_eq!(b.order_guard(&[1], false), 1);
    b.tick();
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
    b.tick();
    let arrival = b.agents[0].motion.walk_arrival;
    let visit = b.agents[0].scan.visit;
    let search = b.agents[0].scan.next;
    assert!(b.tick < arrival && arrival < visit);
    assert_eq!(b.order_stop(&[1]), 1);
    while b.tick < arrival {
        assert_eq!(b.agents[0].order, Order::Idle);
        b.tick();
    }
    assert!(b.walking_to_post(0));
    assert_eq!(b.agents[0].order, Order::Move { x: 2, y: 2 });
    b.tick();
    assert!(b.agents[0].move_cooldown > 0);
    assert_eq!(b.order_stop(&[1]), 1);
    assert!(b.is_area_watch(0));
    assert_eq!(b.agents[0].order, Order::Idle);
    assert_eq!(b.agents[0].scan.visit, visit);
    assert_eq!(b.agents[0].scan.next, search);
    while b.tick < visit {
        b.tick();
    }
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
}

#[test]
fn a_manual_route_replaces_the_watch_even_if_it_leads_to_the_same_post() {
    let mut b = chasing_sentry();
    b.tick();
    assert_eq!(b.order_move(&[1], 2, 2, false), 1);
    assert!(!b.is_area_watch(0));
    assert_eq!(b.order_stop(&[1]), 1);
    assert!(!b.is_area_watch(0));
    let arrival = b.agents[0].motion.walk_arrival;
    while b.tick < arrival {
        b.tick();
    }
    assert!(!b.walking_to_post(0));
}

#[test]
fn a_foot_sentry_approaches_a_firing_cell_without_cell_rangefinding() {
    let mut b = patrol(7);
    b.agents[0].spec.as_mut().unwrap().range_256 = 4 * 256;
    b.agents[0].ballistics[0].cell_rangefinding = false;
    b.agents[0].order = Order::Guard { target: 2 };
    b.ensure_occupancy();
    assert_eq!(b.area_destination(0, 1), Some((7, 2)));
}

fn walking_sentry_with_deploy_order() -> Battle {
    let mut b = chasing_sentry();
    assert!(b.configure_infantry_deploy(
        1,
        crate::battle::InfantryDeploy {
            weapon: 1,
            undeploy_delay: -1,
            immune_to_radiation: false,
            deploy_frames: 3,
            pack_frames: 3,
            fire_frames: 1,
        }
    ));
    b.agents[0].move_cooldown = 2;
    b.agents[0].firing_goal = Some((4, 2));
    assert!(b.toggle_stance(1));
    assert!(b.is_area_watch(0));
    assert!(!b.is_braced(0));
    assert!(b.agents[0].firing_goal.is_none());
    b
}

#[test]
fn walking_sentry_deploys_at_footfall_but_a_renewed_route_interrupts_it() {
    for (new_contact, stop) in [(false, false), (true, false), (false, true)] {
        let mut b = walking_sentry_with_deploy_order();
        if stop {
            b.stop(&[1]);
        } else if new_contact {
            b.agents[0].order = Order::Guard { target: 2 };
            b.agents[0].firing_goal = Some((7, 2));
        }
        b.agents[0].move_cooldown = 0;
        b.visit_foot_deployment(0);
        assert_eq!(b.is_braced(0), !stop);
        assert_eq!(b.continuing_foot_approach(0), new_contact);
        assert_eq!(b.is_area_watch(0), stop);
        assert!(!b.landing_for_deploy(0));
        if new_contact {
            assert_eq!(b.agents[0].order, Order::Move { x: 7, y: 2 });
            b.tick += 1;
            b.agents[0].motion.walk_arrival = b.tick;
            b.visit_foot_deployment(0);
            assert!(!b.is_braced(0));
            assert!(!b.continuing_foot_approach(0));
        }
    }
}

#[test]
fn stop_or_repost_cancels_the_reissued_route_without_packing_the_sentry() {
    let renewed = || {
        let mut b = walking_sentry_with_deploy_order();
        b.agents[0].order = Order::Guard { target: 2 };
        b.agents[0].firing_goal = Some((7, 2));
        b.agents[0].move_cooldown = 0;
        b.visit_foot_deployment(0);
        assert!(b.continuing_foot_approach(0));
        assert!(b.is_braced(0));
        b
    };
    let mut b = renewed();
    let stamp = b.sync_stamp();
    b.cancel_deploy_landing(0);
    assert_ne!(b.sync_stamp(), stamp);
    for repost in [false, true] {
        let mut b = renewed();
        assert_eq!(b.sync_stamp(), stamp);
        if repost {
            b.set_guard(&[1], true);
        } else {
            b.stop(&[1]);
        }
        assert!(!b.continuing_foot_approach(0));
        b.tick += 1;
        b.agents[0].motion.walk_arrival = b.tick;
        b.visit_foot_deployment(0);
        assert!(b.is_braced(0));
        assert_eq!(b.agents[0].order, Order::Idle);
    }
}

#[test]
fn bracing_and_packing_do_not_resume_the_old_sentry_assignment() {
    let mut b = chasing_sentry();
    for _ in 0..2 {
        assert!(b.toggle_stance(1));
        assert!(!b.is_area_watch(0));
        for _ in 0..80 {
            b.tick();
            assert_eq!(b.agents[0].order, Order::Idle);
        }
    }
    assert_eq!(b.order_guard(&[1], false), 1);
    assert!(b.is_area_watch(0));
}

#[test]
fn area_scan_respects_exploration_and_computer_control() {
    for (human, revealed, found) in [
        (true, false, false),
        (false, false, true),
        (true, true, true),
    ] {
        let mut b = patrol(3);
        if !human {
            b.units[0].side = SIDE_ENEMY;
            b.units[1].side = SIDE_PLAYER;
        }
        b.visit_ground_guard_with_sight(0, &|_, x, y| revealed && (x, y) == (5, 2));
        assert_eq!(b.agents[0].order == Order::Guard { target: 2 }, found);
    }
}

#[test]
fn drive_orders_borrow_a_local_clock_until_the_default_area_watch_can_resume() {
    for attack in [false, true] {
        let mut b = patrol(7);
        b.units[0].kind = crate::battle::KIND_TANK;
        assert!(b.configure_locomotor(1, LocomotorKind::Drive));
        assert!(b.configure_motion(1, 65));
        b.set_ground_move_ticks(14);
        b.set_infantry_guard_ticks(26, 26, 26, 27);
        b.scenario_ground_guard(1, 26);
        b.resume_default_watch(0);
        assert!(!b.is_area_watch(0), "an explicit local guard is stationary");
        if attack {
            assert_eq!(b.order_attack(&[1], 2, false), 1);
        } else {
            assert_eq!(b.order_move(&[1], 5, 2, false), 1);
        }
        b.admit_drive_order(0);
        b.visit_ground_guard(0);
        assert!(b.agents[0].ground_guard.is_some());
        b.units[0].x = 5;
        b.agents[0].order = Order::Idle;
        b.agents[0].move_cooldown = 1;
        b.resume_default_watch(0);
        assert!(!b.is_area_watch(0));
        b.tick += 1;
        b.agents[0].move_cooldown = 0;
        b.resume_default_watch(0);
        assert!(b.is_area_watch(0));
        b.visit_ground_guard(0);
        assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
    }
}

#[test]
fn a_new_area_sentry_takes_its_post_after_factory_scatter_or_rally() {
    use crate::battle::{KIND_BASE, KIND_TANK, MOBILITY_LAND, default_hp};
    let unit = |id, kind, x, y| Unit {
        id,
        kind,
        x,
        y,
        side: SIDE_PLAYER,
        hp: default_hp(kind),
    };
    for rally in [None, Some((8, 4))] {
        let mut b = Battle::new(10, 6, vec![unit(1, KIND_BASE, 1, 1)], vec![false; 60]);
        b.set_campaign(true);
        b.set_ground_move_ticks(14);
        b.set_infantry_guard_ticks(26, 26, 26, 27);
        assert!(b.reserve_structure(1, 5, 3));
        assert!(b.set_factory_apron(1));
        assert!(b.spawn_factory_vehicle(unit(2, KIND_TANK, 3, 2), MOBILITY_LAND, 1, 5, 0, rally));
        assert!(b.configure_locomotor(2, LocomotorKind::Drive));
        assert!(b.configure_motion(2, 65));
        b.abilities.rows[1].guard_area = true;
        for _ in 0..240 {
            b.tick();
            if b.is_area_watch(1) {
                break;
            }
        }
        assert!(!b.awaiting_factory_exit(2));
        assert!(b.is_area_watch(1));
        let parked = (b.units[1].x, b.units[1].y);
        assert_ne!(parked, (5, 2));
        if let Some(cell) = rally {
            assert_eq!(parked, cell);
        }
    }
}

#[test]
fn a_competing_boarder_only_finishes_a_route_that_was_already_assigned() {
    for (parasite, goal, continued) in [
        (false, Some((5, 2)), false),
        (true, None, false),
        (true, Some((5, 2)), true),
    ] {
        let mut b = patrol(4);
        b.units[0].kind = crate::battle::KIND_TANK;
        assert!(b.configure_locomotor(1, LocomotorKind::Drive));
        assert!(b.configure_motion(1, 65));
        b.agents[0].ballistics[0].limbo_launch = true;
        assert!(b.configure_warhead(
            1,
            0,
            crate::battle::WarheadEffects {
                parasite,
                ..Default::default()
            }
        ));
        b.agents[0].hunting = true;
        b.agents[0].firing_goal = goal;
        b.agents[0].order = Order::Attack { target: 2 };
        let due = b.agents[0].scan.next;
        assert!(!b.finish_boarding_approach(0, 1));
        assert!(b.status_parasite_boarding(2, true));
        assert_eq!(b.finish_boarding_approach(0, 1), continued);
        assert_eq!(b.agents[0].hunting, !continued);
        assert_eq!(b.agents[0].scan.next, due);
        if continued {
            assert_eq!(b.agents[0].order, Order::Move { x: 5, y: 2 });
            assert_eq!(b.agents[0].firing_goal, None);
            assert_eq!(b.order_stop(&[1]), 1);
            b.resume_default_watch(0);
            assert!(b.is_area_watch(0));
        }
    }
}

#[test]
fn a_returning_boarder_checks_for_new_hosts_from_its_landing_cell() {
    let mut b = patrol(15);
    b.agents[0].hunting = true;
    b.agents[0].scan.next = b.tick + 20;
    b.units[0].x = 13;
    b.resume_after_boarding(0);
    assert!(!b.agents[0].hunting);
    assert_eq!(b.agents[0].order, Order::Idle);
    b.visit_ground_guard(0);
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
}

#[test]
fn stop_keeps_an_authored_local_post_but_finishing_move_starts_a_new_patrol() {
    let mut b = patrol(3);
    b.scenario_ground_guard(1, 26);
    b.stop(&[1]);
    b.resume_default_watch(0);
    assert!(!b.is_area_watch(0));
    b.agents[0].order = Order::Move { x: 4, y: 2 };
    b.stop(&[1]);
    b.resume_default_watch(0);
    assert!(b.is_area_watch(0));
}

#[test]
fn fractional_patrol_radius_is_doubled_before_rounding_to_search_rings() {
    let mut b = patrol(4);
    assert!(b.configure_guard_256(1, 640, false));
    b.visit_ground_guard(0);
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
    assert!(b.agents[0].walk_visited);
    b.agents[0].walk_visited = false;
    b.abilities.rows[0].hold_distance = true;
    assert!(b.area_destination(0, 1).is_some());
    b.units[0].side = SIDE_ENEMY;
    b.units[1].side = SIDE_PLAYER;
    assert!(b.area_destination(0, 1).is_none());
}

#[test]
fn reserving_a_firing_cell_does_not_finish_the_stride() {
    let mut b = patrol(1);
    b.agents[0].move_cooldown = 1;
    assert!(!b.in_attack_range(0, 1, 1));
    b.agents[0].move_cooldown = 0;
    assert!(b.in_attack_range(0, 1, 1));
}
