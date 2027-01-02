use super::*;
use crate::battle::{CombatDamage, SIDE_ENEMY, SIDE_PLAYER, Unit, UnitAbilityBind, VeteranLevel};
use alloc::vec;

fn sentry(side: u8) -> Battle {
    let mut b = Battle::new(
        8,
        8,
        vec![
            Unit {
                id: 1,
                side,
                kind: KIND_TANK,
                x: 4,
                y: 4,
                hp: 100,
            },
            Unit {
                id: 2,
                side: if side == SIDE_ENEMY {
                    SIDE_PLAYER
                } else {
                    SIDE_ENEMY
                },
                kind: KIND_TANK,
                x: 1,
                y: 1,
                hp: 100,
            },
        ],
        vec![false; 64],
    );
    b.scenario_ground_guard(1, 26);
    b.tick = 6;
    b
}

fn engineer_pair() -> Battle {
    use crate::battle::UnitSpec;
    let infantry = |id, x| Unit {
        id,
        x,
        y: 4,
        hp: 75,
        kind: KIND_INFANTRY,
        side: SIDE_ENEMY,
    };
    let mut b = Battle::new(
        9,
        9,
        vec![infantry(1, 4), infantry(2, 4), infantry(3, 5)],
        vec![false; 81],
    );
    b.set_campaign(true);
    b.set_combat_damage(CombatDamage::default());
    for id in 1..=2 {
        assert!(b.configure(
            id,
            UnitSpec {
                max_hp: 75,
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
        assert!(b.configure_locomotor(id, LocomotorKind::Foot));
        assert!(b.configure_motion(id, 100));
        b.scenario_ground_guard(id, 26);
        b.agents[id as usize - 1].special.engineer = true;
    }
    b.seed_infantry_spots(&[(1, 2), (2, 3)]);
    b
}

#[test]
fn simultaneous_puffs_hit_bodies_while_scatter_reserves_distinct_steps() {
    for (tick, second) in [(82, (5, 3)), (99, (3, 3))] {
        let mut b = engineer_pair();
        b.tick = tick;
        let before = [b.surface_position_at(0), b.surface_position_at(1)];
        assert!(b.field_spawn_gas(4, 4, 3, 5, 1, 1));
        b.tick_field();
        assert_eq!((b.units[0].hp, b.units[1].hp, b.units[2].hp), (60, 60, 75));
        assert_eq!((b.units[1].x, b.units[1].y), second);
        assert_eq!((b.units[0].x, b.units[0].y), (4, 5));
        for (i, pose) in before.into_iter().enumerate() {
            assert_eq!(b.surface_position_at(i), pose);
            assert!(b.agents[i].move_cooldown > 0);
            assert!(b.agents[i].hunting);
            assert_eq!(b.agents[i].scan.visit, tick + 1);
        }
        // A pulse over the reserved spot cannot hit the departing body.
        assert!(b.field_spawn_gas(second.0, second.1, 1, 5, 1, 1));
        b.tick += 1;
        b.tick_cooldowns();
        b.tick_field();
        assert_eq!(b.units[1].hp, 60);
        assert_ne!(b.surface_position_at(1), before[1]);
    }
}

#[test]
fn engineer_hunt_admission_is_independent_of_scatter_and_damage_source() {
    for source in [0, 3] {
        let mut b = engineer_pair();
        b.set_combat_damage(CombatDamage {
            mission_responses: crate::battle::MissionResponses::default().with(
                crate::battle::RecruitMission::Guard,
                false,
                true,
            ),
            ..Default::default()
        });
        b.tick = 7;
        b.agents[1].order = Order::Move { x: 1, y: 1 };
        b.scatter_on_wound(0, source, SIDE_ENEMY);
        b.scatter_on_wound(1, source, SIDE_ENEMY);
        assert!(b.agents[0].hunting);
        assert_eq!(b.agents[0].scan.visit, 8);
        assert_eq!(b.agents[0].move_cooldown, 0);
        assert!(!b.agents[1].hunting);
        assert_eq!(b.agents[1].order, Order::Move { x: 1, y: 1 });
        b.agents[1].order = Order::Idle;
        b.units[1].side = SIDE_PLAYER;
        b.scatter_on_wound(1, source, SIDE_ENEMY);
        assert!(!b.agents[1].hunting);
    }
}

#[test]
fn damage_scatter_retaliation_precedes_evasion_and_retains_guard() {
    let mut b = sentry(SIDE_ENEMY);
    let before = b.scenario_rng.clone();
    b.scatter_on_wound(0, 2, SIDE_PLAYER);
    assert_eq!(b.agents[0].order, Order::Idle);
    b.set_combat_damage(CombatDamage {
        mission_responses: crate::battle::MissionResponses::default().with(
            crate::battle::RecruitMission::Guard,
            true,
            false,
        ),
        ..Default::default()
    });
    b.scatter_on_wound(0, 2, SIDE_PLAYER);
    assert_eq!(b.agents[0].order, Order::Move { x: 5, y: 5 });
    assert_eq!(b.agents[0].maneuver, Maneuver::GuardMove);
    assert_eq!(b.retaliation_source(0, 2, SIDE_PLAYER), None);
    b.tick += 1;
    b.scatter_on_wound(0, 2, SIDE_PLAYER);
    assert_eq!(b.agents[0].order, Order::Move { x: 5, y: 5 });
    assert_eq!(b.scenario_rng, before);
}

#[test]
fn a_unit_of_a_person_answers_only_what_it_reaches_or_sees() {
    use crate::battle::{SearchTraits, UnitSpec};
    // The attacker stands three cells away on both axes, 4.24 cells in all.
    for (side, sight, range, answers) in [
        (SIDE_PLAYER, Some(4), 1, true),
        (SIDE_PLAYER, Some(3), 1, false),
        (SIDE_PLAYER, Some(3), 5, true),
        (SIDE_PLAYER, None, 1, true),
        (SIDE_ENEMY, Some(3), 1, true),
    ] {
        for campaign in [false, true] {
            let mut b = sentry(side);
            b.set_campaign(campaign);
            assert!(b.configure(
                1,
                UnitSpec {
                    max_hp: 100,
                    targets: crate::battle::TARGETS_ALL,
                    range_256: range * 256,
                    damage: 10,
                    rof: 30,
                    speed: 6,
                    armor: 0,
                    verses: [1000; 11],
                    secondary: None,
                }
            ));
            assert!(b.configure_search(
                1,
                SearchTraits {
                    sight,
                    ..Default::default()
                }
            ));
            assert_eq!(
                b.retaliation_source(0, 2, 1 - side).is_some(),
                answers,
                "{side} {sight:?} {range} {campaign}"
            );
        }
    }
}

fn drive_sentry() -> Battle {
    let mut b = sentry(SIDE_ENEMY);
    b.set_campaign(true);
    b.set_ground_move_ticks(9);
    b.set_infantry_attack_ticks(14);
    assert!(b.configure_locomotor(1, LocomotorKind::Drive));
    assert!(b.configure_motion(1, 65));
    b.visit_mobile_mission(0, &|_, _, _| true);
    b.tick += 1;
    b
}

fn irradiated_sentry() -> Battle {
    let mut b = drive_sentry();
    b.set_passive_search(28, None);
    b.set_radiation_rules(crate::battle::RadiationRules {
        application_delay: 16,
        level_delay: 90,
        level_factor: 10,
        ..Default::default()
    });
    b.tick = 56;
    b.tick_radiation(56);
    assert!(b.create_rad_site(4, 4, 500, 1));
    b
}

#[test]
fn empty_attack_holds_until_its_visit_then_guard_can_scatter_on_a_dose() {
    let mut b = irradiated_sentry();
    b.agents[0].scan.visit = 107;
    b.begin_counterattack(0, 2);
    b.expire_combat_target(2);
    for tick in 57..=113 {
        b.tick = tick;
        b.tick_radiation(tick);
        b.visit_foot_attack_mission(0);
        if tick < 113 {
            assert_eq!(b.agents[0].order, Order::Idle, "step {tick}");
        }
    }
    assert_eq!(b.units[0].hp, 80);
    assert_eq!(b.agents[0].order, Order::Move { x: 3, y: 3 });
    assert_eq!(b.agents[0].maneuver, Maneuver::GuardMove);
}

#[test]
fn dose_cannot_replace_a_contact_or_an_explicit_destination() {
    let mut b = irradiated_sentry();
    b.agents[0].order = Order::Guard { target: 2 };
    b.tick = 65;
    b.tick_radiation(65);
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
    b.expire_combat_target(2);
    b.tick = 81;
    b.tick_radiation(81);
    assert_eq!(b.agents[0].order, Order::Move { x: 3, y: 3 });
    b.agents[0].order = Order::Move { x: 6, y: 5 };
    b.agents[0].maneuver = Maneuver::None;
    b.tick = 97;
    b.tick_radiation(97);
    assert_eq!(b.agents[0].order, Order::Move { x: 6, y: 5 });
    assert_eq!(b.units[0].hp, 85);
}

fn hit_sentry(b: &mut Battle) {
    let hp = b.units[0].hp;
    let index = b.shot_buf.len();
    b.collect_shot(1, 1, 4, 4);
    assert!(b.fire_shot(index, 1, 0));
    assert!(b.units[0].hp < hp && b.units[0].hp > 0);
}

#[test]
fn drive_reply_inherits_guard_then_visits_attack_independently_of_reloading() {
    let mut b = drive_sentry();
    let mut due = b.agents[0].scan.visit;
    assert!(due > b.tick);
    b.agents[0].cooldown = 80;
    for _ in 0..2 {
        hit_sentry(&mut b);
        assert_eq!(b.agents[0].order, Order::Attack { target: 2 });
        let mut expected = b.scenario_rng.clone();
        b.visit_mobile_mission(0, &|_, _, _| true);
        assert_eq!(b.agents[0].scan.visit, due);
        assert_eq!(b.scenario_rng, expected);
        b.tick = due;
        b.visit_mobile_mission(0, &|_, _, _| true);
        due += 14 + expected.range(0..=2);
        b.visit_mobile_mission(0, &|_, _, _| true);
        assert_eq!(b.agents[0].scan.visit, due);
        assert_eq!(b.scenario_rng, expected);
        b.tick += 1;
    }
}

#[test]
fn held_reply_keeps_guard_and_an_explicit_route_replaces_the_reply_clock() {
    let mut b = drive_sentry();
    b.agents[0].maneuver = Maneuver::Hold;
    hit_sentry(&mut b);
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
    b.agents[0].cooldown = 19;
    b.tick = b.agents[0].scan.visit;
    let before = b.scenario_rng.clone();
    b.visit_mobile_mission(0, &|_, _, _| true);
    assert_eq!(b.agents[0].scan.visit, b.tick + 19);
    assert_eq!(b.scenario_rng, before);

    let mut b = drive_sentry();
    hit_sentry(&mut b);
    assert_eq!(b.agents[0].order, Order::Attack { target: 2 });
    b.agents[0].order = Order::Move { x: 6, y: 4 };
    let mut expected = b.scenario_rng.clone();
    b.visit_mobile_mission(0, &|_, _, _| true);
    assert_eq!(b.agents[0].scan.visit, b.tick + 9 + expected.range(0..=2));
    assert_eq!(b.scenario_rng, expected);
}

#[test]
fn friendly_hit_scatters_an_idle_miner_only_without_a_live_firing_contact() {
    let tank = |id, side, x| Unit {
        id,
        side,
        kind: KIND_TANK,
        x,
        y: 4,
        hp: 100,
    };
    for (acquire, alive, scatter) in [
        (false, true, true),
        (true, true, false),
        (true, false, true),
    ] {
        let mut b = Battle::new(
            8,
            8,
            vec![
                tank(1, SIDE_ENEMY, 4),
                tank(2, SIDE_ENEMY, 2),
                tank(3, SIDE_PLAYER, 3),
            ],
            vec![false; 64],
        );
        b.set_worker(1, true);
        b.scenario_ground_guard(1, 26);
        b.set_passive_search(27, None);
        assert!(b.configure_abilities(
            1,
            UnitAbilityBind {
                opportunity_fire: true,
                ..Default::default()
            }
        ));
        b.tick = 94;
        if acquire {
            b.visit_opportunity(0);
            assert_eq!(b.weapon_order(0), Order::Guard { target: 3 });
        }
        if !alive {
            // Damage can invalidate a target before the next search.
            b.units[2].hp = 0;
        }
        b.agents[0].cooldown = 12;
        assert_eq!(b.agents[0].order, Order::Idle);
        let before = b.scenario_rng.clone();
        b.scatter_on_wound(0, 2, SIDE_ENEMY);
        assert_eq!(b.agents[0].maneuver == Maneuver::GuardMove, scatter);
        assert_eq!(matches!(b.agents[0].order, Order::Move { .. }), scatter);
        assert_eq!(b.scenario_rng, before);
    }
}

#[test]
fn damage_scatter_uses_the_receivers_house_and_current_detection() {
    use crate::battle::DisguiseKind;
    let mut b = sentry(SIDE_ENEMY);
    b.set_campaign(true);
    b.assign_mission_house(1, 10);
    b.assign_mission_house(2, 20);
    b.configure_mission_houses(Some(20), [(10, 20)]);
    assert_eq!(b.retaliation_source(0, 2, SIDE_PLAYER), None);
    b.configure_mission_houses(Some(20), [(20, 10)]);
    assert_eq!(b.retaliation_source(0, 2, SIDE_PLAYER), Some(1));
    assert!(b.configure_abilities(
        2,
        UnitAbilityBind {
            can_disguise: true,
            disguise_when_still: true,
            ..Default::default()
        }
    ));
    assert!(b.abilities_disguise_as(2, DisguiseKind::Terrain, 1));
    // The shooter still recognizes house 10 as a friend, so its disguise
    // cannot fool the receiver until that declaration is withdrawn.
    assert_eq!(b.retaliation_source(0, 2, SIDE_PLAYER), Some(1));
    b.configure_mission_houses(Some(20), []);
    assert_eq!(b.retaliation_source(0, 2, SIDE_PLAYER), None);
    b.scatter_on_wound(0, 2, SIDE_PLAYER);
    assert_eq!(b.agents[0].maneuver, Maneuver::GuardMove);
}

#[test]
fn damage_scatter_observes_owner_rank_and_mission() {
    for (human, promoted, player_scatter, guard_scatter, moves) in [
        (false, false, false, true, true),
        (false, false, false, false, false),
        (true, false, false, true, false),
        (true, true, false, true, true),
        (true, false, true, true, true),
        (true, true, true, false, false),
    ] {
        let side = if human { SIDE_PLAYER } else { SIDE_ENEMY };
        let mut b = sentry(side);
        b.set_combat_damage(CombatDamage {
            player_scatter,
            mission_responses: crate::battle::MissionResponses::default().with(
                crate::battle::RecruitMission::Guard,
                guard_scatter,
                true,
            ),
            ..Default::default()
        });
        assert!(b.configure_abilities(
            1,
            UnitAbilityBind {
                no_retaliation: true,
                veteran_bits: ability_bits::SCATTER,
                initial_level: if promoted {
                    VeteranLevel::Veteran
                } else {
                    VeteranLevel::None
                },
                ..Default::default()
            }
        ));
        b.scatter_on_wound(0, 2, 1 - side);
        assert_eq!(matches!(b.agents[0].order, Order::Move { .. }), moves);
    }
}

#[test]
fn damaged_unarmed_campaign_vehicle_checks_live_house_control() {
    use crate::battle::{SIDE_ALLY, SIDE_NEUTRAL, UnitSpec};

    // Compare active, human-commandable and passive houses without changing
    // the guard order or the player-relative side of the allied vehicle.
    for (side, owner, granted, passive, moves) in [
        (SIDE_ALLY, Some(20), false, false, true),
        (SIDE_ALLY, Some(20), true, false, false),
        (SIDE_ALLY, Some(20), false, true, true),
        (SIDE_ALLY, Some(20), true, true, false),
        (SIDE_ALLY, Some(10), false, false, false),
        (SIDE_ALLY, None, false, false, false),
        (SIDE_PLAYER, Some(10), false, false, false),
        (SIDE_ENEMY, Some(30), false, false, true),
        (SIDE_ENEMY, Some(30), false, true, true),
        (SIDE_ENEMY, Some(30), true, false, false),
        (SIDE_NEUTRAL, Some(40), false, true, true),
        (SIDE_NEUTRAL, None, false, false, false),
    ] {
        let mut b = sentry(side);
        b.set_campaign(true);
        b.configure_mission_houses(Some(10), [(10, 20), (20, 10)]);
        if let Some(owner) = owner {
            b.assign_mission_house(1, owner);
            b.set_mission_controlled_houses(granted.then_some(owner));
            b.configure_mission_sight(false, passive.then_some(owner));
        }
        b.assign_mission_house(2, if side == SIDE_ENEMY { 10 } else { 30 });
        b.set_combat_damage(CombatDamage {
            player_scatter: false,
            ..Default::default()
        });
        assert!(b.configure(
            1,
            UnitSpec {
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
        assert!(b.configure_locomotor(1, LocomotorKind::Drive));
        assert!(b.configure_motion(1, 65));
        b.scenario_ground_guard(1, 26);
        assert!(!b.has_weapon(0));
        // Resolve a normal weapon hit, including HP loss and scatter admission.
        hit_sentry(&mut b);
        assert_eq!(
            matches!(b.agents[0].order, Order::Move { .. }),
            moves,
            "side={side} owner={owner:?} granted={granted} passive={passive}"
        );
        assert_eq!(b.agents[0].maneuver == Maneuver::GuardMove, moves);
        if moves {
            // Suppress further fire while the vehicle travels.
            b.agents[1].sleeping = true;
            assert!((0..26).any(|_| {
                b.tick();
                (b.units[0].x, b.units[0].y) != (4, 4)
            }));
        }
    }
}

#[test]
fn allied_guards_use_current_authority_without_losing_counterfire() {
    use crate::battle::{SIDE_ALLY, TARGETS_AIR, TARGETS_GROUND, UnitSpec};

    for targets in [TARGETS_GROUND, TARGETS_AIR] {
        let mut b = sentry(SIDE_ALLY);
        b.set_campaign(true);
        b.configure_mission_houses(Some(10), [(10, 20), (20, 10)]);
        b.assign_mission_house(1, 20);
        b.assign_mission_house(2, 30);
        assert!(b.configure(
            1,
            UnitSpec {
                max_hp: 100,
                targets,
                range_256: 5 * 256,
                damage: 10,
                rof: 30,
                speed: 4,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        assert!(b.has_weapon(0));
        if targets == TARGETS_GROUND {
            hit_sentry(&mut b);
            assert_eq!(b.agents[0].order, Order::Attack { target: 2 });
        } else {
            // A weapon that cannot answer the hit should not prevent evasion.
            b.set_mission_controlled_houses([20]);
            hit_sentry(&mut b);
            assert_eq!(b.agents[0].order, Order::Idle);
            b.set_mission_controlled_houses([]);
            hit_sentry(&mut b);
            assert_eq!(b.agents[0].maneuver, Maneuver::GuardMove);
        }
    }
}

#[test]
fn allied_infantry_recheck_house_command_before_scatter_and_hunt() {
    use crate::battle::SIDE_ALLY;

    let mut b = engineer_pair();
    b.configure_mission_houses(Some(10), [(10, 20), (20, 10), (10, 21), (21, 10)]);
    b.units[0].side = SIDE_ALLY;
    b.assign_mission_house(1, 20);
    b.set_mission_controlled_houses([20]);
    b.tick = 7;
    let rng = b.scenario_rng.clone();
    b.scatter_on_wound(0, 0, SIDE_ENEMY);
    assert_eq!(b.agents[0].order, Order::Idle);
    assert!(!b.agents[0].hunting);
    assert_eq!(b.scenario_rng, rng);

    // A house transfer within one tactical side changes the reaction.
    b.assign_mission_house(1, 21);
    b.scatter_on_wound(0, 0, SIDE_ENEMY);
    assert!(b.agents[0].move_cooldown > 0);
    assert!(b.agents[0].hunting);
    assert_eq!(b.agents[0].scan.visit, 8);
}

fn unarmed_sentry(side: u8) -> Battle {
    let mut b = sentry(side);
    b.set_campaign(true);
    b.configure_mission_houses(Some(10), [(10, 20), (20, 10)]);
    b.assign_mission_house(
        1,
        if side == crate::battle::SIDE_ALLY {
            20
        } else {
            30
        },
    );
    assert!(b.configure(
        1,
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
    b
}

#[test]
fn sticky_ends_only_when_a_sentry_accepts_the_counterattack() {
    use crate::battle::{TARGETS_GROUND, UnitSpec};
    for (armed, airborne, permitted, leaves) in [
        (true, false, true, true),
        (true, true, true, false),
        (false, false, true, false),
        (true, false, false, false),
    ] {
        let mut b = drive_sentry();
        b.set_passive_search(28, None);
        assert!(b.configure(
            1,
            UnitSpec {
                max_hp: 100,
                targets: if armed { TARGETS_GROUND } else { 0 },
                range_256: 5 * 256,
                damage: if armed { 10 } else { 0 },
                rof: 30,
                speed: 6,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        if airborne {
            assert!(b.set_mobility(2, MOBILITY_FLY));
        }
        b.set_combat_damage(CombatDamage {
            mission_responses: MissionResponses::default().with(
                RecruitMission::Sticky,
                false,
                permitted,
            ),
            ..Default::default()
        });
        b.scenario_sticky(1);
        let due = b.agents[0].scan.visit;
        hit_sentry(&mut b);
        assert_eq!(b.is_sticky_watch(0), !leaves);
        assert_eq!(b.agents[0].scan.visit, due);
        if leaves {
            assert_eq!(b.agents[0].order, Order::Attack { target: 2 });
            // The shooter clears the ground layer during the reply.
            assert!(b.set_mobility(2, MOBILITY_FLY));
            b.expire_combat_target(2);
            b.tick = due;
            b.visit_foot_attack_mission(0);
            b.tick += 1;
            b.visit_foot_attack_mission(0);
        }
        assert_eq!(b.agents[0].order, Order::Idle);
        b.scatter_on_wound(0, 2, SIDE_PLAYER);
        assert_eq!(b.agents[0].maneuver == Maneuver::GuardMove, leaves);
    }
}

#[test]
fn a_player_building_needs_no_permission_to_return_fire_on_guard() {
    let mut b = sentry(SIDE_PLAYER);
    b.units[0].kind = KIND_BASE;
    assert!(b.reserve_structure(1, 1, 1));
    for enabled in [false, true] {
        b.set_combat_damage(CombatDamage {
            player_return_fire: enabled,
            ..Default::default()
        });
        assert_eq!(b.retaliation_source(0, 2, SIDE_ENEMY), Some(1));
    }
}

#[test]
fn vehicles_keep_sticky_posts_even_when_infantry_may_scatter() {
    let mut b = unarmed_sentry(SIDE_ENEMY);
    b.scenario_sticky(1);
    b.scatter_on_wound(0, 0, 0);
    assert_eq!(b.agents[0].order, Order::Idle);
    let mut b = engineer_pair();
    b.scenario_sticky(1);
    b.scatter_on_wound(0, 0, 0);
    assert!(b.agents[0].move_cooldown > 0);
    assert!(!b.agents[0].hunting);
}

#[test]
fn wounded_sentries_observe_their_current_mission_not_the_previous_watch() {
    use crate::battle::SIDE_ALLY;
    for side in [SIDE_ALLY, SIDE_ENEMY] {
        let mut b = unarmed_sentry(side);
        b.set_combat_damage(CombatDamage {
            mission_responses: MissionResponses::default()
                .with(RecruitMission::Sticky, false, false)
                .with(RecruitMission::AreaGuard, false, true),
            ..Default::default()
        });
        b.scenario_sticky(1);
        assert_eq!(b.retaliation_source(0, 2, b.units[1].side), None);
        b.scatter_on_wound(0, 0, 0);
        assert_eq!(b.agents[0].order, Order::Idle);
        b.scenario_area_guard(1);
        b.scatter_on_wound(0, 0, 0);
        assert_eq!(b.agents[0].order, Order::Idle);
        b.script_assign(side, &[1], 6);
        assert!(b.is_sticky_watch(0));
        b.script_assign(side, &[1], 5);
        assert!(!b.is_sticky_watch(0));
        b.scatter_on_wound(0, 0, 0);
        assert!(matches!(b.agents[0].order, Order::Move { .. }));
    }
}

#[test]
fn only_guarding_engineers_leave_their_post_to_hunt() {
    let mut b = engineer_pair();
    b.set_combat_damage(CombatDamage {
        mission_responses: MissionResponses::default()
            .with(RecruitMission::Sticky, false, true)
            .with(RecruitMission::AreaGuard, false, true),
        ..Default::default()
    });
    b.script_assign(SIDE_ENEMY, &[1], 6);
    b.scenario_area_guard(2);
    b.scatter_on_wound(0, 0, 0);
    b.scatter_on_wound(1, 0, 0);
    assert!(!b.agents[0].hunting && b.agents[1].hunting);
    assert_eq!(b.agents[0].order, Order::Idle);
    assert_eq!(b.agents[1].order, Order::Idle);
}

#[test]
fn changing_the_locomotor_keeps_ordinary_drives_eligible() {
    let mut b = sentry(SIDE_ENEMY);
    b.set_worker(1, true);
    assert!(b.configure_travel(1, LocomotorKind::Drive, true));
    assert!(b.configure_motion(1, 65));
    b.scatter_on_wound(0, 0, 0);
    assert_eq!(b.agents[0].order, Order::Idle);
    assert!(b.configure_locomotor(1, LocomotorKind::Drive));
    b.scatter_on_wound(0, 0, 0);
    assert!(matches!(b.agents[0].order, Order::Move { .. }));
}

#[test]
fn waiting_harvest_uses_its_own_rule_until_a_replacement_order() {
    for allow in [false, true] {
        let mut b = unarmed_sentry(SIDE_ENEMY);
        b.set_combat_damage(CombatDamage {
            mission_responses: MissionResponses::default()
                .with(RecruitMission::Harvest, allow, false)
                .with(RecruitMission::Guard, !allow, true),
            ..Default::default()
        });
        b.wait_for_harvest(1);
        b.scatter_on_wound(0, 0, 0);
        assert_eq!(matches!(b.agents[0].order, Order::Move { .. }), allow);
        if !allow {
            b.script_assign(SIDE_ENEMY, &[1], 5);
            b.scatter_on_wound(0, 0, 0);
            assert!(matches!(b.agents[0].order, Order::Move { .. }));
        }
    }
}

#[test]
fn skirmish_uses_the_active_team_mission_instead_of_campaign_scripts() {
    let mut b = unarmed_sentry(SIDE_ENEMY);
    b.tick = 0;
    b.set_campaign(false);
    assert!(b.set_skirmish_seats([(SIDE_PLAYER, 0, false), (SIDE_ENEMY, 0, true)]));
    b.script_assign(SIDE_ENEMY, &[1], 6);
    assert!(!b.is_sticky_watch(0));
    b.ai_team_assign(SIDE_ENEMY, &[1], 6, Some(SIDE_PLAYER));
    assert!(b.is_sticky_watch(0));
    b.scatter_on_wound(0, 0, 0);
    assert_eq!(b.agents[0].order, Order::Idle);
    b.ai_team_assign(SIDE_ENEMY, &[1], 5, Some(SIDE_PLAYER));
    b.scatter_on_wound(0, 0, 0);
    assert!(matches!(b.agents[0].order, Order::Move { .. }));
}

#[test]
fn assigning_an_armed_post_does_not_fire_or_prevent_area_guard_takeover() {
    let mut b = sentry(SIDE_ENEMY);
    b.set_campaign(true);
    b.configure_mission_houses(Some(10), []);
    b.assign_mission_house(1, 20);
    b.assign_mission_house(2, 10);
    assert!(b.configure(
        1,
        crate::battle::UnitSpec {
            max_hp: 100,
            targets: 1,
            range_256: 6 * 256,
            damage: 10,
            rof: 20,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    b.script_assign(SIDE_ENEMY, &[1], 6);
    assert!(b.is_sticky_watch(0));
    assert_eq!(b.agents[0].order, Order::Idle);
    b.script_assign(SIDE_ENEMY, &[1], 11);
    assert!(b.is_area_watch(0));
    assert!(b.wound_mission(0) == RecruitMission::AreaGuard);
}

#[test]
fn fear_redirects_the_next_stride_away_from_the_source_without_moving_the_body() {
    for fraidycat in [false, true] {
        let mut b = engineer_pair();
        b.agents[0].special.engineer = false;
        b.configure_infantry_posture(1, false, fraidycat);
        b.units[2].side = SIDE_PLAYER;
        b.units[2].x = 7;
        b.tick = 82;
        let start = b.surface_position_at(0);
        b.scatter_on_wound(0, 3, SIDE_PLAYER);
        assert_eq!(b.surface_position_at(0), start);
        let reserved = (b.units[0].x, b.units[0].y);
        let remaining = b.agents[0].move_cooldown;
        assert!(remaining > 0);
        let rng = b.scenario_rng.clone();
        b.scatter_on_wound(0, 3, SIDE_PLAYER);
        assert_eq!(b.surface_position_at(0), start);
        assert_eq!(b.agents[0].move_cooldown, remaining);
        assert_eq!((b.units[0].x, b.units[0].y), reserved);
        if fraidycat {
            let Order::Move { x, y } = b.agents[0].order else {
                panic!("missing escape destination")
            };
            assert_eq!(super::super::chebyshev(x, y, reserved.0, reserved.1), 1);
            assert!(x <= reserved.0);
            assert_ne!(b.scenario_rng, rng);
        } else {
            assert_eq!(b.agents[0].order, Order::Idle);
            assert_eq!(b.scenario_rng, rng);
        }
    }
}

#[test]
fn a_wound_does_not_replace_an_explicit_walk_or_invent_a_missing_attacker() {
    let mut b = engineer_pair();
    b.agents[0].special.engineer = false;
    b.configure_infantry_posture(1, false, true);
    b.tick = 82;
    b.scatter_on_wound(0, 0, 0);
    assert!(b.agents[0].move_cooldown > 0);
    assert_eq!(b.agents[0].order, Order::Idle);
    let route = Order::Move { x: 7, y: 6 };
    b.agents[0].order = route;
    let rng = b.scenario_rng.clone();
    b.scatter_on_wound(0, 3, SIDE_ENEMY);
    assert_eq!(b.agents[0].order, route);
    assert_eq!(b.scenario_rng, rng);

    // Autonomous ingress can also own a GuardMove between visits.
    b.agents[0].maneuver = Maneuver::GuardMove;
    b.agents[0].engineer_target = Some(3);
    b.scatter_on_wound(0, 3, SIDE_ENEMY);
    assert_eq!(b.agents[0].order, route);
    assert_eq!(b.scenario_rng, rng);
}

#[test]
fn panic_renews_a_stride_on_arrival_without_displacing_twice() {
    let mut b = engineer_pair();
    b.agents[0].special.engineer = false;
    b.configure_infantry_posture(1, false, true);
    b.tick = 82;
    b.scatter_on_wound(0, 0, 0);
    let travel = b.agents[0].move_cooldown;
    assert!(travel > 0);
    for _ in 0..travel {
        b.tick += 1;
        b.tick_cooldowns();
    }
    let pose = b.surface_position_at(0);
    assert_eq!(b.agents[0].motion.walk_arrival, b.tick);
    b.set_infantry_fear(0, 150);
    b.visit_infantry_posture(0);
    assert!(b.agents[0].move_cooldown > 0);
    assert_eq!(pose, b.surface_position_at(0));
    b.tick += 1;
    b.tick_cooldowns();
    assert_ne!(pose, b.surface_position_at(0));
}
