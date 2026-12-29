use super::super::warheads::{CombatDamage, WarheadEffects};
use super::*;
use crate::battle::{
    KIND_BASE, KIND_INFANTRY, KIND_TANK, SIDE_ENEMY, SIDE_PLAYER, SensorBind, Unit, UnitSpec,
    default_hp,
};
use alloc::vec;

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

#[test]
fn uniform_copies_the_apparent_house_and_rank_follows_the_viewer() {
    use crate::battle::{UnitAbilityBind, VeteranLevel};
    let units = [SIDE_PLAYER, SIDE_ENEMY, 5, 4, SIDE_PLAYER]
        .into_iter()
        .enumerate()
        .map(|(i, side)| Unit {
            id: i as u32 + 1,
            side,
            kind: if i == 4 { KIND_BASE } else { KIND_INFANTRY },
            hp: 100,
            x: i as i32 + 1,
            y: 2,
        })
        .collect();
    let mut b = Battle::new(12, 8, units, open(12, 8));
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 1), (SIDE_ENEMY, 2), (5, 2), (4, 1)]));
    b.abilities.globals.infantry_disguise[1] = 9;
    for id in 1..=4 {
        let spy = matches!(id, 2 | 3);
        assert!(b.configure_abilities(
            id,
            UnitAbilityBind {
                can_disguise: spy,
                perma_disguise: spy,
                house_side: 1,
                type_key: id as u16 + 10,
                trainable: true,
                cost: 100,
                initial_level: VeteranLevel::Elite,
                ..Default::default()
            }
        ));
    }
    // A default uniform belongs to the actual owner. It does not pass as our side.
    assert_eq!(b.infantry_uniform(2).unwrap().as_type, 9);
    assert_eq!(b.disclosed_infantry_type(SIDE_PLAYER, 1), Some(9));
    assert_eq!(b.disclosed_infantry_type(5, 1), None);
    assert!(b.insignia_for(SIDE_PLAYER, 2).is_some());
    assert!(b.status_mark_disguise(1, 0));
    assert_eq!(b.infantry_uniform(2).unwrap().as_side, Some(SIDE_PLAYER));
    assert_eq!(b.infantry_uniform(2).unwrap().as_type, 11);
    assert!(b.insignia_for(SIDE_ENEMY, 2).is_some());
    assert!(b.insignia_for(5, 2).is_some());
    assert!(b.insignia_for(4, 2).is_none());
    assert!(b.insignia_for(SIDE_PLAYER, 2).is_none());
    assert!(b.body_visible_at(SIDE_PLAYER, 1));
    assert!(b.status_mark_disguise(2, 1));
    assert_eq!(b.infantry_uniform(3).unwrap().as_side, Some(SIDE_PLAYER));
    assert_eq!(b.infantry_uniform(3).unwrap().as_type, 11);
    assert!(b.insignia_for(SIDE_PLAYER, 3).is_none());
    assert!(b.configure_sensors(
        5,
        SensorBind {
            detect_disguise: true,
            detect_disguise_range: 5,
            ..Default::default()
        }
    ));
    b.tick_detection();
    assert!(b.disguise_detected_by(SIDE_PLAYER, 2));
    assert!(b.insignia_for(SIDE_PLAYER, 2).is_some());
    assert_eq!(b.disclosed_infantry_type(SIDE_PLAYER, 1), Some(11));
}

#[test]
fn an_ineligible_member_does_not_block_later_units() {
    let mut units: Vec<_> = (1..=182)
        .map(|id| {
            u(
                id,
                SIDE_PLAYER,
                KIND_TANK,
                (id % 32) as i32,
                (id / 32) as i32,
            )
        })
        .collect();
    units.push(u(183, SIDE_ENEMY, KIND_INFANTRY, 95, 95));
    let mut b = Battle::new(96, 96, units, open(96, 96));
    let ids: Vec<_> = (1..=182).collect();
    assert!(b.status_berserk_start(127, 10));
    assert_eq!(b.order_move(&ids, 60, 60, false), 181);
    assert!(!matches!(b.agents[127].order, Order::Move { .. }));
    assert!(matches!(b.agents[181].order, Order::Move { .. }));
    assert_eq!(b.order_move(&ids, 62, 62, true), 181);
    assert_eq!(b.unit_order_depth(128), 0);
    assert_eq!(b.unit_order_depth(182), 1);
}

