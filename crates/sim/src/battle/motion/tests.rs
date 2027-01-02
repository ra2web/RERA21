use super::super::{
    Battle, CombatVisualKind, KIND_BASE, KIND_INFANTRY, KIND_TANK, Quarters, SIDE_ENEMY,
    SIDE_NEUTRAL, SIDE_PLAYER, TARGETS_ALL, Unit, UnitSpec, default_hp,
};
use super::{DIAG_LEPTONS, ORTHO_LEPTONS, take_stride};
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

fn open_map(w: i32, h: i32) -> alloc::vec::Vec<bool> {
    vec![false; (w * h) as usize]
}

fn mobile_spec(speed: u16) -> UnitSpec {
    UnitSpec {
        max_hp: 100,
        targets: TARGETS_ALL,
        range_256: 3 * 256,
        damage: 12,
        rof: 8,
        speed,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    }
}

fn ground_vehicle(speed: u16, hp: i32) -> Battle {
    let mut tank = u(1, SIDE_PLAYER, KIND_TANK, 1, 1);
    tank.hp = hp;
    let mut b = Battle::new(
        16,
        16,
        vec![tank, u(2, SIDE_ENEMY, KIND_BASE, 15, 15)],
        open_map(16, 16),
    );
    assert!(b.configure(1, mobile_spec(speed)));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_locomotor(1, super::loco::LocomotorKind::Drive));
    assert!(b.configure_drive_accel(1, false, 30));
    b
}

fn wall_run(tilt: bool, end: i32) -> Battle {
    let mut b = ground_vehicle(4, 100);
    let mut grid = crate::map::terrain::Grid::default();
    grid.resize(16, 16);
    assert!(b.bind_terrain(grid));
    assert!(b.configure_loco_flags(1, true, true, true, false, false));
    assert!(b.set_tilts_when_crushing(1, tilt));
    assert!(b.field_add_overlay(crate::battle::FieldOverlay {
        x: 3,
        y: 1,
        overlay_id: 2,
        value: 0,
        wall_hp: 300,
    }));
    assert_eq!(b.order_move(&[1], end, 1, false), 1);
    b
}

#[test]
fn wall_contact_uses_two_crossings_and_one_recoil() {
    for tilt in [true, false] {
        let mut b = wall_run(tilt, 5);
        let mut pitches = alloc::vec::Vec::new();
        let mut destroyed = None;
        for step in 0..55 {
            b.tick();
            let wall = b.terrain_grid().unwrap().get(3, 1).unwrap().wall;
            assert_eq!(wall, !b.field_overlays().is_empty());
            let mut contacts = b
                .combat_visuals()
                .iter()
                .filter(|v| matches!(v.kind, CombatVisualKind::WallCrushed { .. }));
            if !wall && destroyed.is_none() {
                let v = contacts.next().unwrap();
                assert_eq!(v.kind, CombatVisualKind::WallCrushed { overlay: 2 });
                assert_eq!(
                    (v.tick, v.target, v.x, v.y, v.deck),
                    (b.tick_count(), 1, 3, 1, 0)
                );
            }
            assert!(contacts.next().is_none());
            if !wall {
                destroyed.get_or_insert(step);
            }
            pitches.push(b.vehicle_pitch_mrad_at(0));
        }
        let hit = destroyed.unwrap();
        if tilt {
            assert_eq!(
                &pitches[hit - 8..=hit + 4],
                &[
                    -250, -295, -314, -309, -299, -284, -264, -239, -209, -154, -94, -29, 0
                ]
            );
        } else {
            assert!(pitches[..=hit].iter().all(|&p| p == 0));
            assert_eq!(&pitches[hit + 1..=hit + 7], &[20, 45, 65, 80, 90, 95, 95]);
        }
        assert_eq!(pitches.last(), Some(&0));
    }
}

#[test]
fn a_variable_speed_drive_destroys_the_wall_in_the_center_of_its_cell() {
    use crate::battle::{NavalProfile, ShipRules};
    let mut b = wall_run(true, 5);
    assert!(b.configure_drive_accel(1, true, 30));
    assert!(b.configure_naval(
        1,
        NavalProfile {
            ship: Some(ShipRules::new(true, 30_000, 2_000, 500)),
            ..NavalProfile::default()
        }
    ));
    let (mut from, mut lifted) = (0, false);
    while b.field_wall(3, 1).is_some() {
        from = b.surface_position_at(0).0[0];
        b.tick();
        lifted |= b.vehicle_pitch_mrad_at(0) < 0;
        assert!(b.tick_count() < 200);
    }
    let to = b.surface_position_at(0).0[0];
    assert!(from <= 3 * 256 && 3 * 256 <= to, "{from} {to}");
    assert!(lifted);
}

#[test]
fn approaching_a_wall_is_not_permission_to_destroy_it() {
    for stop in [false, true] {
        let mut b = wall_run(true, if stop { 5 } else { 2 });
        let mut lifted = false;
        let mut cancelled = false;
        for _ in 0..50 {
            b.tick();
            lifted |= b.vehicle_pitch_mrad_at(0) < 0;
            if stop && !cancelled && b.agents[0].motion.crush_layer.is_some() {
                assert!(b.interrupt_move(1));
                cancelled = true;
            }
            assert!(
                !b.combat_visuals()
                    .iter()
                    .any(|v| matches!(v.kind, CombatVisualKind::WallCrushed { .. }))
            );
        }
        assert!(lifted);
        assert_eq!(stop, cancelled);
        assert_eq!(b.vehicle_pitch_mrad_at(0), 0);
        assert_eq!(b.units[0].x, 2);
        assert_eq!(b.field_overlays().len(), 1);
        assert!(b.terrain_grid().unwrap().get(3, 1).unwrap().wall);
    }
}

#[test]
fn wall_contact_samples_the_remaining_material_once_without_a_random_draw() {
    let mut b = wall_run(true, 5);
    for _ in 0..50 {
        b.tick();
        if b.agents[0].motion.crush_layer.is_some() {
            break;
        }
    }
    assert!(b.agents[0].motion.crush_layer.is_some());
    let mut replacement = *b.field_wall(3, 1).unwrap();
    assert!(b.damage_terrain_wall(3, 1, u16::MAX));
    assert!(b.combat_visuals().is_empty());
    replacement.overlay_id = 9;
    assert!(b.field_add_overlay(replacement));
    let before = b.scenario_rng.clone();
    for _ in 0..50 {
        b.tick();
        if b.agents[0].motion.crush_layer.is_none() {
            break;
        }
    }
    assert!(b.field_wall(3, 1).is_none());
    b.on_cell_entered(0, (2, 1), (3, 1));
    assert_eq!(b.scenario_rng, before);
    assert_eq!(b.combat_visuals().len(), 1);
    assert_eq!(
        b.combat_visuals()[0].kind,
        CombatVisualKind::WallCrushed { overlay: 9 }
    );
}

#[test]
fn another_contact_does_not_restart_pitch_even_at_the_apex() {
    let mut rock = super::Rock::default();
    rock.crush_vehicle();
    let mut uninterrupted = rock;
    for _ in 0..21 {
        rock.crush_vehicle();
        rock.advance();
        uninterrupted.advance();
        assert_eq!(rock, uninterrupted);
    }
    assert_eq!(rock, Default::default());
    rock.crush_vehicle();
    rock.advance();
    assert_eq!(rock.pitch, -50);
}

#[test]
fn crushing_waits_for_track_contact_across_speeds_and_rebuilds() {
    let contacts = |b: &Battle| {
        b.combat_visuals()
            .iter()
            .filter(|v| v.kind == CombatVisualKind::VehicleCrushed)
            .map(|v| (v.target, v.x, v.y))
            .collect::<alloc::vec::Vec<_>>()
    };
    for speed in [4, 8, 14] {
        let mut b = crush_leg(speed);
        let remaining = b.agents[0].move_cooldown;
        for _ in 1..remaining {
            assert!(contacts(&b).is_empty());
            assert!(b.surface_position_at(0).0[0] < 256);
            assert_eq!(b.units[1].hp, default_hp(KIND_TANK));
            assert_eq!(b.abilities.rows[0].veteran.xp, 0);
            assert_eq!(b.agents[0].motion.rock, Default::default());
            b.tick();
        }
        assert_eq!(b.units[1].hp, default_hp(KIND_TANK));
        b.tick();
        assert_eq!(b.surface_position_at(0).0[0], 256);
        assert!(b.index_of(2).is_none());
        assert_eq!(contacts(&b), [(2, 1, 0)]);
        assert_eq!(b.abilities.rows[0].veteran.xp, 20);
        assert_eq!(b.deck_mark(1, false), 1);
        assert!(b.occ_covered.is_empty());
        assert_eq!(b.vehicle_pitch_mrad_at(0), 0);
        b.tick();
        assert!(contacts(&b).is_empty());
        assert_eq!(b.vehicle_pitch_mrad_at(0), -50);
        assert_eq!(b.abilities.rows[0].veteran.xp, 20);
    }
}

