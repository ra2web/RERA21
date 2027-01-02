use super::super::{SIDE_ENEMY, SIDE_PLAYER, TARGETS_ALL, Unit, UnitSpec, default_hp};
use super::*;
use alloc::vec;

fn open_map(w: i32, h: i32) -> alloc::vec::Vec<bool> {
    vec![false; (w * h) as usize]
}

fn gun(damage: i32, range_cells: i32, rof: u16) -> UnitSpec {
    UnitSpec {
        max_hp: 200,
        targets: TARGETS_ALL,
        range_256: range_cells.saturating_mul(256),
        damage,
        rof,
        speed: 4,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    }
}

#[test]
fn real_owner_and_borrowed_uniform_use_opposite_alliance_directions() {
    let mut b = Battle::new(
        8,
        6,
        vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                kind: KIND_INFANTRY,
                hp: 100,
                x: 1,
                y: 1,
            },
            Unit {
                id: 2,
                side: SIDE_ENEMY,
                kind: KIND_INFANTRY,
                hp: 100,
                x: 5,
                y: 2,
            },
        ],
        open_map(8, 6),
    );
    b.set_campaign(true);
    b.configure_mission_houses(Some(6), [(6, 9)]);
    b.assign_mission_house(2, 9);
    b.abilities.globals.infantry_disguise[1] = 4;
    assert!(b.configure_abilities(
        2,
        UnitAbilityBind {
            can_disguise: true,
            perma_disguise: true,
            house_side: 1,
            trainable: true,
            cost: 100,
            initial_level: VeteranLevel::Veteran,
            ..Default::default()
        }
    ));
    assert!(b.insignia_for(SIDE_PLAYER, 2).is_none());
    b.configure_mission_houses(Some(6), [(9, 6)]);
    assert!(b.insignia_for(SIDE_PLAYER, 2).is_some());
    b.abilities.rows[1].disguise.as_house = Some(7);
    b.configure_mission_houses(Some(6), [(6, 7)]);
    assert!(b.insignia_for(SIDE_PLAYER, 2).is_none());
    assert!(!b.can_attack_through_disguise(0, 1, true, false));
    assert!(b.configure_abilities(
        1,
        UnitAbilityBind {
            detect_disguise: true,
            detect_disguise_range: 0,
            ..Default::default()
        }
    ));
    assert!(b.can_attack_through_disguise(0, 1, true, false));
    assert!(b.insignia_for(SIDE_PLAYER, 2).is_none());
    b.configure_mission_houses(Some(6), [(7, 6)]);
    assert!(b.insignia_for(SIDE_PLAYER, 2).is_some());
}

#[test]
fn terrain_cover_checks_the_owners_declaration_even_during_a_weapon_flash() {
    let mut b = Battle::new(
        8,
        6,
        vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                kind: KIND_TANK,
                hp: 150,
                x: 1,
                y: 1,
            },
            Unit {
                id: 2,
                side: SIDE_ENEMY,
                kind: KIND_TANK,
                hp: 150,
                x: 5,
                y: 2,
            },
        ],
        open_map(8, 6),
    );
    b.set_campaign(true);
    b.configure_mission_houses(Some(6), [(6, 9)]);
    b.assign_mission_house(2, 9);
    assert!(b.configure_abilities(
        2,
        UnitAbilityBind {
            can_disguise: true,
            trainable: true,
            cost: 100,
            initial_level: VeteranLevel::Veteran,
            ..Default::default()
        }
    ));
    assert!(b.abilities_disguise_as(2, DisguiseKind::Terrain, 1));
    assert!(!b.body_visible_at(SIDE_PLAYER, 1));
    assert!(b.insignia_for(SIDE_PLAYER, 2).is_none());
    b.abilities.rows[1].disguise.flash_until = 10;
    assert!(b.body_visible_at(SIDE_PLAYER, 1));
    assert!(b.insignia_for(SIDE_PLAYER, 2).is_none());
    b.set_house_alliance(6, 9, true);
    assert_eq!(
        b.insignia_for(SIDE_PLAYER, 2),
        Some((VeteranLevel::Veteran, None))
    );
    b.set_house_alliance(6, 9, false);
    assert!(b.insignia_for(SIDE_PLAYER, 2).is_none());
}