#[test]
fn magnetic_lift_moves_air_reservation_and_restores_original_drive() {
    use crate::battle::MOBILITY_AMPHIBIOUS;
    let mut b = Battle::new(
        10,
        4,
        vec![
            u(1, SIDE_ENEMY, KIND_TANK, 1, 1),
            u(2, SIDE_PLAYER, KIND_TANK, 6, 1),
        ],
        open(10, 4),
    );
    assert!(b.set_mobility(2, MOBILITY_AMPHIBIOUS));
    b.configure_magnetic_motion(2, [24, 8, 32, 8, 4, 0, 0]);
    b.agents[0].order = Order::Attack { target: 2 };
    assert!(b.status_magnetic_acquire(0, 1, 5000));
    assert_eq!(b.order_move(&[2], 7, 1, false), 0);
    for _ in 0..3 {
        b.tick_status();
    }
    assert_eq!(b.air_height(2), 24);
    assert_eq!(b.units[1].x, 6);
    for _ in 0..7 {
        b.tick_status();
    }
    assert_eq!(b.units[1].x, 5);
    let dest = b.cell_index(5, 1).unwrap();
    assert_eq!(b.layer_mark(dest, MOBILITY_FLY), 2);
    assert_eq!(b.layer_mark(dest, MOBILITY_LAND), 0);
    b.agents[0].order = Order::Idle;
    for _ in 0..8 {
        b.tick_status();
    }
    assert_eq!(b.air_height(2), 0);
    assert_eq!(b.agents[1].mobility, MOBILITY_AMPHIBIOUS);
    assert_eq!(b.layer_mark(dest, MOBILITY_FLY), 0);
    assert_eq!(b.layer_mark(dest, MOBILITY_LAND), 2);
}

#[test]
fn magnetic_pull_accelerates_while_climbing_and_crosses_the_emitter() {
    let mut b = Battle::new(
        10,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 2, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 6, 1),
        ],
        open(10, 4),
    );
    b.configure_magnetic_motion(2, [500, 5, 14, 2, 5, 40, 150]);
    b.agents[0].order = Order::Attack { target: 2 };
    assert!(b.status_magnetic_acquire(0, 1, 5000));
    for _ in 0..50 {
        b.tick_status();
    }
    assert_eq!(b.air_height(2), 250);
    assert_eq!(b.magnet_samples(2).unwrap()[1], (0, 0));
    b.tick_status();
    assert_eq!(b.air_height(2), 255);
    assert_eq!(b.magnet_samples(2).unwrap()[1], (-2, 0));
    for _ in 0..180 {
        b.tick_status();
    }
    assert_eq!((b.units[1].x, b.units[1].y), (1, 1));
    assert_eq!(b.air_height(2), 0);
    assert!(!b.is_magnet_lifted(2));
}

#[test]
fn berserk_expires_and_clears_orders() {
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 1),
        ],
        open(6, 4),
    );
    let ti = b.index_of(2).unwrap();
    b.agents[ti].order = Order::Attack { target: 1 };
    assert!(b.status_berserk_start(ti, 3));
    assert!(b.is_berserk(2));
    assert!(matches!(b.agents[ti].order, Order::Idle));
    assert!(
        b.agents[ti].hunting,
        "a new berserk mission starts on the next visit"
    );
    b.tick_status();
    b.tick_status();
    assert!(b.is_berserk(2));
    b.agents[ti].order = Order::Attack { target: 1 };
    b.agents[ti].scan.firing_at_id = 1;
    b.tick_status();
    assert!(!b.is_berserk(2));
    assert!(b.agents[ti].hunting);
    assert_eq!(b.agents[ti].order, Order::Idle);
    assert_eq!(b.agents[ti].scan.firing_at_id, 0);
    assert_eq!(b.agents[ti].scan.visit, b.tick);
    assert!(matches!(
        b.agents[ti].maneuver,
        crate::battle::maneuvers::Maneuver::None
    ));
}

