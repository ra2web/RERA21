use super::super::super::maneuvers::Maneuver;
use super::super::super::{SIDE_ENEMY, SIDE_PLAYER, Unit, default_hp};
use super::*;
use alloc::{vec, vec::Vec};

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

fn open_map(w: i32, h: i32) -> alloc::vec::Vec<bool> {
    vec![false; (w * h) as usize]
}

#[test]
fn drive_rounds_the_land_rate_before_multiplying_the_rated_speed() {
    use crate::map::terrain::{Grid, LandSpeeds};

    let mut b = Battle::new(
        2,
        2,
        vec![u(1, SIDE_PLAYER, KIND_TANK, 1, 1)],
        open_map(2, 2),
    );
    let mut grid = Grid::default();
    grid.resize(2, 2);
    let mut rates = LandSpeeds::default();
    rates.set(LandKind::Tiberium, SpeedClass::Track, 700);
    grid.set_land_speeds(rates);
    assert!(b.bind_terrain(grid));
    assert!(b.configure_locomotor(1, LocomotorKind::Drive));
    assert!(b.configure_motion(1, 65));
    for (speed, clear, ore) in [(4, 10, 6), (6, 15, 10), (7, 17, 11), (8, 20, 13)] {
        b.set_mineral_present(1, 1, true);
        assert_eq!(b.ground_track_pace(0, speed), ore);
        b.set_mineral_present(1, 1, false);
        assert_eq!(b.ground_track_pace(0, speed), clear);
    }
    let generation = b.terrain_grid().unwrap().generation();
    for (overlay, expected) in [(Some(LandKind::Tiberium), 13), (None, 20)] {
        b.terrain_grid_mut()
            .unwrap()
            .get_mut(1, 1)
            .unwrap()
            .travel_land = overlay;
        assert_eq!(b.terrain_grid().unwrap().generation(), generation);
        assert_eq!(b.ground_track_pace(0, 8), expected);
    }
    // Rates above and below their decimal values, plus an exact power of two.
    for (rate, expected) in [(300, 6), (500, 10), (900, 17), (1500, 20)] {
        let (n, d) = drive_rate(rate);
        assert_eq!(20 * n / d, expected);
    }
}

#[test]
fn drive_grade_combines_with_damage_and_surface_before_the_rated_limit() {
    use crate::map::terrain::{Grid, LandSpeeds};

    let mut battle = Battle::new(
        3,
        2,
        vec![u(1, SIDE_PLAYER, KIND_TANK, 1, 1)],
        open_map(3, 2),
    );
    let mut grid = Grid::default();
    grid.resize(3, 2);
    for x in 0..3 {
        grid.get_mut(x, 1).unwrap().z = x as u8;
    }
    grid.get_mut(1, 0).unwrap().z = 1;
    assert!(battle.bind_terrain(grid));
    assert!(battle.configure_locomotor(1, LocomotorKind::Drive));
    assert!(battle.configure_motion(1, 65));
    let mut speeds = LandSpeeds::default();
    let pace = |b: &mut Battle, from: (i16, i16)| {
        let motion = &mut b.agents[0].motion;
        (motion.from_x, motion.from_y) = from;
        motion.flags |= FLAG_STEP_PENDING;
        b.ground_track_pace(0, 7)
    };
    for class in [SpeedClass::Track, SpeedClass::Wheel] {
        assert!(battle.configure_speed_class(1, Some(class)));
        assert_eq!(pace(&mut battle, (1, 0)), 17);
        assert_eq!(pace(&mut battle, (0, 1)), 17);
        assert_eq!(pace(&mut battle, (2, 1)), 17);
        battle.units[0].hp = default_hp(KIND_TANK) * 39 / 100;
        assert_eq!(pace(&mut battle, (1, 0)), 12);
        assert_eq!(pace(&mut battle, (2, 1)), 15);
        battle.units[0].hp = default_hp(KIND_TANK);
        speeds.set(LandKind::Clear, class, 750);
        battle.terrain_grid_mut().unwrap().set_land_speeds(speeds);
        assert_eq!(pace(&mut battle, (2, 1)), 15);
        speeds.set(LandKind::Clear, class, 1000);
    }
    speeds.tracked_uphill = 500;
    speeds.tracked_downhill = 800;
    speeds.wheeled_uphill = 600;
    speeds.wheeled_downhill = 900;
    battle.terrain_grid_mut().unwrap().set_land_speeds(speeds);
    for (class, up, down) in [(SpeedClass::Track, 8, 13), (SpeedClass::Wheel, 10, 15)] {
        assert!(battle.configure_speed_class(1, Some(class)));
        assert_eq!(pace(&mut battle, (0, 1)), up);
        assert_eq!(pace(&mut battle, (2, 1)), down);
        assert_eq!(pace(&mut battle, (1, 0)), 17);
    }
    // Same base level as the flat neighbor, different centers.
    battle
        .terrain_grid_mut()
        .unwrap()
        .get_mut(1, 1)
        .unwrap()
        .ramp = 1;
    assert_eq!(pace(&mut battle, (1, 0)), 10);
    battle
        .terrain_grid_mut()
        .unwrap()
        .get_mut(1, 1)
        .unwrap()
        .ramp = 0;
    battle
        .terrain_grid_mut()
        .unwrap()
        .get_mut(1, 0)
        .unwrap()
        .ramp = 3;
    assert_eq!(pace(&mut battle, (1, 0)), 15);
    speeds.wheeled_downhill = 0;
    battle.terrain_grid_mut().unwrap().set_land_speeds(speeds);
    assert_eq!(
        pace(&mut battle, (2, 1)),
        8,
        "zero product on an admitted step"
    );
}