fn crush_leg(speed: u16) -> Battle {
    use crate::battle::{LocomotorKind, UnitAbilityBind};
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
    assert!(b.configure(
        1,
        UnitSpec {
            targets: 0,
            damage: 0,
            ..mobile_spec(speed)
        }
    ));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_locomotor(1, LocomotorKind::Drive));
    assert!(b.configure_drive_accel(1, false, 30));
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
    assert!(b.configure_loco_flags(1, true, true, true, false, false));
    assert_eq!(b.order_force_move(&[1], 1, 0, false), 1);
    b.tick();
    assert_eq!(b.agents[0].motion.crush_layer, Some(false));
    assert!(b.agents[0].move_cooldown > 1);
    b.rebuild_occupancy();
    assert_eq!(b.deck_mark(1, false), 1);
    assert_eq!(b.occ_covered.get(&1), Some(&2));
    b
}

#[test]
fn cancelled_crush_preserves_the_other_vehicle_and_its_mark() {
    let mut b = crush_leg(6);
    assert!(b.interrupt_move(1));
    for _ in 0..24 {
        b.tick();
        assert_eq!(b.agents[0].motion.rock, Default::default());
    }
    assert_eq!(b.units[1].hp, default_hp(KIND_TANK));
    assert_eq!(b.abilities.rows[0].veteran.xp, 0);
    assert_eq!((b.deck_mark(0, false), b.deck_mark(1, false)), (1, 2));
    assert!(b.occ_covered.is_empty());

    let mut b = crush_leg(6);
    b.units[0].hp = 0;
    b.tick();
    assert_eq!(b.units[0].id, 2);
    assert_eq!(b.deck_mark(1, false), 1);
    assert!(b.occ_covered.is_empty());
}

#[test]
fn a_protected_vehicle_stays_below_the_hull_and_keeps_its_cell() {
    let mut b = crush_leg(6);
    assert!(b.status_set_invulnerable(2, 100));
    for _ in 0..24 {
        b.tick();
        assert_eq!(b.agents[0].motion.rock, Default::default());
    }
    assert_eq!(b.units[1].hp, default_hp(KIND_TANK));
    assert_eq!(b.abilities.rows[0].veteran.xp, 0);
    assert_eq!(b.surface_position_at(0).0, [256, 0, 0]);
    assert_eq!((b.deck_mark(0, false), b.deck_mark(1, false)), (0, 1));
    assert_eq!(b.occ_covered.get(&1), Some(&2));

    assert_eq!(b.order_move(&[1], 0, 0, false), 1);
    for _ in 0..40 {
        b.tick();
    }
    assert_eq!((b.deck_mark(0, false), b.deck_mark(1, false)), (1, 2));
    assert!(b.occ_covered.is_empty());
}

#[test]
fn a_turn_without_an_exit_crushes_on_its_corner() {
    use crate::battle::LocomotorKind;
    let lane = [(0, 0), (1, 1), (1, 2)];
    let blocked = (0..16).map(|i| !lane.contains(&(i % 4, i / 4))).collect();
    let soldier = u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 1);
    let mut b = Battle::new(
        4,
        4,
        vec![u(1, SIDE_PLAYER, KIND_TANK, 0, 0), soldier],
        blocked,
    );
    let mut grid = crate::map::terrain::Grid::default();
    grid.resize(4, 4);
    assert!(b.bind_terrain(grid));
    assert!(b.configure(1, mobile_spec(6)));
    assert!(b.configure_locomotor(1, LocomotorKind::Drive));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_drive_accel(1, false, 30));
    assert!(b.configure_body_turn(1, 225));
    assert!(b.seed_body_yaw(1, 96));
    assert!(b.configure_loco_flags(1, true, false, false, false, false));
    assert_eq!(b.order_move(&[1], 1, 2, false), 1);
    b.tick();
    assert!(b.agents[0].motion.track.entering());
    assert!(b.set_terrain_wall(1, 2, 100));
    while b.agents[0].move_cooldown > 1 {
        b.tick();
        assert!(b.index_of(2).is_some());
    }
    b.tick();
    assert!(b.index_of(2).is_none());
    assert_eq!(b.surface_position_at(0).0, [256, 256, 0]);
}

#[test]
fn crushing_samples_feet_at_arrival_even_when_the_cell_was_empty() {
    use crate::battle::{LocomotorKind, Order};

    // Walk out of the tank's next cell, or reserve it from a cell away.
    // In both cases the tank arrives before the walker reaches halfway.
    for (from, to, stop, diagonal, shield) in [
        (1, 2, false, false, false),
        (2, 1, false, false, false),
        (1, 2, true, false, false),
        (1, 2, false, true, false),
        (1, 2, false, true, true),
    ] {
        let y = i32::from(diagonal);
        let mut b = Battle::new(
            4,
            4,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
                u(2, SIDE_ENEMY, KIND_INFANTRY, from, from * y),
            ],
            open_map(4, 4),
        );
        b.set_campaign(true);
        for (id, speed) in [(1, 14), (2, 1)] {
            assert!(b.configure(
                id,
                UnitSpec {
                    targets: 0,
                    damage: 0,
                    ..mobile_spec(speed)
                }
            ));
            assert!(b.configure_motion(id, 100));
        }
        assert!(b.configure_locomotor(1, LocomotorKind::Drive));
        assert!(b.configure_drive_accel(1, false, 30));
        assert!(b.configure_loco_flags(1, true, false, false, false, false));
        b.seed_infantry_spots(&[(2, 1)]);
        b.agents[1].order = Order::Move { x: to, y: to * y };
        b.tick();
        assert_eq!((b.units[1].x, b.units[1].y), (to, to * y));
        assert_eq!(b.order_force_move(&[1], 1, y, false), 1);
        b.tick();
        let remaining = b.agents[0].move_cooldown;
        assert!(remaining > 1);
        if shield {
            assert!(b.status_set_invulnerable(2, 100));
        }
        if stop {
            let in_flight = b.sync_stamp();
            assert_eq!(b.agents[0].motion.crush_probe.take(), Some(false));
            assert_ne!(b.sync_stamp(), in_flight);
            b.agents[0].motion.crush_probe = Some(false);
            assert!(b.interrupt_move(1));
            assert_eq!(b.agents[0].motion.crush_probe, None);
        }
        for _ in 1..remaining {
            b.tick();
            assert!(b.index_of(2).is_some());
        }
        let [x, _, _] = b.surface_position_at(1).0;
        assert!((x - from * 256).abs() < 128);
        b.tick();
        let killed = from == 1 && !stop && !shield;
        assert_eq!(b.index_of(2).is_none(), killed);
        if killed {
            let event = b
                .combat_visuals()
                .iter()
                .find(|v| v.kind == CombatVisualKind::Crushed)
                .unwrap();
            assert_eq!((event.target, event.x, event.y), (2, 1, y));
            assert_eq!(b.deck_mark(b.cell_index(to, to * y).unwrap(), false), 0);
        } else {
            for _ in 0..140 {
                b.tick();
            }
            assert!(b.index_of(2).is_some());
        }
    }
}

#[test]
fn escaping_before_contact_releases_the_covered_mark() {
    let mut b = crush_leg(6);
    b.agents[1].order = super::super::Order::Move { x: 2, y: 0 };
    for _ in 0..24 {
        b.tick();
    }
    assert_eq!(b.units[1].hp, default_hp(KIND_TANK));
    assert_eq!(b.abilities.rows[0].veteran.xp, 0);
    assert_eq!((b.deck_mark(1, false), b.deck_mark(2, false)), (1, 2));
    assert!(b.occ_covered.is_empty());
}

