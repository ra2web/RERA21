use super::*;
use crate::battle::{
    Ballistics, KIND_INFANTRY, KIND_TANK, SIDE_ENEMY, SIDE_PLAYER, TARGETS_GROUND, Unit, UnitSpec,
    WeaponSpec,
};
use alloc::vec;

fn scene() -> Battle {
    scene_at(2)
}

fn scene_at(x: i32) -> Battle {
    let mut b = Battle::new(
        8,
        4,
        vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 1,
                y: 1,
                hp: 100,
                kind: KIND_INFANTRY,
            },
            Unit {
                id: 2,
                side: SIDE_ENEMY,
                x,
                y: 1,
                hp: 100,
                kind: KIND_TANK,
            },
            Unit {
                id: 3,
                side: SIDE_ENEMY,
                x,
                y: 2,
                hp: 100,
                kind: KIND_TANK,
            },
        ],
        vec![false; 32],
    );
    let mut primary = [1000; 11];
    primary[1] = 0;
    let spec = UnitSpec {
        max_hp: 100,
        range_256: 3 * 256,
        damage: 10,
        rof: 10,
        armor: 0,
        speed: 4,
        targets: TARGETS_GROUND,
        verses: primary,
        secondary: Some(WeaponSpec {
            range_256: 3 * 256,
            damage: 20,
            rof: 10,
            verses: [1000; 11],
            targets: TARGETS_GROUND,
        }),
    };
    assert!(b.configure(1, spec));
    for (id, armor) in [(2, 0), (3, 1)] {
        assert!(b.configure(
            id,
            UnitSpec {
                damage: 0,
                targets: 0,
                armor,
                secondary: None,
                ..spec
            }
        ));
    }
    assert!(b.configure_ballistics(
        1,
        Ballistics {
            infantry_discharge: [2, 0],
            ..Default::default()
        },
        Ballistics {
            infantry_discharge: [7, 1],
            ..Default::default()
        },
    ));
    b
}

fn sentry() -> Battle {
    sentry_at(2)
}

fn sentry_at(x: i32) -> Battle {
    let mut b = scene_at(x);
    b.set_campaign(true);
    b.set_passive_search(9, None);
    b.set_infantry_attack_ticks(14);
    assert!(b.configure_locomotor(1, crate::battle::LocomotorKind::Foot));
    assert!(b.configure_motion(1, 100));
    b.scenario_ground_guard(1, 26);
    b
}

#[test]
fn discharge_precedes_the_next_mission_but_damage_waits_for_impact() {
    let mut b = sentry();
    b.seed_scenario(3);
    b.attack(&[1], 2);
    b.tick();
    let due = b.agents[0].scan.fire_at;
    assert!(due > b.tick);
    b.tick = due;
    let mut stream = b.scenario_rng.clone();
    let reload = 10 + stream.range(0..=2) as u16;
    b.visit_mobile_mission(0, &|_, _, _| true);
    assert_eq!(b.agents[0].cooldown, reload);
    assert_eq!(b.scenario_rng.next_u32(), stream.next_u32());
    assert_eq!(b.shots().len(), 1);
    assert_eq!(b.units[1].hp, 100);
    b.visit_infantry_discharge(0);
    b.resolve_combat();
    assert_eq!(b.shots().len(), 1);
    assert!(!b.agents[0].scan.visited_release);
    b.visit_projectiles(0);
    assert_eq!(b.units[1].hp, 90);
}

#[test]
fn explicit_kill_returns_a_foot_sentry_to_its_original_search() {
    let mut b = sentry();
    b.units[1].hp = 1;
    b.attack(&[1], 2);
    let mut hits = alloc::vec::Vec::new();
    for _ in 0..70 {
        b.tick();
        hits.extend(b.shots().iter().filter(|s| s.from == 1).map(|s| s.to));
    }
    assert!(hits.starts_with(&[2, 3]), "targets {hits:?}");
    assert_eq!((b.units[0].x, b.units[0].y), (1, 1));
}

#[test]
fn stop_cancels_the_windup_without_disabling_sentry_searches() {
    let mut b = sentry();
    b.attack(&[1], 3);
    b.tick();
    assert!(b.infantry_fire_pose(1).is_some());
    b.order_stop(&[1]);
    for _ in 1..46 {
        b.tick();
        assert!(b.shots().is_empty());
    }
    // Search deadline is unaffected by the explicit order and stop.
    assert_eq!(b.infantry_fire_pose(1), Some((0, 0, false)));
    b.tick();
    b.tick();
    assert!(b.shots().iter().any(|s| s.from == 1 && s.to == 2));
}