#[test]
fn can_crush_gates_match_baseline() {
    let src = CrushProfile {
        crusher: true,
        omni_crusher: false,
        crush_walls: true,
    };
    assert!(can_crush(
        src,
        CrushTarget {
            crushable: true,
            wall: false,
            deployed: false,
            deployed_crushable: true,
            omni_crush_resistant: false,
            invulnerable: false,
            is_building: false,
            is_overlay: false,
            is_techno: true,
        }
    ));
    assert!(!can_crush(
        CrushProfile {
            crusher: false,
            omni_crusher: false,
            crush_walls: false,
        },
        CrushTarget {
            crushable: true,
            wall: false,
            deployed: false,
            deployed_crushable: true,
            omni_crush_resistant: false,
            invulnerable: false,
            is_building: false,
            is_overlay: false,
            is_techno: true,
        }
    ));
    assert!(can_crush(
        src,
        CrushTarget {
            crushable: false,
            wall: true,
            deployed: false,
            deployed_crushable: true,
            omni_crush_resistant: false,
            invulnerable: false,
            is_building: false,
            is_overlay: true,
            is_techno: false,
        }
    ));
}

#[test]
fn chrono_delay_uses_min_and_factor() {
    let r = ChronoRules {
        trigger: true,
        range_min: 256,
        min_delay: 15,
        distance_factor: 256,
    };
    assert_eq!(chrono_delay(100, r), 15);
    assert_eq!(chrono_delay(512, r), 15);
    assert_eq!(chrono_delay(4096, r), 16);
    assert_eq!(cell_lepton_dist(1, 1, 4, 5), 5 * 256);
    assert_eq!(chrono_delay(6 * 256, ChronoRules::default()), 32);
    assert_eq!(
        chrono_delay(
            100,
            ChronoRules {
                trigger: false,
                ..r
            }
        ),
        15
    );
}

#[test]
fn configure_and_interrupt_clear_progress() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 5, 0),
        ],
        open_map(6, 1),
    );
    assert!(b.configure_locomotor(1, LocomotorKind::Drive));
    assert_eq!(b.locomotor_of(1), LocomotorKind::Drive);
    let i = b.index_of(1).unwrap();
    b.agents[i].motion.carry = 40;
    b.agents[i].motion.pace = 12;
    b.agents[i].order = Order::Move { x: 4, y: 0 };
    assert!(b.interrupt_move(1));
    assert!(b.order_idle(1));
    assert_eq!(b.agents[i].motion.carry, 0);
    assert_eq!(b.agents[i].motion.pace, 0);
}