#[test]
fn sight_advances_on_arrival_even_when_the_next_stride_starts_immediately() {
    let mut b = ground_vehicle(7, 100);
    let mut grid = crate::map::terrain::Grid::default();
    grid.resize(16, 16);
    grid.get_mut(1, 1).unwrap().z = 2;
    grid.get_mut(2, 1).unwrap().z = 3;
    grid.get_mut(3, 1).unwrap().z = 3;
    assert!(b.bind_terrain(grid));
    b.move_to(&[1], 3, 1);
    b.tick();
    assert_eq!(b.stride_age(1), 1);
    for _ in 1..b.stride_ticks(1) {
        assert_eq!(b.units()[0].x, 2);
        assert_eq!(b.sight_origin(0), Some([1, 1, 208]));
        b.tick();
    }
    assert_eq!(b.units()[0].x, 3);
    assert_eq!(b.sight_origin(0), Some([2, 1, 312]));
    for _ in 0..b.stride_ticks(1) {
        b.tick();
    }
    assert_eq!(b.sight_origin(0), Some([3, 1, 312]));
}

#[test]
fn ground_drive_first_and_continuous_cell_times() {
    for (dy, expected) in [(0, [10, 10, 10, 9, 10, 9]), (1, [14, 13, 13, 14, 13, 13])] {
        let mut b = ground_vehicle(7, 100);
        b.move_to(&[1], 7, 1 + 6 * dy);
        b.tick();
        for (n, interval) in expected.into_iter().enumerate() {
            let pos = (2 + n as i32, 1 + (n as i32 + 1) * dy);
            assert_eq!(b.stride_ticks(1), interval);
            for elapsed in u16::from(n == 0)..interval {
                let tank = b.units()[0];
                assert_eq!((tank.x, tank.y), pos);
                assert_eq!(b.stride_age(1), elapsed);
                b.tick();
            }
        }
        assert_eq!(b.stride_ticks(1), 0);
        // Six cells paid at speed 17, including the terminal adjustment.
        assert_eq!(
            b.agents[0].motion.carry as i16,
            if dy == 0 { 8 } else { -2 }
        );
        assert_eq!(b.agents[0].motion.pace, 0);
    }
}

#[test]
fn rendered_drive_joins_consecutive_cells_without_pauses_or_jumps() {
    for dy in [0, 1] {
        let mut b = ground_vehicle(7, 100);
        b.move_to(&[1], 7, 1 + 6 * dy);
        let mut previous = (256, 256);
        for _ in 0..100 {
            b.tick();
            let Some(samples) = b.drive_samples(1) else {
                break;
            };
            let u = b.units()[0];
            let [from, to] = samples
                .offsets
                .map(|(x, y)| (u.x * 256 + i32::from(x), u.y * 256 + i32::from(y)));
            assert_eq!(from, previous, "discontinuity at tick {}", b.tick_count());
            let distance = to.0 - from.0;
            assert_eq!(to.1 - from.1, dy * distance);
            let ticks = b.stride_ticks(1) - u16::from(u.x == 2);
            let ideal = 256 / i32::from(ticks);
            assert!((ideal..=ideal + 1).contains(&distance));
            previous = to;
        }
        assert_eq!(previous, (7 * 256, (1 + 6 * dy) * 256));
    }
}

#[test]
fn fixed_track_pays_on_admission_and_once_per_tick_through_a_handoff() {
    for (facing, turn) in [(64, 0), (192, 25)] {
        let mut b = ground_vehicle(6, 100);
        assert!(b.configure_body_turn(1, 5 * 45));
        assert!(b.seed_body_yaw(1, facing));
        b.move_to(&[1], 12, 1);
        for _ in 0..turn {
            b.tick();
            assert_eq!(b.surface_position(1).unwrap().0[0], 256);
        }
        for (tick, x) in [(1, 23), (2, 47), (3, 70), (11, 253), (12, 282), (13, 306)] {
            while b.tick_count() < turn + tick {
                b.tick();
            }
            assert_eq!(b.surface_position(1).unwrap().0[0], 256 + x, "step {tick}");
            if tick == 2 {
                b.move_to(&[1], 14, 1);
                b.move_to(&[1], 13, 1);
            }
        }
    }
}

#[test]
fn stop_reprices_only_the_unpaid_track_and_redirect_resumes_normal_speed() {
    for (speed, cap) in [(5, 3), (7, 5), (8, 6)] {
        for dy in [0, 1] {
            let mut b = ground_vehicle(speed, 100);
            b.move_to(&[1], 8, 1 + 7 * dy);
            for _ in 0..4 {
                b.tick();
            }
            let before = b.surface_position(1);
            let drawn = b.drive_samples(1).unwrap().offsets[0];
            let pace = b.agents[0].motion.track.speed();
            assert_eq!(b.order_stop(&[1]), 1);
            assert_eq!(b.surface_position(1), before);
            assert_eq!(b.drive_samples(1).unwrap().offsets[0], drawn);
            assert_eq!(b.agents[0].motion.track.speed(), cap);
            let cost = if dy == 0 { 24 } else { 32 } * 7;
            let remaining = (cost - 4 * pace) / cap + 1;
            assert_eq!(b.agents[0].move_cooldown, remaining);
            b.tick();
            b.stop(&[1]);
            assert_eq!(b.agents[0].move_cooldown, remaining - 1);
            b.move_to(&[1], 5, 1 + 4 * dy);
            for _ in 1..remaining {
                assert_eq!(b.agents[0].motion.track.speed(), cap);
                assert_eq!(b.units[0].x, 2);
                b.tick();
            }
            assert_eq!(b.units[0].x, 3);
            assert_eq!(b.agents[0].motion.track.speed(), pace);
        }
    }
}

#[test]
fn stopping_inside_a_bend_finishes_both_halves_at_the_reduced_pace() {
    for issued in [3, 14] {
        let mut b = bending_vehicle();
        for _ in 0..issued {
            b.tick();
        }
        let position = b.surface_position(1);
        let drawn = b.drive_samples(1).unwrap().offsets[0];
        b.stop(&[1]);
        assert_eq!(b.surface_position(1), position);
        assert_eq!(b.drive_samples(1).unwrap().offsets[0], drawn);
        let remaining = (55 * 7 - 17 * issued) / 5 + 1;
        for _ in 0..remaining {
            assert_eq!(b.agents[0].motion.track.speed(), 5);
            assert!(b.agents[0].motion.track.bending());
            b.tick();
        }
        assert_eq!(b.agents[0].move_cooldown, 0);
        assert_eq!((b.units[0].x, b.units[0].y), (2, 1));
        assert!(!b.agents[0].motion.track.bending());
    }
}

#[test]
fn diagonal_restarts_retain_sample_credit_without_banking_idle_ticks() {
    let mut b = ground_vehicle(5, 100);
    for (cell, offset, wait) in [(1, 13, 10), (2, 14, 13), (3, 16, 2)] {
        b.move_to(&[1], cell + 1, cell + 1);
        b.tick();
        assert_eq!(b.surface_position(1).unwrap().0[0], cell * 256 + offset);
        for _ in 1..19 {
            b.tick();
        }
        assert_eq!(b.surface_position(1).unwrap().0[0], (cell + 1) * 256);
        b.stop(&[1]);
        for _ in 0..wait {
            b.tick();
        }
        assert_eq!(b.agents[0].motion.carry, cell as u16);
        assert_eq!(b.agents[0].motion.pace, 0);
    }
}

#[test]
fn diagonal_restarts_settle_debt_and_failed_admissions_discard_it() {
    let mut b = ground_vehicle(6, 100);
    b.move_to(&[1], 2, 2);
    for _ in 0..20 {
        b.tick();
    }
    assert_eq!(b.agents[0].motion.carry as i16, -2);
    b.move_to(&[1], 3, 3);
    b.tick();
    assert_eq!(b.stride_ticks(1), 16);
    for _ in 0..20 {
        b.tick();
    }
    assert_eq!(b.agents[0].motion.carry, 11);
    assert!(b.apply_path_wrap(1, super::super::routes::PathWrapResult::Blocked));
    assert_eq!(b.agents[0].motion.carry, 0);
}

#[test]
fn ground_drive_strict_terminal_cost_and_signed_debt() {
    // 168 is insufficient to pay the last axial point. 169 pays
    // for the entire track and leaves one plus the five-unit refund.
    assert_eq!(super::drive_track_stride(0, 1, false), (169, 6));
    assert_eq!(super::drive_track_stride(0, 1, true), (225, -2));
    let mut b = ground_vehicle(6, 100);
    b.move_to(&[1], 6, 6);
    b.tick();
    assert_eq!(b.stride_ticks(1), 15);
    assert_eq!(b.agents[0].motion.carry as i16, -2);
    for _ in 0..15 {
        b.tick();
    }
    assert_eq!(b.stride_ticks(1), 16);
    assert_eq!(b.agents[0].motion.carry, 11);
}