#[test]
fn repeated_gas_refreshes_time_and_expiry_consults_the_current_controller() {
    use crate::battle::SIDE_NEUTRAL;
    let mut b = Battle::new(
        5,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            u(3, 4, KIND_TANK, 2, 0),
            u(4, SIDE_NEUTRAL, KIND_INFANTRY, 3, 0),
            u(5, 4, KIND_TANK, 4, 0),
        ],
        open(5, 1),
    );
    assert!(b.set_skirmish_seats([
        (SIDE_PLAYER, 1, false),
        (SIDE_ENEMY, 2, false),
        (4, 2, true)
    ]));
    for i in 1..5 {
        b.psychedelic_hit(SIDE_PLAYER, Some(0), i, 2);
        assert!(b.is_berserk(b.units[i].id));
    }
    b.tick_status();
    b.agents[1].order = Order::Attack { target: 3 };
    b.agents[1].scan.visit = 27;
    b.psychedelic_hit(SIDE_PLAYER, Some(0), 1, 3);
    assert_eq!(b.agents[1].order, Order::Attack { target: 3 });
    assert_eq!(b.agents[1].scan.visit, 27);
    b.units[4].side = SIDE_ENEMY;
    b.tick_status();
    assert!(b.agents[2].hunting, "computer seat resumes Hunt");
    assert!(!b.agents[3].hunting, "passive map owner");
    assert!(!b.agents[4].hunting, "transferred to a human");
    b.tick_status();
    assert!(b.is_berserk(2));
    b.tick_status();
    assert!(!b.is_berserk(2));
    assert!(!b.agents[1].hunting, "remote human returns to Guard");
    assert_eq!(b.agents[1].order, Order::Idle);
}

#[test]
fn gas_receiver_checks_its_own_house_link_and_immunity() {
    use crate::battle::SIDE_NEUTRAL;
    let mut b = Battle::new(
        7,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_NEUTRAL, KIND_INFANTRY, 1, 0),
            u(3, SIDE_NEUTRAL, KIND_INFANTRY, 2, 0),
            u(4, SIDE_ENEMY, KIND_BASE, 3, 0),
            u(5, SIDE_ENEMY, KIND_TANK, 4, 0),
            u(6, SIDE_PLAYER, KIND_TANK, 5, 0),
            u(7, SIDE_ENEMY, KIND_TANK, 6, 0),
        ],
        open(7, 1),
    );
    b.set_campaign(true);
    b.configure_mission_houses(Some(10), [(20, 10), (10, 30)]);
    b.assign_mission_house(2, 20);
    b.assign_mission_house(3, 30);
    assert!(b.configure_status(
        5,
        StatusBind {
            immune_psionics: true,
            ..Default::default()
        }
    ));
    for i in 0..7 {
        b.psychedelic_hit(SIDE_PLAYER, Some(0), i, 300);
        assert_eq!(
            b.is_berserk(b.units[i].id),
            matches!(i, 2 | 6),
            "receiver {i}"
        );
    }
    // The vehicle that fired has since changed sides.
    b.units[0].side = SIDE_ENEMY;
    b.psychedelic_hit(SIDE_PLAYER, Some(0), 5, 300);
    assert!(!b.is_berserk(6));
}