#[test]
fn gas_forces_a_ground_infantryman_to_fire_on_the_prone_release_stage() {
    let mut b = scene();
    b.configure_infantry_posture(1, true, false);
    let health = b.units[0].hp;
    b.psychedelic_hit(SIDE_ENEMY, Some(1), 0, 600);
    assert_eq!(b.units[0].hp, health);
    assert!(b.is_berserk(1));
    b.tick();
    assert_eq!(b.infantry_posture(1), Some((true, 0)));
    assert_eq!(b.infantry_fire_pose(1), Some((0, 0, true)));
    let shot = b.shots().iter().find(|s| s.from == 1).unwrap();
    assert_eq!((shot.to, shot.slot, shot.tick), (2, 0, b.tick));
    assert_eq!(b.units[1].hp, 90);
}

#[test]
fn prone_discharge_respects_secondary_strip_and_resets_an_old_standing_action() {
    let mut b = scene();
    b.configure_infantry_posture(1, true, false);
    b.attack(&[1], 3);
    b.tick();
    assert_eq!(b.infantry_fire_pose(1), Some((0, 1, false)));
    b.fear_on_hit(0, true);
    b.tick();
    assert_eq!(b.infantry_fire_pose(1), Some((0, 1, true)));
    assert!(b.shots().is_empty());
    b.tick();
    assert_eq!(b.infantry_fire_pose(1), Some((1, 1, true)));
    assert_eq!(b.shots()[0].slot, 1);
    assert_eq!(b.units[2].hp, 80);
}

#[test]
fn fear_repeated_hits_use_health_bands_and_recover_below_fifty() {
    let mut b = scene();
    b.configure_infantry_posture(1, true, false);
    b.fear_on_hit(0, true);
    for tick in 1..=50 {
        b.tick = tick;
        b.visit_infantry_posture(0);
        assert!(b.agents[0].motion.posture.prone);
    }
    assert_eq!(b.infantry_raw_damage(0, 5, Some(3000)), 15);
    assert_eq!(b.infantry_raw_damage(0, 5, Some(500)), 2);
    assert_eq!(b.infantry_raw_damage(0, 1, Some(0)), 1);
    assert_eq!(b.infantry_raw_damage(0, 0, Some(1000)), 0);
    b.tick += 1;
    b.visit_infantry_posture(0);
    assert_eq!(b.infantry_posture(1), Some((false, 0)));
    assert_eq!(b.infantry_raw_damage(0, 5, Some(3000)), 5);
    b.fear_on_hit(0, true);
    assert_eq!(b.agents[0].motion.posture.fear, 100);
    for (hp, expected) in [
        (100, 112),
        (50, 137),
        (25, 187),
        (25, 237),
        (25, 287),
        (25, 300),
    ] {
        b.units[0].hp = hp;
        b.fear_on_hit(0, false);
        assert_eq!(b.agents[0].motion.posture.fear, expected);
    }
}

#[test]
fn only_eligible_foot_units_go_down_and_human_navigation_delays_down() {
    let mut b = scene();
    b.configure_infantry_posture(1, true, false);
    b.tick = 1;
    b.abilities.rows[0].fearless = true;
    b.fear_on_hit(0, true);
    assert_eq!(b.agents[0].motion.posture.fear, 0);
    b.configure_infantry_posture(1, true, true);
    b.fear_on_hit(0, true);
    assert_eq!(b.agents[0].motion.posture.fear, 300);
    assert!(b.panic_animation(1));
    assert!(b.unit_panicked(1));
    b.visit_infantry_posture(0);
    assert_eq!(b.infantry_posture(1), None);
    b.abilities.rows[0].fearless = false;
    b.configure_infantry_posture(1, false, false);
    b.visit_infantry_posture(0);
    assert_eq!(b.infantry_posture(1), None);
    b.configure_infantry_posture(1, true, false);
    b.agents[0].order = Order::Move { x: 6, y: 3 };
    b.visit_infantry_posture(0);
    assert_eq!(b.infantry_posture(1), None);
    b.agents[0].order = Order::Idle;
    b.visit_infantry_posture(0);
    assert_eq!(b.infantry_posture(1), Some((true, 0)));
}

#[test]
fn ground_infantry_release_matches_the_selected_strip_every_volley() {
    for (id, slot, delay) in [(2, 0, 2), (3, 1, 7)] {
        let mut b = scene();
        b.attack(&[1], id);
        let mut releases = 0;
        let mut stage = 0;
        for _ in 0..42 {
            b.tick();
            if let Some(pose) = b.infantry_fire_pose(1) {
                assert_eq!(pose, (stage, slot, false));
                assert_eq!(b.infantry_fire_frame(1), Some(stage));
                if stage == delay {
                    let shot = b.shots().iter().find(|s| s.from == 1).unwrap();
                    assert_eq!((shot.to, shot.slot, shot.tick), (id, slot, b.tick));
                    releases += 1;
                    stage = 0;
                    if releases == 2 {
                        break;
                    }
                    continue;
                }
                stage += 1;
            }
            assert!(b.shots().is_empty());
        }
        assert_eq!(releases, 2);
    }
}