#[test]
fn ground_drive_retarget_keeps_credit_until_a_pivot_or_stop() {
    let mut b = ground_vehicle(7, 100);
    assert!(b.configure_body_turn(1, 5 * 45));
    assert!(b.seed_body_yaw(1, 64));
    b.move_to(&[1], 10, 1);
    b.tick();
    assert_eq!(b.agents[0].motion.carry, 7);
    b.move_to(&[1], 11, 1);
    for _ in 0..10 {
        b.tick();
    }
    assert_eq!(b.units()[0].x, 3);
    assert_eq!(b.agents[0].motion.carry, 14);
    b.move_to(&[1], 0, 1);
    assert_eq!(b.agents[0].motion.carry, 14);
    for _ in 0..10 {
        b.tick();
    }
    assert_eq!(b.units()[0].x, 3);
    assert_eq!(b.agents[0].motion.carry, 0);
    assert_eq!(b.agents[0].motion.pace, 0);
}

#[test]
fn crate_contact_follows_the_last_cell_handoff_for_all_three_sources() {
    use crate::battle::{PowerupKind, PowerupWeight};
    for source in 0..3 {
        let mut b = ground_vehicle(7, 100);
        b.field_set_powerups(&[PowerupWeight {
            kind: PowerupKind::Money,
            data: 2000,
            shares: 1,
            water_ok: false,
        }]);
        assert!(match source {
            0 => b.field_seed_crate(5, 1, Some(PowerupKind::Money), false, Some(5000)),
            1 => b.field_spawn_scripted_crate(5, 1, PowerupKind::Money, false, false),
            _ => b.field_spawn_random_crate(5, 1, false, true),
        });
        b.move_to(&[1], 5, 1);
        for _ in 0..29 {
            b.tick();
            assert_eq!(b.field_crates().len(), 1);
        }
        let x = b.surface_position(1).unwrap().0[0];
        assert_eq!(x - 256, 765);
        b.tick();
        assert!(b.field_crates().is_empty());
        assert_eq!(b.units()[0].x, 5);
        assert!(b.surface_position(1).unwrap().0[0] < 5 * 256);
        let mut grants = alloc::vec::Vec::new();
        b.field_drain_crate_grants(&mut grants);
        assert_eq!(grants.len(), 1);
        assert_eq!(grants[0].kind, PowerupKind::Money);
        if source == 0 {
            assert_eq!(grants[0].data, 5000);
        } else {
            assert!((2000..=2900).contains(&grants[0].data));
        }
    }
}

#[test]
fn crate_speed_applies_to_the_first_paid_sample_of_the_prize_leg() {
    use crate::battle::PowerupKind;
    for facing in [64, 192] {
        let mut b = ground_vehicle(7, 100);
        assert!(b.configure_body_turn(1, 225));
        assert!(b.seed_body_yaw(1, facing));
        assert!(b.field_spawn_crate(2, 1, PowerupKind::Speed, 2000, false, false));
        b.move_to(&[1], 3, 1);
        for _ in 0..32 {
            b.tick();
            if b.units()[0].x == 2 {
                break;
            }
            assert_eq!(b.field_peek_crate(2, 1), Some(PowerupKind::Speed));
            assert_eq!(b.field_crate_bonuses(1).speed_1000, 1000);
        }
        assert_eq!(b.units()[0].x, 2);
        assert_eq!(b.field_peek_crate(2, 1), None);
        assert_eq!(b.agents[0].motion.track.speed(), 34);
        assert_eq!(b.stride_ticks(1), 5);
        let mut visuals = b
            .combat_visuals()
            .iter()
            .filter(|e| e.kind == CombatVisualKind::CratePickup(PowerupKind::Speed));
        let event = visuals.next().unwrap();
        assert_eq!((event.x, event.y), (2, 1));
        assert!(visuals.next().is_none());
    }
}

fn bending_vehicle() -> Battle {
    let mut blocked = vec![true; 24];
    for (x, y) in [(0, 0), (1, 0), (2, 1), (3, 1), (4, 2), (5, 3)] {
        blocked[y * 6 + x] = false;
    }
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_BASE, 5, 3),
        ],
        blocked,
    );
    assert!(b.configure(1, mobile_spec(7)));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_body_turn(1, 225));
    assert!(b.seed_body_yaw(1, 64));
    b.move_to(&[1], 4, 2);
    b
}

#[test]
fn crate_vehicle_reserves_a_bend_exit_before_the_second_leg() {
    use crate::battle::PowerupKind;
    let mut b = bending_vehicle();
    assert!(b.field_seed_crate(2, 1, Some(PowerupKind::Unit), false, None));
    for _ in 0..9 {
        b.tick();
        assert!(b.agents[0].motion.track.bending());
        assert_eq!(b.field_peek_crate(2, 1), Some(PowerupKind::Unit));
    }
    b.tick();
    assert!(!b.agents[0].motion.track.bending());
    assert_eq!((b.units()[0].x, b.units()[0].y), (1, 0));
    assert_eq!(b.field_peek_crate(2, 1), None);
    assert!(!b.field_seed_crate(2, 1, Some(PowerupKind::Money), false, None));
    let mut grants = alloc::vec::Vec::new();
    b.field_drain_crate_grants(&mut grants);
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].kind, PowerupKind::Unit);
    assert!(b.reinforce(u(3, SIDE_PLAYER, KIND_TANK, 2, 1)));
}

#[test]
fn ground_drive_retarget_during_a_bend_keeps_its_exit_but_not_the_rest_of_the_path() {
    let mut b = bending_vehicle();
    b.tick();
    assert_eq!(b.stride_ticks(1), 10);
    assert!(b.agents[0].motion.track.bending());
    b.move_to(&[1], 0, 0);
    assert_eq!(b.stride_age(1), 1);
    for _ in 1..10 {
        b.tick();
    }
    assert_eq!((b.units()[0].x, b.units()[0].y), (2, 1));
    assert_eq!(b.stride_ticks(1), 13);
    assert!(b.agents[0].motion.track.exiting());
    for _ in 0..13 {
        assert_eq!(b.sight_origin(0), Some([0, 0, 0]));
        b.tick();
    }
    assert_eq!(b.sight_origin(0), Some([2, 1, 0]));
    assert!(!b.agents[0].motion.track.bending());
    assert_eq!((b.units()[0].x, b.units()[0].y), (2, 1));
    assert!(matches!(
        b.agents[0].order,
        super::super::Order::Move { x: 0, y: 0 }
    ));
}

#[test]
fn ground_drive_uses_destination_grade_and_damage_before_rounding() {
    use crate::map::terrain::{Grid, LandKind};
    for (hp, expected_pace, expected_ticks) in [(51, 16, 11), (50, 12, 15)] {
        let mut b = ground_vehicle(7, hp);
        let mut grid = Grid::default();
        grid.resize(16, 16);
        grid.get_mut(1, 1).unwrap().z = 1;
        grid.get_mut(2, 1).unwrap().land = LandKind::Beach;
        assert!(b.bind_terrain(grid));
        b.move_to(&[1], 3, 1);
        b.tick();
        assert_eq!((b.units()[0].x, b.units()[0].y), (2, 1));
        assert_eq!(b.agents[0].motion.pace, expected_pace);
        assert_eq!(b.stride_ticks(1), expected_ticks);
    }
}

#[test]
fn ground_drive_clock_is_isolated_from_other_locomotors() {
    use super::loco::LocomotorKind;
    let mut b = ground_vehicle(6, 100);
    assert_eq!(b.start_stride_clock(0, true), 15);
    assert!(b.set_mobility(1, super::super::MOBILITY_WATER));
    assert!(!b.is_ground_drive(0));
    assert_eq!(b.start_stride_clock(0, false), 11);
    assert_eq!(b.agents[0].motion.carry, 0);
    assert!(b.set_mobility(1, super::super::MOBILITY_LAND));
    assert_eq!(b.start_stride_clock(0, true), 15);
    assert!(b.configure_drive_accel(1, true, 30));
    assert!(!b.fixed_ground_drive(0));
    assert_eq!(b.agents[0].motion.carry, 0);
    assert_eq!(b.agents[0].motion.pace, 0);
    assert!(b.configure_drive_accel(1, false, 30));
    for kind in [
        LocomotorKind::Hover,
        LocomotorKind::Chrono,
        LocomotorKind::Foot,
    ] {
        assert!(b.configure_locomotor(1, kind));
        assert!(b.configure_motion(1, 65));
        assert!(!b.is_ground_drive(0));
        assert_eq!(b.start_stride_clock(0, false), 11);
    }
    assert!(b.configure_locomotor(1, LocomotorKind::Drive));
    assert!(b.configure_motion(1, 100));
    assert!(!b.is_ground_drive(0));
    assert_eq!(b.start_stride_clock(0, false), 17);
}

