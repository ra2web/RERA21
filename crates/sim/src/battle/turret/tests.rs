use super::*;
use crate::battle::{
    Ballistics, GunMount, KIND_INFANTRY, KIND_TANK, MOBILITY_FLY, SIDE_ENEMY, SIDE_PLAYER,
    TARGETS_AIR, TARGETS_GROUND, Unit, UnitSpec, WeaponSpec, default_hp,
};
use alloc::vec;
use alloc::vec::Vec;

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

fn open_map(w: i32, h: i32) -> Vec<bool> {
    vec![false; (w * h) as usize]
}

fn armed(range_cells: i32, damage: i32, rof: u16) -> UnitSpec {
    UnitSpec {
        max_hp: 240,
        targets: TARGETS_GROUND,
        range_256: range_cells * 256,
        damage,
        rof,
        speed: 4,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    }
}

fn dual_ground_air() -> UnitSpec {
    UnitSpec {
        max_hp: 240,
        targets: TARGETS_GROUND,
        range_256: 6 * 256,
        damage: 10,
        rof: 20,
        speed: 4,
        armor: 0,
        verses: [1000; 11],
        secondary: Some(WeaponSpec {
            targets: TARGETS_AIR,
            range_256: 6 * 256,
            damage: 10,
            rof: 20,
            verses: [1000; 11],
        }),
    }
}

fn unarmed() -> UnitSpec {
    UnitSpec {
        max_hp: 800,
        targets: TARGETS_GROUND,
        range_256: 0,
        damage: 0,
        rof: 0,
        speed: 0,
        armor: 0,
        verses: [0; 11],
        secondary: None,
    }
}

/// ROT 8 → step32 = 8 × 45 = 360 (11.25° per tick).
const STEP_ROT8: u16 = 8 * 45;

#[test]
fn docking_and_departure_use_the_same_ground_turn_clock() {
    let mut b = Battle::new(
        10,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 2, 5),
            u(2, SIDE_ENEMY, KIND_TANK, 9, 1),
        ],
        open_map(10, 8),
    );
    assert!(b.configure(
        1,
        UnitSpec {
            speed: 4,
            ..unarmed()
        }
    ));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_locomotor(1, crate::battle::LocomotorKind::Drive));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_body_turn(1, 5 * 45));
    assert!(b.seed_body_yaw(1, 32));
    b.set_worker(1, true);
    b.face_worker(SIDE_ENEMY, 1, 2);
    assert!(b.body_turn_idle(1));
    for facing in [2, 3] {
        let start = b.body_yaw32(1).unwrap();
        b.face_worker(SIDE_PLAYER, 1, facing);
        assert_eq!(b.body_yaw32(1), Some(start));
        for elapsed in 1..=6 {
            b.tick();
            assert_eq!(b.body_yaw32(1), Some(start - elapsed * 240));
            assert_eq!(b.body_turn_idle(1), elapsed == 6);
            if elapsed == 2 {
                b.face_worker(SIDE_PLAYER, 1, facing);
            }
        }
    }
    assert_eq!(b.body_yaw32(1), Some(225 * 32));
}

fn parked_vehicle(distance: i32, guided: bool) -> Battle {
    let mut b = Battle::new(
        10,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 2, 5),
            u(2, SIDE_ENEMY, KIND_TANK, 2 + distance, 5),
            u(3, SIDE_ENEMY, KIND_TANK, 2, 1),
        ],
        open_map(10, 8),
    );
    assert!(b.configure(1, armed(6, 10, 50)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.configure_locomotor(1, crate::battle::LocomotorKind::Drive));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_turret(1, 5 * 45, [guided, false], [false; 2]));
    assert!(b.configure_turret_dwell(1, 36));
    assert!(b.seed_turret(1, 192));
    assert!(b.is_ground_drive(0));
    b
}

#[test]
fn parked_vehicle_commits_the_full_turn_before_firing() {
    for distance in [4, 5] {
        let mut b = parked_vehicle(distance, false);
        if distance == 4 {
            let shell = Ballistics {
                style: 1,
                gravity: 6,
                speed_256: 74,
                ..Ballistics::default()
            };
            assert!(b.configure_ballistics(1, shell, Ballistics::default()));
        }
        for _ in 0..45 {
            b.tick();
        }
        b.attack(&[1], 2);
        for step in 1..=25 {
            b.tick();
            let tur = b.agents[0].turret.unwrap();
            let aim = tur.aim.unwrap();
            // Rounding east to the nearest degree would reverse this turn.
            assert_eq!(aim.destination, 16_383);
            assert_eq!(tur.travel.remaining, 25 - step);
            assert!(aim.rotating);
            assert_eq!(
                ((tur.yaw32 + 180) / 360) % 32,
                (40 - (step * 16 + 12) / 25) % 32
            );
            assert!(b.shots().is_empty());
        }
        assert_eq!(b.turret_yaw32(1), Some(8_640));
        b.tick();
        assert_eq!(b.tick_count(), 71);
        assert!(!b.agents[0].turret.unwrap().aim.unwrap().rotating);
        assert!(b.shots().is_empty());
        b.tick();
        let shot = b.shots().first().unwrap();
        assert_eq!(
            (shot.tick, shot.from, shot.to, shot.yaw32),
            (72, 1, 2, 8_640)
        );
        b.stop(&[1]);
        for _ in 0..40 {
            b.tick();
            assert_eq!(b.turret_yaw32(1), Some(8_640));
        }
        b.tick();
        assert_eq!(b.tick_count(), 113);
        assert!(b.turret_yaw32(1).unwrap() > 8_640);
    }
}

#[test]
fn opportunity_fire_tracks_the_contact_while_the_hull_keeps_driving() {
    let mut b = Battle::new(
        32,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 5, 2),
            u(2, SIDE_ENEMY, KIND_TANK, 2, 2),
        ],
        open_map(32, 5),
    );
    assert!(b.configure(1, armed(30, 15, 20)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_locomotor(1, crate::battle::LocomotorKind::Drive));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_turret(1, 5 * 45, [false, true], [false; 2]));
    assert!(b.seed_turret(1, 64));
    b.set_worker(1, true);
    b.agents[0].opportunity_fire = true;
    b.set_passive_search(27, None);
    for _ in 0..30 {
        b.tick();
    }
    b.move_to(&[1], 30, 2);
    for step in 31..=71 {
        b.tick();
        assert!(b.shots().is_empty());
        if step < 46 {
            continue;
        }
        let tur = b.agents[0].turret.unwrap();
        let aim = tur.aim.unwrap();
        assert_eq!(aim.destination, 49_153);
        assert_eq!(aim.rotating, step < 71);
        if step == 46 {
            // An east-facing gun aiming due west turns through north.
            assert!(tur.yaw32 > 8_640);
        }
        if step == 70 {
            // Inside the aim cone. Only the guided slot can fire now.
            assert!(!b.turret_slot_ready(0, 0));
            assert!(b.turret_slot_ready(0, 1));
        }
    }
    b.tick();
    let shot = b.shots().first().unwrap();
    assert_eq!(
        (shot.tick, shot.from, shot.to, shot.yaw32),
        (72, 1, 2, 2_880)
    );
    assert_eq!(b.agents[0].order, Order::Move { x: 30, y: 2 });
    assert!(b.surface_position_at(0).0[0] > 5 * 256);
}