#[test]
fn control_centers_follow_type_owner_and_supply_without_replaying_orders() {
    let units = (1..=6)
        .map(|id| Unit {
            id,
            side: if id == 2 || id == 5 {
                SIDE_ENEMY
            } else {
                SIDE_PLAYER
            },
            x: id as i32,
            y: 1,
            hp: 150,
            kind: if id <= 2 { KIND_TANK } else { KIND_BASE },
        })
        .collect();
    let mut b = Battle::new(12, 8, units, open_map(12, 8));
    for id in 1..=6 {
        assert!(b.configure_abilities(
            id,
            UnitAbilityBind {
                powered_unit: id <= 2,
                type_key: if id <= 2 { 10 } else { 11 },
                powers_key: match id {
                    3..=5 => 10,
                    6 => 20,
                    _ => 0,
                },
                ..UnitAbilityBind::default()
            }
        ));
    }
    b.detection_set_power(SIDE_PLAYER, true);
    b.detection_set_power(SIDE_ENEMY, false);
    b.tick_abilities();
    assert!(!b.is_power_offline(1) && !b.is_power_offline(2));
    b.on_cell_entered(1, (2, 2), (2, 1));
    assert!(b.is_power_offline(2));
    assert_eq!(
        b.ability_pulses(),
        &[AbilityPulse::PowerOffline {
            id: 2,
            offline: true,
            from_center: false
        }]
    );
    assert_eq!(b.order_move(&[1], 3, 6, false), 1);
    assert_eq!(b.order_move(&[1], 8, 7, true), 1);
    assert!(b.set_building_turned_on(3, false));
    b.clear_ability_pulses();
    b.tick_abilities();
    assert!(!b.is_power_offline(1));
    assert!(b.set_building_turned_on(4, false));
    b.tick_abilities();
    assert_eq!(
        b.ability_pulses(),
        &[AbilityPulse::PowerOffline {
            id: 1,
            offline: true,
            from_center: true
        }]
    );
    assert_eq!(b.order_move(&[1], 3, 6, false), 0);
    assert_eq!(b.order_attack(&[1], 2, false), 0);
    b.clear_ability_pulses();
    b.tick_abilities();
    assert!(b.ability_pulses().is_empty());
    b.detection_set_power(SIDE_ENEMY, true);
    b.tick_abilities();
    assert!(b.is_power_offline(1) && !b.is_power_offline(2));
    assert!(b.set_building_turned_on(4, true));
    b.tick_abilities();
    assert!(!b.is_power_offline(1));
    assert!(matches!(b.agents[0].order, Order::Idle));
    assert_eq!(b.order_move(&[1], 3, 6, false), 1);
    b.detection_set_power(SIDE_PLAYER, false);
    b.tick_abilities();
    assert!(b.is_power_offline(1) && !b.is_power_offline(2));
}

fn promotion_battle() -> Battle {
    let units = (1..=5)
        .map(|id| Unit {
            id,
            side: if id <= 2 { SIDE_PLAYER } else { SIDE_ENEMY },
            x: id as i32 - 1,
            y: 0,
            hp: default_hp(KIND_TANK),
            kind: KIND_TANK,
        })
        .collect();
    let mut b = Battle::new(6, 1, units, open_map(6, 1));
    for (id, cost) in [(1, 100), (2, 300), (3, 150), (4, 300), (5, 600)] {
        assert!(b.configure_abilities(
            id,
            UnitAbilityBind {
                cost,
                trainable: id != 2,
                ..UnitAbilityBind::default()
            }
        ));
    }
    b
}

#[test]
fn starting_rank_is_silent_and_earned_promotions_share_one_tick() {
    use crate::battle::CombatVisualKind;
    let mut b = promotion_battle();
    assert!(b.seed_veterancy(1, 50));
    assert!(b.seed_veterancy(2, 200));
    b.tick_abilities();
    assert_eq!(b.veteran_level(2), Some(VeteranLevel::Elite));
    assert_eq!(b.elite_promotion_tick(2), None);
    assert!(b.ability_pulses().is_empty());
    assert!(b.combat_visuals().is_empty());

    assert!(b.abilities_award_kill(1, 3));
    assert_eq!(b.veteran_level(1), Some(VeteranLevel::Veteran));
    assert!(!b.abilities_award_kill(1, 3));
    assert!(b.abilities_award_kill(1, 4));
    assert_eq!(b.veteran_level(1), Some(VeteranLevel::Elite));
    assert_eq!(b.elite_promotion_tick(1), None);
    b.tick = 31;
    b.tick_abilities();
    assert_eq!(b.elite_promotion_tick(1), Some(31));
    assert_eq!(
        b.ability_pulses(),
        &[AbilityPulse::Promoted {
            id: 1,
            level: VeteranLevel::Elite
        }]
    );
    assert_eq!(b.combat_visuals().len(), 1);
    let event = b.combat_visuals()[0];
    assert_eq!(
        (event.target, event.tick, event.kind),
        (1, 31, CombatVisualKind::Promoted { elite: true })
    );

    b.clear_ability_pulses();
    assert!(b.configure_abilities(
        1,
        UnitAbilityBind {
            cost: 100,
            trainable: true,
            initial_level: VeteranLevel::Veteran,
            ..Default::default()
        }
    ));
    b.tick = 32;
    b.tick_abilities();
    assert_eq!(b.veteran_level(1), Some(VeteranLevel::Elite));
    assert_eq!(b.elite_promotion_tick(1), Some(31));
    assert!(b.ability_pulses().is_empty());
}