fn ceil_total(distances: &[u32], scale: u8, speed: u16) -> u32 {
    let scale_u = u32::from(scale);
    let pace = u32::from(speed.min(u16::from(scale)));
    let den = pace * ORTHO_LEPTONS;
    let mut sum_d = 0u32;
    for &d in distances {
        sum_d = sum_d.saturating_add(d);
    }
    let num = sum_d.saturating_mul(scale_u);
    num.div_ceil(den)
}

#[test]
fn stride_series_matches_ceil_total() {
    // 100/12 → three orthogonal steps total 25 (9+8+8).
    let mut rem = u16::MAX;
    let mut total = 0u32;
    for _ in 0..3 {
        total += u32::from(take_stride(&mut rem, 100, 12, false));
    }
    assert_eq!(total, 25);

    // 65/6 → six orthogonal steps total 65.
    rem = u16::MAX;
    total = 0;
    for _ in 0..6 {
        total += u32::from(take_stride(&mut rem, 65, 6, false));
    }
    assert_eq!(total, 65);
}

#[test]
fn mixed_ortho_diag_shares_remainder_ceil_total() {
    let scale = 100u8;
    let speed = 12u16;
    let path = [ORTHO_LEPTONS, DIAG_LEPTONS, ORTHO_LEPTONS, DIAG_LEPTONS];
    let expected = ceil_total(&path, scale, speed);

    let mut rem = u16::MAX;
    let mut total = 0u32;
    for (i, _) in path.iter().enumerate() {
        let diag = i % 2 == 1;
        total += u32::from(take_stride(&mut rem, scale, speed, diag));
    }
    assert_eq!(total, expected);
    assert_eq!(expected, 41);
}

#[test]
fn all_diagonal_series_matches_ceil_total() {
    let scale = 100u8;
    let speed = 12u16;
    let n = 5u32;
    let path: alloc::vec::Vec<u32> = (0..n).map(|_| DIAG_LEPTONS).collect();
    let expected = ceil_total(&path, scale, speed);

    let mut rem = u16::MAX;
    let mut total = 0u32;
    for _ in 0..n {
        total += u32::from(take_stride(&mut rem, scale, speed, true));
    }
    assert_eq!(total, expected);
    // 5 × 362 × 100 / (12 × 256) → ceil(58.919) = 59.
    assert_eq!(expected, 59);
}

#[test]
fn configure_motion_rejects_illegal_and_dead() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 3, 0),
        ],
        open_map(4, 1),
    );
    assert!(!b.configure_motion(99, 100));
    assert_eq!(b.stride_ticks(99), 0);

    let i = b.units().iter().position(|x| x.id == 2).unwrap();
    b.units[i].hp = 0;
    assert!(!b.configure_motion(2, 65));
}

fn foot_at_center() -> Battle {
    let mut b = Battle::new(
        8,
        1,
        vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 6, 0)],
        open_map(8, 1),
    );
    b.set_campaign(true);
    b.seed_scenario(0);
    assert!(b.configure(1, mobile_spec(4)));
    assert!(b.configure_motion(1, 100));
    b.seed_infantry_spots(&[(1, 1)]);
    assert_eq!(b.unit_sub_cell(1), Some(0));
    b
}

#[test]
fn speed_crate_reduces_walk_time_even_below_one_whole_speed_point() {
    let travel = |bonus| {
        let mut b = foot_at_center();
        if bonus {
            assert!(b.field_spawn_crate(
                5,
                0,
                crate::battle::PowerupKind::Speed,
                1200,
                false,
                false
            ));
        }
        b.move_to(&[1], 1, 0);
        for tick in 1..200 {
            b.tick();
            if b.units[0].x == 1 {
                assert_eq!(
                    b.field_crate_bonuses(1).speed_1000,
                    if bonus { 1200 } else { 1000 }
                );
                return tick;
            }
        }
        panic!("infantry did not reach the destination");
    };
    let normal = travel(false);
    let boosted = travel(true);
    assert!(
        boosted < normal,
        "{boosted} ticks with the crate, {normal} without"
    );
}

#[test]
fn water_pose_follows_the_current_foot_contact_in_both_directions() {
    let mut b = foot_at_center();
    b.move_to(&[1], 2, 0);
    b.tick();
    assert_eq!(b.units[0].x, 5);
    let mut water = vec![false; 8];
    water[5] = true;
    b.set_surfaces(water, vec![false; 8]);
    assert!(!b.swimming(1));
    for _ in 0..19 {
        b.tick();
    }
    assert!(b.swimming(1));
    b.tick();
    assert_eq!(b.units[0].x, 4);
    assert!(b.swimming(1));
    for _ in 0..25 {
        b.tick();
    }
    assert!(!b.swimming(1));
}

#[test]
fn walk_action_crosses_waypoints_and_resets_on_arrival() {
    let mut b = foot_at_center();
    assert_eq!(b.walk_action(1), None);
    b.move_to(&[1], 4, 0);
    for elapsed in 0..45 {
        b.tick();
        assert_eq!(b.walk_action(1).map(|s| s.0), Some(elapsed));
        if elapsed == 19 {
            assert_eq!(b.stride_ticks(1), 0);
        }
    }
    b.tick();
    assert_eq!(b.walk_action(1), None);
    b.move_to(&[1], 3, 0);
    b.tick();
    assert_eq!(b.walk_action(1), Some((0, 6)));
}

#[test]
fn variable_foot_stride_finishes_before_starting_the_next_step() {
    let mut b = foot_at_center();
    b.move_to(&[1], 2, 0);
    b.tick();
    assert_eq!(b.stride_ticks(1), 19);
    assert_eq!(b.units[0].x, 5);
    assert_eq!(b.surface_position_at(0).0[..2], [6 * 256, 0]);
    for _ in 0..19 {
        b.tick();
        assert_eq!(b.units[0].x, 5);
    }
    assert_eq!(b.surface_position_at(0).0[..2], [5 * 256 + 64, 64]);
    b.tick();
    assert_eq!(b.units[0].x, 4);
    assert_eq!(b.stride_ticks(1), 25);
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
    assert_eq!(b.stride_ticks(1), 25);
    for _ in 0..26 {
        b.tick();
    }
    assert_eq!(b.units[0].x, 3);
    // The script changes the walking sequence, not its displacement.
    assert_eq!(b.stride_ticks(1), 25);
    assert!(b.configure_motion(1, 100));
    assert!(b.unit_panicked(1));
    assert_eq!(b.stride_ticks(1), 0);
    assert_eq!(b.agents[0].motion.walk_arrival, 0);
    b.tick();
    assert_eq!(b.units[0].x, 2);
    assert_eq!(b.stride_ticks(1), 25);
}

#[test]
fn walk_redirect_does_not_restart_the_cycle_and_stop_at_waypoint_ends_it() {
    let mut b = foot_at_center();
    b.move_to(&[1], 5, 0);
    for _ in 0..8 {
        b.tick();
    }
    b.move_to(&[1], 2, 0);
    for _ in 0..12 {
        b.tick();
    }
    assert_eq!(b.stride_ticks(1), 0);
    assert_eq!(b.walk_action(1).map(|s| s.0), Some(19));
    b.stop(&[1]);
    assert_eq!(b.walk_action(1), None);
    b.tick();
    b.move_to(&[1], 2, 0);
    b.tick();
    assert_eq!(b.walk_action(1).map(|s| s.0), Some(0));
}

#[test]
fn blocked_walk_keeps_the_original_spot_and_first_stride() {
    let mut b = foot_at_center();
    b.blocked[5] = true;
    b.move_to(&[1], 0, 0);
    for _ in 0..12 {
        b.tick();
        assert_eq!(b.stride_ticks(1), 0);
        assert_eq!(b.unit_sub_cell(1), Some(0));
        assert_eq!(b.walk_action(1), None);
        assert_eq!(b.agents[0].motion.walk_arrival, 0);
    }
    b.blocked[5] = false;
    b.move_to(&[1], 1, 0);
    b.tick();
    assert_eq!(b.unit_sub_cell(1), Some(4));
    assert_eq!(b.stride_ticks(1), 19);
}