#[test]
fn preempt_clears_attack_and_maneuver() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 5, 0),
        ],
        open_map(6, 1),
    );
    b.set_campaign(true);
    let i = b.index_of(1).unwrap();
    b.agents[i].order = Order::Attack { target: 2 };
    b.agents[i].maneuver = Maneuver::Advance { x: 5, y: 0 };
    assert!(b.preempt_mission_move(1));
    assert!(b.order_idle(1));
    assert_eq!(b.agents[i].maneuver, Maneuver::None);
}

#[test]
fn teleport_cell_draws_once_and_reuses_the_selected_spot_for_all_samples() {
    for (cursor, occupied, expected) in [
        (178, None, 3),
        (244, None, 2),
        (178, Some(3), 4),
        (244, Some(2), 3),
    ] {
        let mut units = vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1)];
        if occupied.is_some() {
            units.push(u(2, SIDE_PLAYER, KIND_INFANTRY, 5, 1));
        }
        let mut b = Battle::new(8, 3, units, open_map(8, 3));
        b.set_campaign(true);
        assert!(b.configure_locomotor(1, LocomotorKind::Chrono));
        b.seed_infantry_spots(&[(1, 1)]);
        if let Some(spot) = occupied {
            b.seed_infantry_spots(&[(2, spot)]);
        }
        b.scenario_rng = crate::time::scenario::ScenarioRng::new(3);
        for _ in 0..cursor {
            b.scenario_rng.next_u32();
        }
        let mut after = b.scenario_rng.clone();
        after.next_u32();
        assert_eq!(
            b.chrono_move_to(1, 5, 1, ChronoRules::default(), false),
            LocoStep::Teleported { x: 5, y: 1 }
        );
        assert_eq!(b.unit_sub_cell(1), Some(expected));
        assert_eq!(b.unit_sub_cell(2), occupied);
        let (dx, dy) = match expected {
            2 => (64, -64),
            3 => (-64, 64),
            _ => (64, 64),
        };
        let (position, _) = b.surface_position_at(0);
        assert_eq!((position[0], position[1]), (5 * 256 + dx, 256 + dy));
        assert_eq!(
            b.combat_visuals()[1].kind,
            CombatVisualKind::WarpArrival {
                position,
                defer_ring: false
            }
        );
        for _ in 0..4 {
            let samples = b.drive_samples(1).unwrap();
            assert_eq!(samples.offsets, [(dx as i16, dy as i16); 2]);
        }
        assert_eq!(b.scenario_rng, after);
    }
}

#[test]
fn skirmish_chrono_arrives_before_recovery_and_cannot_warp_twice() {
    let mut b = Battle::new(
        10,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(9, SIDE_ENEMY, KIND_BASE, 9, 0),
        ],
        open_map(10, 1),
    );
    assert!(b.configure_locomotor(1, LocomotorKind::Chrono));
    b.set_chrono_rules(ChronoRules {
        trigger: false,
        min_delay: 2,
        ..Default::default()
    });
    b.move_to(&[1], 4, 0);
    b.tick();
    assert_eq!(b.units()[0].x, 4);
    assert!(b.in_chrono_transition(1));
    assert_eq!(
        b.combat_visuals().iter().map(|v| v.x).collect::<Vec<_>>(),
        [0, 4]
    );
    b.move_to(&[1], 1, 0);
    b.tick();
    assert!(b.in_chrono_transition(1));
    b.tick();
    assert!(!b.in_chrono_transition(1));
    assert_eq!(b.units()[0].x, 4);
    b.move_to(&[1], 1, 0);
    b.tick();
    assert_eq!(b.units()[0].x, 1);
}