#[test]
fn elite_rebind_rebuilds_inherited_passives_and_reports_organic() {
    let mut b = promotion_battle();
    let mut bind = UnitAbilityBind {
        cost: 100,
        trainable: true,
        organic: true,
        veteran_bits: ability_bits::C4 | ability_bits::SENSORS | ability_bits::SELF_HEAL,
        elite_bits: ability_bits::RADAR_INVISIBLE | ability_bits::CRUSHER,
        ..Default::default()
    };
    assert!(b.configure_abilities(1, bind));
    assert!(!b.abilities.rows[0].c4);
    assert!(b.seed_veterancy(1, 200));
    assert_eq!(b.rank_display(1), Some((VeteranLevel::Elite, None, true)));
    for expected in [true, false, true] {
        if !expected {
            bind.veteran_bits = 0;
        } else {
            bind.veteran_bits = ability_bits::C4 | ability_bits::SENSORS | ability_bits::SELF_HEAL;
        }
        assert!(b.configure_abilities(1, bind));
        let row = &b.abilities.rows[0];
        assert_eq!(row.c4, expected);
        assert_eq!(row.detect.sensors, expected);
        assert_eq!(row.self_heal.enabled, expected);
        assert!(row.detect.radar_invisible && row.radar_invisible && row.crusher);
    }
}

#[test]
fn mission_house_quotes_and_directed_alliances_precede_tactical_side() {
    let mut b = promotion_battle();
    b.set_campaign(true);
    b.configure_mission_houses(Some(11), [(11, 13)]);
    for id in [1, 3, 4, 5] {
        b.assign_mission_house(id, 10 + id);
        assert!(b.configure_abilities(
            id,
            UnitAbilityBind {
                type_key: id as u16,
                trainable: true,
                cost: 100,
                ..Default::default()
            }
        ));
    }
    b.set_experience_prices(SIDE_ENEMY, [(1, 100), (3, 300), (4, 300), (5, 300)]);
    b.set_mission_experience_prices(14, [(1, 50), (4, 75)]);
    b.set_mission_experience_prices(15, [(1, 200), (5, 300)]);
    assert_eq!(b.selection_cost(1), Some(100));
    assert_eq!(b.selection_cost(4), Some(75));
    assert_eq!(b.selection_cost(5), Some(300));
    assert_eq!(b.selection_cost(999), None);
    assert!(!b.abilities_award_kill(1, 3));
    assert!(!b.abilities_award_kill(1, 4));
    assert_eq!(b.abilities.rows[0].veteran.xp, 150);
    assert!(b.abilities_award_kill(1, 5));
    assert_eq!(b.veteran_level(1), Some(VeteranLevel::Veteran));
    assert_eq!(b.abilities.rows[0].veteran.xp, 0);
}

#[test]
fn missile_owner_gets_credit_but_allied_and_excluded_kills_never_train() {
    let mut b = promotion_battle();
    let missile = b.index_of(2).unwrap();
    b.agents[missile].naval.missile_spawn = true;
    b.agents[missile].sortie_home = 1;
    assert!(b.configure_abilities(
        5,
        UnitAbilityBind {
            cost: 600,
            dont_score: true,
            ..Default::default()
        }
    ));
    assert!(!b.abilities_note_kill(1, 2, true));
    assert!(!b.abilities_award_kill(2, 5));
    assert_eq!(b.veteran_level(1), Some(VeteranLevel::None));
    assert!(b.abilities_award_kill(2, 4));
    assert_eq!(b.veteran_level(1), Some(VeteranLevel::Veteran));
    assert_eq!(b.veteran_level(2), Some(VeteranLevel::None));
    b.tick_abilities();
    assert_eq!(
        b.ability_pulses(),
        &[AbilityPulse::Promoted {
            id: 1,
            level: VeteranLevel::Veteran
        }]
    );
    assert_eq!(b.elite_promotion_tick(1), None);
}

#[test]
fn innate_and_promoted_self_healers_share_one_scenario_clock() {
    let hp = default_hp(KIND_TANK);
    let units = (1..=5)
        .map(|id| Unit {
            id,
            side: if id == 2 { SIDE_ENEMY } else { SIDE_PLAYER },
            x: id as i32 - 1,
            y: 0,
            hp,
            kind: KIND_TANK,
        })
        .collect();
    let mut b = Battle::new(6, 1, units, open_map(6, 1));
    let mut globals = AbilityGlobals::default();
    globals.repair.self_heal_period = 14;
    globals.repair.u_repair_period = 3;
    b.set_ability_globals(globals);
    for id in 1..=5 {
        assert!(b.configure_abilities(
            id,
            UnitAbilityBind {
                self_healing: id <= 2 || id == 5,
                trainable: true,
                veteran_bits: ability_bits::SELF_HEAL,
                ..UnitAbilityBind::default()
            }
        ));
    }
    for tick in 30..=57 {
        b.tick = tick;
        match tick {
            30 => b.units[0].hp -= 3,
            39 => b.units[1].hp -= 1,
            42 => {
                b.units[2].hp -= 3;
                b.units[3].hp -= 3;
                b.units[4].hp = 0;
                assert!(b.abilities_promote(3, 1));
            }
            _ => {}
        }
        b.tick_self_heal();
        let pulses = i32::from(tick >= 43) + i32::from(tick >= 57);
        assert_eq!(b.units[0].hp, hp - 3 + pulses);
        assert_eq!(b.units[1].hp, hp - i32::from((39..43).contains(&tick)));
        if tick >= 42 {
            assert_eq!(b.units[2].hp, hp - 3 + pulses);
            assert_eq!(b.units[3].hp, hp - 3);
            assert_eq!(b.units[4].hp, 0);
        }
    }
}