#[test]
fn parked_guided_weapon_uses_its_own_cone_and_configured_dwell() {
    let mut b = parked_vehicle(5, true);
    assert!(b.configure_turret_dwell(1, 2));
    b.attack(&[1], 2);
    for _ in 0..22 {
        b.tick();
        assert!(b.shots().is_empty());
    }
    b.tick();
    assert_eq!(b.shots()[0].tick, 23);
    assert!(b.agents[0].turret.unwrap().aim.unwrap().rotating);
    b.stop(&[1]);
    for _ in 0..6 {
        b.tick();
    }
    assert_eq!(b.turret_yaw32(1), Some(8_640));
    b.tick();
    assert!(b.turret_yaw32(1).unwrap() > 8_640);
}

#[test]
fn parked_turn_holds_across_retarget_but_yields_to_drive() {
    let mut b = parked_vehicle(5, false);
    b.attack(&[1], 2);
    b.tick();
    b.attack(&[1], 3);
    for _ in 0..25 {
        b.tick();
        assert!(b.shots().is_empty());
        assert_eq!(b.agents[0].turret.unwrap().aim.unwrap().destination, 16_383);
    }
    b.tick();
    assert!(b.shots().is_empty());
    assert_eq!(b.agents[0].turret.unwrap().aim.unwrap().destination, 0);
    b.move_to(&[1], 1, 5);
    b.tick();
    assert!(b.agents[0].turret.unwrap().aim.is_none());
}

#[test]
fn mount_age_starts_on_install_and_survives_weapon_changes() {
    let unit = u(1, SIDE_PLAYER, KIND_BASE, 0, 0);
    let mut b = Battle::new(2, 2, vec![unit], open_map(2, 2));
    b.tick = 77;
    assert_eq!(b.turret_pose(1), None);
    assert!(b.configure_turret(1, 360, [true; 2], [false; 2]));
    assert_eq!(b.turret_pose(1), Some((0, 0)));
    b.tick += 3;
    assert!(b.configure_turret(1, 180, [false; 2], [false; 2]));
    assert_eq!(b.turret_pose(1), Some((0, 3)));
}

#[test]
fn stationary_air_defense_tracks_then_launches_without_a_move_order() {
    let mut b = Battle::new(
        5,
        7,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 5),
            u(3, SIDE_ENEMY, KIND_TANK, 2, 1),
        ],
        open_map(5, 7),
    );
    let mut launcher = armed(6, 10, 30);
    launcher.speed = 0;
    launcher.targets = TARGETS_AIR;
    assert!(b.configure(1, launcher));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.set_mobility(2, MOBILITY_FLY));
    assert!(b.configure_turret(1, STEP_ROT8, [true, false], [false, false]));
    let mut weapon = Ballistics::default();
    weapon.mount.building = true;
    weapon.mount.voxel = true;
    assert!(b.configure_ballistics(1, weapon, Ballistics::default()));
    b.set_passive_search(27, Some(14));
    b.agents[0].order = Order::Guard { target: 2 };
    // Due south is one heading unit short of a half-turn. The barrel
    // turns clockwise in fifteen samples. Fire waits for visit seventeen.
    for step in 1..=16 {
        b.tick();
        let raw = 32_767 - 2_184 * (15 - step.min(15));
        assert_eq!(b.turret_yaw32(1), Some(DriveTurn::yaw_from_raw(raw)));
        assert!(b.shots().is_empty());
    }
    b.tick();
    assert_eq!(b.shots().len(), 1);
    assert_eq!((b.shots()[0].from, b.shots()[0].to), (1, 2));
    assert_eq!(b.shots()[0].yaw32, 180 * 32);
    assert_eq!((b.units()[0].x, b.units()[0].y), (1, 1));
}

#[test]
fn building_gate_depends_on_mount_not_projectile_turn_rate() {
    let mut b = Battle::new(
        7,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 5, 1),
        ],
        open_map(7, 4),
    );
    assert!(b.configure(1, armed(6, 10, 30)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_turret(1, STEP_ROT8, [true; 2], [false; 2]));
    let mount = GunMount {
        building: true,
        voxel: true,
        flh: [90, 50, 100],
        ..Default::default()
    };
    b.agents[0].ballistics[0].mount = mount;
    b.agents[0].order = Order::Guard { target: 2 };
    b.aim_turrets();
    for _ in 0..7 {
        assert!(!b.turret_may_fire(0, 1));
        b.turn_turrets();
    }
    assert!(b.turret_may_fire(0, 1));
    assert_eq!(b.turret_yaw32(1), Some(8640));
    let moving = DriveTurn::yaw_from_raw(
        stationary_bearing((8, -2), (-13, 53), mount.aim_offset()).unwrap(),
    );
    assert_eq!(moving, 8994);
    assert_eq!(mount.offset(moving, 0), [-50, -194, 100]);

    let turret = b.agents[0].turret.as_mut().unwrap();
    turret.desired_yaw32 = 0;
    turret.yaw32 = YAW_CIRCLE - GATE_NORMAL;
    assert!(!b.turret_may_fire(0, 1));
    b.agents[0].ballistics[0].mount.voxel = false;
    assert!(b.turret_may_fire(0, 1));
    b.agents[0].turret.as_mut().unwrap().yaw32 -= 1;
    assert!(!b.turret_may_fire(0, 1));
}

#[test]
fn offset_tower_finishes_its_turn_before_the_shell_leaves() {
    let mut b = Battle::new(
        10,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 8, 1),
        ],
        open_map(10, 4),
    );
    assert!(b.reserve_structure(1, 2, 2));
    assert!(b.configure(1, armed(12, 10, 90)));
    assert!(b.configure(2, unarmed()));
    let mount = GunMount {
        building: true,
        voxel: true,
        flh: [250, 0, 230],
        turret_xy: [3, 28],
        ..Default::default()
    };
    let shell = Ballistics {
        style: 1,
        gravity: 6,
        instant: Default::default(),
        speed_256: 101,
        mount,
        ..Default::default()
    };
    assert!(b.configure_ballistics(1, shell, Ballistics::default()));
    assert!(b.configure_turret(1, 45, [false; 2], [false; 2]));
    assert_eq!(
        b.building_aim(0, 1).map(DriveTurn::yaw_from_raw),
        Some(9079)
    );
    b.agents[0].order = Order::Guard { target: 2 };
    b.track_turret_motion(1);
    let mut edges = Vec::new();
    for step in 1..=55 {
        if step == 12 {
            b.track_turret_motion(1);
        }
        b.tick();
        for event in b.combat_visuals() {
            if let crate::battle::CombatVisualKind::TurretMotion { turning } = event.kind {
                edges.push((event.tick, event.target, turning));
            }
        }
        if step < 55 {
            assert!(b.shots().is_empty());
        }
    }
    assert_eq!(edges, [(2, 1, true), (55, 1, false)]);
    let shot = b.shots()[0];
    assert_eq!(shot.yaw32, 9079);
    assert_eq!(mount.offset(shot.yaw32, 0), [368, 50, 230]);
    assert_eq!(shot.effect.arc, Some([96, -3, 28, 6]));
    assert_eq!(shot.flight, 13);
}