#[test]
fn temporal_link_drops_when_attacker_stops_aiming() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 1),
        ],
        open(8, 4),
    );
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 100,
            targets: 1,
            range_256: 5 * 256,
            damage: 50,
            rof: 1,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        },
    ));
    assert!(b.configure(
        2,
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
        },
    ));
    let ai = b.index_of(1).unwrap();
    let ti = b.index_of(2).unwrap();
    // Real spawn HP (tank default); do not rewrite unit HP to mask interrupt bugs.
    let hp_spawn = b.units[ti].hp;
    assert!(hp_spawn > 0);
    b.agents[ai].order = Order::Attack { target: 2 };
    assert!(b.status_temporal_acquire(ai, ti));
    assert!(b.is_warped(2));
    assert_eq!(
        b.units[ti].hp, hp_spawn,
        "warp acquire must not change hit points"
    );
    // One erase tick burns budget only; HP stays at the real pre-interrupt value.
    b.tick_status();
    assert!(b.is_warped(2));
    assert_eq!(b.units[ti].hp, hp_spawn);
    let hp_before_interrupt = b.units[ti].hp;
    // Interrupt: attacker goes Idle → link must release next tick without HP change.
    b.agents[ai].order = Order::Idle;
    b.tick_status();
    assert!(
        !b.is_warped(2),
        "chrono link must interrupt when aim is lost"
    );
    assert_eq!(
        b.units[ti].hp, hp_before_interrupt,
        "interrupt must keep real pre-interrupt HP"
    );
}

#[test]
fn a_target_of_a_chrono_weapon_cannot_be_repaired() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 1),
        ],
        open(8, 4),
    );
    b.units[1].hp = 20;
    b.restore_health(2, 5);
    assert_eq!(b.units[1].hp, 25);
    assert!(b.status_temporal_acquire(0, 1));
    assert!(b.is_warped(2));
    b.restore_health(2, 5);
    assert_eq!(b.units[1].hp, 25);
}

#[test]
fn temporal_erases_after_budget() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 1),
        ],
        open(8, 4),
    );
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 100,
            targets: 1,
            range_256: 5 * 256,
            damage: 50,
            rof: 1,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        },
    ));
    assert!(b.configure(
        2,
        UnitSpec {
            max_hp: 10,
            targets: 0,
            range_256: 0,
            damage: 0,
            rof: 0,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        },
    ));
    let ai = b.index_of(1).unwrap();
    let ti = b.index_of(2).unwrap();
    b.agents[ai].order = Order::Attack { target: 2 };
    assert!(b.status_temporal_acquire(ai, ti));
    assert!(b.is_warped(2));
    // erase = 10 * 10 = 100; damage 50 → 2 ticks.
    b.tick_status();
    assert!(b.units[b.index_of(2).unwrap()].hp > 0);
    b.tick_status();
    assert!(
        b.combat_visuals()
            .iter()
            .any(|e| e.target == 2 && e.kind == crate::battle::CombatVisualKind::WarpAway)
    );
    assert!(
        b.index_of(2).is_none() || b.units[b.index_of(2).unwrap()].hp == 0,
        "temporal erase should kill"
    );
}

#[test]
fn erasure_takes_an_attached_charge_with_it() {
    let units = [(1, SIDE_PLAYER), (2, SIDE_ENEMY), (3, SIDE_ENEMY)].map(|(id, side)| Unit {
        id,
        side,
        kind: KIND_INFANTRY,
        hp: 100,
        x: id as i32,
        y: 0,
    });
    let mut b = Battle::new(5, 1, units.to_vec(), vec![false; 5]);
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 100,
            targets: 1,
            range_256: 5 * 256,
            damage: 500,
            rof: 1,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    let arm = WarheadEffects {
        ivan_bomb: true,
        ..WarheadEffects::default()
    };
    assert!(b.warhead_hit(0, 1, 0, 0, Some(arm)).applied_special);
    b.agents[0].order = Order::Attack { target: 2 };
    assert!(b.status_temporal_acquire(0, 1));
    // Ten times the strength goes in two steps, long before the fuse.
    b.tick_status();
    assert!(b.units[1].hp > 0 && b.has_ivan_charge(2));
    b.tick_status();
    assert_eq!(b.units[1].hp, 0);
    assert!(!b.has_ivan_charge(2));
    b.cull_dead();
    assert_eq!(
        b.units.iter().map(|u| (u.id, u.hp)).collect::<Vec<_>>(),
        [(1, 100), (3, 100)]
    );
    assert!(b.impacts().is_empty());
}