#[test]
fn authored_sight_and_promotions_use_the_full_radius() {
    let mut b = Battle::new(
        2,
        1,
        vec![Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 200,
            kind: KIND_TANK,
        }],
        open_map(2, 1),
    );
    for sight in [0, 11, 12, 50, u16::MAX] {
        assert_eq!(b.effective_sight_cells(1, sight), sight);
    }
    let mut globals = AbilityGlobals::default();
    globals.veteran.sight = VeteranRate::from_parts(2 * VeteranRate::SCALE);
    b.set_ability_globals(globals);
    assert!(b.configure_abilities(
        1,
        UnitAbilityBind {
            trainable: true,
            cost: 100,
            veteran_bits: ability_bits::SIGHT,
            ..UnitAbilityBind::default()
        }
    ));
    assert_eq!(b.effective_sight_cells(1, 12), 12);
    assert!(b.abilities_promote(1, 1));
    assert_eq!(b.effective_sight_cells(1, 12), 24);
    assert_eq!(b.effective_sight_cells(1, u16::MAX), u16::MAX);
}

#[test]
fn elite_primary_swaps_on_promote_and_fires() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 1,
                y: 1,
                hp: 200,
                kind: KIND_TANK,
            },
            Unit {
                id: 9,
                side: SIDE_ENEMY,
                x: 4,
                y: 1,
                hp: default_hp(KIND_INFANTRY),
                kind: KIND_INFANTRY,
            },
        ],
        open_map(8, 4),
    );
    b.set_campaign(true);
    assert!(b.configure(1, gun(30, 5, 8)));
    let mut bind = UnitAbilityBind {
        cost: 100,
        trainable: true,
        ..UnitAbilityBind::default()
    };
    bind.set_elite_weapons(
        WeaponSpec {
            targets: TARGETS_ALL,
            range_256: 6 * 256,
            damage: 55,
            rof: 6,
            verses: [1000; 11],
        },
        None,
        Ballistics::default(),
        Ballistics::default(),
    );
    assert!(b.configure_abilities(1, bind));
    assert_eq!(
        b.agents[b.index_of(1).unwrap()]
            .spec
            .as_ref()
            .unwrap()
            .damage,
        30,
        "rook primary until elite"
    );
    assert!(b.abilities_promote(1, 2));
    assert_eq!(b.veteran_level(1), Some(VeteranLevel::Elite));
    assert_eq!(
        b.agents[b.index_of(1).unwrap()]
            .spec
            .as_ref()
            .unwrap()
            .damage,
        55,
        "ElitePrimary applied on promote"
    );
    let before = b.units[b.index_of(9).unwrap()].hp;
    b.attack(&[1], 9);
    let mut hit = false;
    for _ in 0..48 {
        b.tick();
        if b.shots().iter().any(|s| s.from == 1) {
            hit = true;
            break;
        }
    }
    assert!(hit, "elite pack must be live for combat");
    let after = b.units[b.index_of(9).unwrap()].hp;
    assert!(
        before - after >= 50,
        "elite damage must land; delta={}",
        before - after
    );
}

#[test]
fn dont_score_and_berserk_friendly_from_bind() {
    let mut b = Battle::new(
        6,
        4,
        vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 1,
                y: 1,
                hp: 200,
                kind: KIND_TANK,
            },
            Unit {
                id: 2,
                side: SIDE_PLAYER,
                x: 2,
                y: 1,
                hp: 200,
                kind: KIND_TANK,
            },
            Unit {
                id: 3,
                side: SIDE_ENEMY,
                x: 4,
                y: 1,
                hp: 200,
                kind: KIND_TANK,
            },
        ],
        open_map(6, 4),
    );
    assert!(b.configure(1, gun(20, 5, 8)));
    assert!(b.configure(2, gun(20, 5, 8)));
    assert!(b.configure(3, gun(20, 5, 8)));
    assert!(b.configure_abilities(
        1,
        UnitAbilityBind {
            cost: 100,
            trainable: true,
            ..UnitAbilityBind::default()
        },
    ));
    assert!(b.configure_abilities(
        2,
        UnitAbilityBind {
            cost: 80,
            trainable: true,
            dont_score: true,
            berserk_friendly: true,
            ..UnitAbilityBind::default()
        },
    ));
    assert!(b.configure_abilities(
        3,
        UnitAbilityBind {
            cost: 90,
            trainable: true,
            ..UnitAbilityBind::default()
        },
    ));
    assert!(!b.abilities_award_kill(1, 2), "DontScore blocks XP");
    let ai = b.index_of(1).unwrap();
    assert_eq!(b.abilities.rows[ai].veteran.xp, 0);
    // The return value indicates a promotion. This kill banks 90 XP
    // toward the 301 XP threshold without advancing rank.
    assert!(!b.abilities_award_kill(1, 3));
    assert_eq!(b.abilities.rows[ai].veteran.xp, 90);
    assert!(!b.abilities_award_kill(1, 3));
    assert_eq!(b.abilities.rows[ai].veteran.xp, 90);
    // BerserkFriendly target: combat_may_target rejects when attacker is berserk.
    let ti = b.index_of(2).unwrap();
    // Without berserk, AttackFriendlies=false → friendly blocked.
    assert!(!b.combat_may_target(ai, ti));
}