#[test]
fn stationary_mount_aims_from_foundation_center_and_keeps_bearing() {
    let mut b = Battle::new(
        9,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 1, 5),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 6, 2),
        ],
        open_map(9, 8),
    );
    assert!(b.reserve_structure(1, 2, 2));
    assert!(b.reserve_structure(2, 4, 2));
    assert_eq!(b.turret_target_delta(0, 1), (2, 8));
    assert_eq!(b.turret_target_delta(0, 2), (9, 1));
    assert!(b.configure_turret(1, 0, [false; 2], [false; 2]));
    b.agents[0].order = Order::Guard { target: 3 };
    b.aim_turrets();
    b.turn_turrets();
    assert_eq!(b.turret_yaw32(1), Some(8462));
    b.agents[0].order = Order::Idle;
    b.aim_turrets();
    b.turn_turrets();
    assert_eq!(b.turret_yaw32(1), Some(8462));
}

#[test]
fn ordinary_rot8_south_fires_on_t17() {
    let mut b = Battle::new(
        3,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 5),
        ],
        open_map(3, 6),
    );
    assert!(b.configure(1, armed(6, 10, 30)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_turret(1, STEP_ROT8, [false, false], [false, false]));
    b.attack(&[1], 2);

    b.tick();
    assert_eq!(b.turret_yaw32(1), Some(360), "T1 end 11.25°");
    assert!(b.shots().is_empty());

    for _ in 0..7 {
        b.tick();
    }
    assert_eq!(b.turret_yaw32(1), Some(8 * 360), "T8 end 90°");
    assert!(b.shots().is_empty());

    for _ in 0..8 {
        b.tick();
    }
    assert_eq!(b.turret_yaw32(1), Some(16 * 360), "T16 end 180°");
    assert!(b.shots().is_empty(), "T16 aimed but must not fire yet");

    b.tick();
    assert_eq!(b.turret_yaw32(1), Some(16 * 360));
    assert_eq!(b.shots().len(), 1, "T17 ordinary first shot");
    assert_eq!(b.shots()[0].from, 1);
    assert_eq!(b.shots()[0].to, 2);
}

#[test]
fn guided_rot8_south_fires_on_t14() {
    let mut b = Battle::new(
        3,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 5),
        ],
        open_map(3, 6),
    );
    assert!(b.configure(1, armed(6, 10, 30)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_turret(1, STEP_ROT8, [true, false], [false, false]));
    b.attack(&[1], 2);

    for _ in 0..13 {
        b.tick();
        assert!(b.shots().is_empty());
    }
    b.tick();
    assert_eq!(b.shots().len(), 1, "guided T14 may fire");
    assert_eq!(b.turret_yaw32(1), Some(14 * 360));
}

#[test]
fn non_octant_delta_sets_exact_desired_yaw() {
    assert_eq!(yaw32_from_delta(0, 1), 180 * 32);
    assert_eq!(yaw32_from_delta(2, 1), 243 * 32);
    assert_eq!(yaw32_from_delta(5, 2), 248 * 32);
    assert_eq!(yaw32_from_delta(1, 0), 270 * 32);
    assert_eq!(yaw32_from_delta(-1, 0), 90 * 32);

    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 2),
        ],
        open_map(8, 4),
    );
    assert!(b.configure(1, armed(6, 1, 40)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_turret(1, STEP_ROT8, [false, false], [false, false]));
    b.attack(&[1], 2);
    // Aim only: desired 243°; short arc from 0 is negative → first step 11160.
    b.aim_turrets();
    let tur = b.agents[b.index_of(1).unwrap()].turret.unwrap();
    assert_eq!(tur.desired_yaw32, 243 * 32);
    b.turn_turrets();
    assert_eq!(b.turret_yaw32(1), Some(11_160));
}

#[test]
fn raw_facing_byte_is_256_circle_not_octant() {
    // Clockwise map raw → CCW yaw32 via 256-period negate (0N/64E/128S/192W).
    assert_eq!(yaw32_from_raw_facing(0), 0);
    assert_eq!(yaw32_from_raw_facing(64), 192 * 45); // 8640 = 270° east
    assert_eq!(yaw32_from_raw_facing(128), 128 * 45); // 5760 = 180° south
    assert_eq!(yaw32_from_raw_facing(192), 64 * 45); // 2880 = 90° west
    assert_eq!(yaw32_from_raw_facing(255), 45);
    // Non-cardinal samples: still 256-step scale, never octant×90°×32.
    assert_eq!(yaw32_from_raw_facing(2), 254 * 45);
    assert_eq!(yaw32_from_raw_facing(42), 214 * 45);
    assert_ne!(yaw32_from_raw_facing(2), 90u16 * 32);
    assert_ne!(yaw32_from_raw_facing(42), 90u16 * 32);
    // Full byte domain: negate is involution and never uses raw×45.
    for raw in 0u8..=255 {
        let yaw = yaw32_from_raw_facing(raw);
        assert_eq!(yaw, u16::from(raw.wrapping_neg()) * 45);
        assert_eq!(yaw % YAW_CIRCLE, yaw);
        if raw != 0 && raw != 128 {
            assert_ne!(
                yaw,
                u16::from(raw) * 45,
                "raw {raw} must not positive-scale"
            );
        }
    }
}

#[test]
fn short_arc_across_zero_is_continuous() {
    // From 11160 toward 360°, short arc is +720 and crosses 0.
    assert_eq!(turn_toward(11_160, 360, STEP_ROT8), 0);
    assert_eq!(turn_toward(0, 360, STEP_ROT8), 360);
    // Negative short arc from east-of-north toward west-of-north crosses 0.
    let desired = YAW_CIRCLE - 100;
    assert_eq!(turn_toward(400, desired, STEP_ROT8), 40);
    assert_eq!(turn_toward(40, desired, STEP_ROT8), desired);
}

#[test]
fn dual_weapon_omni_secondary_skips_gate() {
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 3),
        ],
        open_map(6, 4),
    );
    assert!(b.configure(1, dual_ground_air()));
    assert!(b.configure(2, unarmed()));
    assert!(b.set_mobility(2, MOBILITY_FLY));
    // Primary needs aim; secondary (AA) is omni.
    assert!(b.configure_turret(1, STEP_ROT8, [false, false], [false, true]));
    b.attack(&[1], 2);
    b.tick();
    assert_eq!(b.shots().len(), 1, "omni secondary fires without waiting");
    assert_eq!(b.turret_yaw32(1), Some(360), "still turns after the check");
}

#[test]
fn cooldown_still_tracks_new_bearing() {
    let mut b = Battle::new(
        5,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 2, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 4),
        ],
        open_map(5, 6),
    );
    assert!(b.configure(1, armed(6, 10, 20)));
    assert!(b.configure(2, unarmed()));
    // Instant snap so the first shot lands on T2 (judge then snap).
    assert!(b.configure_turret(1, 0, [false, false], [false, false]));
    b.attack(&[1], 2);
    b.tick();
    assert!(b.shots().is_empty());
    assert_eq!(b.turret_yaw32(1), Some(180 * 32));
    b.tick();
    assert_eq!(b.shots().len(), 1);
    let ai = b.index_of(1).unwrap();
    assert!(b.agents[ai].cooldown > 0);

    // Shift target east while cooling; turret must keep tracking.
    let ti = b.index_of(2).unwrap();
    b.units[ti].x = 4;
    b.tick();
    assert!(b.shots().is_empty(), "cooldown must block fire");
    assert_eq!(
        b.turret_yaw32(1),
        Some(yaw32_from_delta(2, 3)),
        "cooldown still tracks"
    );
}