#[test]
fn jumpjet_lifts_on_move_and_lands_when_idle() {
    let mut b = Battle::new(
        5,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(9, SIDE_ENEMY, KIND_BASE, 4, 0),
        ],
        open_map(5, 1),
    );
    assert!(b.configure_locomotor(1, LocomotorKind::Jumpjet));
    assert!(b.configure_loco_flags(1, false, false, false, false, true));
    let i = b.index_of(1).unwrap();
    b.agents[i].order = Order::Move { x: 3, y: 0 };
    assert!(b.update_air_ground(1));
    assert_eq!(b.move_zone_of(1), MoveZone::Air);
    let i = b.index_of(1).unwrap();
    assert_eq!(b.agents[i].mobility, MOBILITY_FLY);
    b.agents[i].order = Order::Idle;
    assert!(b.update_air_ground(1));
    assert_eq!(b.move_zone_of(1), MoveZone::Ground);
    let i = b.index_of(1).unwrap();
    assert_eq!(b.agents[i].mobility, MOBILITY_LAND);
}

#[test]
fn omni_crush_follows_the_order_path_and_scores_once() {
    use crate::battle::{UnitAbilityBind, VeteranLevel};
    for forced in [false, true] {
        let mut b = Battle::new(
            4,
            1,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
                u(2, SIDE_ENEMY, KIND_TANK, 1, 0),
            ],
            open_map(4, 1),
        );
        b.set_campaign(true);
        assert!(b.configure_locomotor(1, LocomotorKind::Drive));
        for (id, cost) in [(1, 100), (2, 320)] {
            assert!(b.configure_abilities(
                id,
                UnitAbilityBind {
                    trainable: true,
                    cost,
                    ..Default::default()
                }
            ));
        }
        assert!(b.configure_loco_flags(1, true, false, false, false, false));
        assert!(!b.can_move_over(&[1], 2));
        assert!(b.configure_loco_flags(1, true, true, true, false, false));
        assert!(b.can_move_over(&[1], 2));
        if forced {
            assert_eq!(b.order_force_move(&[1], 1, 0, false), 1);
        } else {
            assert_eq!(b.order_move(&[1], 1, 0, false), 1);
        }
        assert_eq!(b.agents[0].order, Order::Move { x: 1, y: 0 });
        for _ in 0..8 {
            b.tick();
            if b.index_of(2).is_none() {
                break;
            }
        }
        assert!(b.index_of(2).is_none());
        assert_eq!(b.units()[0].x, 1);
        assert_eq!(b.veteran_level(1), Some(VeteranLevel::Veteran));
        assert_eq!(b.abilities.rows[0].veteran.xp, 20);
        assert_eq!(b.vehicle_pitch_mrad_at(0), 0);
        // The vehicle has arrived. The remaining motion is independent
        // of its move order and of how often it is drawn.
        for expected in [
            -50, -95, -135, -170, -200, -225, -245, -260, -270, -275, -275, -270, -260, -245, -225,
            -200, -170, -135, -95, -50, 0, 0,
        ] {
            b.tick();
            assert_eq!(b.vehicle_pitch_mrad_at(0), expected);
            assert_eq!(b.units()[0].x, 1);
        }
    }
}

#[test]
fn a_hull_rolls_over_civilians_but_not_over_an_allied_map_owner() {
    for allied in [false, true] {
        let mut b = Battle::new(
            5,
            1,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
                u(2, crate::battle::SIDE_NEUTRAL, KIND_INFANTRY, 2, 0),
                u(3, SIDE_ENEMY, KIND_TANK, 4, 0),
            ],
            open_map(5, 1),
        );
        assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
        assert!(b.configure_locomotor(1, LocomotorKind::Drive));
        assert!(b.configure_loco_flags(1, true, false, false, false, false));
        if allied {
            b.set_common_ally(2);
        }
        assert_eq!(b.can_move_over(&[1], 2), !allied);
        assert_eq!(b.order_move(&[1], 2, 0, false), 1);
        for _ in 0..40 {
            b.tick();
        }
        assert_eq!(b.index_of(2).is_some(), allied);
    }
}