#[test]
fn a_vehicle_eaten_from_inside_fires_its_death_weapon_at_the_parasite() {
    use crate::battle::{CrashPayload, UnitAbilityBind};
    use crate::combat::debris::Blast;
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 1),
            u(3, SIDE_ENEMY, KIND_TANK, 2, 1),
            u(4, SIDE_ENEMY, KIND_TANK, 7, 1),
        ],
        open(8, 4),
    );
    let blast = Blast {
        damage: 10_000,
        verses: [1000; 11],
        spread_256: 512,
        edge_1000: 1000,
        affects_allies: true,
        ..Blast::default()
    };
    b.bind_death_payloads(
        1,
        0,
        [Some(CrashPayload {
            blast,
            ..Default::default()
        }); 2],
    );
    let bind = UnitAbilityBind {
        type_key: 1,
        explodes: true,
        ..Default::default()
    };
    assert!(b.configure_abilities(2, bind));
    let bite = ParasiteBite {
        damage: 10_000,
        period: 1,
        ..Default::default()
    };
    assert!(b.status_infest(0, 1, bite));
    for _ in 0..4 {
        b.tick_status();
    }
    assert_eq!(
        b.units.iter().map(|u| u.hp > 0).collect::<Vec<_>>(),
        [false, false, false, true]
    );
    assert_eq!(b.impacts().len(), 1);
    assert!(b.combat_visuals().iter().any(
        |v| v.target == 2 && v.kind == super::super::super::CombatVisualKind::VehicleDeath
    ));
}

#[test]
fn warhead_and_status_ivan_fuse() {
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 1, 1),
        ],
        open(6, 4),
    );
    b.set_combat_damage(CombatDamage {
        ivan_timed_delay: 2,
        ivan_damage: 10_000,
        ..CombatDamage::default()
    });
    let ai = b.index_of(1).unwrap();
    let ti = b.index_of(2).unwrap();
    let r = b.warhead_hit(
        ai,
        ti,
        0,
        0,
        Some(WarheadEffects {
            ivan_bomb: true,
            ..WarheadEffects::default()
        }),
    );
    assert!(!r.detonate_normally);
    assert!(b.has_ivan_charge(2));
    b.tick_status();
    assert!(b.has_ivan_charge(2));
    b.tick_status();
    assert!(!b.has_ivan_charge(2));
    assert!(
        b.index_of(2).is_none_or(|i| b.units[i].hp <= 0),
        "ivan fuse destroys"
    );
}

#[test]
fn early_damage_survives_the_combat_view_reset() {
    let mut b = Battle::new(
        16,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 15, 0),
        ],
        open(16, 2),
    );
    b.set_campaign(true);
    let ti = b.index_of(2).unwrap();
    assert!(b.status_poison(ti, 45, 1));
    let before = b.units[ti].hp;
    b.tick();
    assert!(b.combat_wounds().is_empty());
    let damage = before - b.units[b.index_of(2).unwrap()].hp;
    assert!(damage > 0);
    assert_eq!(
        b.settled_wounds(),
        &[(2, SIDE_ENEMY, KIND_INFANTRY, 1, SIDE_PLAYER, damage)]
    );
}

