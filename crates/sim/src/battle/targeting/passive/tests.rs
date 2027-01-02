use super::*;
use crate::battle::{KIND_TANK, SIDE_ENEMY, SIDE_PLAYER, Unit, default_hp};
use alloc::vec;

fn scene(guard: Option<u32>) -> Battle {
    let unit = |id, side, kind, x| Unit {
        id,
        side,
        kind,
        x,
        y: 1,
        hp: default_hp(kind),
    };
    let mut b = Battle::new(
        8,
        4,
        vec![
            unit(1, SIDE_PLAYER, KIND_BASE, 1),
            unit(2, SIDE_ENEMY, KIND_TANK, 2),
        ],
        vec![false; 32],
    );
    b.set_passive_search(27, guard);
    b
}

fn foot_attack(guard: bool) -> Battle {
    use crate::battle::{KIND_INFANTRY, LocomotorKind, TARGETS_GROUND, UnitSpec};
    let mut b = Battle::new(
        8,
        4,
        vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                kind: KIND_INFANTRY,
                x: 1,
                y: 1,
                hp: 100,
            },
            Unit {
                id: 2,
                side: SIDE_ENEMY,
                kind: KIND_TANK,
                x: 3,
                y: 1,
                hp: 100,
            },
        ],
        vec![false; 32],
    );
    b.seed_scenario(3);
    b.set_infantry_attack_ticks(14);
    b.set_passive_search(9, None);
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 100,
            targets: TARGETS_GROUND,
            range_256: 4 * 256,
            damage: 10,
            rof: 100,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(b.configure_locomotor(1, LocomotorKind::Foot));
    assert!(b.configure_motion(1, 100));
    if guard {
        b.scenario_ground_guard(1, 26);
    }
    b.attack(&[1], 2);
    b.tick = 1;
    b.tick_cooldowns();
    assert_eq!(b.agents[0].scan.foot_attack, FootAttack::Committed);
    b
}

