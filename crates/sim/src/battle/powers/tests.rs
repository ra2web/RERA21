use super::*;
use crate::battle::{KIND_TANK, Special, Unit, UnitSpec};
use alloc::vec;

fn open(units: Vec<Unit>) -> Battle {
    let n = (12 * 12) as usize;
    let mut b = Battle::new(12, 12, units, vec![false; n]);
    b.set_campaign(true);
    b
}

#[test]
fn mutation_blast_hits_each_slot_once_and_births_use_the_casting_house() {
    use crate::battle::{CombatVisualKind, UnitAbilityBind, WarheadEffects};
    use crate::combat::debris::Blast;

    let infantry = |id, x| Unit {
        id,
        side: SIDE_ENEMY,
        x,
        y: 3,
        hp: 100,
        kind: KIND_INFANTRY,
    };
    let tank = Unit {
        id: 7,
        side: SIDE_PLAYER,
        x: 4,
        y: 4,
        hp: 300,
        kind: KIND_TANK,
    };
    let mut b = open(vec![
        infantry(1, 3),
        infantry(2, 3),
        infantry(3, 3),
        infantry(4, 4),
        infantry(5, 5),
        infantry(6, 10),
        tank,
    ]);
    let spec = UnitSpec {
        max_hp: 300,
        targets: 0,
        range_256: 0,
        damage: 0,
        rof: 1,
        speed: 4,
        armor: 4,
        verses: [1000; 11],
        secondary: None,
    };
    assert!(b.configure(7, spec));
    let animal = UnitAbilityBind {
        not_human: true,
        ..Default::default()
    };
    assert!(b.configure_abilities(4, animal));
    b.set_mutation_animation(13, 3);
    b.set_ion_ticks(5);
    b.power_visual(SIDE_PLAYER, 3, 3, crate::battle::PowerPhase::Mutate);
    let mut verses = [0; 11];
    verses[0] = 1000;
    let blast = Blast {
        damage: 10_000,
        spread_256: 5 * 256,
        edge_1000: 1000,
        verses,
        infantry_death: 9,
        affects_allies: true,
        ..Default::default()
    };
    let caster = crate::battle::DamageOwner {
        side: SIDE_PLAYER,
        house: Some(7),
    };
    b.detonate_power(caster, 0, (3, 3), blast, WarheadEffects::default());
    let deaths: Vec<_> = b
        .combat_visuals()
        .iter()
        .filter_map(|event| match event.kind {
            CombatVisualKind::InfantryDeath { code, .. } => Some((event.target, code)),
            CombatVisualKind::InfantryMutation {
                owner: SIDE_PLAYER,
                house: Some(7),
                ..
            } => Some((event.target, 9)),
            _ => None,
        })
        .collect();
    assert_eq!(deaths, [(1, 9), (2, 9), (3, 9), (4, 1), (5, 9)]);
    assert_eq!(b.units()[5].hp, 100);
    assert_eq!(b.units()[6].hp, 300);
    let mut due = Vec::new();
    for _ in 0..3 {
        b.drain_mutations(&mut due);
        assert!(due.is_empty());
        b.tick();
    }
    let mut births = Vec::new();
    for expected in [2, 1, 0, 1] {
        b.drain_mutations(&mut due);
        assert_eq!(due.len(), expected);
        births.append(&mut due);
        b.tick();
    }
    assert_eq!(
        births.iter().map(|j| j.victim.id).collect::<Vec<_>>(),
        [1, 3, 2, 5]
    );
    for (index, job) in births.into_iter().enumerate() {
        let victim = job.victim;
        assert_eq!(
            (victim.owner, victim.house, job.infantry_type),
            (SIDE_PLAYER, Some(7), 13)
        );
        let u = Unit {
            id: 8 + index as u32,
            side: victim.owner,
            x: victim.x,
            y: victim.y,
            hp: 200,
            kind: KIND_INFANTRY,
        };
        assert!(b.spawn_mutant(u, MOBILITY_LAND, victim.sub_cell, victim.on_bridge));
        assert_eq!(b.unit_sub_cell(u.id), Some(victim.sub_cell));
    }
    assert!(!b.spawn_mutant(
        Unit {
            id: 20,
            x: 4,
            y: 4,
            ..infantry(20, 4)
        },
        MOBILITY_LAND,
        0,
        false
    ));
}