#[test]
fn idle_returns_turret_to_body() {
    // Unarmed foe stays present; base_ai off so Idle player tanks do not re-Guard.
    let mut b = Battle::new(
        3,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 5),
        ],
        open_map(3, 6),
    );
    assert!(b.configure(1, armed(6, 10, 30)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_turret(1, STEP_ROT8, [false, false], [false, false]));
    b.attack(&[1], 2);
    for _ in 0..8 {
        b.tick();
    }
    assert_eq!(b.turret_yaw32(1), Some(90 * 32));
    b.stop(&[1]);
    assert!(b.order_idle(1));
    assert!(b.units().iter().any(|u| u.id == 2 && u.hp > 0));
    // Body still north; shortest arc from 90° is negative.
    b.tick();
    assert!(b.order_idle(1), "must stay idle without auto re-lock");
    assert_eq!(b.turret_yaw32(1), Some(7 * 360));
    for _ in 0..7 {
        b.tick();
    }
    assert!(b.order_idle(1));
    assert!(b.units().iter().any(|u| u.id == 2 && u.hp > 0));
    assert_eq!(b.turret_yaw32(1), Some(0));
}

#[test]
fn zero_step_snaps_after_gate() {
    let mut b = Battle::new(
        3,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 5),
        ],
        open_map(3, 6),
    );
    assert!(b.configure(1, armed(6, 10, 30)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_turret(1, 0, [false, false], [false, false]));
    b.attack(&[1], 2);
    b.tick();
    assert!(b.shots().is_empty());
    assert_eq!(b.turret_yaw32(1), Some(180 * 32), "0 ROT snaps after check");
    b.tick();
    assert_eq!(b.shots().len(), 1);
}

#[test]
fn seed_turret_tick0_sets_body_and_barrel() {
    // A second living side is required: one-side Battle::new auto-wins and
    // tick() would not advance, so the post-tick seed gate could not be tested.
    let mut b = Battle::new(
        3,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
        ],
        open_map(3, 3),
    );
    assert!(
        b.configure(2, unarmed()),
        "foe present only to keep the match open"
    );
    assert!(b.configure_turret(1, STEP_ROT8, [false, false], [false, false]));
    // Raw 128 → 180° south (self-inverse under 256 negate; not octant index 4).
    assert!(b.seed_turret(1, 128));
    assert_eq!(b.turret_yaw32(1), Some(128 * 45));
    let tur = b.agents[b.index_of(1).unwrap()].turret.unwrap();
    assert_eq!(tur.body_yaw32, 180 * 32);
    assert_eq!(tur.yaw32, tur.body_yaw32, "seed aligns barrel with hull");
    assert_eq!(b.tick_count(), 0);
    assert_eq!(b.winner(), None);
    b.tick();
    assert_eq!(b.tick_count(), 1);
    assert!(!b.seed_turret(1, 64), "seed only on tick 0");
    assert_eq!(
        b.turret_yaw32(1),
        Some(128 * 45),
        "idle seed facing must hold"
    );
}

#[test]
fn without_turret_fires_immediately() {
    let mut b = Battle::new(
        3,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(3, 3),
    );
    assert!(b.configure(1, armed(4, 10, 30)));
    assert!(b.configure(2, unarmed()));
    b.attack(&[1], 2);
    b.tick();
    assert_eq!(b.shots().len(), 1);
    assert_eq!(b.turret_yaw32(1), None);
}

#[test]
fn body_follows_displacement_only() {
    let mut b = Battle::new(
        6,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 5, 1),
        ],
        open_map(6, 3),
    );
    assert!(b.configure(1, armed(1, 0, 30)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_turret(1, STEP_ROT8, [false, false], [false, false]));
    b.move_to(&[1], 3, 1);
    b.tick();
    let tur = b.agents[b.index_of(1).unwrap()].turret.unwrap();
    assert_eq!(tur.body_yaw32, 270 * 32, "step east faces east");
}

#[test]
fn zero_step_body_snaps_without_blocking_move() {
    let mut b = Battle::new(
        8,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 7, 1),
        ],
        open_map(8, 3),
    );
    b.set_campaign(true);
    assert!(b.configure_body_turn(1, 0));
    assert!(b.seed_body_yaw(1, 0));
    assert_eq!(b.scripted_body_yaw32(1), None);
    // Octant 2 → west/east web 270° → yaw32 8640.
    b.script_force_facing(SIDE_PLAYER, &[1], 2);
    assert!(b.body_turn_idle(1));
    assert_eq!(b.scripted_body_yaw32(1), Some(270 * 32));
    b.script_move(SIDE_PLAYER, &[1], 4, 1);
    assert!(!b.order_idle(1), "zero-ROT snap must not block later move");
    b.tick();
    let u = b.units().iter().find(|u| u.id == 1).unwrap();
    assert_ne!((u.x, u.y), (1, 1), "infantry must advance after snap");
    assert_eq!(
        b.scripted_body_yaw32(1),
        None,
        "move clears scripted overlay"
    );
}

#[test]
fn slow_body_turn_crosses_north_and_half_circle_forward() {
    let mut b = Battle::new(
        4,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 3),
        ],
        open_map(4, 4),
    );
    b.set_campaign(true);
    // ROT 1 → step32 = 45 (1.40625°/tick).
    const STEP_ROT1: u16 = 45;
    assert!(b.configure_body_turn(1, STEP_ROT1));
    assert!(b.seed_body_yaw(1, 0));
    // Half circle: octant 4 → south 180°.
    b.script_force_facing(SIDE_PLAYER, &[1], 4);
    assert!(!b.body_turn_idle(1));
    b.tick();
    let yaw = b.scripted_body_yaw32(1).unwrap();
    assert_eq!(yaw, STEP_ROT1, "180° tie turns positive");
    // Cross north: start near 359°, face octant 1 (315° web? wait octant 1 → 315°).
    // Reset via seed is tick-0 only; snap with step 0 then reconfigure.
    assert!(b.configure_body_turn(1, 0));
    b.script_force_facing(SIDE_PLAYER, &[1], 0);
    // Set near-circle via raw-equivalent: octant stay, write yaw by slow path.
    // Use large step to place at 11_160 then turn toward 360 (octant faces east? 2→270).
    // Place at 11_160 (348.75°) facing octant with desired 360 yaw32 (11.25°).
    assert!(b.configure_body_turn(1, STEP_ROT8));
    {
        let i = b.index_of(1).unwrap();
        let body = b.agents[i].body.as_mut().unwrap();
        body.yaw32 = 11_160;
        body.desired_yaw32 = 11_160;
        body.turning = false;
        body.drive = DriveTurn::default();
        body.scripted = false;
        body.step32 = STEP_ROT8;
    }
    // Desired 360: from 11160 short arc crosses 0.
    {
        let i = b.index_of(1).unwrap();
        let body = b.agents[i].body.as_mut().unwrap();
        body.desired_yaw32 = 360;
        body.turning = true;
        body.scripted = true;
    }
    b.tick();
    assert_eq!(b.scripted_body_yaw32(1), Some(0));
    b.tick();
    assert_eq!(b.scripted_body_yaw32(1), Some(360));
    b.tick();
    assert!(b.body_turn_idle(1), "completes on next check after arrival");
}