/// Cross-tick poison: seat kept, wound cleared by advance_projectiles, health once.
#[test]
fn poison_keeps_source_seat_pre_clear_survives_advance() {
    let mut b = Battle::new(
        4,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open(4, 2),
    );
    b.set_campaign(true);
    let ti = b.index_of(2).unwrap();
    b.units[ti].hp = 80;
    let max = b.unit_max_hp(ti);
    assert!(b.status_poison(ti, 45, 1));
    b.tick_status();
    let w = b.combat_wounds();
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].3, 1);
    assert_eq!(w[0].4, SIDE_PLAYER);
    let hp_after = b.units[b.index_of(2).unwrap()].hp;
    assert!(hp_after < 80);
    // Only projectile advance — no second status tick — clears wound + promotes.
    b.advance_projectiles();
    assert!(
        b.combat_wounds().is_empty(),
        "status wound cleared by advance: {:?}",
        b.combat_wounds()
    );
    let ch = b.campaign_health_changes();
    assert_eq!(ch.len(), 1, "poison health once: {ch:?}");
    assert_eq!(ch[0], (2, 80.min(max), hp_after.min(max), max, true));
}

#[test]
fn an_attached_parasite_has_no_recruitment_order_or_world_position() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 1),
            u(3, SIDE_PLAYER, KIND_TANK, 2, 1),
        ],
        open(8, 4),
    );
    assert!(b.inventory_mission(1).is_some());
    assert!(b.status_infest(0, 1, ParasiteBite::default()));
    assert!(b.inventory_mission(1).is_none());
    assert!(b.recruit_mission(1, false).is_none());
    assert_eq!(b.script_recruit_center(&[1]), None);
    assert_eq!(b.script_team_center(&[1, 3]), b.script_team_center(&[3]));
}

#[test]
fn a_locked_boarder_stops_being_a_world_target_during_launch() {
    use crate::battle::Order;
    for order in [Order::Attack { target: 2 }, Order::Guard { target: 2 }] {
        let mut b = Battle::new(
            9,
            4,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
                u(2, SIDE_ENEMY, KIND_INFANTRY, 6, 1),
                u(3, SIDE_PLAYER, KIND_INFANTRY, 7, 1),
            ],
            open(9, 4),
        );
        b.agents[0].order = order;
        assert!(b.can_engage_target(0, 1));
        b.start_boarding(1, 3, true);
        // An existing contact may be visited before the next acquisition pass.
        b.resolve_movers(0..1, false);
        assert_eq!(b.agents[0].order, Order::Idle);
        assert!(!b.can_engage_target(0, 1));
        assert!(b.units[1].hp > 0 && b.units[1].in_parasite_limbo());
        b.agents[0].order = order;
        b.collect_actor_shot(0);
        assert_eq!(b.agents[0].order, Order::Idle);
        assert!(b.shot_buf.is_empty());
        b.agents[0].order = order;
        b.clear_stale_attack_orders();
        assert_eq!(b.agents[0].order, Order::Idle);
    }
}

fn infested_vehicle(rof: u16) -> Battle {
    let mut b = Battle::new(
        8,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 2, 2),
            u(2, SIDE_ENEMY, KIND_TANK, 3, 2),
            u(3, SIDE_PLAYER, KIND_TANK, 5, 2),
        ],
        open(8, 5),
    );
    assert!(b.configure_status(
        1,
        StatusBind {
            suppression_threshold: 5,
            ..Default::default()
        }
    ));
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: default_hp(KIND_TANK),
            targets: crate::battle::TARGETS_GROUND,
            range_256: 512,
            damage: 24,
            rof,
            speed: 1,
            armor: 0,
            verses: [500; 11],
            secondary: None,
        }
    ));
    assert!(b.configure_warhead(
        1,
        0,
        WarheadEffects {
            parasite: true,
            rocker: true,
            ..Default::default()
        }
    ));
    b.ensure_occupancy();
    b.start_boarding(0, 2, false);
    b.finish_boarding(2, b.tick);
    assert!(b.land_parasite(0, 1, 48, 0));
    assert_eq!(b.units[1].hp, default_hp(KIND_TANK) - 12);
    assert!(b.is_infested(2));
    assert!(!b.grip_blocks_action(1));
    assert!(!b.status_infest(2, 1, ParasiteBite::default()));
    b
}