#[test]
fn gunner_and_rider_configure_then_fire() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 1,
                y: 1,
                hp: default_hp(KIND_INFANTRY),
                kind: KIND_INFANTRY,
            },
            Unit {
                id: 3,
                side: SIDE_PLAYER,
                x: 1,
                y: 2,
                hp: 300,
                kind: KIND_TANK,
            },
            Unit {
                id: 9,
                side: SIDE_ENEMY,
                x: 5,
                y: 2,
                hp: default_hp(KIND_INFANTRY),
                kind: KIND_INFANTRY,
            },
        ],
        open_map(8, 4),
    );
    b.set_campaign(true);
    let mode0 = (
        WeaponSpec {
            targets: TARGETS_ALL,
            range_256: 5 * 256,
            damage: 10,
            rof: 8,
            verses: [1000; 11],
        },
        WeaponSpec {
            targets: 0,
            range_256: 0,
            damage: 0,
            rof: 0,
            verses: [1000; 11],
        },
        Ballistics::default(),
        Ballistics::default(),
    );
    let mode1 = (
        WeaponSpec {
            targets: TARGETS_ALL,
            range_256: 4 * 256,
            damage: 25,
            rof: 6,
            verses: [1000; 11],
        },
        mode0.1,
        Ballistics::default(),
        Ballistics::default(),
    );
    assert!(b.configure(3, gun(10, 5, 8)));
    assert!(b.configure(1, gun(15, 4, 5)));
    assert!(b.configure_abilities(3, UnitAbilityBind::default()));
    assert!(b.configure_abilities(1, UnitAbilityBind::default()));
    assert!(b.configure_gunner(3, &[mode0, mode1]));
    assert!(b.configure_open_topped(3, true));
    assert!(b.configure_rider(1, 1, -1, true, true));
    assert!(b.configure_lift(3, 1, 1, 1));
    assert!(b.board(&[(1, 1)], 3, 1, 1));
    assert_eq!(
        b.agents[b.index_of(3).unwrap()]
            .spec
            .as_ref()
            .unwrap()
            .damage,
        25,
        "passenger IFVMode=1"
    );
    let before = b.units[b.index_of(9).unwrap()].hp;
    b.attack(&[3], 9);
    // The passenger can reload before the host hits. Attribute every
    // wound, including repeat shots, up to the first hit from each.
    let mut launched = [false; 2];
    let mut wounds = [None; 2];
    let mut inflicted = 0;
    for _ in 0..48 {
        b.tick();
        for (slot, id) in [1, 3].into_iter().enumerate() {
            launched[slot] |= b.shots().iter().any(|s| s.from == id && s.to == 9);
            for w in b.combat_wounds().iter().filter(|w| w.3 == id && w.0 == 9) {
                assert!(launched[slot]);
                assert_eq!(w.5, [15, 25][slot]);
                inflicted += w.5;
                wounds[slot] = Some(w.5);
            }
        }
        if wounds.iter().all(Option::is_some) {
            break;
        }
    }
    assert_eq!(launched, [true, true]);
    assert_eq!(wounds, [Some(15), Some(25)]);
    let after = b.units[b.index_of(9).unwrap()].hp;
    assert_eq!(before - after, inflicted);
}

fn electric_pair() -> Battle {
    electric_scene((9, 9))
}

fn electric_scene(enemy: (i32, i32)) -> Battle {
    use crate::battle::WarheadEffects;
    let mut b = Battle::new(
        10,
        10,
        vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                hp: 100,
                kind: KIND_INFANTRY,
                x: 4,
                y: 4,
            },
            Unit {
                id: 2,
                side: SIDE_PLAYER,
                hp: 200,
                kind: KIND_BASE,
                x: 3,
                y: 3,
            },
            Unit {
                id: 3,
                side: SIDE_ENEMY,
                hp: 200,
                kind: KIND_TANK,
                x: enemy.0,
                y: enemy.1,
            },
        ],
        open_map(10, 10),
    );
    b.set_campaign(true);
    b.configure_mission_houses(Some(4), []);
    b.assign_mission_house(1, 4);
    b.assign_mission_house(2, 4);
    b.assign_mission_house(3, 5);
    assert!(b.reserve_structure(2, 1, 1));
    let mut loadout = gun(7, 1, 11);
    loadout.secondary = Some(WeaponSpec {
        targets: TARGETS_ALL,
        range_256: 470,
        damage: 12,
        rof: 25,
        verses: [1000; 11],
    });
    assert!(b.configure(2, loadout));
    loadout.range_256 = 3 * 256;
    assert!(b.configure(1, loadout));
    assert!(b.configure_warhead(
        1,
        1,
        WarheadEffects {
            electric_assault: true,
            ..Default::default()
        }
    ));
    assert!(b.configure_abilities(
        2,
        UnitAbilityBind {
            overpower: true,
            ..Default::default()
        }
    ));
    b.scenario_ground_guard(1, 26);
    b.set_control_power(true);
    // Placement precedes the first mission visit. A sentry must stay idle
    // until that visit, even with a compatible neighbour already present.
    b.visit_ground_guard(0);
    assert_eq!(b.agents[0].order, Order::Idle);
    b.tick = b.agents[0].scan.visit;
    b
}