#[test]
fn every_round_uses_the_infantry_discharge_stage_for_objects_and_ground() {
    use crate::orders::{OrderFocus, OrderKind, OrderSpec};

    for ground in [false, true] {
        let mut b = scene();
        let gun = &mut b.agents[0].ballistics[0];
        gun.burst = 3;
        gun.burst_delays[..2].copy_from_slice(&[5, 3]);
        if ground {
            let order =
                OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x: 3, y: 1 });
            assert_eq!(b.issue_player_orders(&[1], order), 1);
        } else {
            b.attack(&[1], 2);
        }
        let mut released = alloc::vec::Vec::new();
        for _ in 0..16 {
            b.tick();
            released.extend(b.shots().iter().filter(|s| s.from == 1).map(|s| s.tick));
        }
        // Action stage 2 applies both initially and after each burst gap.
        assert_eq!(released, [3, 10, 15]);
    }
}

#[test]
fn ordered_walk_finishes_before_the_first_weapon_action() {
    use crate::orders::{OrderFocus, OrderKind, OrderSpec};

    for ground in [false, true] {
        let mut b = sentry_at(7);
        b.seed_scenario(3);
        b.set_ground_move_ticks(14);
        b.seed_infantry_spots(&[(1, 1)]);
        if ground {
            let order =
                OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x: 7, y: 1 });
            assert_eq!(b.issue_player_orders(&[1], order), 1);
        } else {
            assert_eq!(b.order_attack(&[1], 2, false), 1);
        }
        let mut last_stride = None;
        let mut fired = false;
        for _ in 0..240 {
            b.tick();
            if b.agents[0].move_cooldown != 0 {
                last_stride = Some(b.tick);
                assert_eq!(b.infantry_fire_pose(1), None);
            }
            if let Some(shot) = b.shots().iter().find(|s| s.from == 1) {
                assert_eq!(shot.to, if ground { 0 } else { 2 });
                assert!(b.tick > last_stride.unwrap() + 2);
                fired = true;
                break;
            }
        }
        assert!(
            fired,
            "ground={ground} pos={:?} moving={} target={:?} units={:?}",
            b.surface_position(1),
            b.agents[0].move_cooldown,
            b.agents[0].order,
            b.units()
        );
    }
}

#[test]
fn ground_windup_is_cancelled_by_a_new_order_or_lost_reach() {
    let mut b = scene();
    b.attack(&[1], 3);
    b.tick();
    assert_eq!(b.infantry_fire_pose(1), Some((0, 1, false)));
    b.attack(&[1], 2);
    b.tick();
    assert_eq!(b.infantry_fire_pose(1), Some((0, 0, false)));
    b.tick();
    // Evaluate just the firing pass with reach lost on the due step.
    // Do not let a movement visit reacquire range before this check.
    b.agents[0].spec.as_mut().unwrap().range_256 = 32;
    b.tick += 1;
    b.resolve_combat();
    assert_eq!(b.infantry_fire_pose(1), None);
    assert!(b.shots().is_empty());
    b.agents[0].spec.as_mut().unwrap().range_256 = 3 * 256;
    b.tick();
    assert_eq!(b.infantry_fire_pose(1), Some((0, 0, false)));
    b.order_stop(&[1]);
    b.tick += 1;
    b.resolve_combat();
    assert!(b.shots().is_empty());
    assert_eq!(b.infantry_fire_pose(1), None);
}

#[test]
fn switching_weapon_on_the_same_object_restarts_the_ground_action() {
    let mut b = scene();
    b.attack(&[1], 2);
    b.tick();
    b.tick();
    b.agents[1].spec.as_mut().unwrap().armor = 1;
    b.tick();
    assert!(b.shots().is_empty());
    assert_eq!(b.infantry_fire_pose(1), Some((0, 1, false)));
}

#[test]
fn changing_posture_keeps_the_spot_and_retimes_only_the_remaining_walk() {
    let mut b = sentry();
    let ticks = b.walk_from_door(0, (0, 1));
    b.agents[0].move_cooldown = ticks;
    let before = b.walk_samples(0);
    b.agents[0].motion.posture.prone = true;
    b.refresh_walk_pace(0);
    let after = b.walk_samples(0);
    assert_eq!(before[0], after[0]);
    assert!(after[1].0 < before[1].0);
    assert!(b.agents[0].move_cooldown > ticks);
    b.agents[0].motion.posture.prone = false;
    b.refresh_walk_pace(0);
    assert_eq!(b.agents[0].move_cooldown, ticks);
    assert_eq!(b.walk_samples(0), before);
}