#[test]
fn scaled_move_first_step_immediate_and_stride_while_cooling() {
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 7, 0),
        ],
        open_map(8, 1),
    );
    // Exercise the whole-cell stride accumulator without foot spot travel.
    assert!(b.configure_locomotor(1, super::loco::LocomotorKind::Hover));
    assert!(b.configure(1, mobile_spec(12)));
    assert!(b.configure_motion(1, 100));
    assert_eq!(b.stride_ticks(1), 0);

    b.move_to(&[1], 3, 0);
    b.tick();
    assert_eq!(b.units().iter().find(|x| x.id == 1).unwrap().x, 1);
    // First scaled interval is ceil(100/12) = 9.
    assert_eq!(b.stride_ticks(1), 9);

    let mut total = 9u32;
    let mut steps = 1u32;
    let mut last_x = 1i32;
    for _ in 0..80 {
        b.tick();
        let x = b.units().iter().find(|u| u.id == 1).unwrap().x;
        if x != last_x {
            steps += 1;
            total += u32::from(b.stride_ticks(1));
            last_x = x;
            if steps == 3 {
                break;
            }
        }
    }
    assert_eq!(steps, 3);
    assert_eq!(total, 25);
    assert_eq!(last_x, 3);
}

#[test]
fn legacy_scale_zero_keeps_period_and_zero_stride() {
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 7, 0),
        ],
        open_map(8, 1),
    );
    // No configure_motion: scale stays 0.
    b.move_to(&[1], 7, 0);
    b.tick();
    assert_eq!(b.units().iter().find(|x| x.id == 1).unwrap().x, 1);
    assert_eq!(b.stride_ticks(1), 0);
    for _ in 0..4 {
        b.tick();
        assert_eq!(b.units().iter().find(|x| x.id == 1).unwrap().x, 1);
        assert_eq!(b.stride_ticks(1), 0);
    }
    b.tick();
    assert_eq!(b.units().iter().find(|x| x.id == 1).unwrap().x, 2);
}

#[test]
fn blocked_search_does_not_consume_remainder() {
    let mut blocked = open_map(8, 1);
    blocked[3] = true;
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 7, 0),
        ],
        blocked,
    );
    // Exercise the whole-cell stride accumulator without foot spot travel.
    assert!(b.configure_locomotor(1, super::loco::LocomotorKind::Hover));
    assert!(b.configure(1, mobile_spec(12)));
    assert!(b.configure_motion(1, 100));
    b.move_to(&[1], 7, 0);
    b.tick();
    assert_eq!(b.units().iter().find(|x| x.id == 1).unwrap().x, 1);
    assert_eq!(b.stride_ticks(1), 9);

    // Reach the cell before the wall (second success → interval 8).
    let mut saw_second = false;
    for _ in 0..40 {
        b.tick();
        if b.units().iter().find(|x| x.id == 1).unwrap().x == 2 {
            assert_eq!(b.stride_ticks(1), 8);
            saw_second = true;
            break;
        }
    }
    assert!(saw_second);

    let i = b.units().iter().position(|x| x.id == 1).unwrap();
    // Far goal keeps Move while sealed by terrain (dist > 4).
    b.agents[i].order = super::super::Order::Move { x: 7, y: 0 };
    b.agents[i].move_cooldown = 0;
    let rem_before = b.agents[i].motion.rem;
    for _ in 0..12 {
        b.resolve_movement();
        assert_eq!(b.units[i].x, 2);
        assert_eq!(b.agents[i].motion.rem, rem_before);
        b.agents[i].move_cooldown = 0;
        b.agents[i].order = super::super::Order::Move { x: 7, y: 0 };
    }

    // Open the wall; next success continues the series (third interval = 8).
    b.blocked[3] = false;
    b.agents[i].move_cooldown = 0;
    b.agents[i].order = super::super::Order::Move { x: 7, y: 0 };
    b.resolve_movement();
    assert_eq!(b.units[i].x, 3);
    assert_eq!(b.agents[i].motion.stride, 8);
}

#[test]
fn reconfigure_resets_remainder_for_fresh_series() {
    let mut b = Battle::new(
        10,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 9, 0),
        ],
        open_map(10, 1),
    );
    // Exercise the whole-cell stride accumulator without foot spot travel.
    assert!(b.configure_locomotor(1, super::loco::LocomotorKind::Hover));
    assert!(b.configure(1, mobile_spec(6)));
    assert!(b.configure_motion(1, 65));
    b.move_to(&[1], 8, 0);
    b.tick();
    assert_eq!(b.stride_ticks(1), 11);

    // Morph / reconfigure: remainder and stride restart; next step immediate.
    assert!(b.configure_motion(1, 65));
    assert_eq!(b.stride_ticks(1), 0);
    let i = b.units().iter().position(|x| x.id == 1).unwrap();
    assert_eq!(b.agents[i].move_cooldown, 0);
    // Six cells remain from x=1 → 7.
    b.move_to(&[1], 7, 0);

    b.tick();
    assert_eq!(b.units().iter().find(|x| x.id == 1).unwrap().x, 2);
    assert_eq!(b.stride_ticks(1), 11);

    let mut total = 11u32;
    let mut steps = 1u32;
    let mut last_x = 2i32;
    for _ in 0..120 {
        b.tick();
        let x = b.units().iter().find(|u| u.id == 1).unwrap().x;
        if x != last_x {
            steps += 1;
            total += u32::from(b.stride_ticks(1));
            last_x = x;
            if steps == 6 {
                break;
            }
        }
    }
    assert_eq!(steps, 6);
    assert_eq!(total, 65);
    assert_eq!(last_x, 7);
}

#[test]
fn speed_cap_uses_min_pace_one_tick_when_speed_ge_scale() {
    let mut rem = u16::MAX;
    for _ in 0..5 {
        assert_eq!(take_stride(&mut rem, 100, 200, false), 1);
    }
    // Diagonal with pace == scale still shares rem; each step is longer than 256.
    rem = u16::MAX;
    let mut total = 0u32;
    for _ in 0..3 {
        total += u32::from(take_stride(&mut rem, 100, 200, true));
    }
    assert_eq!(total, ceil_total(&[DIAG_LEPTONS; 3], 100, 200));
    // First diagonal alone is 2 ticks when speed ≥ scale.
    rem = u16::MAX;
    assert_eq!(take_stride(&mut rem, 100, 200, true), 2);
}

#[test]
fn commit_move_stride_diag_and_reconfigure_reset() {
    let mut b = Battle::new(
        4,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 3, 3),
        ],
        open_map(4, 4),
    );
    assert!(b.configure(1, mobile_spec(12)));
    assert!(b.configure_motion(1, 100));
    let i = b.index_of(1).unwrap();

    let t0 = b.commit_move_stride(i, false);
    assert_eq!(t0, 9);
    let t1 = b.commit_move_stride(i, true);
    let t2 = b.commit_move_stride(i, false);
    assert_eq!(
        u32::from(t0) + u32::from(t1) + u32::from(t2),
        ceil_total(&[ORTHO_LEPTONS, DIAG_LEPTONS, ORTHO_LEPTONS], 100, 12)
    );

    // Reconfigure clears rem; next orthogonal is again the first-of-series 9.
    assert!(b.configure_motion(1, 100));
    let i = b.index_of(1).unwrap();
    assert_eq!(b.commit_move_stride(i, false), 9);
    assert_eq!(b.commit_move_stride(i, true), t1);
}

#[test]
fn stride_age_tracks_elapsed_ticks_resets_when_idle() {
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 7, 0),
        ],
        open_map(8, 1),
    );
    assert_eq!(b.stride_age(99), 0);
    assert!(b.configure(1, mobile_spec(12)));
    assert!(b.configure_motion(1, 100));
    assert_eq!(b.stride_age(1), 0);

    // One-cell goal → Idle after landing so cooldown can drain without a second step.
    b.move_to(&[1], 1, 0);
    b.tick();
    assert_eq!(b.units().iter().find(|x| x.id == 1).unwrap().x, 1);
    assert_eq!(b.stride_ticks(1), 9);
    // Just landed: full cooldown remains → age 0.
    assert_eq!(b.stride_age(1), 0);

    // Four cooling ticks without another cell step → age 4.
    for expected in 1u16..=4 {
        b.tick();
        assert_eq!(b.units().iter().find(|x| x.id == 1).unwrap().x, 1);
        assert_eq!(b.stride_ticks(1), 9);
        assert_eq!(b.stride_age(1), expected);
    }

    // Drain the rest of the stride while Idle → age 0.
    for _ in 0..5 {
        b.tick();
    }
    assert_eq!(b.units().iter().find(|x| x.id == 1).unwrap().x, 1);
    assert_eq!(b.stride_ticks(1), 0);
    assert_eq!(b.stride_age(1), 0);
}