/// A player's sentry (1), an armed map unit (2) and a parked one (3), all
/// within range of each other, and a distant opponent.
fn wildlife(campaign: bool) -> Battle {
    use crate::battle::{SIDE_NEUTRAL, TARGETS_GROUND, UnitSpec};
    let unit = |id, side, x, y| Unit {
        id,
        side,
        kind: KIND_TANK,
        x,
        y,
        hp: 100,
    };
    let mut b = Battle::new(
        16,
        8,
        vec![
            unit(1, SIDE_PLAYER, 2, 2),
            unit(2, SIDE_NEUTRAL, 4, 2),
            unit(3, SIDE_NEUTRAL, 2, 5),
            unit(4, SIDE_ENEMY, 15, 7),
        ],
        vec![false; 128],
    );
    b.seed_scenario(3);
    b.set_passive_search(9, None);
    if campaign {
        b.set_campaign(true);
        b.configure_mission_houses(Some(1), [(2, 5)]);
        for (id, house) in [(2, 2), (3, 2), (4, 4)] {
            b.assign_mission_house(id, house);
        }
    } else {
        assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
        b.set_base_ai(true);
    }
    for id in 1..=4 {
        assert!(b.configure(
            id,
            UnitSpec {
                max_hp: 100,
                targets: TARGETS_GROUND,
                range_256: 4 * 256,
                damage: 5,
                rof: 10,
                speed: 4,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        b.scenario_ground_guard(id, 26);
    }
    b.scenario_sleep(&[3]);
    b
}

#[test]
fn an_armed_map_unit_opens_fire_and_only_its_victim_answers() {
    use crate::battle::CombatDamage;
    for retaliate in [false, true] {
        let mut b = wildlife(false);
        b.set_combat_damage(CombatDamage {
            mission_responses: crate::battle::MissionResponses::default().with(
                crate::battle::RecruitMission::Guard,
                true,
                retaliate,
            ),
            ..Default::default()
        });
        for _ in 0..80 {
            b.tick();
        }
        // The seats never start this fight, and sleeping units stay out of it.
        assert!(b.units[0].hp < 100);
        assert_eq!(b.units[1].hp < 100, retaliate);
        assert_eq!((b.units[2].hp, b.agents[2].order), (100, Order::Idle));
        if retaliate {
            assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
            assert!(!b.directed_fire(0, 2));
        } else {
            assert_eq!(b.agents[0].order, Order::Idle);
        }
    }
}

#[test]
fn an_allied_map_owner_and_a_bare_battle_stay_passive() {
    let mut b = wildlife(false);
    b.set_common_ally(2);
    assert!(!b.hostile_contact(1, 0));
    assert!(!b.hostile_damage_source(0, 1, crate::battle::SIDE_NEUTRAL));
    for _ in 0..80 {
        b.tick();
    }
    assert_eq!(b.units[0].hp, 100);

    let bare = scene(None);
    assert!(!bare.map_owner_fights(0) && bare.hostile_contact(0, 1));
}

/// The seats of a skirmish pass map units over, so only a reply can start
/// this fight. A mission search finds the attacker by itself.
#[test]
fn a_guard_order_answers_a_map_unit_and_never_chases_it() {
    use crate::battle::{CombatDamage, SearchTraits};
    for (campaign, insignificant) in [(false, false), (true, false), (true, true)] {
        let mut b = wildlife(campaign);
        b.set_combat_damage(CombatDamage::default());
        assert!(b.configure_search(
            2,
            SearchTraits {
                insignificant,
                ..Default::default()
            }
        ));
        b.units[2].y = 7;
        b.guard(&[1]);
        let mut engaged = false;
        for _ in 0..80 {
            b.tick();
            let holds = b.agents[0].order == Order::Guard { target: 2 };
            assert!(holds || !engaged, "a live contact in range is kept");
            engaged |= holds;
        }
        assert!(
            b.units[0].hp < 100 && b.units[1].hp < 100,
            "{campaign} {insignificant}"
        );
        // The attacker leaves the reach of the held weapon.
        b.units[1].x = 12;
        let hp = b.units[1].hp;
        for _ in 0..20 {
            b.tick();
        }
        assert_eq!(
            (b.agents[0].order, b.units[0].x, b.units[1].hp),
            (Order::Idle, 2, hp)
        );
    }
}

#[test]
fn an_attacker_that_searches_ignore_is_answered() {
    let mut b = wildlife(false);
    b.set_combat_damage(crate::battle::CombatDamage::default());
    b.units[1].side = SIDE_ENEMY;
    let harmless = crate::battle::SearchTraits {
        harmless: true,
        ..Default::default()
    };
    assert!(b.configure_search(2, harmless));
    b.prepare_targeting_index();
    assert_eq!(b.nearest_hostile_in_weapon_range(0), None);
    for _ in 0..80 {
        b.tick();
    }
    assert!(b.units[0].hp < 100 && b.units[1].hp < 100);
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
}

#[test]
fn a_hit_that_cannot_be_answered_leaves_the_unit_at_its_post() {
    use crate::battle::{CombatDamage, MOBILITY_FLY};
    for guard in [false, true] {
        let mut b = wildlife(true);
        b.set_combat_damage(CombatDamage::default());
        assert!(b.configure_motion(1, 65));
        // The gun of the sentry cannot reach an aircraft. Its only other
        // enemy stands at the far end of the map.
        assert!(b.set_mobility(2, MOBILITY_FLY));
        b.units[2].y = 7;
        if guard {
            b.guard(&[1]);
        }
        for _ in 0..200 {
            b.tick();
        }
        assert!(b.units[0].hp < 100 && b.units[1].hp == 100);
        assert_eq!(
            (b.units[0].x, b.units[0].y, b.agents[0].order),
            (2, 2, Order::Idle)
        );
    }
}

#[test]
fn a_mission_advance_stops_for_a_hostile_map_unit_and_then_moves_on() {
    let mut b = wildlife(true);
    b.scenario_sleep(&[2]);
    b.units[1].x = 6;
    b.units[2].y = 7;
    assert!(b.configure_motion(1, 65));
    b.attack_move(&[1], 12, 2);
    let mut held = 0;
    for _ in 0..500 {
        b.tick();
        if b.units[1].hp > 0 && matches!(b.agents[0].order, Order::Guard { target: 2 }) {
            held += 1;
            assert!(b.units[0].x < 6);
        }
    }
    assert!(
        held > 100,
        "the fight lasts until the map unit is dead: {held}"
    );
    assert!(b.index_of(2).is_none_or(|i| b.units[i].hp <= 0));
    assert_eq!((b.units[0].x, b.units[0].y), (12, 2));
}

#[test]
fn mission_treaties_decide_whether_guards_engage_a_map_owner() {
    let mut b = wildlife(true);
    assert_eq!(b.nearest_hostile_in_weapon_range(0), Some(2));
    assert_eq!(b.nearest_hostile_in_weapon_range(1), Some(1));
    // Rules can exclude an object from every search without an alliance.
    let barred = crate::battle::SearchTraits {
        barred: true,
        ..Default::default()
    };
    assert!(b.configure_search(2, barred));
    assert_eq!(b.nearest_hostile_in_weapon_range(0), Some(3));
    b.set_house_alliance(1, 2, true);
    assert_eq!(b.nearest_hostile_in_weapon_range(0), None);
    assert_eq!(b.nearest_hostile_in_weapon_range(1), None);
    assert!(!b.combat_may_target(0, 1) && !b.combat_may_target(1, 0));
}

#[test]
fn berserk_foot_hunter_keeps_the_search_and_mission_deadline_together() {
    let mut b = foot_attack(true);
    b.set_campaign(true);
    b.configure_ground_hunt(21, 1, &[]);
    assert!(b.status_berserk_start(0, 600));
    b.tick = 2;
    b.visit_hunt(0);
    assert_eq!(b.agents[0].order, Order::Attack { target: 2 });

    b.tick = b.agents[0].scan.visit;
    b.agents[0].cooldown = 10;
    let mut expected = b.scenario_rng.clone();
    b.tick_cooldowns();
    assert_eq!(b.agents[0].scan.foot_attack, FootAttack::Inactive);
    assert_eq!(b.agents[0].scan.visit, b.tick);
    assert_eq!(b.scenario_rng, expected);
    b.visit_mobile_mission(0, &|_, _, _| true);
    assert_eq!(b.agents[0].scan.next, b.tick + 9 + expected.range(0..=2));
    assert_eq!(b.agents[0].scan.visit, b.tick + 21 + expected.range(0..=2));
    assert_eq!(b.scenario_rng, expected);
}

#[test]
fn a_reserved_doorway_does_not_restore_guard_before_the_body_arrives() {
    let mut b = foot_attack(true);
    let a = &mut b.agents[0];
    a.order = Order::Idle;
    a.scan = PassiveScan::new(0);
    a.scan.next = 0;
    a.scan.visit = 0;
    a.move_cooldown = 3;
    b.begin_ingress(0);
    assert_ne!(b.agents[0].ingress_visit, 0);
    let rng = b.scenario_rng.clone();
    b.prepare_targeting_index();
    b.visit_ground_guard(0);
    b.visit_mobile_search(0);
    assert_eq!(b.passive_target(0), None);
    assert_eq!(b.scenario_rng, rng);
    assert_eq!(b.agents[0].scan.next, 0);
    assert_eq!(b.agents[0].scan.visit, 0);
}

#[test]
fn stop_and_loss_leave_one_attack_visit_before_guard_resumes() {
    for stop in [true, false] {
        let mut b = foot_attack(true);
        let due = b.agents[0].scan.visit;
        b.agents[0].scan.next = 2;
        if stop {
            b.order_stop(&[1]);
        } else {
            b.units[1].hp = 0;
            b.expire_combat_target(2);
        }
        assert_eq!(b.agents[0].order, Order::Idle);
        let mut rng = b.scenario_rng.clone();
        b.tick = due - 1;
        b.tick_cooldowns();
        b.visit_ground_guard(0);
        b.visit_mobile_search(0);
        assert_eq!(b.passive_target(0), None);
        assert_eq!(b.agents[0].scan.visit, due);
        assert_eq!(b.scenario_rng, rng);
        b.tick = due;
        b.tick_cooldowns();
        b.visit_ground_guard(0);
        b.visit_mobile_search(0);
        assert_eq!(b.passive_target(0), None);
        assert_eq!(b.agents[0].scan.foot_attack, FootAttack::GuardQueued);
        rng.range(0..=2);
        assert_eq!(b.scenario_rng, rng);
        assert_eq!(b.agents[0].scan.visit, due + 1);
        assert_eq!(b.agents[0].scan.next, 2);
        b.tick += 1;
        b.tick_cooldowns();
        assert_eq!(b.agents[0].scan.foot_attack, FootAttack::Inactive);
        b.visit_ground_guard(0);
        assert_eq!(b.agents[0].scan.visit, b.tick + 26 + rng.range(0..=2));
        assert_eq!(b.scenario_rng, rng);
        b.prepare_targeting_index();
        b.visit_mobile_search(0);
        assert_eq!(b.agents[0].scan.next, b.tick + 9 + rng.range(0..=2));
        assert_eq!(b.scenario_rng, rng);
        if stop {
            assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
        }
    }
}

#[test]
fn foot_attack_exit_is_independent_of_initial_guard_and_yields_to_new_orders() {
    for retask in [true, false] {
        let mut b = foot_attack(false);
        let due = b.agents[0].scan.visit;
        b.order_stop(&[1]);
        if retask {
            b.order_move(&[1], 5, 2, false);
            assert!(matches!(b.agents[0].order, Order::Move { .. }));
        }
        let mut rng = b.scenario_rng.clone();
        b.tick = due;
        b.tick_cooldowns();
        if !retask {
            rng.range(0..=2);
        }
        let phase = if retask {
            FootAttack::Inactive
        } else {
            FootAttack::GuardQueued
        };
        assert_eq!(b.agents[0].scan.foot_attack, phase);
        assert_eq!(b.scenario_rng, rng);
    }
}

#[test]
fn magnetic_lift_follows_the_weapon_contact_until_it_is_released() {
    let mut b = scene(None);
    b.agents[0].scan.opportunity = 2;
    b.configure_magnetic_motion(2, [500, 5, 14, 2, 5, 40, 150]);
    assert_eq!(b.agents[0].order, Order::Idle);
    assert_eq!(b.weapon_order(0), Order::Guard { target: 2 });
    assert!(b.status_magnetic_acquire(0, 1, 5000));
    b.tick_status();
    assert_eq!(b.air_height(2), 5);
    b.release_weapon_contact(0);
    b.tick_status();
    assert!(b.magnet_released(1, 2));
    b.tick_status();
    assert!(!b.is_magnet_lifted(2));
}

#[test]
fn opportunity_fire_keeps_navigation_and_respects_search_deadlines() {
    for enabled in [false, true] {
        let mut b = scene(None);
        b.set_worker(2, true);
        let route = Order::Move { x: 6, y: 1 };
        b.agents[1].order = route;
        assert!(b.configure_abilities(
            2,
            crate::battle::UnitAbilityBind {
                opportunity_fire: enabled,
                ..Default::default()
            }
        ));
        b.agents[1].scan = PassiveScan::new(10);
        b.tick = b.agents[1].scan.next - 1;
        b.visit_opportunity(1);
        assert_eq!(b.weapon_order(1), route);
        b.tick += 1;
        b.visit_opportunity(1);
        assert_eq!(
            b.weapon_order(1),
            if enabled {
                Order::Guard { target: 1 }
            } else {
                route
            }
        );
        b.resolve_combat();
        assert_eq!(b.shots().iter().any(|s| s.from == 2 && s.to == 1), enabled);
        assert_eq!(b.agents[1].order, route);
        b.units[0].hp = 0;
        b.expire_combat_target(1);
        assert_eq!(b.weapon_order(1), route);
        assert_eq!(b.agents[1].order, route);
        b.visit_opportunity(1);
        assert_eq!(b.weapon_order(1), route);
    }
}

#[test]
fn revisiting_the_same_mining_route_keeps_the_gun_contact() {
    for campaign in [false, true] {
        let mut b = scene(None);
        b.set_campaign(campaign);
        b.set_worker(2, true);
        assert!(b.configure_abilities(
            2,
            crate::battle::UnitAbilityBind {
                opportunity_fire: true,
                ..Default::default()
            }
        ));
        b.move_computer_worker(SIDE_ENEMY, 2, 6, 1);
        b.tick = b.agents[1].scan.next;
        b.visit_opportunity(1);
        assert_eq!(b.weapon_order(1), Order::Guard { target: 1 });
        let scan = b.agents[1].scan;
        let rng = b.scenario_rng.clone();
        b.tick += 15;
        b.move_computer_worker(SIDE_ENEMY, 2, 6, 1);
        b.visit_opportunity(1);
        assert_eq!(b.agents[1].scan, scan);
        assert_eq!(b.scenario_rng, rng);
        b.resolve_combat();
        assert!(b.shots().iter().any(|s| s.from == 2 && s.to == 1));
        assert_eq!(b.agents[1].order, Order::Move { x: 6, y: 1 });

        // A different deposit still replaces the drive and its contact.
        b.move_computer_worker(SIDE_ENEMY, 2, 5, 2);
        assert_eq!(b.weapon_order(1), Order::Move { x: 5, y: 2 });
    }
}

#[test]
fn placed_miner_keeps_the_guard_deadline_until_a_dock_is_found() {
    let mut b = scene(None);
    b.set_campaign(true);
    b.seed_scenario(3);
    b.scenario_ground_guard(2, 26);
    b.set_worker(2, true);
    let mut expected = b.scenario_rng.clone();
    let due = 1 + 26 + expected.range(0..=2);
    assert!(!b.prepare_placed_miner_guard(2, |_, _| false));
    b.tick = 1;
    b.update_maneuvers(&|_, _, _| true);
    assert_eq!(b.agents[1].scan.visit, due);
    assert_eq!(b.scenario_rng, expected);
    // A newly placed dock does not wake an outstanding Guard early.
    b.tick = due - 2;
    assert!(!b.prepare_placed_miner_guard(2, |_, _| panic!("premature dock check")));
    b.tick += 1;
    b.update_maneuvers(&|_, _, _| true);
    assert_eq!(b.scenario_rng, expected);
    // Harvest supersedes the next Guard visit, with no Guard rearm.
    assert!(b.prepare_placed_miner_guard(2, |_, _| true));
    b.tick += 1;
    b.update_maneuvers(&|_, _, _| true);
    assert_eq!(b.scenario_rng, expected);
}

#[test]
fn placed_miner_keeps_guard_during_evasion_and_weapon_reload() {
    use crate::battle::{LocomotorKind, maneuvers::Maneuver};
    let mut b = scene(None);
    assert!(b.configure_motion(2, 65));
    assert!(b.configure_locomotor(2, LocomotorKind::Drive));
    b.set_ground_move_ticks(14);
    b.scenario_ground_guard(2, 26);
    b.set_worker(2, true);
    b.tick = 52;
    b.agents[1].scan.visit = 53;
    let mut expected = b.scenario_rng.clone();
    let route = Order::Move { x: 3, y: 1 };
    b.agents[1].order = route;
    assert!(!b.prepare_placed_miner_guard(2, |_, _| panic!("player route")));
    b.agents[1].maneuver = Maneuver::GuardMove;
    assert!(!b.prepare_placed_miner_guard(2, |_, _| false));
    b.tick += 1;
    b.update_maneuvers(&|_, _, _| true);
    let due = b.tick + 26 + expected.range(0..=2);
    assert_eq!(b.agents[1].scan.visit, due);
    assert_eq!(b.agents[1].order, route);
    assert_eq!(b.scenario_rng, expected);
    b.agents[1].maneuver = Maneuver::None;
    b.agents[1].order = Order::Guard { target: 1 };
    b.agents[1].cooldown = 11;
    b.tick = due - 1;
    assert!(!b.prepare_placed_miner_guard(2, |_, _| false));
    b.tick = due;
    b.update_maneuvers(&|_, _, _| true);
    assert_eq!(b.agents[1].scan.visit, due + 11);
    assert_eq!(b.agents[1].order, Order::Guard { target: 1 });
    assert_eq!(b.scenario_rng, expected);
}

#[test]
fn worker_guard_after_stop_visits_on_the_next_mission_pass() {
    let mut b = scene(None);
    b.seed_scenario(3);
    b.set_worker(2, true);
    b.tick = 11;
    b.agents[1].scan.visit = 60;
    let mut expected = b.scenario_rng.clone();
    b.start_worker_guard(2, 26);
    b.visit_worker_guard(2);
    assert_eq!(b.scenario_rng, expected);
    b.tick += 1;
    b.visit_worker_guard(2);
    assert_eq!(b.agents[1].scan.visit, 12 + 26 + expected.range(0..=2));
    b.visit_worker_guard(2);
    assert_eq!(b.scenario_rng, expected);
}

#[test]
fn worker_guard_keeps_its_deadline_without_starting_a_move_timer() {
    let mut b = scene(None);
    b.seed_scenario(3);
    b.scenario_ground_guard(2, 26);
    b.set_ground_move_ticks(14);
    b.set_worker(2, true);
    b.tick = 1;
    let mut expected = b.scenario_rng.clone();
    let due = 1 + 26 + expected.range(0..=2);
    b.visit_worker_guard(2);
    assert_eq!(b.agents[1].scan.visit, due);
    b.tick = due - 1;
    b.visit_worker_guard(2);
    assert_eq!(b.scenario_rng, expected);
    b.tick = due;
    b.visit_worker_guard(2);
    assert_eq!(b.agents[1].scan.visit, due + 26 + expected.range(0..=2));
    b.agents[1].order = Order::Move { x: 4, y: 1 };
    b.visit_worker_guard(2);
    assert_eq!(b.scenario_rng, expected);
}

#[test]
fn scan_and_guard_visits_are_independent_of_orders() {
    let mut b = scene(Some(90));
    for tick in 1..=45 {
        b.tick = tick;
        assert_eq!(b.passive_target(0), None);
    }
    b.tick = 46;
    assert_eq!(b.passive_target(0), None);
    let clock = b.agents[0].scan;
    assert!((73..=75).contains(&clock.next));
    assert!((91..=93).contains(&clock.visit));
    assert_eq!(clock.pending, 2);
    b.tick = clock.visit;
    assert_eq!(b.passive_target(0), Some(2));

    let mut manual = scene(Some(90));
    manual.attack(&[1], 2);
    manual.tick();
    assert!(manual.shots().iter().any(|s| s.from == 1 && s.to == 2));
}

#[test]
fn simultaneous_guard_and_search_wait_for_the_next_visit() {
    let mut b = scene(Some(1));
    b.tick = b.agents[0].scan.next;
    b.agents[0].scan.visit = b.tick;
    assert_eq!(b.passive_target(0), None);
    let clock = b.agents[0].scan;
    assert_eq!(clock.pending, 2);
    assert!((1..=3).contains(&(clock.visit - b.tick)));
    assert!(clock.visit < clock.next);
    for tick in b.tick..clock.visit {
        b.tick = tick;
        assert_eq!(b.passive_target(0), None);
        assert_eq!(b.agents[0].scan, clock);
    }
    b.tick = clock.visit;
    let rng = b.scenario_rng.clone();
    assert_eq!(b.passive_target(0), Some(2));
    assert_eq!(b.agents[0].scan.pending, 0);
    assert_eq!(b.agents[0].scan.visit, b.tick + 1);
    assert_eq!(b.scenario_rng, rng);
}

#[test]
fn sub_tick_guard_clamps_after_jitter_and_visits_once_per_tick() {
    let mut b = scene(Some(0));
    let mut expected = b.scenario_rng.clone();
    for _ in 0..20 {
        b.tick = b.agents[0].scan.visit;
        assert!(b.tick < b.agents[0].scan.next);
        let delay = expected.range(0..=2).max(1);
        assert_eq!(b.passive_target(0), None);
        assert_eq!(b.agents[0].scan.visit, b.tick + delay);
        assert_eq!(b.passive_target(0), None);
        assert_eq!(b.scenario_rng, expected);
    }
    b.tick = b.agents[0].scan.next;
    assert_eq!(b.passive_target(0), None);
    assert_eq!(b.agents[0].scan.pending, 2);
}

#[test]
fn guard_visits_do_not_delay_mobile_or_unconfigured_searches() {
    let mut b = scene(Some(90));
    b.tick = b.agents[1].scan.next;
    assert_eq!(b.passive_target(1), Some(1));
    assert_eq!(b.agents[1].scan.pending, 0);

    let mut b = scene(None);
    b.tick = b.agents[0].scan.next;
    assert_eq!(b.passive_target(0), Some(2));
    assert_eq!(b.agents[0].scan.pending, 0);
}

#[test]
fn new_orders_and_lost_targets_clear_the_scheduled_shot() {
    let mut b = scene(Some(1));
    let mut scan = b.agents[0].scan;
    assert_eq!((scan.fire_at, scan.firing_at_id), (0, 0));
    scan.pending = 2;
    scan.fire_at = 48;
    scan.firing_at_id = 2;
    let mut lost = scan;
    scan.ordered();
    assert_eq!((scan.pending, scan.fire_at, scan.firing_at_id), (0, 0, 0));
    lost.lost(47, &mut b.scenario_rng);
    assert_eq!((lost.pending, lost.fire_at, lost.firing_at_id), (0, 0, 0));
    assert_eq!(lost.next, 46);
}

#[test]
fn a_boarding_launch_expires_contacts_before_the_attacker_can_land() {
    for timed in [false, true] {
        for order in [Order::Attack { target: 2 }, Order::Guard { target: 2 }] {
            let mut b = scene(None);
            if !timed {
                b.set_passive_search(0, None);
            }
            b.tick = 25;
            let observer = &mut b.agents[0];
            observer.order = order;
            observer.scan.next = 50;
            observer.scan.fire_at = 28;
            observer.scan.firing_at_id = 2;
            observer.firing_goal = Some((2, 1));
            let mut rng = b.scenario_rng.clone();
            let due = if timed { b.tick + rng.range(4..=8) } else { 50 };
            b.start_boarding(1, 1, false);
            let observer = &b.agents[0];
            assert_eq!(observer.order, Order::Idle);
            assert_eq!(observer.firing_goal, None);
            assert_eq!(observer.scan.next, due);
            assert_eq!(observer.scan.fire_at, 0);
            assert_eq!(observer.scan.firing_at_id, 0);
            b.clear_stale_attack_orders();
            assert_eq!(b.scenario_rng, rng);
        }
    }
}

#[test]
fn only_a_long_remaining_search_interval_is_shortened() {
    for remaining in [0, 4, 10, 11, 20] {
        let mut scan = PassiveScan::new(0);
        let mut rng = ScenarioRng::new(3);
        let mut expected = rng.clone();
        scan.next = 82 + remaining;
        let wait = if remaining > 10 {
            expected.range(4..=8)
        } else {
            remaining
        };
        scan.lost(82, &mut rng);
        assert_eq!(scan.next, 82 + wait);
        assert_eq!(rng, expected);
    }
}

#[test]
fn pending_guard_refreshes_while_waiting_and_loses_target_on_death() {
    let mut b = scene(Some(90));
    b.tick = 1;
    assert_eq!(b.passive_target(0), None);
    b.tick = 46;
    assert_eq!(b.passive_target(0), None);
    b.tick = b.agents[0].scan.next;
    let mut rng = b.scenario_rng.clone();
    let next = b.tick + 27 + rng.range(0..=2);
    assert_eq!(b.passive_target(0), None);
    assert_eq!(b.agents[0].scan.pending, 2);
    assert_eq!(b.agents[0].scan.next, next);
    assert_eq!(b.scenario_rng, rng);
    b.tick = 82;
    b.units[1].hp = 0;
    b.combat_fell(1, 0);
    assert_eq!(b.agents[0].scan.pending, 0);
    assert_eq!(b.agents[0].scan.next, 82 + rng.range(4..=8));
    assert_eq!(b.scenario_rng, rng);
    b.cull_dead();
    assert_eq!(b.scenario_rng, rng, "the cull must not repeat expiry");
    b.tick = b.agents[0].scan.visit;
    assert_eq!(b.passive_target(0), None);
}

#[test]
fn guard_retains_a_valid_target_on_refresh_and_replaces_one_out_of_range() {
    let mut b = scene(None);
    assert!(b.reinforce_exact(
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            kind: KIND_TANK,
            x: 5,
            y: 1,
            hp: 100,
        },
        crate::battle::MOBILITY_LAND
    ));
    b.agents[1].order = Order::Guard { target: 3 };
    b.agents[1].scan.next = 73;
    b.tick = 73;
    let mut rng = b.scenario_rng.clone();
    let next = 73 + 27 + rng.range(0..=2);
    b.visit_mobile_search(1);
    assert_eq!(b.agents[1].order, Order::Guard { target: 3 });
    assert_eq!(b.agents[1].scan.next, next);
    b.visit_mobile_search(1);
    assert_eq!(b.scenario_rng, rng);
    b.units[2].x = 7;
    b.tick = next;
    b.visit_mobile_search(1);
    assert_eq!(b.agents[1].order, Order::Guard { target: 1 });
    assert_eq!(b.agents[1].scan.next, next + 27 + rng.range(0..=2));
    assert_eq!(
        b.scenario_rng, rng,
        "leaving range does not expire an object"
    );
    b.tick = b.agents[1].scan.next;
    b.agents[1].order = Order::Attack { target: 3 };
    b.visit_mobile_search(1);
    assert_eq!(b.agents[1].order, Order::Attack { target: 3 });
    assert_eq!(b.scenario_rng, rng);
}

#[test]
fn attack_visits_survive_redirect_and_use_their_own_mission_rate() {
    let mut b = scene(None);
    assert!(b.configure_motion(2, 65));
    assert!(b.configure_locomotor(2, crate::battle::LocomotorKind::Drive));
    b.set_ground_move_ticks(4);
    b.set_infantry_attack_ticks(8);
    b.set_infantry_guard_ticks(26, 0, 0, 0);
    b.agents[1].ground_guard = None;
    b.agents[1].sleeping = true;
    b.agents[1].order = Order::Attack { target: 1 };
    b.tick = 57;
    let mut expected = b.scenario_rng.clone();
    b.admit_drive_order(1);
    assert!(b.agents[1].ground_guard.is_none());
    b.agents[1].sleeping = false;
    b.agents[1].cooldown = 100;
    b.admit_drive_order(1);
    b.visit_ground_guard(1);
    let due = b.tick + 8 + expected.range(0..=2);
    assert_eq!(b.agents[1].scan.visit, due);
    b.tick += 1;
    b.agents[1].order = Order::AttackGround {
        x: 5,
        y: 1,
        scenery: false,
    };
    b.visit_ground_guard(1);
    assert_eq!(b.scenario_rng, expected);
    b.tick = due;
    b.visit_ground_guard(1);
    assert_eq!(b.agents[1].scan.visit, due + 8 + expected.range(0..=2));
    b.tick += 1;
    b.agents[1].order = Order::Move { x: 6, y: 1 };
    b.visit_ground_guard(1);
    assert_eq!(b.agents[1].scan.visit, b.tick + 4 + expected.range(0..=2));
    assert_eq!(b.scenario_rng, expected);
    assert_eq!(b.agents[1].cooldown, 100);
}

#[test]
fn diagnostic_stamp_observes_pending_visits_and_incomplete_dives() {
    let mut b = scene(None);
    let before = b.sync_stamp();
    let journal = b.save_stamp();
    b.agents[0].scan.visit += 1;
    assert_ne!(before, b.sync_stamp());
    assert_eq!(journal, b.save_stamp());
    b.agents[0].scan.visit -= 1;
    assert_eq!(before, b.sync_stamp());
    b.agents[0].naval.diving = 1;
    assert_ne!(before, b.sync_stamp());
}

#[test]
fn drive_visits_start_on_admission_and_return_to_guard_after_the_stride() {
    let mut b = scene(None);
    assert!(b.configure_motion(2, 65));
    assert!(b.configure_locomotor(2, crate::battle::LocomotorKind::Drive));
    b.scenario_ground_guard(2, 26);
    b.set_ground_move_ticks(14);
    b.agents[1].scan.visit = 81;
    b.tick = 57;
    b.agents[1].order = Order::Attack { target: 1 };
    let mut expected = b.scenario_rng.clone();
    b.visit_ground_guard(1);
    assert_eq!(b.scenario_rng, expected);

    b.tick = 58;
    b.agents[1].order = Order::Move { x: 6, y: 1 };
    b.visit_ground_guard(1);
    let due = 58 + 14 + expected.range(0..=2);
    assert_eq!(b.agents[1].scan.visit, due);
    b.visit_ground_guard(1);
    assert_eq!(b.scenario_rng, expected);
    b.tick = due;
    b.visit_ground_guard(1);
    assert_eq!(b.agents[1].scan.visit, due + 14 + expected.range(0..=2));

    b.tick += 1;
    b.agents[1].order = Order::Idle;
    b.agents[1].move_cooldown = 1;
    b.visit_ground_guard(1);
    b.visit_mobile_search(1);
    assert_eq!(b.passive_target(1), None);
    assert_eq!(b.scenario_rng, expected);

    b.tick += 1;
    b.agents[1].move_cooldown = 0;
    b.visit_ground_guard(1);
    assert_eq!(b.agents[1].scan.visit, b.tick + 26 + expected.range(0..=2));
    assert_eq!(b.scenario_rng, expected);
    b.visit_mobile_search(1);
    assert_eq!(b.agents[1].order, Order::Guard { target: 1 });
}

#[test]
fn clearing_obstructions_and_changing_mobility_do_not_leave_a_move_clock() {
    use crate::battle::{LocomotorKind, MOBILITY_AMPHIBIOUS, maneuvers::Maneuver};
    let mut b = scene(None);
    assert!(b.configure_motion(2, 65));
    assert!(b.configure_locomotor(2, LocomotorKind::Drive));
    b.scenario_ground_guard(2, 26);
    b.set_ground_move_ticks(14);
    b.tick = 64;
    b.agents[1].scan.visit = 84;
    b.agents[1].order = Order::Move { x: 4, y: 1 };
    b.agents[1].maneuver = Maneuver::GuardMove;
    let before = b.scenario_rng.clone();
    b.visit_ground_guard(1);
    assert_eq!(b.agents[1].scan.visit, 84);
    assert_eq!(b.scenario_rng, before);
    b.agents[1].maneuver = Maneuver::None;
    b.visit_ground_guard(1);
    b.agents[1].order = Order::Idle;
    b.agents[1].move_cooldown = 1;
    assert!(b.finishing_drive(1));
    assert!(b.set_mobility(2, MOBILITY_AMPHIBIOUS));
    assert!(!b.finishing_drive(1));
    b.visit_ground_guard(1);
    assert_eq!(b.agents[1].ground_guard, Some(GroundGuard::new(26)));
}

#[test]
fn mobile_guard_keeps_tracking_during_reload_without_chasing_or_shooting() {
    let mut b = scene(None);
    assert!(b.configure_motion(2, 65));
    assert!(b.configure_locomotor(2, crate::battle::LocomotorKind::Drive));
    b.units[0].x = 7;
    b.agents[1].order = Order::Guard { target: 1 };
    b.agents[1].cooldown = 3;
    b.agents[1].scan.next = 1;
    b.tick = 1;
    b.visit_mobile_search(1);
    assert_eq!(b.agents[1].order, Order::Guard { target: 1 });
    b.agents[1].cooldown = 0;
    b.tick = b.agents[1].scan.next - 1;
    b.visit_mobile_search(1);
    b.resolve_movement();
    b.resolve_combat();
    assert_eq!(b.units[1].x, 2);
    assert!(b.shots().is_empty());
    assert_eq!(b.agents[1].order, Order::Guard { target: 1 });
    b.tick += 1;
    b.visit_mobile_search(1);
    assert_eq!(b.agents[1].order, Order::Idle);
}

#[test]
fn mobile_reload_and_tower_visit_share_one_ordered_clock() {
    use crate::battle::{TARGETS_ALL, UnitSpec};
    let mut b = scene(Some(14));
    b.set_campaign(true);
    let gun = UnitSpec {
        max_hp: 300,
        targets: TARGETS_ALL,
        range_256: 5 * 256,
        damage: 1,
        rof: 30,
        speed: 0,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    };
    assert!(b.configure(1, gun));
    assert!(b.configure(2, gun));
    b.seed_scenario(3);
    for _ in 0..276 {
        b.scenario_rng.next_u32();
    }
    b.agents[1].order = Order::Attack { target: 1 };
    b.agents[0].scan.visit = 48;
    b.agents[0].scan.next = 73;
    b.tick = 47;
    b.tick();
    assert!(b.shots().iter().any(|s| s.from == 2));
    assert_eq!(b.agents[1].cooldown, 30);
    assert_eq!(b.agents[0].scan.visit, 64);
}

#[test]
fn accepting_the_contact_precedes_the_first_turret_step() {
    use crate::battle::{Ballistics, TARGETS_ALL, UnitSpec};
    let mut b = scene(Some(14));
    b.set_base_ai(true);
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 300,
            targets: TARGETS_ALL,
            range_256: 5 * 256,
            damage: 1,
            rof: 30,
            speed: 0,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    let mut launcher = Ballistics::default();
    launcher.mount.building = true;
    launcher.mount.voxel = true;
    assert!(b.configure_ballistics(1, launcher, Ballistics::default()));
    assert!(b.configure_turret(1, 360, [true, false], [false; 2]));
    b.agents[1].sleeping = true;
    b.agents[0].scan.pending = 2;
    b.agents[0].scan.visit = 1;
    b.tick();
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
    assert_eq!(b.turret_yaw32(1), Some(0));
    assert!(b.shots().is_empty());
    b.tick();
    assert_ne!(b.turret_yaw32(1), Some(0));
    assert!(b.shots().is_empty());
}

#[test]
fn flight_guard_scans_before_tower_even_if_tower_has_lower_id() {
    use crate::battle::{JumpjetProfile, KIND_INFANTRY, TARGETS_ALL, UnitSpec};
    let mut b = scene(Some(16));
    b.set_campaign(true);
    b.units[1].kind = KIND_INFANTRY;
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 200,
            targets: TARGETS_ALL,
            range_256: 5 * 256,
            damage: 20,
            rof: 30,
            speed: 0,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(b.configure_jumpjet(
        2,
        JumpjetProfile {
            height: 500,
            climb: 500,
            crash: None,
            speed: 0,
            acceleration: 1,
            turn_rate: 5,
            guard_ticks: 26,
            ground_fire_up: 0,
            fire_frames: 0,
            hover_frames: 0,
            balloon_hover: true,
            deploy_to_land: false,
            deploy_frames: 0,
            deploy_frame_ticks: 0,
            hover_attack: true,
            turn_to_fire: false,
            walk_rate: 1,
            idle_rate: 0,
        }
    ));
    b.scenario_jumpjet_guard(2);
    b.agents[0].scan.visit = 80;
    b.agents[1].scan.visit = 54;
    b.agents[1].cooldown = 100;
    b.scenario_rng = ScenarioRng::new(3);
    for _ in 0..274 {
        b.scenario_rng.next_u32();
    }
    b.tick = 45;
    b.tick();
    assert_eq!(b.agents[1].order, Order::Guard { target: 1 });
    assert_eq!(b.agents[1].scan.next, 74);
    assert_eq!(b.agents[0].scan.next, 73);
    assert_eq!(b.agents[0].scan.pending, 2);
}

#[test]
fn ownership_change_drops_contacts_without_cancelling_navigation() {
    for flight in [
        FlightContact::None,
        FlightContact::Queued(2),
        FlightContact::Approach(2),
    ] {
        let mut b = scene(None);
        b.set_campaign(true);
        b.configure_mission_houses(Some(1), []);
        let route = Order::Move { x: 5, y: 2 };
        b.agents[0].order = route;
        if flight == FlightContact::None {
            b.agents[0].scan.opportunity = 2;
        } else {
            b.agents[0].scan.flight = flight;
        }
        b.assign_mission_house(2, 2);
        b.assign_mission_house(2, 2);
        assert!(!b.target_watch_ready, "binding a house is not a takeover");
        assert_eq!(
            b.weapon_order(0) == Order::Guard { target: 2 },
            flight == FlightContact::None
        );
        assert_eq!(b.agents[0].scan.flight, flight);
        b.assign_mission_house(2, 3);
        assert!(b.hostile_contact(0, 1));
        assert_eq!(b.agents[0].order, route);
        assert_eq!(b.weapon_order(0), route);
        assert_eq!(b.agents[0].scan.flight, flight.lost());
    }
}

#[test]
fn second_owner_change_in_a_phase_expires_a_new_reply() {
    let mut b = scene(None);
    b.set_campaign(true);
    b.configure_mission_houses(Some(1), []);
    b.assign_mission_house(2, 2);
    b.assign_mission_house(2, 3);
    assert!(b.target_watch_ready && b.target_watch.is_empty());
    // A hit after the transfer is a valid new reason to fire.
    b.begin_counterattack(0, 2);
    b.assign_mission_house(2, 3);
    assert_eq!(b.agents[0].order, Order::Attack { target: 2 });
    b.assign_mission_house(2, 4);
    assert_eq!(b.agents[0].order, Order::Idle);
}

#[test]
fn casualty_batch_reuses_watchers_and_an_order_rebuilds_them() {
    let mut b = scene(None);
    for (id, side) in [(3, SIDE_PLAYER), (4, SIDE_ENEMY), (5, SIDE_PLAYER)] {
        assert!(b.reinforce_exact(
            Unit {
                id,
                side,
                kind: KIND_TANK,
                x: id as i32,
                y: 1,
                hp: 100,
            },
            crate::battle::MOBILITY_LAND
        ));
    }
    b.agents[0].order = Order::Guard { target: 2 };
    b.agents[2].order = Order::Attack { target: 4 };
    b.agents[4].order = Order::Guard { target: 2 };
    let mut rng = b.scenario_rng.clone();
    b.units[1].hp = 0;
    b.combat_fell(1, 0);
    assert_eq!(b.target_watch, [(2, 1), (2, 5), (4, 3)]);
    assert_eq!(b.agents[0].scan.next, rng.range(4..=8));
    assert_eq!(b.agents[4].scan.next, rng.range(4..=8));
    assert!(b.target_watch_ready);
    b.units[3].hp = 0;
    b.combat_fell(3, 0);
    assert_eq!(b.agents[2].scan.next, rng.range(4..=8));
    assert_eq!(b.target_watch.len(), 3, "reuse the index across kills");
    assert_eq!(b.scenario_rng, rng);
    b.stop(&[1]);
    assert!(!b.target_watch_ready);
}

#[test]
fn map_tower_needs_a_house_and_obeys_its_own_treaties() {
    use crate::battle::{SIDE_NEUTRAL, TARGETS_ALL, UnitSpec};
    for (bound, allied, fires) in [
        (true, false, true),
        (true, true, false),
        (false, false, false),
    ] {
        let mut b = scene(Some(14));
        b.units[0].side = SIDE_NEUTRAL;
        b.set_campaign(true);
        b.configure_mission_houses(Some(1), []);
        b.assign_mission_house(2, 2);
        if bound {
            b.assign_mission_house(1, 3);
        }
        if allied {
            b.set_house_alliance(2, 3, true);
        }
        assert!(b.configure(
            1,
            UnitSpec {
                max_hp: 300,
                targets: TARGETS_ALL,
                range_256: 5 * 256,
                damage: 12,
                rof: 30,
                speed: 0,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        let start = b.units[1].hp;
        for _ in 0..120 {
            b.tick();
        }
        assert_eq!(
            b.units[1].hp < start,
            fires,
            "bound={bound} allied={allied}"
        );
    }
}

#[test]
fn computer_team_search_uses_the_weapon_clock_and_expires_after_one_visit() {
    let mut b = scene(None);
    b.set_campaign(true);
    let route = Order::Move { x: 6, y: 1 };
    b.agents[1].order = route;
    b.agents[1].scan = PassiveScan::new(10);
    b.tick = b.agents[1].scan.next - 1;
    b.script_move_search(SIDE_ENEMY, &[2]);
    b.visit_opportunity(1);
    assert_eq!(b.weapon_order(1), route);
    b.tick += 1;
    b.script_move_search(SIDE_ENEMY, &[2]);
    b.visit_opportunity(1);
    assert_eq!(b.weapon_order(1), Order::Guard { target: 1 });
    assert_eq!(b.agents[1].order, route);
    b.tick = b.agents[1].scan.next;
    let rng = b.scenario_rng.clone();
    b.script_move_search(SIDE_ENEMY, &[2]);
    b.visit_opportunity(1);
    assert_eq!(b.scenario_rng, rng);
    assert_eq!(b.weapon_order(1), Order::Guard { target: 1 });
    b.tick += 1;
    b.visit_opportunity(1);
    assert_eq!(b.weapon_order(1), route);
    b.agents[0].order = route;
    b.script_move_search(SIDE_PLAYER, &[1]);
    assert!(!b.agents[0].scan.team_search);
}

#[test]
fn interceptor_exits_on_the_next_attack_visit_before_rolling_guard() {
    use crate::battle::{MOBILITY_FLY, TARGETS_ALL, UnitSpec};
    for (impact, returning) in [(26, 28), (27, 28), (28, 30)] {
        let mut b = scene(Some(14));
        assert!(b.configure(
            1,
            UnitSpec {
                max_hp: 300,
                targets: TARGETS_ALL,
                range_256: 5 * 256,
                damage: 1,
                rof: 30,
                speed: 0,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        b.agents[1].mobility = MOBILITY_FLY;
        b.agents[1].motion.air_height = 700;
        b.agents[0].scan.pending = 2;
        b.tick = 16;
        assert_eq!(b.passive_target(0), Some(2));
        assert!(b.agents[0].scan.intercepting);
        b.agents[0].order = Order::Guard { target: 2 };
        b.agents[0].scan.note_interceptor_release(21);
        b.agents[0].scan.next = 24;
        b.tick = impact;
        b.units[1].hp = 0;
        b.expire_combat_target(2);
        assert_eq!(b.agents[0].scan.visit, returning);
        let mut expected = b.scenario_rng.clone();
        b.tick = returning - 1;
        assert_eq!(b.passive_target(0), None);
        assert_eq!(b.scenario_rng, expected);
        b.tick = returning;
        assert_eq!(b.passive_target(0), None);
        assert_eq!(b.agents[0].scan.visit, returning + 1);
        assert_eq!(
            b.agents[0].scan.next,
            returning + 27 + expected.range(0..=2)
        );
        assert_eq!(b.scenario_rng, expected);
        b.tick += 1;
        assert_eq!(b.passive_target(0), None);
        assert_eq!(b.agents[0].scan.visit, b.tick + 14 + expected.range(0..=2));
        assert_eq!(b.scenario_rng, expected);
    }
}

#[test]
fn interceptor_clock_is_synced_and_does_not_survive_an_order_or_ground_attack() {
    let mut b = scene(Some(14));
    b.agents[0].scan.pending = 2;
    b.tick = 16;
    assert_eq!(b.passive_target(0), Some(2));
    assert!(!b.agents[0].scan.intercepting);
    b.agents[0].scan.note_interceptor_release(21);
    assert_eq!(b.agents[0].scan.visit, 17);
    let before = b.sync_stamp();
    b.agents[0].scan.intercepting = true;
    assert_ne!(before, b.sync_stamp());
    b.agents[0].scan.ordered();
    assert_eq!(before, b.sync_stamp());
}

#[test]
fn free_crew_follow_earlier_guards_but_do_not_defer_orders_or_contacts() {
    let mut b = foot_attack(false);
    b.set_campaign(true);
    b.agents[0].scan = PassiveScan::new(b.tick);
    b.agents[0].order = Order::Idle;
    b.activate_survivor(1, 26);
    b.configure_survivor_idle(1, 0, false, false);
    assert!(b.foot_sentry(0));
    b.agents[0].activation = 2;
    b.agents[1].activation = 1;
    b.agents[0].scan.next = b.tick;
    assert!(b.schedule_crew_guard(0));
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
    assert!(b.building_visits.is_empty());
    b.agents[0].scan.visit = b.tick;
    b.agents[0].scan.next = b.tick + 1;
    b.agents[0].order = Order::Move { x: 2, y: 1 };
    assert!(!b.schedule_crew_guard(0));
    b.agents[0].order = Order::Idle;
    let before = b.scenario_rng.clone();
    assert!(b.schedule_crew_guard(0));
    b.units[1].kind = KIND_BASE;
    b.building_visits.push(2);
    b.order_building_fires();
    assert_eq!(b.building_visits, [2, 1]);
    assert_eq!(b.scenario_rng, before);
    b.visit_building_guards();
    assert!(b.agents[0].scan.visit > b.tick);
    assert!(b.building_visits.is_empty());
    b.agents[0].scan.crew = false;
    b.agents[0].scan.visit = b.tick;
    assert!(!b.schedule_crew_guard(0));
}

#[test]
fn ordered_crew_timer_does_not_repeat_the_search_after_movement() {
    let mut b = foot_attack(false);
    b.set_campaign(true);
    b.agents[0].scan = PassiveScan::new(b.tick);
    b.agents[0].order = Order::Idle;
    b.activate_survivor(1, 26);
    b.configure_survivor_idle(1, 0, false, false);
    b.agents[0].scan.next = b.tick;
    b.units[1].x = 7;
    assert!(b.schedule_crew_guard(0));
    assert_eq!(b.building_visits, [1]);
    b.units[1].x = 3;
    b.visit_building_guards();
    assert_eq!(b.agents[0].order, Order::Idle);
    assert!(b.agents[0].scan.next > b.tick);
}

#[test]
fn crew_search_starts_on_activation_and_waits_for_a_free_order() {
    let mut b = foot_attack(false);
    b.tick = 120;
    b.agents[0].scan = PassiveScan::new(b.tick);
    b.agents[0].order = Order::Idle;
    let deadline = b.tick + INITIAL_DELAY;
    // Normal insertions still enter on the next object pass.
    assert_eq!(b.agents[0].scan.next, deadline + 1);
    b.activate_survivor(1, 26);
    assert_eq!(b.agents[0].scan.visit, b.tick);
    assert_eq!(b.agents[0].scan.next, deadline);
    let before = b.scenario_rng.clone();
    b.tick = deadline - 1;
    b.visit_mobile_search(0);
    assert_eq!(b.scenario_rng, before);
    b.tick = deadline;
    b.agents[0].order = Order::Move { x: 2, y: 1 };
    b.visit_mobile_search(0);
    assert_eq!(b.scenario_rng, before);
    b.agents[0].order = Order::Idle;
    b.visit_mobile_search(0);
    assert_ne!(b.scenario_rng, before);
    assert!(b.agents[0].scan.next > b.tick);
    let after = b.scenario_rng.clone();
    b.visit_mobile_search(0);
    assert_eq!(b.scenario_rng, after);
}

#[test]
fn interceptor_checks_supply_on_attack_visits_and_keeps_its_search_deadline() {
    for (needs_supply, online) in [(true, false), (false, false), (true, true)] {
        let mut b = scene(Some(14));
        b.agents[0].special.powered = needs_supply;
        b.set_control_power(online);
        let order = Order::Guard { target: 2 };
        b.agents[0].order = order;
        b.agents[0].scan.intercepting = true;
        b.agents[0].scan.visit = 26;
        b.agents[0].scan.next = 59;
        let expected = b.scenario_rng.clone();
        b.tick = 39;
        b.check_interceptor_supply(0);
        assert_eq!(b.agents[0].order, order);
        b.tick = 40;
        b.check_interceptor_supply(0);
        if needs_supply && !online {
            assert_eq!(b.agents[0].order, Order::Idle);
            assert_eq!(b.agents[0].scan.visit, 41);
            b.expire_combat_target(2);
            assert!(!b.agents[0].scan.intercepting);
        } else {
            assert_eq!(b.agents[0].order, order);
        }
        assert_eq!(b.agents[0].scan.next, 59);
        assert_eq!(b.scenario_rng, expected);
    }
}

#[test]
fn distributed_guard_shots_release_the_contact_but_keep_the_search_clock() {
    let mut b = scene(None);
    b.units[0].kind = KIND_TANK;
    let guard = Order::Guard { target: 2 };
    let attack = Order::Attack { target: 2 };
    b.agents[0].order = guard;
    b.finish_distributed_shot(0, 2);
    assert_eq!(b.agents[0].order, guard);
    b.agents[0].distribution = Some(Default::default());
    b.agents[0].scan.next = 125;
    b.finish_distributed_shot(0, 2);
    assert_eq!(b.agents[0].scan.next, 125);
    assert_eq!(b.agents[0].order, Order::Idle);
    let cycle = b.agents[0].distribution.as_mut().unwrap();
    cycle.record(4);
    cycle.record(3);
    assert!(cycle.visited(4));
    assert!(cycle.visited(2));
    cycle.finish_scan(false);
    assert!(!cycle.visited(3));
    assert!(cycle.visited(2));
    cycle.finish_scan(true);
    assert!(!cycle.visited(2));
    b.agents[0].order = attack;
    b.finish_distributed_shot(0, 2);
    assert_eq!(b.agents[0].order, attack);
}

#[test]
fn guard_sleep_respects_early_contacts_and_building_visits() {
    let mut scan = PassiveScan::new(0);
    scan.next = 17;
    scan.visit = 8;
    assert!(scan.waiting_for_guard(7, true));
    assert!(!scan.waiting_for_guard(8, true));
    assert!(scan.waiting_for_guard(16, false));
    assert!(!scan.waiting_for_guard(17, false));
    scan.pending = 3;
    assert!(scan.waiting_for_guard(7, false));
    assert!(!scan.waiting_for_guard(8, false));
    scan.pending = 0;
    scan.intercepting = true;
    assert!(!scan.waiting_for_guard(8, false));
    scan.retarget(5);
    assert!(!scan.waiting_for_guard(5, false));
}

#[test]
fn idle_dispatch_preserves_independent_search_and_guard_wakeups() {
    let mut b = scene(None);
    b.seed_scenario(3);
    b.prepare_targeting_index();
    let mut expected = b.scenario_rng.clone();
    // Neither a building nor an unassigned mobile owns a mobile search.
    b.tick = 10;
    for i in [0, 1] {
        b.agents[i].scan.next = b.tick;
        let before = b.agents[i].scan;
        b.visit_mobile_mission(i, &|_, _, _| true);
        assert_eq!(b.agents[i].scan, before);
        assert_eq!(b.scenario_rng, expected);
    }
    b.scenario_ground_guard(2, 26);
    b.agents[1].scan.visit = 21;
    b.agents[1].scan.next = 14;
    b.tick = 13;
    b.visit_mobile_mission(1, &|_, _, _| true);
    assert_eq!(b.agents[1].order, Order::Idle);
    assert_eq!(b.scenario_rng, expected);
    b.tick = 14;
    b.visit_mobile_mission(1, &|_, _, _| true);
    let next = 14 + 27 + expected.range(0..=2);
    assert_eq!(b.agents[1].order, Order::Guard { target: 1 });
    assert_eq!(b.agents[1].scan.next, next);
    assert_eq!(b.agents[1].scan.visit, 21);
    assert_eq!(b.scenario_rng, expected);
    b.tick = 21;
    b.visit_mobile_mission(1, &|_, _, _| true);
    assert_eq!(b.agents[1].scan.visit, 21 + 26 + expected.range(0..=2));
    assert_eq!(b.agents[1].scan.next, next);
    assert_eq!(b.scenario_rng, expected);
}

#[test]
fn guard_arrival_and_response_cleanup_do_not_wait_for_a_timer() {
    use crate::battle::maneuvers::Maneuver;
    let mut b = foot_attack(true);
    let a = &mut b.agents[0];
    a.scan = PassiveScan::new(b.tick);
    a.scan.visit = 120;
    a.ground_guard = Some(GroundGuard {
        watch: Watch::Posted((6, 1)),
        ..GroundGuard::new(26)
    });
    a.order = Order::Idle;
    a.maneuver = Maneuver::None;
    a.motion.walk_arrival = b.tick;
    let expected = b.scenario_rng.clone();
    b.visit_ground_guard(0);
    assert_eq!(b.agents[0].order, Order::Move { x: 6, y: 1 });
    assert_eq!(b.agents[0].maneuver, Maneuver::GuardMove);
    assert_eq!(b.agents[0].scan.visit, 120);
    assert_eq!(b.scenario_rng, expected);

    b.scenario_ground_guard(2, 26);
    b.agents[1].scan.visit = 120;
    b.agents[1].scan.drive_response = true;
    b.visit_ground_guard(1);
    assert!(!b.agents[1].scan.drive_response);
    assert_eq!(b.agents[1].scan.visit, 120);
    assert_eq!(b.scenario_rng, expected);
}