#[test]
fn direct_mutation_is_confined_to_the_selected_ground_cell() {
    let mut b = open(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 80,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 2,
            y: 4,
            hp: 90,
            kind: KIND_INFANTRY,
        },
    ]);
    b.set_mutation_animation(2, 1);
    let caster = crate::battle::DamageOwner {
        side: SIDE_ENEMY,
        house: Some(4),
    };
    b.mutate_infantry_cell(caster, 3, 4, 9);
    assert_eq!(b.units()[0].hp, 0);
    assert_eq!(b.units()[1].hp, 90);
    let pending = b.abilities.mutation.pending_mutations();
    assert_eq!(pending.len(), 1);
    let victim = pending[0].victim;
    assert_eq!(
        (victim.owner, victim.house, victim.id),
        (SIDE_ENEMY, Some(4), 1)
    );
}

#[test]
fn damage_and_destroy_and_occupant() {
    let mut b = open(vec![
        Unit {
            id: 1,
            side: SIDE_ENEMY,
            x: 3,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 1,
            hp: 800,
            kind: KIND_BASE,
        },
    ]);
    assert_eq!(b.power_occupant(3, 3), Some(1));
    assert_eq!(b.power_damage(1, 40, 2, SIDE_PLAYER, true), 40);
    assert_eq!(b.units()[0].hp, 60);
    assert!(b.power_destroy(1, 2));
    assert_eq!(b.units()[0].hp, 0);
}

#[test]
fn force_shield_uses_the_foundation_centre_and_one_expiry_clock() {
    let base = |id, x, y, side| Unit {
        id,
        side,
        x,
        y,
        hp: 500,
        kind: KIND_BASE,
    };
    let mut b = open(vec![
        base(1, 2, 2, SIDE_PLAYER),
        base(2, 7, 3, SIDE_PLAYER),
        base(3, 5, 3, SIDE_ENEMY),
        Unit {
            kind: KIND_TANK,
            ..base(4, 4, 3, SIDE_PLAYER)
        },
    ]);
    assert!(b.reserve_structure(1, 2, 2));
    b.force_shield(SIDE_PLAYER, 5, 3, 3, 6);
    assert!(b.curtain_tint(1).is_some_and(|(force, _)| force));
    assert!(!b.status_invulnerable(3));
    assert!(!b.status_invulnerable(4));
    assert_eq!(b.power_damage(1, 100, 0, SIDE_ENEMY, true), 0);
    b.tick = 6;
    assert!(b.curtain_tint(1).is_none());
    assert_eq!(b.power_damage(1, 100, 0, SIDE_ENEMY, true), 100);
    b.force_shield(SIDE_PLAYER, 4, 3, 3, 6);
    assert!(!b.status_invulnerable(2));
}

#[test]
fn every_protected_unit_keeps_its_clock_and_can_be_recast() {
    let mut b = open(
        (1..=513)
            .map(|id| Unit {
                id,
                side: SIDE_PLAYER,
                x: 2,
                y: 3,
                hp: 100,
                kind: KIND_TANK,
            })
            .collect(),
    );
    for id in 1..=513 {
        b.apply_curtain(id, 30, false);
    }
    b.tick = 20;
    b.apply_curtain(1, 20, false);
    b.tick = 30;
    assert!(b.status_invulnerable(1));
    assert!(!b.status_invulnerable(513));
    b.tick = 40;
    assert!(!b.status_invulnerable(1));
}

#[test]
fn invulnerable_blocks_power_damage() {
    let mut b = open(vec![Unit {
        id: 1,
        side: SIDE_ENEMY,
        x: 3,
        y: 3,
        hp: 100,
        kind: KIND_TANK,
    }]);
    assert!(b.power_arm_invulnerable(1, 100));
    assert_eq!(b.power_damage(1, 50, 0, SIDE_PLAYER, true), 0);
    assert_eq!(b.units()[0].hp, 100);
    assert!(b.power_clear_invulnerable(1));
    assert_eq!(b.power_damage(1, 50, 0, SIDE_PLAYER, true), 50);
    assert_eq!(b.units()[0].hp, 50);
}