#[test]
fn electric_guard_supplies_the_tower_and_restores_primary_on_departure() {
    let mut b = electric_pair();
    assert_eq!(b.select_engage_weapon(1, 2).unwrap().0, 0);
    assert_eq!(b.select_engage_weapon(0, 2).unwrap().0, 0);
    b.visit_ground_guard(0);
    assert!(matches!(b.agents[0].order, Order::Guard { target: 2 }));
    assert_eq!(b.select_engage_weapon(0, 1).unwrap().0, 1);
    for _ in 0..2 {
        let hit = b.warhead_hit(0, 1, 12, 1, None);
        assert!(hit.applied_special && !hit.detonate_normally);
    }
    assert_eq!(b.units[1].hp, 200);
    assert_eq!(b.abilities.rows[1].overpower.charger_count(), 1);
    assert!(b.is_overpowered(2));
    assert_eq!(b.select_engage_weapon(1, 2).unwrap().0, 1);
    assert_eq!(b.ground_attack_slot(2, 4, 4), Some(1));
    assert_eq!(b.ground_attack_reach(&[2], 4, 4), Some(true));
    b.agents[0].order = Order::Move { x: 6, y: 6 };
    b.tick_overpower();
    assert!(!b.is_overpowered(2));
    assert_eq!(b.select_engage_weapon(1, 2).unwrap().0, 0);
    assert_eq!(b.adjacent_receiver(0), None);
}

#[test]
fn automatic_charging_yields_to_a_nearby_enemy_and_resumes_after_loss() {
    let mut b = electric_scene((6, 4));
    b.set_infantry_attack_ticks(14);
    b.set_passive_search(27, None);
    b.set_house_alliance(4, 5, true);
    let mut scan = b.agents[0].scan;
    let mut rng = b.scenario_rng.clone();
    let due = b.tick + 14 + rng.range(0..=2);
    b.visit_ground_guard(0);
    assert_eq!(b.agents[0].scan.visit, due);
    assert_eq!(b.scenario_rng, rng);
    assert!(b.overpower_charge(2, 1));
    b.agents[0].cooldown = 10;
    b.set_house_alliance(4, 5, false);
    b.tick = due - 1;
    b.visit_ground_guard(0);
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
    b.tick = due;
    b.visit_ground_guard(0);
    assert_eq!(b.agents[0].order, Order::Attack { target: 3 });
    assert_eq!(b.agents[0].cooldown, 10);
    scan.visit = due + 14 + rng.range(0..=2);
    assert_eq!(b.agents[0].scan, scan);
    assert_eq!(b.scenario_rng, rng);
    b.tick_overpower();
    assert!(!b.is_overpowered(2));

    b.units[2].hp = 0;
    b.expire_combat_target(3);
    b.tick = b.agents[0].scan.visit;
    b.agents[0].cooldown = 0;
    b.visit_ground_guard(0);
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
    assert!(!b.is_overpowered(2), "a fresh bolt must reach the receiver");
    assert!(b.overpower_charge(2, 1));
    assert!(b.is_overpowered(2));
}

#[test]
fn an_electric_sentry_keeps_its_sticky_post_when_a_threat_interrupts_charging() {
    let mut b = electric_scene((6, 4));
    b.scenario_sticky(1);
    b.set_house_alliance(4, 5, true);
    assert!(b.visit_electric_guard(0));
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
    b.set_house_alliance(4, 5, false);
    assert!(b.visit_electric_guard(0));
    assert_eq!(b.agents[0].order, Order::Attack { target: 3 });
    assert!(b.is_sticky_watch(0));
    b.units[2].hp = 0;
    b.expire_tracked_target(3);
    assert!(b.visit_electric_guard(0));
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
    assert!(b.is_sticky_watch(0));
}

#[test]
fn an_enemy_in_range_preempts_the_first_charge_but_not_a_forced_order() {
    let mut b = electric_scene((6, 4));
    b.visit_ground_guard(0);
    assert_eq!(b.agents[0].order, Order::Attack { target: 3 });
    assert_eq!(b.select_engage_weapon(0, 2).unwrap().0, 0);
    assert_eq!(b.order_force_attack(&[1], 2, false), 1);
    b.tick = b.agents[0].scan.visit;
    b.visit_ground_guard(0);
    b.visit_mobile_search(0);
    assert_eq!(b.agents[0].order, Order::Attack { target: 2 });
    assert_eq!(b.select_engage_weapon(0, 1).unwrap().0, 1);
}