#[test]
fn a_waypoint_responder_releases_once_at_the_footfall() {
    use crate::battle::{Order, maneuvers::Maneuver};
    let mut b = sentry();
    b.attack(&[1], 2);
    b.agents[0].maneuver = Maneuver::WaypointReply {
        x: 6,
        y: 1,
        engage: false,
    };
    b.agents[0].motion.posture.prone = true;
    b.agents[0].move_cooldown = 1;
    b.resolve_combat();
    assert!(b.shots().is_empty());
    b.agents[0].move_cooldown = 0;
    b.update_waypoint_reply(0, 6, 1);
    assert!(matches!(b.agents[0].order, Order::Move { x: 6, y: 1 }));
    assert_eq!(b.shots().len(), 1);
    b.resolve_combat();
    assert_eq!(b.shots().len(), 1);
}

#[test]
fn script_fear_expires_on_infantry_visits_and_refreshes_after_a_hit() {
    let mut b = scene();
    b.set_campaign(true);
    let side = b.units[0].side;
    b.fear_on_hit(0, true);
    assert_eq!(b.agents[0].motion.posture.fear, 100);
    assert!(b.set_script_panic(side, 1, true));
    assert_eq!(b.agents[0].motion.posture.fear, 300);
    for _ in 0..299 {
        b.visit_infantry_posture(0);
    }
    assert_eq!(b.agents[0].motion.posture.fear, 1);
    b.visit_infantry_posture(0);
    assert_eq!(b.agents[0].motion.posture.fear, 0);
    b.visit_infantry_posture(0);
    assert_eq!(b.agents[0].motion.posture.fear, 0);
}

#[test]
fn control_uses_the_release_stage_then_one_non_damaging_contact() {
    use crate::battle::{Order, ShotContact, Special};
    for cancel in [false, true] {
        let mut b = sentry();
        assert!(b.configure_special(
            1,
            Special {
                capacity: 1,
                ..Special::default()
            }
        ));
        b.agents[0].ballistics[0].impact_id = 4;
        b.agents[0].ballistics[0].anim[0] = b'X';
        b.attack(&[1], 2);
        b.tick();
        assert!(b.shots().is_empty());
        assert!(!b.is_controlled(2));
        let due = b.agents[0].scan.fire_at;
        assert!(due > b.tick);
        if cancel {
            b.order_stop(&[1]);
        }
        b.tick = due;
        b.visit_mobile_mission(0, &|_, _, _| true);
        if cancel {
            assert!(b.shots().is_empty());
            assert!(!b.is_controlled(2));
            continue;
        }
        assert_eq!(b.shots().len(), 1);
        let shot = &b.shots()[0];
        assert_eq!(shot.effect.contact, ShotContact::Fired);
        assert_eq!(shot.anim[0], b'X');
        assert_eq!(
            shot.effect.projectile_position,
            Some(b.surface_position(1).unwrap().0)
        );
        assert!(b.impacts().is_empty());
        assert!(!b.is_controlled(2));
        b.agents[0].order = Order::Move { x: 7, y: 2 };
        b.visit_projectiles(0);
        assert!(matches!(b.agents[0].order, Order::Move { x: 7, y: 2 }));
        assert_eq!(b.impacts().len(), 1);
        let impact = &b.impacts()[0];
        assert_eq!(impact.effect.contact, ShotContact::Impact);
        assert_eq!(impact.effect.profile, 4);
        assert_eq!((impact.from, impact.to), (1, 2));
        assert!(b.hits().is_empty());
        assert_eq!(b.units[1].hp, 100);
        assert_eq!(b.control_links().collect::<alloc::vec::Vec<_>>(), [(1, 2)]);
    }
}

#[test]
fn a_control_round_fired_at_a_cell_rearms_without_affecting_its_occupant() {
    use crate::battle::Special;
    use crate::orders::{OrderFocus, OrderKind, OrderSpec};

    let mut b = sentry();
    assert!(b.configure_special(
        1,
        Special {
            capacity: 1,
            ..Special::default()
        }
    ));
    let order = OrderSpec {
        kind: OrderKind::ForceAttack,
        focus: OrderFocus::Cell { x: 2, y: 1 },
        queued: false,
    };
    assert_eq!(b.ground_attack_reach(&[1], 2, 1), Some(true));
    assert_eq!(b.issue_player_orders(&[1], order), 1);
    b.tick();
    assert!(b.shots().is_empty());
    for _ in 0..10 {
        b.tick();
        if !b.shots().is_empty() {
            break;
        }
    }
    assert_eq!(b.shots().len(), 1);
    assert_eq!(b.shots()[0].to, 0);
    assert!(b.agents[0].cooldown > 0);
    assert!(b.hits().is_empty());
    assert_eq!(b.units[1].hp, 100);
    assert!(b.control_links().next().is_none());
    b.attack(&[1], 2);
    b.tick();
    assert!(b.shots().is_empty());
    assert!(!b.is_controlled(2));
}