#[test]
fn building_burst_and_scorch_follow_the_same_clockwise_byte_heading() {
    let battle = open(Vec::new());
    let origin = [1024, 1280, 208];
    for (heading, dx, dy) in [(0, 0, -1), (64, 1, 0), (128, 0, 1), (192, -1, 0)] {
        for radius in [64, 128] {
            let target = battle.radial_point(origin, radius.into(), heading);
            assert_eq!(target, [1024 + radius * dx, 1280 + radius * dy, 208]);
        }
    }
    let cell = |heading| {
        let [x, y, _] = battle.radial_point(origin, 128, heading);
        ((x + 128) >> 8, (y + 128) >> 8)
    };
    assert_eq!(cell(64), (5, 5));
    assert_eq!(cell(128), (4, 6));
    assert_eq!(cell(127), (4, 5));
    assert_eq!(cell(129), (4, 5));
}

#[test]
fn lost_building_interleaves_quarters_and_marks_before_releasing_the_survivor() {
    use crate::battle::field::FieldSmudge;
    let mut b = open(vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 4,
        y: 4,
        hp: 500,
        kind: KIND_BASE,
    }]);
    assert!(b.reserve_structure(1, 2, 2));
    let mut globals = crate::battle::AbilityGlobals::default();
    globals.crew.allied_divisor = 100;
    globals.crew.allied_crew = 7;
    b.set_ability_globals(globals);
    b.configure_abilities(
        1,
        crate::battle::UnitAbilityBind {
            crewed: true,
            type_key: 8,
            ..Default::default()
        },
    );
    b.set_crew_types([(7, 125, MOBILITY_LAND)]);
    b.set_crew_quotes(SIDE_PLAYER, 0, [(8, 125, false)]);
    let mark = |kind, burn: bool| FieldSmudge {
        x: 0,
        y: 0,
        kind,
        width: 1,
        height: 1,
        crater: !burn,
        burn,
    };
    b.field_configure_marks(12, vec![true; 144], vec![mark(1, true), mark(2, false)]);
    let mut rng = b.scenario_rng.clone();
    assert_ne!(rng.range(0..=2), 1);
    let first = rng.range(0..=99) < 50;
    rng.next_u32();
    assert_eq!(rng.range(0..=2), 1);
    rng.range(0..=99);
    let report = rng.next_u32() as u16;
    assert_eq!(rng.range(0..=3), 1);
    let hp = rng.range(5..=125) as i32;
    rng.range(0..=4);
    let mut marks = vec![first];
    for _ in 0..3 {
        marks.push(rng.range(0..=99) < 50);
        rng.next_u32();
    }
    assert!(b.power_destroy(1, 0));
    assert_eq!(b.scenario_rng, rng);
    assert_eq!(
        b.field_smudges().iter().map(|m| m.burn).collect::<Vec<_>>(),
        marks
    );
    // On this frame the fourth open spot around (5,4) is (6,5).
    // The three cells on the fallen building are still excluded.
    b.tick = 4;
    assert_eq!(b.place_next_crew(2), Some((7, SIDE_PLAYER)));
    assert_eq!(b.agents[1].order, Order::Move { x: 6, y: 5 });
    assert!(!b.has_crew_arrivals());
    assert_eq!(b.scenario_rng, rng);
    assert_eq!(b.unit_sub_cell(2), Some(2));
    assert_eq!(
        b.units()[1],
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 5,
            y: 4,
            hp,
            kind: KIND_INFANTRY
        }
    );
    assert_eq!(b.agents[1].report_variant, report);
    assert!(hp < 125);
    b.set_ground_move_ticks(14);
    assert!(b.configure(
        2,
        UnitSpec {
            max_hp: 125,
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
    assert!(b.configure_locomotor(2, crate::battle::LocomotorKind::Foot));
    assert!(b.configure_motion(2, 100));
    b.activate_survivor(2, 26);
    assert_eq!(
        b.agents[1].maneuver,
        crate::battle::maneuvers::Maneuver::WalkMove
    );
    assert_eq!(b.scenario_rng, rng);
    b.visit_crew_escapes(2);
    assert_eq!(b.scenario_rng, rng);
    b.visit_crew_escapes(1);
    let due = b.tick + 14 + rng.range(0..=2);
    assert_eq!(b.agents[1].scan.visit, due);
    assert_eq!(b.scenario_rng, rng);
    b.visit_walk_move(1);
    assert_eq!(b.scenario_rng, rng);
}

#[test]
fn survivor_inherits_the_specific_mission_house_on_a_shared_side() {
    let mut b = open(vec![Unit {
        id: 1,
        side: SIDE_ENEMY,
        x: 1,
        y: 2,
        hp: 500,
        kind: KIND_BASE,
    }]);
    assert!(b.reserve_structure(1, 6, 5));
    b.assign_mission_house(1, 17);
    let mut globals = crate::battle::AbilityGlobals::default();
    globals.crew.soviet_divisor = 100;
    globals.crew.soviet_crew = 13;
    b.set_ability_globals(globals);
    assert!(b.configure_abilities(
        1,
        crate::battle::UnitAbilityBind {
            crewed: true,
            type_key: 8,
            ..Default::default()
        }
    ));
    b.set_crew_types([(13, 125, MOBILITY_LAND)]);
    b.set_crew_quotes(SIDE_ENEMY, 0, [(8, 250, false)]);
    b.set_mission_crew_quotes(17, 1, [(8, 100, false)]);
    assert!(b.power_destroy(1, 0));
    assert_eq!(b.place_next_crew(2), Some((13, SIDE_ENEMY)));
    assert_eq!(b.mission_house(2), Some(17));
    assert!(!b.has_crew_arrivals());
}

#[test]
fn defeated_crew_leaves_ground_damage_without_exit_attempts() {
    use crate::battle::field::FieldSmudge;
    // Seat registration checks for a winner. Both sides must still be
    // present when the losing house begins to remove its buildings.
    let mut b = Battle::new(
        12,
        12,
        vec![
            Unit {
                id: 1,
                side: SIDE_ENEMY,
                x: 4,
                y: 4,
                hp: 500,
                kind: KIND_BASE,
            },
            Unit {
                id: 2,
                side: SIDE_PLAYER,
                x: 9,
                y: 9,
                hp: 500,
                kind: KIND_BASE,
            },
        ],
        vec![false; 144],
    );
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
    assert!(b.reserve_structure(1, 2, 2));
    let mut globals = crate::battle::AbilityGlobals::default();
    globals.crew.allied_divisor = 100;
    globals.crew.allied_crew = 7;
    b.set_ability_globals(globals);
    assert!(b.configure_abilities(
        1,
        crate::battle::UnitAbilityBind {
            crewed: true,
            type_key: 8,
            ..Default::default()
        }
    ));
    b.set_crew_types([(7, 125, MOBILITY_LAND)]);
    b.set_crew_quotes(SIDE_ENEMY, 0, [(8, 125, false)]);
    b.field_configure_marks(
        12,
        vec![true; 144],
        [false, true]
            .into_iter()
            .map(|burn| FieldSmudge {
                x: 0,
                y: 0,
                kind: 1 + u16::from(burn),
                width: 1,
                height: 1,
                crater: !burn,
                burn,
            })
            .collect(),
    );
    b.mark_skirmish_eliminated(SIDE_ENEMY);
    assert_eq!(b.winner, None);
    assert!(b.skirmish_eliminated(SIDE_ENEMY));
    let mut rng = b.scenario_rng.clone();
    for _ in 0..4 {
        rng.range(0..=99);
        rng.next_u32();
    }
    assert!(b.power_destroy(1, 0));
    assert_eq!(b.scenario_rng, rng);
    assert!(!b.has_crew_arrivals());
    assert!(!b.field_smudges().is_empty());
}

#[test]
fn combat_crew_rolls_use_the_lost_foundation_once_without_presentation() {
    let roll = |crewed| {
        let mut b = open(vec![Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 1,
            y: 2,
            hp: 500,
            kind: KIND_BASE,
        }]);
        assert!(b.reserve_structure(1, 6, 5));
        let mut globals = crate::battle::AbilityGlobals::default();
        globals.crew.allied_divisor = 100;
        globals.crew.allied_crew = 7;
        b.set_ability_globals(globals);
        let bind = crate::battle::UnitAbilityBind {
            crewed,
            ..Default::default()
        };
        assert!(b.configure_abilities(1, bind));
        b.set_crew_types([(7, 125, MOBILITY_LAND)]);
        b.set_crew_quotes(SIDE_PLAYER, 0, [(0, 250, false)]);
        assert!(b.power_destroy(1, 0));
        assert!(!b.power_destroy(1, 0));
        let mut out = Vec::new();
        while b.has_crew_arrivals() {
            let id = out.len() as u32 + 2;
            assert_eq!(b.place_next_crew(id), Some((7, SIDE_PLAYER)));
            let u = *b.units().last().unwrap();
            assert!((5..=125).contains(&u.hp));
            assert!(matches!(b.unit_sub_cell(id), Some(2..=4)));
            out.push(u);
        }
        out
    };
    let plans = roll(true);
    assert_eq!(plans.len(), 2);
    assert_eq!(plans, roll(true));
    assert!(plans.iter().all(|p| (1..7).contains(&p.x)
        && (2..7).contains(&p.y)
        && p.kind == KIND_INFANTRY
        && p.side == SIDE_PLAYER));
    assert!(roll(false).is_empty());
}

#[test]
fn sale_crew_follows_the_refund_and_the_construction_yard() {
    use crate::battle::{AbilityGlobals, UnitAbilityBind};
    let plan = |bind, refund| {
        let mut b = open(vec![Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 1,
            y: 2,
            hp: 500,
            kind: KIND_BASE,
        }]);
        let mut globals = AbilityGlobals::default();
        globals.crew.allied_divisor = 100;
        b.set_ability_globals(globals);
        assert!(b.configure_abilities(1, bind));
        let mut plans = Vec::new();
        let queued = b.queue_sale_crew(1, refund, 0);
        b.drain_survivors(&mut plans);
        assert_eq!(queued, !plans.is_empty());
        plans.pop()
    };
    let crewed = UnitAbilityBind {
        crewed: true,
        ..Default::default()
    };
    let yard = UnitAbilityBind {
        construction_yard: true,
        ..crewed
    };
    for (refund, count) in [(1, 1), (250, 2), (900, 5)] {
        let p = plan(crewed, refund).unwrap();
        assert_eq!((p.crew_count, p.last_is_engineer), (count, false));
        assert_eq!((p.x, p.y, p.side, p.source), (1, 2, SIDE_PLAYER, 1));
        assert!(p.from_building);
    }
    assert!(plan(yard, 250).unwrap().last_is_engineer);
    assert_eq!(plan(crewed, 0), None);
    assert_eq!(plan(UnitAbilityBind::default(), 250), None);
}