#[test]
fn charging_a_single_weapon_receiver_keeps_its_primary_and_target_rules() {
    let mut b = electric_pair();
    b.agents[1].spec.as_mut().unwrap().secondary = None;
    let before = b.select_engage_weapon(1, 2).unwrap();
    let stats = (before.0, before.1.damage, before.1.range_256);
    b.visit_ground_guard(0);
    assert!(b.overpower_charge(2, 1));
    assert!(b.is_overpowered(2));
    let after = b.select_engage_weapon(1, 2).unwrap();
    assert_eq!((after.0, after.1.damage, after.1.range_256), stats);
    assert_eq!(b.ground_attack_slot(2, 4, 3), Some(0));
    assert_eq!(b.ground_attack_reach(&[2], 4, 3), Some(true));
    assert_eq!(b.ground_attack_reach(&[2], 9, 9), None);
    b.agents[1].spec.as_mut().unwrap().verses.fill(0);
    assert!(b.select_engage_weapon(1, 2).is_none());
}

#[test]
fn electric_guard_requires_an_enabled_adjacent_receiver_of_its_house() {
    let mut b = electric_pair();
    assert_eq!(b.adjacent_receiver(0), Some(2));
    b.assign_mission_house(2, 7);
    assert_eq!(b.adjacent_receiver(0), None);
    b.assign_mission_house(2, 4);
    b.units[0].x = 5;
    assert_eq!(b.adjacent_receiver(0), None);
    b.units[0].x = 4;
    assert!(b.configure_abilities(2, UnitAbilityBind::default()));
    assert_eq!(b.adjacent_receiver(0), None);
    assert!(!b.overpower_charge(2, 1));
    assert!(!b.abilities.rows[1].overpower.enabled);
}

#[test]
fn electric_links_do_not_survive_stop_transfer_death_or_loss_of_reach() {
    for interruption in 0..4 {
        let mut b = electric_pair();
        b.visit_ground_guard(0);
        assert!(b.overpower_charge(2, 1));
        b.tick_overpower();
        assert!(b.is_overpowered(2));
        match interruption {
            0 => b.script_stop(SIDE_PLAYER, &[1]),
            1 => b.assign_mission_house(2, 7),
            2 => b.units[0].hp = 0,
            _ => {
                // Rebinding the weapon can shorten its reach without changing
                // the current contact id.
                let mut spec = b.agents[0].spec.unwrap();
                spec.secondary.as_mut().unwrap().range_256 = 1;
                assert!(b.configure(1, spec));
            }
        }
        b.tick_overpower();
        assert!(!b.is_overpowered(2));
        assert!(b.abilities.electric_links.is_empty());
    }
}

#[test]
fn restoring_grid_supply_reactivates_a_live_contact_without_another_bolt() {
    use crate::battle::Special;
    let mut b = electric_pair();
    assert!(b.configure_special(
        2,
        Special {
            powered: true,
            ..Default::default()
        }
    ));
    b.visit_ground_guard(0);
    let off = b.sync_stamp();
    assert!(b.overpower_charge(2, 1));
    let on = b.sync_stamp();
    assert_ne!(off, on);
    assert!(!b.overpower_charge(2, 1));
    assert_eq!(on, b.sync_stamp());
    assert!(b.is_overpowered(2));
    b.set_control_power(false);
    b.tick_overpower();
    assert!(!b.is_overpowered(2));
    assert!(!b.weapon_powered(1));
    assert_eq!(b.abilities.rows[1].overpower.charger_count(), 1);
    b.set_control_power(true);
    b.tick_overpower();
    assert!(b.weapon_powered(1));
    assert!(b.is_overpowered(2));
    assert_eq!(b.abilities.rows[1].overpower.charger_count(), 1);
}

#[test]
fn control_manager_survives_weapon_promotion_and_elite_placement() {
    use super::super::Special;
    let unit = |id, side, x| Unit {
        id,
        side,
        kind: KIND_INFANTRY,
        hp: 100,
        x,
        y: 1,
    };
    for placed in [false, true] {
        let mut b = Battle::new(
            20,
            4,
            vec![
                unit(1, SIDE_PLAYER, 1),
                unit(2, SIDE_ENEMY, 3),
                unit(3, SIDE_ENEMY, 13),
            ],
            open_map(20, 4),
        );
        b.set_campaign(true);
        assert!(b.configure(1, gun(1, 7, 17)));
        assert!(b.configure_special(
            1,
            Special {
                capacity: 1,
                ..Special::default()
            }
        ));
        let mut bind = UnitAbilityBind {
            cost: 100,
            trainable: true,
            ..Default::default()
        };
        bind.set_elite_weapons(
            WeaponSpec {
                targets: TARGETS_ALL,
                range_256: 14 * 256,
                damage: 10,
                rof: 23,
                verses: [1000; 11],
            },
            None,
            Ballistics::default(),
            Ballistics::default(),
        );
        if placed {
            b.place_veterancy(1, 200);
        }
        assert!(b.configure_abilities(1, bind));
        if !placed {
            assert!(b.control_fire(0, 1));
            let delay = b.agents[0].cooldown;
            assert!(b.abilities_promote(1, 2));
            assert!(b.is_controlled(2));
            assert_eq!(b.agents[0].cooldown, delay);
        }
        let weapon = b.agents[0].spec.as_ref().unwrap();
        assert_eq!(
            (weapon.range_256, weapon.rof, weapon.damage),
            (14 * 256, 23, 10)
        );
        assert_eq!(b.control_load(1).unwrap().capacity, 1);
        assert!(b.control_fire(0, 2));
        assert!(!b.is_controlled(2));
        assert!(b.is_controlled(3));
        assert_eq!(b.control_load(1).unwrap().held, 1);
    }
}