#[test]
fn body_turn_keeps_turret_barrel_independent() {
    let mut b = Battle::new(
        3,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 5),
        ],
        open_map(3, 6),
    );
    b.set_campaign(true);
    assert!(b.configure(1, armed(6, 10, 30)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_turret(1, STEP_ROT8, [false, false], [false, false]));
    assert!(b.configure_body_turn(1, STEP_ROT8));
    assert!(b.seed_turret(1, 0));
    assert!(b.seed_body_yaw(1, 0));
    let barrel_before = b.turret_yaw32(1).unwrap();
    // Turret tracks the southern foe; hull ForceFacing turns east (octant 2).
    b.attack(&[1], 2);
    b.script_force_facing(SIDE_PLAYER, &[1], 2);
    b.tick();
    let barrel = b.turret_yaw32(1).unwrap();
    let body = b.scripted_body_yaw32(1).unwrap();
    assert_ne!(barrel, body, "barrel must not force-sync to hull");
    assert_eq!(
        barrel,
        barrel_before + STEP_ROT8,
        "turret still turns toward foe"
    );
    // East (270°) shortest arc from north is westward → 11160 after one ROT8 step.
    assert_eq!(
        body,
        YAW_CIRCLE - STEP_ROT8,
        "hull turns toward east independently"
    );
    let tur = b.agents[b.index_of(1).unwrap()].turret.unwrap();
    assert_eq!(tur.body_yaw32, body, "hull slot tracks scripted body");
    assert_ne!(tur.yaw32, tur.body_yaw32);
}

#[test]
fn unscripted_unit_has_no_scripted_body_yaw() {
    let mut b = Battle::new(
        3,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
        ],
        open_map(3, 3),
    );
    assert!(b.configure_body_turn(1, STEP_ROT8));
    assert!(b.seed_body_yaw(1, 64));
    assert_eq!(b.scripted_body_yaw32(1), None, "seed alone is not scripted");
    assert_eq!(b.tick_count(), 0);
    b.tick();
    assert!(!b.seed_body_yaw(1, 128), "seed_body_yaw only on tick 0");
}

#[test]
fn facing_octant_conversion_is_counterclockwise() {
    assert_eq!(yaw32_from_facing_octant(0), 0);
    assert_eq!(yaw32_from_facing_octant(2), 270 * 32);
    assert_eq!(yaw32_from_facing_octant(4), 180 * 32);
    assert_eq!(yaw32_from_facing_octant(6), 90 * 32);
    assert_eq!(yaw32_from_facing_octant(1), 315 * 32);
    assert_eq!(yaw32_from_facing_octant(8), 0, "low 3 bits only");
}

#[test]
fn raw_64_192_same_facing_idle_opposite_turns_hull_not_barrel() {
    // raw 64 → east; raw 192 → west. Octant 2 = east, 6 = west (unchanged converter).
    assert_eq!(yaw32_from_raw_facing(64), yaw32_from_facing_octant(2));
    assert_eq!(yaw32_from_raw_facing(192), yaw32_from_facing_octant(6));
    assert_eq!(yaw32_from_raw_facing(42), 214 * 45);
    assert_eq!(yaw32_from_raw_facing(2), 254 * 45);

    let mut b = Battle::new(
        6,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 5, 1),
        ],
        open_map(6, 3),
    );
    b.set_campaign(true);
    assert!(b.configure(1, armed(1, 0, 30)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_turret(1, STEP_ROT8, [false, false], [false, false]));
    assert!(b.configure_body_turn(1, STEP_ROT8));
    assert!(b.seed_turret(1, 64));
    assert!(b.seed_body_yaw(1, 64));
    {
        let tur = b.agents[b.index_of(1).unwrap()].turret.unwrap();
        assert_eq!(tur.body_yaw32, 270 * 32);
        assert_eq!(tur.yaw32, 270 * 32);
    }

    // Same bearing as seed: TurnTask completes immediately; barrel untouched.
    let barrel_before = b.turret_yaw32(1).unwrap();
    b.script_force_facing(SIDE_PLAYER, &[1], 2);
    assert!(b.body_turn_idle(1), "raw 64 already faces octant 2");
    assert_eq!(b.scripted_body_yaw32(1), None);
    assert_eq!(b.turret_yaw32(1), Some(barrel_before));

    // Opposite bearing needs a hull turn; barrel stays independent.
    b.script_force_facing(SIDE_PLAYER, &[1], 6);
    assert!(!b.body_turn_idle(1), "raw 64 vs octant 6 must turn");
    assert_eq!(b.scripted_body_yaw32(1), Some(270 * 32));
    b.tick();
    let body = b.scripted_body_yaw32(1).unwrap();
    let barrel = b.turret_yaw32(1).unwrap();
    assert_ne!(body, 270 * 32, "hull advances toward west");
    assert_eq!(
        barrel, barrel_before,
        "idle barrel does not follow hull step"
    );
    let tur = b.agents[b.index_of(1).unwrap()].turret.unwrap();
    assert_eq!(tur.body_yaw32, body);

    // Fresh seed west + travel east: hull adopts step facing (east).
    let mut w = Battle::new(
        6,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 5, 1),
        ],
        open_map(6, 3),
    );
    w.set_campaign(true);
    assert!(w.configure(1, armed(1, 0, 30)));
    assert!(w.configure(2, unarmed()));
    assert!(w.configure_turret(1, STEP_ROT8, [false, false], [false, false]));
    assert!(w.configure_body_turn(1, STEP_ROT8));
    assert!(w.seed_turret(1, 192));
    assert!(w.seed_body_yaw(1, 192));
    {
        let tur = w.agents[w.index_of(1).unwrap()].turret.unwrap();
        assert_eq!(tur.body_yaw32, 90 * 32);
        assert_eq!(tur.yaw32, 90 * 32);
    }
    w.script_force_facing(SIDE_PLAYER, &[1], 6);
    assert!(w.body_turn_idle(1), "raw 192 already faces octant 6");
    w.script_force_facing(SIDE_PLAYER, &[1], 2);
    assert!(!w.body_turn_idle(1), "raw 192 vs octant 2 must turn");
    // Move cancels the script turn; drive TurnTask holds the cell until east.
    w.move_to(&[1], 3, 1);
    w.tick();
    let u = w.units().iter().find(|x| x.id == 1).unwrap();
    assert_eq!((u.x, u.y), (1, 1), "bound ROT holds step while turning");
    let yaw_mid = w.body_yaw32(1).unwrap();
    assert_ne!(yaw_mid, 90 * 32, "hull advances toward east");
    assert_ne!(yaw_mid, 270 * 32, "not snapped on the hold tick");
    let mut stepped = false;
    for _ in 0..32 {
        w.tick();
        let u = w.units().iter().find(|x| x.id == 1).unwrap();
        if (u.x, u.y) != (1, 1) {
            stepped = true;
            break;
        }
    }
    assert!(stepped, "drive resumes after facing the waypoint");
    assert_eq!(w.body_yaw32(1), Some(270 * 32), "hull faces east on commit");
}

#[test]
fn stationary_pivot_paints_the_end_of_the_turn_without_committing_it() {
    let mut b = Battle::new(
        12,
        18,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 5, 9),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 11, 17),
        ],
        open_map(12, 18),
    );
    assert!(b.configure(1, armed(1, 0, 30)));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_body_turn(1, 225));
    let i = b.index_of(1).unwrap();
    for target in [180 * 32, 270 * 32, 0] {
        b.begin_drive_turn(i, target, false);
        while !b.body_turn_idle(1) {
            let before = b.agents[i].body;
            let drawn = b.render_body_yaw32(1);
            assert_eq!(b.render_body_yaw32(1), drawn);
            assert_eq!(b.agents[i].body, before);
            b.waiting_for_drive_turn(i);
            assert_eq!(drawn, b.body_yaw32(1));
        }
        assert_eq!(b.render_body_yaw32(1), Some(target));
    }
    b.begin_drive_turn(i, 90 * 32, true);
    b.agents[i].move_cooldown = 1;
    assert_eq!(b.render_body_yaw32(1), b.body_yaw32(1));
}