#[test]
fn permanent_capture_keeps_the_ring_until_the_victim_is_removed() {
    let mut b = open(vec![Unit {
        id: 2,
        side: SIDE_ENEMY,
        x: 1,
        y: 2,
        hp: 100,
        kind: KIND_TANK,
    }]);
    b.apply_curtain(2, 5, false);
    assert!(!b.power_capture(2, SIDE_PLAYER));
    b.tick = 5;
    assert!(b.power_capture(2, SIDE_PLAYER));
    b.tick = 9;
    assert_eq!(b.permanent_control().next(), Some((2, 4)));
    assert!(!b.is_controlled(2));
    assert!(b.power_destroy(2, 0));
    b.compact_living_units(false);
    assert_eq!(b.permanent_control().next(), None);
}

#[test]
fn capture_uses_the_registered_owner_table_in_skirmish() {
    let units = [SIDE_PLAYER, 4, 9]
        .into_iter()
        .enumerate()
        .map(|(i, side)| Unit {
            id: i as u32 + 1,
            side,
            x: i as i32 + 1,
            y: 1,
            hp: 100,
            kind: KIND_TANK,
        })
        .collect();
    let mut b = Battle::new(8, 8, units, vec![false; 64]);
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (4, 0), (9, 0)]));
    for side in [
        SIDE_ENEMY,
        SIDE_ALLY,
        crate::battle::SIDE_NEUTRAL,
        8,
        u8::MAX,
    ] {
        assert!(!b.power_capture(1, side));
        assert_eq!(b.units()[0].side, SIDE_PLAYER);
    }
    assert!(b.power_capture(1, 9));
    assert_eq!(b.units()[0].side, 9);
}