#[test]
fn earned_weapon_change_keeps_the_link_but_uses_the_new_payload() {
    use super::super::{Special, WarheadEffects};
    let mut b = promotion_battle();
    b.set_projectile_payloads(&[
        WarheadEffects {
            mind_control: true,
            ..Default::default()
        },
        WarheadEffects::default(),
    ]);
    assert!(b.configure(1, gun(1, 7, 17)));
    assert!(b.configure_special(
        1,
        Special {
            capacity: 1,
            ..Default::default()
        }
    ));
    assert!(b.configure_ballistics(
        1,
        Ballistics {
            payload_id: 1,
            ..Default::default()
        },
        Ballistics::default()
    ));
    let mut bind = UnitAbilityBind {
        cost: 100,
        trainable: true,
        ..Default::default()
    };
    bind.set_elite_weapons(
        WeaponSpec {
            targets: TARGETS_ALL,
            range_256: 7 * 256,
            damage: 30,
            rof: 9,
            verses: [1000; 11],
        },
        None,
        Ballistics {
            payload_id: 2,
            ..Default::default()
        },
        Ballistics::default(),
    );
    assert!(b.configure_abilities(1, bind));
    assert!(b.uses_control_weapon(1));
    assert!(b.control_fire(0, 2));
    assert!(b.abilities_award_kill(1, 5));
    assert_eq!(b.veteran_level(1), Some(VeteranLevel::Elite));
    assert!(!b.uses_control_weapon(1));
    assert!(b.is_controlled(3));
    assert_eq!(b.control_load(1).unwrap().held, 1);
    let (units, control) = b.order_attack_with_feedback(&[1], 4);
    assert_eq!(units, &[1]);
    assert!(!control);
    let hp = b.units[3].hp;
    for _ in 0..25 {
        b.tick();
    }
    assert!(b.units[3].hp < hp);
    assert!(b.is_controlled(3));
    assert!(!b.is_controlled(4));
}

#[test]
fn a_control_payload_without_a_manager_neither_captures_nor_deals_slot_damage() {
    let mut b = promotion_battle();
    b.set_projectile_payloads(&[super::super::WarheadEffects {
        mind_control: true,
        ..Default::default()
    }]);
    assert!(b.configure(1, gun(3, 7, 17)));
    assert!(b.configure_ballistics(
        1,
        Ballistics {
            payload_id: 1,
            ..Default::default()
        },
        Ballistics::default()
    ));
    assert!(!b.uses_control_weapon(1));
    let hp = b.units[3].hp;
    let (_, control) = b.order_attack_with_feedback(&[1], 4);
    assert!(!control);
    for _ in 0..30 {
        b.tick();
        assert!(b.shots().iter().all(|s| s.from != 1));
    }
    assert_eq!(b.units[3].hp, hp);
    assert!(!b.is_controlled(4));
}

#[test]
fn chrono_source_protection_skips_healing_without_resetting_the_pulse() {
    let unit = Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 0,
        y: 0,
        kind: KIND_TANK,
        hp: 10,
    };
    let mut b = Battle::new(4, 1, vec![unit], open_map(4, 1));
    b.set_campaign(true);
    let mut globals = AbilityGlobals::default();
    globals.repair.self_heal_period = 3;
    b.set_ability_globals(globals);
    assert!(b.configure_abilities(
        1,
        UnitAbilityBind {
            self_healing: true,
            ..UnitAbilityBind::default()
        }
    ));
    b.hold_chrono(1, 9);
    assert!(b.power_arm_invulnerable(1, 9));
    for tick in 1..=7 {
        b.tick = tick;
        if tick == 5 {
            assert!(b.power_clear_invulnerable(1));
            assert_eq!(b.settle_chrono(1, 2, 0, Some(4)), None);
            assert_eq!(b.units[0].x, 2);
            b.apply_curtain(1, 10, false);
        }
        assert!(b.in_chrono_transition(1));
        assert!(b.status_invulnerable(1));
        assert_eq!(b.chrono_source_held(0), tick < 5);
        b.tick_self_heal();
        assert_eq!(b.units[0].hp, 10 + i32::from(tick == 7));
    }
}