#[test]
fn drive_heading_uses_remaining_time_and_signed_half_turn() {
    for (octants, ticks) in [(1, 6), (2, 12), (3, 19), (4, 25)] {
        let mut arc = DriveTurn::begin(0, 8192 * octants, 5 * 45);
        assert_eq!(arc.remaining, ticks);
        arc.remaining = 0;
        assert_eq!(arc.sample(8192 * octants), 8192 * octants);
    }
    for (from, to, start, next) in [
        (0, 16384, 4, 1369),
        (0, 49152, 65532, 64167),
        (16384, 49152, 16366, 15056),
        (16385, 49152, 16402, 17712),
    ] {
        let mut arc = DriveTurn::begin(from, to, 5 * 45);
        assert_eq!(arc.sample(to), start);
        arc.remaining -= 1;
        assert_eq!(arc.sample(to), next);
    }
    assert_eq!(DriveTurn::begin(16385, 16384, 225).remaining, 0);
    assert_eq!(DriveTurn::begin(0, 16384, 0).sample(16384), 16384);
}

#[test]
fn rolling_reversal_turns_the_barrel_first_and_finishes_the_current_stride() {
    let mut b = Battle::new(
        12,
        18,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 5, 9),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 11, 17),
        ],
        open_map(12, 18),
    );
    let mut spec = armed(1, 0, 30);
    spec.speed = 7;
    assert!(b.configure(1, spec));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_body_turn(1, 225));
    assert!(b.configure_turret(1, 225, [false; 2], [false; 2]));
    b.move_to(&[1], 5, 5);
    for _ in 0..21 {
        b.tick();
    }
    assert_eq!(b.units()[0].y, 6);
    b.move_to(&[1], 5, 12);
    for elapsed in 0..=33 {
        b.tick();
        let bin = |yaw: u16| ((yaw + 180) / 360) % 32;
        let steps = |n: u16| (n.min(25) * 16 + 12) / 25;
        assert_eq!(bin(b.turret_yaw32(1).unwrap()), (32 - steps(elapsed)) % 32);
        assert_eq!(
            bin(b.body_yaw32(1).unwrap()),
            steps(elapsed.saturating_sub(8))
        );
        assert_eq!(b.units()[0].y, if elapsed < 33 { 6 } else { 7 });
    }
}

#[test]
fn replacing_a_drive_order_preserves_the_turn_and_skips_old_destination() {
    let mut b = Battle::new(
        20,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 9, 2),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 19, 4),
        ],
        open_map(20, 5),
    );
    let mut stats = armed(1, 0, 30);
    stats.speed = 7;
    assert!(b.configure(1, stats));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_body_turn(1, 5 * 45));
    assert!(b.seed_body_yaw(1, 0));
    b.move_to(&[1], 15, 2);
    for frame in 0..12 {
        if frame == 4 || frame == 7 {
            b.move_to(&[1], 2, 2);
            assert!(matches!(
                b.player_order_target(1),
                Some(super::super::OrderTarget::Move { x: 2, y: 2 })
            ));
        }
        b.tick();
        assert_eq!(b.units()[0].x, 9);
        let yaw = DriveTurn::begin(0, 16384, 225);
        assert_eq!(
            b.body_yaw32(1),
            Some(
                DriveTurn {
                    remaining: 12 - frame,
                    ..yaw
                }
                .yaw(8640)
            )
        );
    }
    for _ in 0..25 {
        b.tick();
        assert_eq!(b.units()[0].x, 9);
    }
    b.tick();
    assert_eq!(b.units()[0].x, 8);
    assert_eq!(b.body_yaw32(1), Some(2880));
}

#[test]
fn drive_turn_blocks_step_until_hull_faces_waypoint() {
    let mut b = Battle::new(
        8,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 7, 1),
        ],
        open_map(8, 3),
    );
    assert!(b.configure(1, armed(1, 0, 30)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_body_turn(1, STEP_ROT8));
    assert!(b.seed_body_yaw(1, 0)); // north
    b.move_to(&[1], 4, 1);
    b.tick();
    let u = b.units().iter().find(|x| x.id == 1).unwrap();
    assert_eq!((u.x, u.y), (1, 1), "first tick turns only");
    assert!(b.drive_facing_blocks(b.index_of(1).unwrap(), 1, 0));
    assert!(!b.body_turn_idle(1));
    let mut left = (1, 1);
    for _ in 0..40 {
        b.tick();
        let u = b.units().iter().find(|x| x.id == 1).unwrap();
        if (u.x, u.y) != left {
            left = (u.x, u.y);
            break;
        }
    }
    assert_ne!(left, (1, 1), "steps once facing east");
    assert_eq!(b.body_yaw32(1), Some(270 * 32));
}

#[test]
fn unbound_body_steps_without_drive_hold() {
    let mut b = Battle::new(
        6,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 5, 1),
        ],
        open_map(6, 3),
    );
    assert!(b.configure(1, armed(1, 0, 30)));
    assert!(b.configure(2, unarmed()));
    // No configure_body_turn: unbound.
    assert!(b.body_yaw32(1).is_none());
    b.move_to(&[1], 3, 1);
    b.tick();
    let u = b.units().iter().find(|x| x.id == 1).unwrap();
    assert_ne!((u.x, u.y), (1, 1), "unbound advances immediately");
}

#[test]
fn infantry_faces_its_last_shot_until_the_next_stride() {
    let mut b = Battle::new(
        3,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 6),
        ],
        open_map(3, 8),
    );
    b.set_campaign(true);
    assert!(b.configure(1, armed(6, 1000, 1)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_body_turn(1, STEP_ROT8));
    assert!(b.seed_body_yaw(1, 0));
    b.attack(&[1], 2);
    for _ in 0..80 {
        b.tick();
    }
    assert!(b.index_of(2).is_none());
    assert_eq!(b.infantry_body_yaw32(1), Some(180 * 32));
    assert_eq!(b.scripted_body_yaw32(1), None);
    b.move_to(&[1], 2, 1);
    for _ in 0..48 {
        b.tick();
    }
    assert_eq!(b.units[0].x, 2);
    assert_eq!(b.infantry_body_yaw32(1), None);
}

#[test]
fn body_and_turret_can_turn_on_an_ally_only_with_fire_permission() {
    for kind in [KIND_INFANTRY, KIND_TANK] {
        let mut b = Battle::new(
            3,
            8,
            vec![
                u(1, SIDE_PLAYER, kind, 1, 1),
                u(2, SIDE_PLAYER, KIND_TANK, 1, 5),
            ],
            open_map(3, 8),
        );
        b.set_campaign(true);
        assert!(b.configure(1, armed(6, 10, 20)));
        assert!(b.configure(2, unarmed()));
        if kind == KIND_TANK {
            assert!(b.configure_turret(1, STEP_ROT8, [false; 2], [false; 2]));
            assert!(b.seed_turret(1, 0));
        } else {
            assert!(b.configure_body_turn(1, STEP_ROT8));
            assert!(b.seed_body_yaw(1, 0));
        }
        // A stale target after a team change must not authorize friendly fire.
        b.agents[0].order = Order::Attack { target: 2 };
        let hp = b.units[1].hp;
        b.tick();
        assert!(b.shots().is_empty());
        assert_eq!(b.units[1].hp, hp);
        assert!(!b.combat_may_target(0, 1));
        assert!(b.status_berserk_start(0, 80));
        let fired = (0..48).any(|_| {
            b.tick();
            b.shots().iter().any(|s| s.from == 1 && s.to == 2)
        });
        assert!(fired, "an authorized attacker must turn before firing");
    }
}