#[test]
fn capture_flips_side_and_relocate_moves() {
    let mut b = open(vec![Unit {
        id: 1,
        side: SIDE_ENEMY,
        x: 2,
        y: 2,
        hp: 100,
        kind: KIND_INFANTRY,
    }]);
    assert!(b.power_capture(1, SIDE_PLAYER));
    assert_eq!(b.units()[0].side, SIDE_PLAYER);
    assert!(b.power_relocate(1, 5, 5));
    assert_eq!((b.units()[0].x, b.units()[0].y), (5, 5));
    assert!(!b.power_relocate(1, 99, 99));
}

#[test]
fn sphere_retries_on_factory_apron_and_recovers_at_the_alternate_cell() {
    let mut b = open(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 3,
            y: 8,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_BASE,
        },
    ]);
    assert!(b.reserve_structure(2, 5, 3));
    assert!(b.set_factory_apron(2));
    assert!(b.passable_for(7, 4, 1));
    let (x, y) = b.settle_chrono(1, 7, 4, None).expect("occupied apron");
    assert_eq!((x, y), (6, 3));
    assert_eq!((b.units()[0].x, b.units()[0].y), (3, 8));
    b.tick();
    assert_eq!(b.settle_chrono(1, x, y, Some(60)), None);
    assert_eq!((b.units()[0].x, b.units()[0].y), (6, 3));
    assert!(b.combat_visuals().iter().any(|e| matches!(
        e.kind,
        crate::battle::CombatVisualKind::WarpArrival {
            defer_ring: false,
            ..
        }
    )));
    for _ in 0..60 {
        assert!(b.in_chrono_transition(1));
        b.tick();
    }
    assert!(!b.in_chrono_transition(1));
}