#[test]
fn omni_crush_does_not_admit_protected_vehicles_or_mixed_infantry() {
    let mut b = Battle::new(
        5,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 0),
            u(3, SIDE_ENEMY, KIND_TANK, 2, 0),
            u(4, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
            u(5, SIDE_PLAYER, KIND_INFANTRY, 3, 0),
            u(6, SIDE_ENEMY, KIND_BASE, 4, 0),
        ],
        open_map(5, 1),
    );
    let profile = CrushProfile {
        crusher: true,
        omni_crusher: true,
        crush_walls: true,
    };
    assert!(b.configure_crushing(1, profile, false, true, true));
    assert!(b.configure_crushing(2, profile, false, true, true));
    assert!(b.status_set_invulnerable(3, 60));
    b.ensure_occupancy();
    b.reseed_infantry_subs();
    for id in [2, 3, 5, 6] {
        assert!(!b.can_move_over(&[1], id));
    }
    for cell in 1..=4 {
        assert!(!b.can_crush_cell(0, cell, false));
        assert!(!b.crush_at_contact(0, cell, false));
    }
    assert!(b.units().iter().all(|u| u.hp > 0));
    assert_eq!(b.agents[0].motion.rock, Default::default());
}

#[test]
fn paratrooper_at_low_altitude_is_crushable_only_after_landing() {
    let mut b = Battle::new(
        4,
        1,
        vec![u(1, SIDE_PLAYER, KIND_TANK, 0, 0)],
        open_map(4, 1),
    );
    b.set_campaign(true);
    assert!(b.configure_locomotor(1, LocomotorKind::Drive));
    assert!(b.configure_loco_flags(1, true, false, true, false, false));
    let mut reports = b.board_airlift(1);
    let soldier = u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0);
    assert!(
        b.release_paratrooper(
            soldier,
            crate::battle::MOBILITY_LAND,
            2,
            1,
            false,
            &mut reports,
        )
        .is_some()
    );
    assert!(b.crush_at_contact(0, 1, false));
    assert_eq!(b.units()[1].hp, soldier.hp);
    assert!(b.combat_visuals().is_empty());
    assert!(!b.advance_paratrooper(2, 0));
    assert!(b.crush_at_contact(0, 1, false));
    assert_eq!(b.units()[1].hp, 0);
    assert_eq!(b.combat_visuals()[0].kind, CombatVisualKind::Crushed);
}

/// Every victim type carries a weapon that destroys all around it.
fn arm_death_weapons(b: &mut Battle) {
    use crate::battle::{CrashPayload, UnitAbilityBind};
    use crate::combat::debris::Blast;
    let payload = CrashPayload {
        blast: Blast {
            damage: 10_000,
            verses: [1000; 11],
            spread_256: 1024,
            edge_1000: 1000,
            affects_allies: true,
            ..Blast::default()
        },
        ..CrashPayload::default()
    };
    b.bind_death_payloads(1, 0, [Some(payload); 2]);
    for id in [2, 3] {
        let bind = UnitAbilityBind {
            type_key: 1,
            explodes: true,
            ..Default::default()
        };
        assert!(b.configure_abilities(id, bind));
    }
}

#[test]
fn crushed_infantry_and_vehicles_do_not_fire_their_death_weapons() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            u(3, SIDE_ENEMY, KIND_TANK, 2, 0),
        ],
        open_map(4, 1),
    );
    b.set_campaign(true);
    arm_death_weapons(&mut b);
    let profile = CrushProfile {
        crusher: true,
        omni_crusher: true,
        crush_walls: true,
    };
    assert!(b.configure_crushing(1, profile, false, true, false));
    b.ensure_occupancy();
    b.reseed_infantry_subs();
    for cell in [1, 2] {
        assert!(b.crush_at_contact(0, cell, false));
    }
    assert_eq!(
        b.units().iter().map(|u| u.hp > 0).collect::<Vec<_>>(),
        [true, false, false]
    );
    assert!(b.impacts().is_empty());
    // The vehicle still breaks up.
    assert!(
        b.combat_visuals()
            .iter()
            .any(|v| v.target == 3 && v.kind == CombatVisualKind::VehicleDeath)
    );
}