#[test]
fn fire_arc_includes_its_endpoints_across_north() {
    for (guided, edge) in [(false, 2_048u16), (true, 4_096u16)] {
        for delta in [edge, edge.wrapping_neg()] {
            assert!(within_fire_arc(delta, 0, guided));
            assert!(within_fire_arc(0, delta, guided));
        }
        assert!(!within_fire_arc(edge + 1, 0, guided));
        assert!(!within_fire_arc(0, edge + 1, guided));
        assert!(!within_fire_arc(0, 32_768, guided));
    }
}

#[test]
fn fixed_naval_weapon_tracks_physical_contacts_and_keeps_ground_aim_separate() {
    use crate::battle::{LocomotorKind, MOBILITY_WATER, NavalProfile, ShipRules, TARGETS_ALL};
    let mut b = Battle::new(
        9,
        9,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 3, 6),
            u(2, SIDE_ENEMY, KIND_TANK, 4, 4),
            u(3, SIDE_ENEMY, KIND_BASE, 3, 2),
        ],
        open_map(9, 9),
    );
    assert!(b.configure(
        1,
        UnitSpec {
            targets: TARGETS_ALL,
            ..armed(6, 10, 20)
        }
    ));
    assert!(b.configure(2, unarmed()));
    assert!(b.reserve_structure(3, 3, 1));
    assert!(b.set_mobility(1, MOBILITY_WATER));
    assert!(b.set_mobility(2, MOBILITY_WATER));
    assert!(b.configure_naval(
        1,
        NavalProfile {
            ship: Some(ShipRules::new(true, 30_000, 2_000, 500)),
            naval: true,
            floats: true,
            ..Default::default()
        }
    ));
    assert!(b.configure_locomotor(1, LocomotorKind::Drive));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_body_turn(1, STEP_ROT8));
    assert!(b.seed_body_yaw(1, 0));

    // Only a quarter of the way into the cell, still in the forward arc.
    let mover = &mut b.agents[1];
    mover.motion.from_x = 3;
    mover.motion.from_y = 4;
    mover.motion.stride = 12;
    mover.move_cooldown = 9;
    assert!(b.body_may_fire(0, 1));
    assert!(!b.body_facing_cell(0, 0, 4, 4));
    assert!(!b.body_may_fire(0, 2));
    assert!(b.body_facing_cell(0, 0, 3, 2));

    // During a turn, only a changed bearing starts a new arc.
    assert!(b.seed_body_yaw(1, 128));
    b.agents[0].order = Order::Guard { target: 2 };
    b.aim_turrets();
    let first = b.agents[0].body.unwrap();
    assert!(first.turning);
    assert!(b.waiting_for_drive_turn(0));
    let underway = b.agents[0].body.unwrap();
    b.aim_turrets();
    assert_eq!(b.agents[0].body.unwrap(), underway);
    b.agents[1].move_cooldown = 3;
    b.aim_turrets();
    let changed = b.agents[0].body.unwrap();
    assert_ne!(changed.desired_yaw32, first.desired_yaw32);
    assert_eq!(
        changed.desired_yaw32,
        DriveTurn::yaw_from_raw(b.contact_bearing(0, 1).unwrap())
    );
}

#[test]
fn fixed_weapon_uses_selected_projectile_turn_for_unit_and_cell_fire() {
    let mut b = Battle::new(
        3,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 4),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
        ],
        open_map(3, 6),
    );
    assert!(b.configure(1, dual_ground_air()));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_body_turn(1, STEP_ROT8));
    b.agents[0].ballistics[1].turn = 1;
    assert!(b.seed_body_yaw(1, 16));
    assert!(!b.body_may_fire(0, 1));
    assert!(!b.body_facing_cell(0, 0, 1, 1));
    assert!(b.body_facing_cell(0, 1, 1, 1));
    assert!(b.set_mobility(2, MOBILITY_FLY));
    assert!(b.body_may_fire(0, 1));
    assert!(b.seed_body_yaw(1, 17));
    assert!(!b.body_may_fire(0, 1));
    b.agents[0].ballistics[1].omni_fire = true;
    assert!(b.body_may_fire(0, 1));
}

#[test]
fn a_fixed_rail_keeps_the_launch_offset_inside_the_selected_projectile_arc() {
    for (turn, offset, holds) in [(0, 7, true), (0, 9, false), (1, 15, true), (1, 17, false)] {
        let mut b = Battle::new(
            10,
            3,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
                u(2, SIDE_ENEMY, KIND_TANK, 7, 1),
            ],
            open_map(10, 3),
        );
        assert!(b.configure(1, armed(8, 10, 1)));
        assert!(b.configure(2, unarmed()));
        assert!(b.configure_body_turn(1, STEP_ROT8));
        assert!(b.configure_ballistics(
            1,
            Ballistics {
                turn,
                rocket: Some(crate::battle::RocketRules::default()),
                ..Ballistics::default()
            },
            Ballistics::default()
        ));
        let heading = b.contact_bearing(0, 1).unwrap();
        assert!(b.seed_body_yaw(1, ((heading >> 8) as u8).wrapping_add(offset)));
        b.attack(&[1], 2);
        b.aim_turrets();
        assert_eq!(b.body_turn_idle(1), holds, "turn={turn} offset={offset}");
    }
}

#[test]
fn vehicle_jump_uses_drive_turn_time_and_releases_on_the_actual_heading() {
    for (start, release, facing, dx, dy) in [
        (64, 4, 192, 4, 0),
        (0, 2, 192, 4, 0),
        (224, 2, 192, 4, 0),
        (209, 2, 192, 4, 0),
        (208, 1, 208, 3, 1),
        (200, 1, 200, 3, 0),
        (192, 1, 192, 4, 0),
        (168, 2, 192, 4, 0),
    ] {
        let mut b = Battle::new(
            6,
            5,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 3, 2),
                u(2, SIDE_ENEMY, KIND_TANK, 2, 2),
            ],
            open_map(6, 5),
        );
        assert!(b.configure(1, armed(2, 10, 30)));
        assert!(b.configure(2, unarmed()));
        assert!(b.configure_locomotor(1, crate::battle::LocomotorKind::Drive));
        assert!(b.configure_motion(1, 65));
        assert!(b.configure_body_turn(1, 40 * 45));
        assert!(b.seed_body_yaw(1, start));
        assert!(b.configure_ballistics(
            1,
            Ballistics {
                limbo_launch: true,
                mount: GunMount {
                    flh: [0, 0, 30],
                    ..GunMount::default()
                },
                style: 2,
                speed_256: 76,
                turn: 8,
                arm: 2,
                acceleration_q8: 768,
                ..Ballistics::default()
            },
            Ballistics::default()
        ));
        b.attack(&[1], 2);
        for _ in 1..release {
            b.tick();
            assert!(b.shots().is_empty());
        }
        b.tick();
        let shot = b.shots().first().expect("jump released");
        let yaw = (256 - facing) * 45;
        assert_eq!(shot.hull_yaw32, yaw);
        assert_eq!(shot.yaw32, yaw);
        let jump = b.missile_samples().next().expect("jump in flight");
        assert_eq!(jump.position, [3 * 256 - dx, 2 * 256 - dy, 30]);
    }
}