#[test]
fn sphere_redirect_uses_the_blocked_frame_and_rechecks_a_contested_landing() {
    for frame in 0..6 {
        let mut b = open(vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 1,
                y: 1,
                hp: 100,
                kind: KIND_TANK,
            },
            Unit {
                id: 2,
                side: SIDE_PLAYER,
                x: 5,
                y: 3,
                hp: 100,
                kind: KIND_BASE,
            },
            Unit {
                id: 3,
                side: SIDE_PLAYER,
                x: 2,
                y: 1,
                hp: 100,
                kind: KIND_TANK,
            },
        ]);
        assert!(b.reserve_structure(2, 3, 3));
        for _ in 0..=frame {
            b.tick();
        }
        let (x, y) = b.settle_chrono(1, 6, 5, None).expect("foundation");
        assert_eq!((x, y), (5 + frame % 3, 6));
        assert!(b.power_relocate(3, x, y));
        let protected = frame >= 3;
        if protected {
            assert!(b.power_arm_invulnerable(3, 100));
        }
        b.tick();
        assert_eq!(b.settle_chrono(1, x, y, Some(60)), None);
        let tank = b.units()[0];
        let other = b.units()[2];
        if protected {
            assert_eq!((tank.hp, other.hp), (0, 100));
            assert_eq!((other.x, other.y), (x, y));
        } else {
            assert_eq!((tank.hp, other.hp), (100, 0));
            assert_eq!((tank.x, tank.y), (x, y));
        }
    }
}

#[test]
fn organic_reads_naval_profile() {
    let mut b = open(vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 1,
        y: 1,
        hp: 100,
        kind: KIND_INFANTRY,
    }]);
    let naval = crate::battle::NavalProfile {
        organic: true,
        ..Default::default()
    };
    assert!(b.configure_naval(1, naval));
    assert!(b.power_organic(1));
    let _ = Special::default();
    let _ = UnitSpec {
        max_hp: 100,
        targets: 3,
        range_256: 256,
        damage: 10,
        rof: 10,
        speed: 4,
        verses: [1000; 11],
        armor: 0,
        secondary: None,
    };
}