#[test]
fn legacy_and_unmoved_stride_age_stay_zero() {
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 7, 0),
        ],
        open_map(8, 1),
    );
    b.move_to(&[1], 7, 0);
    b.tick();
    assert_eq!(b.stride_ticks(1), 0);
    assert_eq!(b.stride_age(1), 0);
    for _ in 0..4 {
        b.tick();
        assert_eq!(b.stride_age(1), 0);
    }
}

#[test]
fn script_panic_permissions_reject_and_read_is_honest() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 5, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 4, 0),
        ],
        open_map(6, 1),
    );
    // Non-campaign: reject; read stays false (not fabricated).
    assert!(!b.set_script_panic(SIDE_PLAYER, 1, true));
    assert!(!b.unit_panicked(1));
    assert!(!b.unit_panicked(99));

    b.set_campaign(true);
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
    assert!(b.unit_panicked(1));
    // Wrong side cannot clear; flag remains.
    assert!(!b.set_script_panic(SIDE_ENEMY, 1, false));
    assert!(b.unit_panicked(1));
    // Tank / wrong id / dead.
    assert!(!b.set_script_panic(SIDE_ENEMY, 2, true));
    assert!(!b.unit_panicked(2));
    assert!(!b.set_script_panic(SIDE_PLAYER, 99, true));
    assert!(!b.unit_panicked(99));
    let di = b.index_of(3).unwrap();
    b.units[di].hp = 0;
    assert!(!b.set_script_panic(SIDE_ENEMY, 3, true));
    assert!(!b.unit_panicked(3));

    assert!(b.set_script_panic(SIDE_PLAYER, 1, false));
    assert!(!b.unit_panicked(1));
    // Repeat toggles.
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
    assert!(b.unit_panicked(1));
    assert!(b.set_script_panic(SIDE_PLAYER, 1, false));
    assert!(!b.unit_panicked(1));

    // Ended campaign rejects set/clear; stored flag remains readable.
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
    b.end_campaign(SIDE_PLAYER);
    assert!(!b.set_script_panic(SIDE_PLAYER, 1, false));
    assert!(b.unit_panicked(1));
}

#[test]
fn panic_preserves_scaled_stride_ortho_diag_and_real_move() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 7, 3),
        ],
        open_map(8, 4),
    );
    // Exercise the whole-cell stride accumulator without foot spot travel.
    assert!(b.configure_locomotor(1, super::loco::LocomotorKind::Hover));
    b.set_campaign(true);
    assert!(b.configure(1, mobile_spec(12)));
    assert!(b.configure_motion(1, 100));
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));

    let i = b.index_of(1).unwrap();
    // At speed 12 the first orthogonal stride takes ceil(100/12) steps.
    assert_eq!(b.commit_move_stride(i, false), 9);
    let d0 = b.commit_move_stride(i, true);
    let o1 = b.commit_move_stride(i, false);
    assert_eq!(
        9u32 + u32::from(d0) + u32::from(o1),
        ceil_total(&[ORTHO_LEPTONS, DIAG_LEPTONS, ORTHO_LEPTONS], 100, 12)
    );

    // Fresh series on the real move path (three cells → total 25).
    assert!(b.configure_motion(1, 100));
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
    b.move_to(&[1], 3, 0);
    b.tick();
    assert_eq!(b.units().iter().find(|x| x.id == 1).unwrap().x, 1);
    assert_eq!(b.stride_ticks(1), 9);

    let mut total = 9u32;
    let mut steps = 1u32;
    let mut last_x = 1i32;
    for _ in 0..40 {
        b.tick();
        let x = b.units().iter().find(|u| u.id == 1).unwrap().x;
        if x != last_x {
            steps += 1;
            total += u32::from(b.stride_ticks(1));
            last_x = x;
            if steps == 3 {
                break;
            }
        }
    }
    assert_eq!(steps, 3);
    assert_eq!(total, 25);
    assert_eq!(last_x, 3);
}

#[test]
fn panic_preserves_zero_speed_legacy_cooldown_and_reconfiguration() {
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 7, 0),
        ],
        open_map(8, 1),
    );
    // Exercise the whole-cell stride accumulator without foot spot travel.
    assert!(b.configure_locomotor(1, super::loco::LocomotorKind::Hover));
    b.set_campaign(true);

    // Zero speed: panic still cannot invent a pace (spec period → 0).
    assert!(b.configure(1, mobile_spec(0)));
    assert!(b.configure_motion(1, 100));
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
    let i = b.index_of(1).unwrap();
    assert_eq!(b.commit_move_stride(i, false), 0);
    assert_eq!(b.agents[i].motion.stride, 0);

    // A nonzero speed still uses the normal type rate.
    assert!(b.configure(1, mobile_spec(60)));
    assert!(b.configure_motion(1, 100));
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
    assert_eq!(b.commit_move_stride(i, false), 2);

    assert!(b.set_script_panic(SIDE_PLAYER, 1, false));
    assert!(b.configure_motion(1, 100));
    assert!(b.configure(1, mobile_spec(12)));
    assert_eq!(b.commit_move_stride(i, false), 9);

    assert!(b.configure_motion(1, 100));
    b.move_to(&[1], 4, 0);
    b.tick();
    assert_eq!(b.stride_ticks(1), 9);
    let cool_before = b.agents[i].move_cooldown;
    let rem_before = b.agents[i].motion.rem;
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
    assert_eq!(b.agents[i].move_cooldown, cool_before);
    assert_eq!(b.agents[i].motion.rem, rem_before);
    assert_eq!(b.stride_ticks(1), 9);
    b.agents[i].move_cooldown = 0;
    b.agents[i].order = super::super::Order::Move { x: 4, y: 0 };
    b.resolve_movement();
    assert_eq!(b.units[i].x, 2);
    assert_eq!(b.agents[i].motion.stride, 8);
    assert!(b.unit_panicked(1));
    assert!(b.configure_motion(1, 100));
    assert!(b.unit_panicked(1));

    // Period = 20/speed with speed=4 → 5; destination must not be enemy-owned.
    assert!(b.configure(1, mobile_spec(4)));
    assert!(b.configure_motion(1, 0));
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
    assert!(b.unit_panicked(1));
    let start_x = b.units().iter().find(|x| x.id == 1).unwrap().x;
    b.move_to(&[1], 5, 0);
    b.tick();
    assert_eq!(b.units().iter().find(|x| x.id == 1).unwrap().x, start_x + 1);
    assert_eq!(b.stride_ticks(1), 0);
    for _ in 0..4 {
        b.tick();
        assert_eq!(b.units().iter().find(|x| x.id == 1).unwrap().x, start_x + 1);
    }
    b.tick();
    assert_eq!(b.units().iter().find(|x| x.id == 1).unwrap().x, start_x + 2);
}

#[test]
fn panic_restarts_the_shared_fear_clock_and_unpanic_clears_it() {
    let mut b = foot_at_center();
    b.configure_infantry_posture(1, true, false);
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
    for _ in 0..100 {
        b.tick();
    }
    assert!(b.unit_panicked(1));
    assert!(b.agents[0].motion.posture.prone);
    // Refreshing while the panic strip is active resets the counter to 300.
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
    for _ in 0..100 {
        b.tick();
    }
    assert!(b.unit_panicked(1));
    b.tick();
    assert!(!b.unit_panicked(1));
    assert!(b.agents[0].motion.posture.prone);
    for _ in 0..149 {
        b.tick();
    }
    assert!(b.agents[0].motion.posture.prone);
    b.tick();
    assert!(!b.agents[0].motion.posture.prone);
    b.fear_on_hit(0, true);
    b.tick();
    assert!(b.agents[0].motion.posture.prone);
    assert!(b.set_script_panic(SIDE_PLAYER, 1, false));
    b.tick();
    assert!(!b.agents[0].motion.posture.prone);
}

#[test]
fn panic_observes_type_and_rank_immunity_but_unpanic_only_checks_type() {
    use super::super::abilities::{UnitAbilityBind, VeteranLevel, ability_bits};
    let mut b = foot_at_center();
    assert!(b.configure_abilities(
        1,
        UnitAbilityBind {
            fearless: true,
            ..Default::default()
        }
    ));
    assert!(!b.set_script_panic(SIDE_PLAYER, 1, true));
    assert!(!b.set_script_panic(SIDE_PLAYER, 1, false));
    for rank in [VeteranLevel::Veteran, VeteranLevel::Elite] {
        let mut b = foot_at_center();
        assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
        assert!(b.configure_abilities(
            1,
            UnitAbilityBind {
                trainable: true,
                initial_level: rank,
                veteran_bits: if rank == VeteranLevel::Veteran {
                    ability_bits::FEARLESS
                } else {
                    0
                },
                elite_bits: if rank == VeteranLevel::Elite {
                    ability_bits::FEARLESS
                } else {
                    0
                },
                ..Default::default()
            }
        ));
        assert_eq!(b.abilities.rows[0].veteran.level, rank);
        assert!(!b.set_script_panic(SIDE_PLAYER, 1, true));
        assert!(b.set_script_panic(SIDE_PLAYER, 1, false));
        assert!(!b.unit_panicked(1));
        b.configure_infantry_posture(1, true, false);
        b.fear_on_hit(0, true);
        b.tick();
        assert!(!b.agents[0].motion.posture.prone);
    }
}