#[test]
fn a_vehicle_bite_uses_primary_verses_and_counts_the_pulse_step_in_reload() {
    for period in [1u16, 7, 60] {
        let mut b = infested_vehicle(period);
        let hp = b.units[1].hp;
        for offset in 1..=period {
            b.tick += 1;
            b.tick_status();
            assert_eq!(b.units[1].hp, hp - if offset == period { 12 } else { 0 });
            if offset == 1 && period > 1 {
                assert_ne!(b.hull_roll_mrad_at(1), 0);
            }
        }
        assert!(b.units[0].in_parasite_limbo());
    }
}

#[test]
fn only_external_hits_over_threshold_prevent_release_while_suppression_lasts() {
    // Six damage against a threshold of five suppresses escape for seven
    // steps. Neither the firing rhythm nor the host's movement is disabled.
    for (source, damage, period, survives) in [
        (3, 5, 1, true),
        (1, 6, 1, true),
        (3, 6, 6, false),
        (3, 6, 7, true),
    ] {
        let mut b = infested_vehicle(period);
        b.units[1].hp = 12 + damage;
        assert_eq!(
            b.power_damage(2, damage, source, SIDE_PLAYER, false),
            damage
        );
        assert!(!b.grip_blocks_action(1));
        for _ in 0..period {
            b.tick += 1;
            b.tick_status();
        }
        assert_eq!(b.units[1].hp, 0);
        assert!(!b.is_infested(2));
        assert_eq!(b.units[0].hp > 0, survives);
        if survives {
            assert_eq!((b.units[0].x, b.units[0].y), (3, 2));
            assert!(!b.grip_blocks_action(0));
        }
    }
}

#[test]
fn repair_clears_an_attached_land_parasite_once_and_stops_future_bites() {
    let mut b = infested_vehicle(1);
    assert!(!b.heal_hitpoints(2, 0));
    assert!(b.is_infested(2));
    assert!(b.heal_hitpoints(2, 1));
    assert_eq!(b.units[0].hp, 0);
    assert!(!b.is_infested(2));
    b.tick += 1;
    b.tick_status();
    assert_eq!(b.units[1].hp, default_hp(KIND_TANK) - 11);
}

#[test]
fn an_unseen_suppression_clock_is_part_of_the_battle_stamp() {
    let mut left = infested_vehicle(7);
    let mut right = infested_vehicle(7);
    assert_eq!(left.sync_stamp(), right.sync_stamp());
    left.parasite_host_damage(2, 3, 6);
    assert_ne!(left.sync_stamp(), right.sync_stamp());
    right.parasite_host_damage(2, 3, 6);
    assert_eq!(left.sync_stamp(), right.sync_stamp());
}

#[test]
fn a_dead_vehicle_passes_its_heading_to_the_surviving_parasite() {
    for heading in [0, 64, 128, 192] {
        let mut b = infested_vehicle(1);
        for id in [1, 2] {
            assert!(b.configure_body_turn(id, 360));
            assert!(b.seed_body_yaw(id, if id == 1 { 32 } else { heading }));
        }
        let yaw = b.body_yaw32(2);
        b.units[1].hp = 1;
        b.tick += 1;
        b.tick_status();
        assert!(!b.is_infested(2));
        assert_eq!(b.body_yaw32(1), yaw);
    }
}

#[test]
fn passive_healing_keeps_the_parasite_but_protection_and_recycling_remove_it() {
    let mut b = infested_vehicle(1);
    assert!(b.heal_mobile(2, 1));
    assert!(b.is_infested(2));
    b.apply_curtain(2, 75, false);
    assert!(!b.is_infested(2));
    assert_eq!(b.units[0].hp, 0);

    let mut b = infested_vehicle(1);
    let refund = b.roster_recycling_value(0);
    assert_eq!(b.release_recycled_host(2), refund);
    assert_eq!(b.release_recycled_host(2), 0);
    assert!(!b.is_infested(2));
    assert_eq!(b.units[0].hp, 0);
}