#[test]
fn crush_contact_is_a_strict_horizontal_radius() {
    let center = (256, 512);
    for (dx, dy, hit) in [
        (127, 0, true),
        (128, 0, false),
        (0, -128, false),
        (-90, 90, true),
        (91, 91, false),
    ] {
        assert_eq!(inside_crush_radius(center, [256 + dx, 512 + dy, 64]), hit);
    }
}

#[test]
fn crush_on_enter_kills_infantry() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    b.set_campaign(true);
    assert!(b.configure_locomotor(1, LocomotorKind::Drive));
    assert!(b.configure_loco_flags(1, true, false, true, false, false));
    let i = b.index_of(1).unwrap();
    b.on_cell_entered(i, (0, 0), (1, 0));
    assert_eq!(b.units().iter().find(|u| u.id == 2).unwrap().hp, 0);
    let events = b.combat_visuals();
    assert_eq!(events.len(), 1);
    let event = events[0];
    assert_eq!(event.kind, CombatVisualKind::Crushed);
    assert_eq!(
        (event.target, event.side, event.x, event.y),
        (2, SIDE_ENEMY, 1, 0)
    );
    b.on_cell_entered(i, (0, 0), (1, 0));
    assert_eq!(b.combat_visuals().len(), 1);
    assert_eq!(b.agents[i].motion.rock, Default::default());
}

#[test]
fn commit_move_stride_runs_crush_via_drive_facing_stash() {
    // Real resolve_movement path: prepare_drive → drive_facing_blocks stashes
    // from-cell → position write → commit_move_stride → on_cell_entered.
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    b.set_campaign(true);
    assert!(b.configure_locomotor(1, LocomotorKind::Drive));
    assert!(b.configure_loco_flags(1, true, false, true, false, false));
    let i = b.index_of(1).unwrap();
    // Unbound hull: facing does not block; stashes from=(0,0).
    assert!(!b.drive_facing_blocks(i, 1, 0));
    assert!(!b.loco_facing_blocks(i, 1, 0));
    assert!(b.agents[i].motion.flags & FLAG_STEP_PENDING != 0);
    b.units[i].x = 1;
    b.units[i].y = 0;
    let _ = b.commit_move_stride(i, false);
    assert_eq!(b.units().iter().find(|u| u.id == 2).unwrap().hp, 0);
    assert_eq!(b.agents[i].motion.flags & FLAG_STEP_PENDING, 0);
}

#[test]
fn drive_accelerate_and_hover_brake_are_integer() {
    assert_eq!(drive_accelerate(0, 100, 1, 4), 25);
    assert_eq!(drive_accelerate(90, 100, 1, 4), 100);
    // 零倍率: factor_num 0 keeps current (no fixed Δ).
    assert_eq!(drive_accelerate(40, 100, 0, 1000), 40);
    assert_eq!(drive_decelerate(100, 0), 100);
    assert_eq!(drive_decelerate(100, 1000), 1);
    // ticks = 10/2 = 5; dist = 10*5 - 2*5*5/2 = 50 - 25 = 25
    assert_eq!(hover_brake_distance(10, 2), 25);
    assert_eq!(hover_rate(150, 1), 10);
    assert_eq!(hover_rate(150, 0), 150); // zero secs → immediate
}

#[test]
fn classify_waypoint_start_end_single() {
    assert_eq!(
        classify_waypoint((1, 0), (5, 0), WaypointKind::None),
        WaypointKind::Start
    );
    assert_eq!(
        classify_waypoint((5, 0), (5, 0), WaypointKind::Normal),
        WaypointKind::End
    );
    assert_eq!(
        classify_waypoint((5, 0), (5, 0), WaypointKind::None),
        WaypointKind::Single
    );
    assert_eq!(step_turn_degrees((1, 0), (0, 1)), 90);
}

#[test]
fn step_facing_degrees_matches_octants() {
    let b = Battle::new(
        2,
        2,
        vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)],
        open_map(2, 2),
    );
    assert_eq!(b.step_facing_degrees(0, -1), 0);
    assert_eq!(b.step_facing_degrees(1, 0), 270);
    assert_eq!(b.step_facing_degrees(-1, 0), 90);
}