#[test]
fn vehicle_jump_cannot_steer_a_committed_stride_to_bring_a_target_into_arc() {
    let mut b = Battle::new(
        6,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 3, 3),
            u(2, SIDE_ENEMY, KIND_TANK, 2, 3),
            u(3, SIDE_ENEMY, KIND_TANK, 2, 2),
        ],
        open_map(6, 6),
    );
    assert!(b.configure(1, armed(2, 10, 30)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.configure_locomotor(1, crate::battle::LocomotorKind::Drive));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_body_turn(1, 40 * 45));
    assert!(b.seed_body_yaw(1, 224));
    assert!(b.configure_ballistics(
        1,
        Ballistics {
            limbo_launch: true,
            turn: 8,
            ..Ballistics::default()
        },
        Ballistics::default()
    ));
    b.attack(&[1], 2);
    let mover = &mut b.agents[0];
    mover.motion.from_x = 4;
    mover.motion.from_y = 4;
    mover.motion.stride = 12;
    mover.move_cooldown = 3;
    b.aim_turrets();
    assert_eq!(b.body_yaw32(1), Some(45 * 32));
    assert!(!b.body_may_fire(0, 1));
    assert!(b.body_may_fire(0, 2));

    b.agents[0].move_cooldown = 0;
    b.aim_turrets();
    assert!(!b.body_may_fire(0, 1));
    b.turn_turrets();
    assert_eq!(b.body_yaw32(1), Some(90 * 32));
    assert!(b.body_may_fire(0, 1));
}

#[test]
fn only_a_jump_defers_the_short_hull_pivot_until_after_the_fire_check() {
    for jump in [false, true] {
        let mut b = Battle::new(
            5,
            5,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 3, 3),
                u(2, SIDE_ENEMY, KIND_TANK, 2, 3),
            ],
            open_map(5, 5),
        );
        assert!(b.configure(1, armed(2, 10, 30)));
        assert!(b.configure(2, unarmed()));
        assert!(b.configure_locomotor(1, crate::battle::LocomotorKind::Drive));
        assert!(b.configure_motion(1, 65));
        assert!(b.configure_body_turn(1, 40 * 45));
        assert!(b.seed_body_yaw(1, 224));
        assert!(b.configure_ballistics(
            1,
            Ballistics {
                limbo_launch: jump,
                rocket: (!jump).then(crate::battle::RocketRules::default),
                turn: 8,
                ..Ballistics::default()
            },
            Ballistics::default()
        ));
        // A coincident aim point has no bearing and must not force a pivot.
        assert!(b.body_facing_cell(0, 0, 3, 3));
        assert_eq!(b.vehicle_bearing(0, 3 * 256, 3 * 256), None);
        b.attack(&[1], 2);
        assert!(!b.body_may_fire(0, 1));
        b.aim_turrets();
        assert_eq!(b.body_may_fire(0, 1), !jump);
        b.turn_turrets();
        assert!(b.body_may_fire(0, 1));
    }
}

#[test]
fn attack_without_turret_gates_fire_on_hull_facing() {
    let mut b = Battle::new(
        3,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 6),
        ],
        open_map(3, 8),
    );
    assert!(b.configure(1, armed(6, 10, 1)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_body_turn(1, STEP_ROT8));
    assert!(b.seed_body_yaw(1, 0)); // north; foe is south
    b.attack(&[1], 2);
    b.tick();
    assert!(b.shots().is_empty(), "fire waits for hull aim");
    assert!(!b.body_turn_idle(1));
    let mut fired = false;
    for _ in 0..48 {
        b.tick();
        if !b.shots().is_empty() {
            fired = true;
            break;
        }
    }
    assert!(fired, "fires after hull faces the target");
    let yaw = b.body_yaw32(1).unwrap();
    let south = 180 * 32;
    assert!(
        plain_abs_yaw(yaw, south) < GATE_NORMAL || yaw == south,
        "hull near south when firing"
    );
}

#[test]
fn attack_with_turret_ignores_hull_fire_gate() {
    let mut b = Battle::new(
        3,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 6),
        ],
        open_map(3, 8),
    );
    assert!(b.configure(1, armed(6, 10, 1)));
    assert!(b.configure(2, unarmed()));
    // Instant turret aim + body still north: turret gate alone decides.
    assert!(b.configure_turret(1, 0, [false, false], [false, false]));
    assert!(b.configure_body_turn(1, STEP_ROT8));
    assert!(b.seed_turret(1, 0));
    assert!(b.seed_body_yaw(1, 0));
    b.attack(&[1], 2);
    b.tick();
    // step32 0 snaps turret to desired after fire check; first tick aims only.
    b.tick();
    assert!(
        !b.shots().is_empty() || b.turret_yaw32(1).is_some(),
        "turret path remains live"
    );
    // Hull may still face north — body_may_fire must not block turret units.
    assert_eq!(b.body_yaw32(1), Some(0));
    let mut fired = false;
    for _ in 0..8 {
        if !b.shots().is_empty() {
            fired = true;
            break;
        }
        b.tick();
    }
    assert!(fired, "turret unit fires without waiting for hull");
}

#[test]
fn stop_mid_drive_turn_preserves_yaw_then_resume() {
    let mut b = Battle::new(
        8,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 7, 1),
        ],
        open_map(8, 3),
    );
    b.set_campaign(true);
    assert!(b.configure(1, armed(1, 0, 30)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_body_turn(1, STEP_ROT8));
    assert!(b.seed_body_yaw(1, 0));
    b.move_to(&[1], 5, 1);
    b.tick();
    b.tick();
    let yaw_mid = b.body_yaw32(1).unwrap();
    assert_ne!(yaw_mid, 0);
    assert_ne!(yaw_mid, 270 * 32);
    let pos = {
        let u = b.units().iter().find(|x| x.id == 1).unwrap();
        (u.x, u.y)
    };
    assert_eq!(pos, (1, 1), "still turning in place");
    b.script_stop(SIDE_PLAYER, &[1]);
    assert!(b.order_idle(1));
    assert!(b.body_turn_idle(1), "stop cancels turning flag");
    assert_eq!(b.body_yaw32(1), Some(yaw_mid), "yaw preserved");
    b.move_to(&[1], 5, 1);
    b.tick();
    let yaw_resume = b.body_yaw32(1).unwrap();
    // Continues from mid yaw toward east — not reset to north.
    assert_ne!(yaw_resume, 0, "resume does not snap north");
    assert!(
        plain_abs_yaw(yaw_resume, 270 * 32) <= plain_abs_yaw(yaw_mid, 270 * 32),
        "resume progresses toward waypoint facing"
    );
}

#[test]
fn order_change_cancels_drive_turn_for_attack_reaim() {
    let mut b = Battle::new(
        8,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 6),
        ],
        open_map(8, 8),
    );
    assert!(b.configure(1, armed(6, 10, 1)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_body_turn(1, STEP_ROT8));
    assert!(b.seed_body_yaw(1, 0));
    b.move_to(&[1], 6, 1); // east drive turn
    b.tick();
    assert!(!b.body_turn_idle(1));
    b.attack(&[1], 2); // cancels drive turn; in-range south reaim
    assert!(b.body_turn_idle(1), "attack order clears drive turning");
    b.tick();
    assert!(!b.body_turn_idle(1), "attack aim starts hull turn south");
    assert!(b.shots().is_empty());
}
