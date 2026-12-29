use super::*;
use crate::battle::{
    Ballistics, SIDE_ENEMY, SIDE_PLAYER, StatusBind, TARGETS_GROUND, Unit, UnitSpec, WarheadEffects,
};
use alloc::vec;

fn pair() -> Battle {
    let mut battle = Battle::new(
        7,
        5,
        vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                kind: KIND_INFANTRY,
                hp: 100,
                x: 2,
                y: 2,
            },
            Unit {
                id: 2,
                side: SIDE_ENEMY,
                kind: KIND_INFANTRY,
                hp: 125,
                x: 3,
                y: 2,
            },
        ],
        vec![false; 35],
    );
    assert!(battle.configure_catalog_unit(
        1,
        Some(42),
        UnitSpec {
            max_hp: 100,
            targets: TARGETS_GROUND,
            range_256: 384,
            damage: 30,
            rof: 30,
            speed: 0,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(battle.configure_status(
        1,
        StatusBind {
            drainable: true,
            organic: true,
            ..Default::default()
        }
    ));
    assert!(battle.configure_ballistics(
        1,
        Ballistics {
            limbo_launch: true,
            style: 2,
            speed_256: 76,
            turn: 8,
            arm: 2,
            acceleration_q8: 768,
            ..Ballistics::default()
        },
        Ballistics::default()
    ));
    assert!(battle.configure_warhead(
        1,
        0,
        WarheadEffects {
            parasite: true,
            infantry_death: 1,
            ..WarheadEffects::default()
        }
    ));
    battle.ensure_occupancy();
    for (id, x) in [(1, 2), (2, 3)] {
        battle.infantry_release_at(id, x, 2);
        assert_eq!(battle.infantry_claim_at(id, x, 2, Some(2)), Some(2));
    }
    battle
}

fn launch(battle: &mut Battle) {
    battle.collect_shot(0, 2, 3, 2);
    assert!(battle.fire_shot(0, 0, 1));
}

fn step(battle: &mut Battle) {
    battle.tick += 1;
    battle.tick_status();
    battle.advance_projectiles();
    battle.resolve_landings();
    battle.visit_projectiles(0);
}

#[test]
fn boarding_uses_guided_motion_then_replaces_the_victim_on_the_next_update() {
    let mut battle = pair();
    for (id, raw) in [(1, 64), (2, 192)] {
        assert!(battle.configure_body_turn(id, 0));
        assert!(battle.seed_body_yaw(id, raw));
    }
    let inherited = battle.body_yaw32(2).unwrap();
    assert_ne!(battle.body_yaw32(1), Some(inherited));
    let origin = battle.surface_position_at(0).0;
    launch(&mut battle);
    assert_eq!(battle.boarding_infantry_type(1, SIDE_PLAYER), Some(42));
    assert_eq!(battle.boarding_infantry_type(1, SIDE_ENEMY), None);
    assert_eq!(battle.layer_mark(16, crate::battle::MOBILITY_LAND), 0);
    for travel in [4, 11, 21, 34, 50, 69, 91, 116, 144, 175] {
        let sample = battle.missile_samples().next().unwrap();
        assert_eq!(sample.position, [origin[0] + travel, origin[1], origin[2]]);
        assert!(battle.units[0].in_parasite_limbo());
        assert_eq!(battle.units[1].hp, 125);
        step(&mut battle);
    }
    assert_eq!(battle.missile_samples().count(), 0);
    assert!(battle.units[0].in_parasite_limbo());
    assert_eq!(battle.units[1].hp, 125);
    step(&mut battle);
    assert_eq!(battle.units[1].hp, 0);
    assert_eq!((battle.units[0].x, battle.units[0].y), (3, 2));
    assert_eq!(battle.layer_mark(17, crate::battle::MOBILITY_LAND), 1);
    assert_eq!(battle.unit_sub_cell(1), Some(2));
    assert_eq!(battle.boarding_infantry_type(1, SIDE_PLAYER), None);
    assert!(!battle.is_infested(2));
    assert_eq!(battle.infantry_body_yaw32(1), Some(inherited));
    assert_eq!(battle.scripted_body_yaw32(1), None);
    step(&mut battle);
    assert_eq!(battle.infantry_body_yaw32(1), Some(inherited));
    battle.note_turret_body_step(0, 1, 0);
    assert_eq!(battle.infantry_body_yaw32(1), None);
    assert_ne!(battle.body_yaw32(1), Some(inherited));
}

#[test]
fn the_attacker_stands_in_the_blast_its_victim_sets_off() {
    use crate::battle::{CombatDamage, CrashPayload, UnitAbilityBind};
    let mut battle = pair();
    battle.set_combat_damage(CombatDamage {
        ivan_damage: 450,
        ..Default::default()
    });
    let effects = WarheadEffects {
        ivan_bomb: true,
        ..Default::default()
    };
    battle.bind_death_payloads(
        1,
        0,
        [Some(CrashPayload {
            effects,
            ..Default::default()
        }); 2],
    );
    let bind = UnitAbilityBind {
        type_key: 1,
        explodes: true,
        ..Default::default()
    };
    assert!(battle.configure_abilities(2, bind));
    launch(&mut battle);
    for _ in 0..11 {
        assert!(battle.units[0].hp > 0);
        step(&mut battle);
    }
    assert!(battle.units.iter().all(|u| u.hp <= 0));
    assert_eq!((battle.units[0].x, battle.units[0].y), (3, 2));
    assert_eq!(battle.impacts().len(), 1);
}

#[test]
fn boarding_respects_immunity_and_prevents_a_second_reservation() {
    let mut battle = pair();
    assert!(battle.configure_status(
        2,
        StatusBind {
            parasiteable: false,
            drainable: true,
            organic: true,
            ..Default::default()
        }
    ));
    assert!(!battle.can_launch_parasite(0, 1, 0));
    assert!(!battle.warhead_hit(0, 1, 30, 0, None).applied_special);
    assert_eq!(battle.units[1].hp, 125);
    assert!(battle.configure_status(
        2,
        StatusBind {
            drainable: true,
            organic: true,
            ..Default::default()
        }
    ));
    assert!(battle.can_launch_parasite(0, 1, 0));
    assert!(battle.status_parasite_boarding(2, true));
    assert!(!battle.can_launch_parasite(0, 1, 0));
    for _ in 1..20 {
        step(&mut battle);
    }
    assert!(!battle.can_launch_parasite(0, 1, 0));
    step(&mut battle);
    assert!(battle.can_launch_parasite(0, 1, 0));
    assert!(battle.status_parasite_boarding(2, true));
    battle.finish_boarding(2, 0);
    assert!(!battle.can_launch_parasite(0, 1, 0));
}

#[test]
fn boarding_follows_the_live_host_and_rechecks_immunity_after_contact() {
    let mut battle = pair();
    launch(&mut battle);
    for _ in 0..9 {
        step(&mut battle);
    }
    battle.occ_clear_unit_cells(1);
    battle.units[1].x = 4;
    assert_eq!(battle.infantry_claim_at(2, 4, 2, Some(3)), Some(3));
    battle.set_layer_mark(18, crate::battle::MOBILITY_LAND, 2);
    step(&mut battle);
    step(&mut battle);
    assert_eq!(battle.units[1].hp, 0);
    assert_eq!(battle.units[0].x, 4);
    assert_eq!(battle.unit_sub_cell(1), Some(3));

    let mut protected = pair();
    launch(&mut protected);
    for _ in 0..10 {
        step(&mut protected);
    }
    assert!(protected.status_set_invulnerable(2, 30));
    step(&mut protected);
    assert_eq!(protected.units[1].hp, 125);
    assert_eq!((protected.units[0].x, protected.units[0].y), (2, 2));
    assert!(!protected.is_infested(2));
}

#[test]
fn boarding_lost_host_restores_release_occupancy_without_a_second_kill() {
    let mut battle = pair();
    launch(&mut battle);
    battle.units[1].hp = 0;
    for _ in 0..20 {
        step(&mut battle);
        if !battle.units[0].in_parasite_limbo() {
            break;
        }
    }
    assert_eq!((battle.units[0].x, battle.units[0].y), (2, 2));
    assert_eq!(battle.layer_mark(16, crate::battle::MOBILITY_LAND), 1);
    assert_eq!(battle.units[0].hp, 100);
    assert!(!battle.is_infested(2));
}

fn vehicle_pair() -> Battle {
    let mut battle = pair();
    for i in 0..2 {
        battle.occ_clear_unit_cells(i);
        battle.units[i].kind = crate::battle::KIND_TANK;
        battle.set_layer_mark(16 + i, crate::battle::MOBILITY_LAND, i as u32 + 1);
    }
    battle
}

#[test]
fn vehicle_leap_releases_occupancy_and_bites_on_entry_then_each_reload() {
    let mut battle = vehicle_pair();
    launch(&mut battle);
    assert_eq!(battle.boarding_infantry_type(1, SIDE_PLAYER), None);
    for _ in 0..10 {
        assert!(battle.units[0].in_parasite_limbo());
        assert_eq!(battle.layer_mark(16, crate::battle::MOBILITY_LAND), 0);
        assert!(!battle.parasite_target_ok(1));
        assert_eq!(battle.missile_samples().count(), 1);
        step(&mut battle);
    }
    assert_eq!(battle.units[1].hp, 125);
    assert_eq!(battle.missile_samples().count(), 0);
    step(&mut battle);
    assert!(battle.is_infested(2));
    assert_eq!(battle.units[1].hp, 95);
    assert!(battle.units[0].in_parasite_limbo());
    for _ in 1..30 {
        step(&mut battle);
        assert_eq!(battle.units[1].hp, 95);
    }
    step(&mut battle);
    assert_eq!(battle.units[1].hp, 65);
}

#[test]
fn lost_vehicle_lock_never_retargets_and_cannot_displace_an_occupant() {
    let mut battle = vehicle_pair();
    launch(&mut battle);
    battle.occ_clear_unit_cells(1);
    battle.units[1].x = 2;
    battle.set_layer_mark(16, crate::battle::MOBILITY_LAND, 2);
    assert!(battle.status_set_invulnerable(2, 50));
    for _ in 0..32 {
        step(&mut battle);
    }
    assert!(!battle.is_infested(2));
    assert_eq!(battle.units[1].hp, 125);
    assert_eq!(battle.units[0].hp, 0);
    assert_eq!(battle.layer_mark(16, crate::battle::MOBILITY_LAND), 2);
}

#[test]
fn a_miss_leaves_the_host_reserved_until_the_original_approach_expires() {
    let mut battle = vehicle_pair();
    launch(&mut battle);
    let flight = battle.projectiles.flights.remove(0);
    battle.boarding_contact(flight, false);
    assert!(!battle.units[0].in_parasite_limbo());
    assert!(!battle.is_infested(2));
    assert!(!battle.can_launch_parasite(0, 1, 0));
    for _ in 1..20 {
        step(&mut battle);
    }
    assert!(!battle.can_launch_parasite(0, 1, 0));
    step(&mut battle);
    assert!(battle.can_launch_parasite(0, 1, 0));
}