#[test]
fn hunt_and_versed_damage() {
    let mut b = open(vec![Unit {
        id: 1,
        side: SIDE_ENEMY,
        x: 4,
        y: 4,
        hp: 100,
        kind: KIND_TANK,
    }]);
    assert!(b.power_set_hunt(1, true));
    let verses = [500i32; 11];
    assert_eq!(b.power_damage_versed(1, 40, 0, SIDE_PLAYER, &verses), 20);
    assert_eq!(b.units()[0].hp, 80);
}

/// Cross-tick: sourced power wound settles once; next advance clears without replay.
#[test]
fn power_damage_wound_once_clears_next_tick_source_free_distinct() {
    let mut b = open(vec![
        Unit {
            id: 1,
            side: SIDE_ENEMY,
            x: 3,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 1,
            hp: 800,
            kind: KIND_TANK,
        },
    ]);
    // Source-free SW splash (firer_id 0).
    assert_eq!(b.power_damage(1, 10, 0, 0, true), 10);
    let free = b.combat_wounds().last().copied().unwrap();
    assert_eq!((free.3, free.4), (0, 0));
    // Living player-0 firer keeps non-zero id.
    assert_eq!(b.power_damage(1, 10, 2, SIDE_PLAYER, true), 10);
    let sourced = b.combat_wounds().last().copied().unwrap();
    assert_eq!(sourced.3, 2);
    assert_eq!(sourced.4, SIDE_PLAYER);
    assert_ne!(free.3, sourced.3);
    let n = b.combat_wounds().len();
    assert!(n >= 2);
    // Next sim tick clears prior power wounds at advance_projectiles.
    b.tick();
    assert!(
        b.combat_wounds().len() < n
            || b.combat_wounds()
                .iter()
                .all(|w| !(w.0 == 1 && w.5 == 10 && w.3 == 0)),
        "prior power wounds must clear: {:?}",
        b.combat_wounds()
    );
}

#[test]
fn vehicle_crew_respects_capacity_house_chance_and_wounded_health() {
    let run = |capacity, crewed, chance, side| {
        let mut b = open(vec![Unit {
            id: 1,
            kind: KIND_TANK,
            side,
            hp: 10,
            x: 3,
            y: 2,
        }]);
        let mut globals = crate::battle::AbilityGlobals::default();
        globals.crew.escape_1000 = chance;
        globals.crew.third_crew = 9;
        b.set_ability_globals(globals);
        b.assign_mission_house(1, 17);
        b.set_mission_crew_quotes(17, 4, []);
        b.set_crew_types([(9, 125, MOBILITY_LAND)]);
        assert!(b.configure_lift(1, capacity, 1, 2));
        assert!(b.configure_abilities(
            1,
            crate::battle::UnitAbilityBind {
                crewed,
                ..Default::default()
            }
        ));
        assert!(b.power_destroy(1, 0));
        b
    };
    let passenger = run(1, true, 1000, SIDE_ENEMY);
    let uncrewed = run(0, false, 1000, SIDE_ENEMY);
    assert_eq!(passenger.scenario_rng, uncrewed.scenario_rng);
    assert!(!passenger.has_crew_arrivals());
    assert!(!uncrewed.has_crew_arrivals());
    assert!(!run(0, true, 0, SIDE_ENEMY).has_crew_arrivals());
    for side in [SIDE_ENEMY, SIDE_PLAYER] {
        let mut b = run(0, true, 1000, side);
        assert_eq!(b.place_next_crew(2), Some((9, side)));
        assert!(!b.has_crew_arrivals());
        assert_eq!(b.mission_house(2), Some(17));
        let crew = b.units()[1];
        assert_eq!((crew.x, crew.y), (3, 2));
        assert!((5..=62).contains(&crew.hp));
        assert_eq!(b.agents[1].hunting, side == SIDE_ENEMY);
        assert_eq!(b.scenario_rng, run(0, true, 1000, side).scenario_rng);
    }
}