#[test]
fn only_active_computer_seats_may_apply_skirmish_team_panic() {
    for computer in [true, false] {
        let mut b = Battle::new(
            6,
            1,
            vec![
                u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
                u(2, SIDE_ENEMY, KIND_INFANTRY, 5, 0),
            ],
            open_map(6, 1),
        );
        assert!(b.set_skirmish_seats([(SIDE_PLAYER, 1, false), (SIDE_ENEMY, 2, computer)]));
        assert!(!b.set_script_panic(SIDE_PLAYER, 1, true));
        assert!(!b.set_script_panic(SIDE_ENEMY, 1, true));
        assert_eq!(b.set_script_panic(SIDE_ENEMY, 2, true), computer);
        assert_eq!(b.unit_panicked(2), computer);
        assert_eq!(b.set_script_panic(SIDE_ENEMY, 2, false), computer);
        assert!(!b.unit_panicked(2));
    }
}

#[test]
fn panic_toggle_mid_series_ortho_diag_keeps_phase() {
    let mut b = foot_at_center();
    assert!(b.configure(1, mobile_spec(10)));
    let mut rem = u16::MAX;
    for (diagonal, panic) in [(false, false), (true, true), (true, true), (false, false)] {
        let before = b.agents[0].motion.rem;
        assert!(b.set_script_panic(SIDE_PLAYER, 1, panic));
        assert_eq!(b.agents[0].motion.rem, before);
        assert_eq!(
            b.commit_move_stride(0, diagonal),
            take_stride(&mut rem, 100, 10, diagonal)
        );
    }
}

#[test]
fn panic_does_not_affect_the_speed_cap() {
    let mut b = foot_at_center();
    assert!(b.configure(1, mobile_spec(60)));
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
    assert_eq!(b.commit_move_stride(0, false), 2);
    assert!(b.set_script_panic(SIDE_PLAYER, 1, false));
    assert_eq!(b.commit_move_stride(0, false), 2);
    assert_eq!(b.commit_move_stride(0, false), 1);
    assert!(b.configure_motion(1, 100));
    assert!(b.configure(1, mobile_spec(120)));
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
    assert_eq!(b.commit_move_stride(0, false), 1);
}

#[test]
fn panic_clear_before_first_move_keeps_unprimed_series() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 5, 0),
        ],
        open_map(6, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, mobile_spec(10)));
    assert!(b.configure_motion(1, 100));
    assert!(b.set_script_panic(SIDE_PLAYER, 1, true));
    assert!(b.set_script_panic(SIDE_PLAYER, 1, false));
    let i = b.index_of(1).unwrap();
    assert_eq!(b.agents[i].motion.rem, u16::MAX);
    // Never committed under panic: first ortho is the plain speed-10 interval.
    assert_eq!(b.commit_move_stride(i, false), 10);
    assert!(!b.unit_panicked(1));
}

#[test]
fn drive_facing_blocks_only_when_bound_hull_mismatches_step() {
    let mut b = Battle::new(
        6,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 5, 1),
        ],
        open_map(6, 3),
    );
    let i = b.index_of(1).unwrap();
    assert!(!b.drive_facing_blocks(i, 1, 0), "unbound never blocks");
    assert!(b.configure_body_turn(1, 8 * 45));
    assert!(b.seed_body_yaw(1, 0));
    assert!(b.drive_facing_blocks(i, 1, 0), "north vs east step");
    assert!(!b.drive_facing_blocks(i, 0, -1), "north vs north step");
    assert!(!b.drive_facing_blocks(i, 0, 0), "zero delta never blocks");
}

#[test]
fn drive_inertia_ramps_pace_not_fixed_delta() {
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 7, 0),
        ],
        open_map(8, 1),
    );
    assert!(b.configure(1, mobile_spec(100)));
    assert!(b.configure_motion(1, 100));
    assert!(b.configure_locomotor(1, super::loco::LocomotorKind::Drive));
    assert!(b.configure_drive_accel(1, true, 30));
    let i = b.index_of(1).unwrap();
    b.agents[i].order = super::super::Order::Move { x: 5, y: 0 };
    // First step: Start waypoint → accel from 0.
    assert!(!b.drive_facing_blocks(i, 1, 0));
    b.units[i].x = 1;
    let t0 = b.commit_move_stride(i, false);
    assert!(t0 > 0);
    let pace0 = b.agents[i].motion.pace;
    assert!(pace0 > 0, "pace must ramp via AccelerationFactor");
    // Second step continues ramp (not a fixed +1).
    assert!(!b.drive_facing_blocks(i, 1, 0));
    b.units[i].x = 2;
    let _ = b.commit_move_stride(i, false);
    let pace1 = b.agents[i].motion.pace;
    assert!(pace1 >= pace0);
    // Zero-rate accel keeps pace stuck.
    assert!(b.configure_drive_accel(1, true, 0));
    b.agents[i].motion.pace = 40;
    b.agents[i].motion.wp = super::loco::WaypointKind::Normal as u8;
    let stuck = b.apply_inertia_pace(i);
    assert_eq!(stuck, 40);
}

#[test]
fn continuous_turn_allows_gentle_bend_with_momentum() {
    let mut b = Battle::new(
        6,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 5, 1),
        ],
        open_map(6, 3),
    );
    assert!(b.configure_body_turn(1, 8 * 45));
    assert!(b.seed_body_yaw(1, 0)); // north
    let i = b.index_of(1).unwrap();
    b.agents[i].motion.pace = 50; // momentum
    // South is 180° from north — still blocks (no pending stash).
    assert!(b.drive_facing_blocks(i, 0, 1), "sharp reverse still blocks");
    // NE is 45° from north — continuous, must not block.
    assert!(
        !b.drive_facing_blocks(i, 1, -1),
        "gentle bend with momentum"
    );
}

#[test]
fn garrison_ingress_step_commits_scaled_stride() {
    // Move-Inside onto a 1×1 shelter publishes a real stride (not a zero-tick snap).
    let mut b = Battle::new(
        8,
        8,
        vec![
            u(1, SIDE_NEUTRAL, KIND_BASE, 4, 4),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 3, 4),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 7, 7),
        ],
        open_map(8, 8),
    );
    assert!(b.reserve_structure(1, 1, 1));
    assert!(b.configure_quarters(
        1,
        Quarters {
            capacity: 2,
            ..Quarters::default()
        }
    ));
    assert!(b.configure_quarters(
        2,
        Quarters {
            occupier: true,
            ..Quarters::default()
        }
    ));
    assert!(b.configure(2, mobile_spec(12)));
    assert!(b.configure_motion(2, 100));
    assert!(b.garrison(&[2], 1));
    assert!(!b.is_carried(2));
    // One sim tick: Move-Inside step onto the shelter; embark waits out the stride.
    b.tick();
    assert!(!b.is_carried(2), "landing stride must finish before embark");
    assert_eq!(
        (
            b.units[b.index_of(2).unwrap()].x,
            b.units[b.index_of(2).unwrap()].y
        ),
        (4, 4)
    );
    assert!(
        b.stride_ticks(2) > 0,
        "ingress step must bind a scaled stride"
    );
    assert_eq!(b.stride_age(2), 0);
}

#[test]
fn cover_can_mean_running_or_crawling_on_the_same_route() {
    let duration = |running, crawls, shot| {
        let mut b = foot_at_center();
        b.set_running_cover(running);
        b.configure_infantry_posture(1, crawls, false);
        if shot {
            b.fear_on_hit(0, true);
        }
        b.tick();
        b.move_to(&[1], 3, 0);
        for tick in 1..200 {
            b.tick();
            if b.units[0].x == 3 {
                return tick;
            }
        }
        panic!("foot did not arrive")
    };
    let normal = duration(false, false, false);
    assert_eq!(duration(false, false, true), normal);
    assert!(duration(true, false, true) < normal);
    assert!(duration(true, true, true) > normal);
    assert_eq!(duration(false, true, true), duration(true, true, true));
}
