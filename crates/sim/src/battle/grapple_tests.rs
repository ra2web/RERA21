use super::{
    Ballistics, Battle, KIND_TANK, MOBILITY_WATER, NavalProfile, SIDE_ENEMY, SIDE_PLAYER,
    TARGETS_GROUND, Unit, UnitSpec, WarheadEffects,
};
use alloc::vec;

const HULL: u32 = 1;
const DOLPHIN: u32 = 2;
const SQUID: u32 = 3;

fn encounter_setup(rof: u16) -> Battle {
    let ship = |id, side, x, y, hp| Unit {
        id,
        side,
        x,
        y,
        hp,
        kind: KIND_TANK,
    };
    let mut b = Battle::new(
        9,
        5,
        vec![
            ship(HULL, SIDE_PLAYER, 6, 2, 300),
            ship(DOLPHIN, SIDE_PLAYER, 2, 2, 200),
            ship(SQUID, SIDE_ENEMY, 6, 3, 200),
        ],
        vec![false; 45],
    );
    b.set_surfaces(vec![true; 45], vec![false; 45]);
    for (id, damage, reload, range) in [
        (HULL, 0, 0, 0),
        // Keep the next automatic volley outside both recovery windows.
        (DOLPHIN, 10, 200, 6 * 256),
        (SQUID, 15, rof, 384),
    ] {
        assert!(b.set_mobility(id, MOBILITY_WATER));
        assert!(b.configure(
            id,
            UnitSpec {
                max_hp: if id == HULL { 300 } else { 200 },
                targets: if id == HULL { 0 } else { TARGETS_GROUND },
                range_256: range,
                damage,
                rof: reload,
                speed: 0,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        assert!(b.configure_naval(
            id,
            NavalProfile {
                naval: true,
                organic: id != HULL,
                floats: true,
                ..Default::default()
            }
        ));
    }
    for (id, facing) in [(HULL, 192), (SQUID, 0)] {
        assert!(b.configure_body_turn(id, 360));
        assert!(b.seed_body_yaw(id, facing));
    }
    assert!(b.configure_dive(SQUID, 5, 9, 18));
    assert!(b.configure_ballistics(
        DOLPHIN,
        Ballistics {
            sonic_damage: Some(10),
            silent_fire: true,
            spread_256: 26,
            edge_1000: 1000,
            ..Default::default()
        },
        Ballistics::default()
    ));
    assert!(b.configure_warhead(
        DOLPHIN,
        0,
        WarheadEffects {
            sonic: true,
            ..Default::default()
        }
    ));
    assert!(b.configure_warhead(
        SQUID,
        0,
        WarheadEffects {
            parasite: true,
            paralyzes: 32767,
            rocker: true,
            ..Default::default()
        }
    ));
    b
}

fn encounter(rof: u16) -> Battle {
    let mut b = encounter_setup(rof);
    let squid = b.index_of(SQUID).unwrap();
    let hull = b.index_of(HULL).unwrap();
    b.warhead_hit(squid, hull, 15, 0, None);
    assert!(b.is_infested(HULL));
    assert!(b.grip_blocks_action(hull));
    assert!(b.units[squid].in_parasite_limbo());
    b
}

#[test]
fn friendly_wave_releases_the_swimmer_and_stops_at_three_hull_hits() {
    for rof in [13, 37] {
        let mut b = encounter(rof);
        let squid = b.index_of(SQUID).unwrap();
        let hull = b.index_of(HULL).unwrap();
        assert!(b.sonic_rescue(DOLPHIN, HULL));
        assert_eq!(b.order_force_attack(&[DOLPHIN], HULL, false), 1);
        let mut saw_wave = false;
        for _ in 0..60 {
            b.tick();
            saw_wave |= b.sonic_waves().any(|(a, t, _)| (a, t) == (DOLPHIN, HULL));
            if !b.is_infested(HULL) {
                break;
            }
        }
        assert!(saw_wave);
        assert!(!b.sonic_rescue(DOLPHIN, HULL));
        assert!(b.grapple_pose(HULL).is_none());
        assert!(!b.grip_blocks_action(hull));
        assert_eq!(b.reentry_age_at(squid), Some(0));
        assert_eq!(b.body_yaw32(SQUID), Some(180 * 32));
        let release = b.tick;
        for elapsed in 0..3 * u32::from(rof) {
            assert_eq!(b.tick, release + elapsed);
            assert_eq!(b.units[hull].hp, 270 + (2 - elapsed.min(2) as i32) * 10);
            assert_eq!(b.units[squid].hp, 200);
            assert_eq!((b.units[squid].x, b.units[squid].y), (6, 3));
            assert_eq!(b.underwater_opacity(SQUID), 255);
            assert!(!b.can_engage_target(squid, hull));
            assert!(!b.is_infested(HULL));
            b.tick();
        }
        assert!(!b.grip_blocks_action(squid));
        assert!(b.sonic_waves().next().is_none());
    }
}

#[test]
fn a_lethal_grapple_releases_at_the_wreck_without_sonic_paralysis() {
    let mut b = encounter(37);
    let hull = b.index_of(HULL).unwrap();
    b.units[hull].hp = 15;
    for _ in 0..70 {
        b.tick();
    }
    assert_eq!(b.units[hull].hp, 15);
    b.tick();
    let squid = b.index_of(SQUID).unwrap();
    assert!(!b.is_infested(HULL));
    assert_eq!(b.reentry_age_at(squid), Some(0));
    assert!(!b.grip_blocks_action(squid));
    assert_eq!((b.units[squid].x, b.units[squid].y), (6, 2));
    assert_eq!(b.units[squid].hp, 200);
}

#[test]
fn tentacles_roll_and_impact_share_the_damage_clock() {
    let mut a = encounter(99);
    let mut b = encounter(99);
    let hull = a.index_of(HULL).unwrap();
    for sim in [&mut a, &mut b] {
        sim.set_water_impact_count(3);
    }
    for age in 0..=111 {
        let pose = a.grapple_pose(HULL).unwrap();
        assert_eq!(Some(pose), b.grapple_pose(HULL));
        assert_eq!(pose.attacker, SQUID);
        match age {
            0..=31 => {
                assert_eq!(pose.bank, 0);
                assert_eq!(
                    pose.stage,
                    ((age as u32).saturating_sub(1) / 3).min(9) as u8
                );
                assert_eq!(pose.roll_mrad, 0);
            }
            50 | 90 => {
                assert!(matches!(pose.bank, 1 | 2));
                assert_eq!(pose.stage, 5);
                assert_eq!(pose.roll_mrad.abs(), 785);
            }
            70..=73 => {
                assert_ne!(pose.bank, 0);
                assert_eq!(pose.stage, 9);
                assert_eq!(pose.roll_mrad, 0);
            }
            _ => {}
        }
        let hits = i32::from(age >= 71) + i32::from(age >= 111);
        assert_eq!(a.units[hull].hp, 300 - hits * 15);
        let mut wakes = vec![];
        a.visit_wakes(|w| wakes.push(w));
        // Reading the pose or the wake queue must not advance simulation RNG.
        let mut second = vec![];
        b.visit_wakes(|w| second.push(w));
        assert_eq!(wakes, second);
        let impact = matches!(age, 71 | 111);
        assert_eq!(
            wakes.len(),
            if impact {
                6
            } else if age == 32 {
                3
            } else {
                0
            }
        );
        assert_eq!(
            wakes.iter().filter(|w| w.splash.is_some()).count(),
            if impact { 3 } else { 0 }
        );
        assert!(
            wakes
                .iter()
                .all(|w| w.from == HULL && w.splash.is_none_or(|i| i < 3))
        );
        let _ = a.grapple_pose(HULL);
        a.tick();
        b.tick();
    }
}

#[test]
fn swimmer_keeps_its_own_frame_across_limbo_and_rebinding() {
    let mut b = encounter(99);
    let rates = Some(super::BodyRates { walk: 2, idle: 4 });
    for id in [SQUID, DOLPHIN] {
        b.configure_body_rates(id, rates);
    }
    for _ in 0..9 {
        b.tick();
    }
    assert_eq!(b.body_frame(DOLPHIN), Some(3));
    assert_eq!(b.body_frame(SQUID), Some(0));
    let from = b.index_of(DOLPHIN).unwrap();
    let to = b.index_of(HULL).unwrap();
    assert!(b.status_sonic_hit(from, to));
    for _ in 0..8 {
        b.tick();
    }
    assert_eq!(b.body_frame(SQUID), Some(2));
    b.configure_body_rates(SQUID, rates);
    assert_eq!(b.body_frame(SQUID), Some(2));
    assert_eq!(b.body_frame(DOLPHIN), Some(5));
    b.configure_body_rates(SQUID, None);
    assert_eq!(b.body_frame(SQUID), None);
}

#[test]
fn invisible_grapple_uses_the_first_landing_visit_for_both_animation_and_damage() {
    let mut b = encounter_setup(99);
    assert!(b.configure_ballistics(
        SQUID,
        Ballistics {
            limbo_launch: true,
            inviso: true,
            ..Default::default()
        },
        Ballistics::default()
    ));
    let squid = b.index_of(SQUID).unwrap();
    let hull = b.index_of(HULL).unwrap();
    b.ensure_occupancy();
    b.collect_shot(squid, HULL, 6, 2);
    assert!(b.fire_shot(0, squid, hull));
    assert_eq!(b.grapple_age(HULL), None);
    assert!(b.units[squid].in_parasite_limbo());
    for age in 1..=111 {
        b.tick += 1;
        b.tick_status();
        b.advance_projectiles();
        b.resolve_landings();
        b.visit_projectiles(0);
        assert_eq!(b.grapple_age(HULL), Some(age));
        let pose = b.grapple_pose(HULL).unwrap();
        if age == 1 {
            assert_eq!((pose.bank, pose.stage), (0, 0));
            b.tick_status();
            assert_eq!(b.grapple_age(HULL), Some(age));
        } else if age == 50 || age == 90 {
            assert_eq!((pose.stage, pose.roll_mrad.abs()), (5, 785));
        }
        let hits = i32::from(age >= 71) + i32::from(age >= 111);
        assert_eq!(b.units[hull].hp, 300 - hits * 15);
    }
}
