use super::super::{
    CampaignEvent, KIND_BASE, KIND_INFANTRY, KIND_TANK, Order, SIDE_ALLY, SIDE_ENEMY, SIDE_PLAYER,
    StatusBind, TARGETS_AIR, TARGETS_ALL, TARGETS_GROUND, Unit, UnitSpec, WeaponSpec, default_hp,
};
use super::*;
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

fn gunner(damage: i32, rof: u16) -> UnitSpec {
    UnitSpec {
        max_hp: 200,
        targets: TARGETS_GROUND,
        range_256: 5 * 256,
        damage,
        rof,
        speed: 4,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    }
}

fn unarmed() -> UnitSpec {
    UnitSpec {
        max_hp: 500,
        targets: 0,
        range_256: 0,
        damage: 0,
        rof: 0,
        speed: 0,
        armor: 0,
        verses: [0; 11],
        secondary: None,
    }
}

fn instant_burst(burst: u8, delays: [u8; 7], anim: [u8; 16]) -> Ballistics {
    Ballistics {
        arm: 0,
        turn: 0,
        gravity: 0,
        instant: Default::default(),
        mount: Default::default(),
        laser_id: 0,
        impact_id: 0,
        style: 0,
        speed_256: 0,
        spread_256: 0,
        edge_1000: 1000,
        affects_allies: false,
        anim,
        burst,
        burst_delays: delays,
        minimum_256: 0,
        launch_ticks: 0,
        acceleration_q8: 0,
        beam: None,
        ..Default::default()
    }
}

fn arc_burst(burst: u8, delays: [u8; 7]) -> Ballistics {
    Ballistics {
        arm: 0,
        turn: 0,
        gravity: 0,
        instant: Default::default(),
        mount: Default::default(),
        laser_id: 0,
        impact_id: 0,
        style: 1,
        speed_256: 256,
        spread_256: 0,
        edge_1000: 1000,
        affects_allies: false,
        anim: *b"ARCSHOT\0\0\0\0\0\0\0\0\0",
        burst,
        burst_delays: delays,
        minimum_256: 0,
        launch_ticks: 0,
        acceleration_q8: 0,
        beam: None,
        ..Default::default()
    }
}

fn hp(b: &Battle, id: u32) -> i32 {
    b.units().iter().find(|u| u.id == id).unwrap().hp
}

fn ai(b: &Battle, id: u32) -> usize {
    b.index_of(id).unwrap()
}

fn crossing_vehicle(shooter: u32, mover: u32) -> Battle {
    let target = u(mover, SIDE_PLAYER, KIND_TANK, 1, 2);
    let mut b = Battle::new(
        10,
        8,
        vec![target, u(shooter, SIDE_ENEMY, KIND_TANK, 3, 5)],
        open_map(10, 8),
    );
    assert!(b.configure(
        mover,
        UnitSpec {
            max_hp: target.hp,
            speed: 6,
            ..unarmed()
        }
    ));
    assert!(b.configure(shooter, gunner(35, 60)));
    for id in [mover, shooter] {
        assert!(b.configure_motion(id, 65));
        assert!(b.configure_locomotor(id, crate::battle::LocomotorKind::Drive));
        assert!(b.configure_drive_accel(id, false, 30));
    }
    assert!(b.configure_body_turn(mover, 5 * 45));
    assert!(b.seed_body_yaw(mover, 64));
    let mut gun = arc_burst(1, [0; 7]);
    gun.mount.flh = [0, 0, 100];
    gun.gravity = 6;
    assert!(b.configure_ballistics(shooter, gun, Ballistics::default()));
    let firer = ai(&b, shooter);
    b.agents[firer].sleeping = true;
    b.move_to(&[mover], 8, 2);
    b.tick();
    b
}

#[test]
fn earlier_shooter_sees_the_prior_drive_but_later_shooter_sees_this_tick() {
    for (shooter, mover) in [(1, 2), (2, 1)] {
        let mut b = crossing_vehicle(shooter, mover);
        let (from, to) = (ai(&b, shooter), ai(&b, mover));
        let prior = b.surface_position_at(to).0;
        b.tick_cooldowns();
        let current = b.surface_position_at(to).0;
        assert_ne!(prior, current);
        assert_eq!(
            b.fire_target_position(from, to),
            if from < to { prior } else { current }
        );
        b.finish_drive_aim();
        assert_eq!(b.fire_target_position(from, to), current);
    }
}

#[test]
fn earlier_gun_aims_at_rest_cell_before_the_first_stride_only() {
    for (shooter, mover, expected) in [(1, 2, Some([1, 2])), (2, 1, None)] {
        let mut b = crossing_vehicle(shooter, mover);
        let (from, to) = (ai(&b, shooter), ai(&b, mover));
        assert_eq!(b.pre_departure_cell(from, to), expected);
        b.tick_cooldowns();
        assert_eq!(b.pre_departure_cell(from, to), None);
    }
}

#[test]
fn an_escort_keeps_the_players_anchor_when_a_reply_ends() {
    use crate::battle::{LocomotorKind, maneuvers::Maneuver};

    let mut b = Battle::new(
        10,
        8,
        vec![
            u(1, SIDE_ENEMY, KIND_TANK, 4, 2),
            u(2, SIDE_PLAYER, KIND_TANK, 2, 2),
            u(3, SIDE_PLAYER, KIND_TANK, 8, 3),
        ],
        open_map(10, 8),
    );
    b.set_campaign(true);
    b.configure_mission_houses(Some(0), []);
    b.configure_mission_guards([(0, false)]);
    b.assign_mission_house(1, 1);
    b.assign_mission_house(2, 0);
    b.assign_mission_house(3, 0);
    assert!(b.configure(1, gunner(20, 30)));
    assert!(b.configure(2, gunner(10, 15)));
    assert!(b.configure_locomotor(2, LocomotorKind::Drive));
    assert!(b.configure_motion(2, 65));
    b.post_guard(1, (7, 3), Some(3));
    b.agents[1].maneuver = Maneuver::GuardMove;
    b.agents[1].order = Order::Move { x: 7, y: 3 };
    b.retaliate_from_primary(&Flight {
        from_id: 1,
        to_id: 2,
        firer_side: SIDE_ENEMY,
        ..Flight::default()
    });
    assert_eq!(b.agents[1].order, Order::Attack { target: 1 });
    b.expire_tracked_target(1);
    assert_eq!(b.agents[1].order, Order::Idle);
    assert_eq!(b.agents[1].escorted_object(), Some(3));
}

#[test]
fn only_the_returning_infantry_sentry_breaks_its_move_to_answer_a_hit() {
    use crate::battle::{LocomotorKind, maneuvers::Maneuver};

    for returning in [false, true] {
        let mut b = Battle::new(
            10,
            8,
            vec![
                u(1, SIDE_ENEMY, KIND_TANK, 4, 2),
                u(2, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            ],
            open_map(10, 8),
        );
        assert!(b.configure(1, gunner(20, 30)));
        assert!(b.configure(2, gunner(10, 15)));
        assert!(b.configure_locomotor(2, LocomotorKind::Foot));
        assert!(b.configure_motion(2, 100));
        b.seed_infantry_spots(&[(2, 2)]);
        if returning {
            b.scenario_area_guard(2);
            b.agents[1].maneuver = Maneuver::GuardMove;
        }
        let route = Order::Move { x: 1, y: 2 };
        b.agents[1].order = route;
        b.retaliate_from_primary(&Flight {
            from_id: 1,
            to_id: 2,
            firer_side: SIDE_ENEMY,
            ..Flight::default()
        });
        let expected = if returning {
            Order::Attack { target: 1 }
        } else {
            route
        };
        assert_eq!(b.agents[1].order, expected);
    }
}

#[test]
fn a_mission_guard_already_tracking_its_attacker_can_switch_duty_after_the_fight() {
    for area in [false, true] {
        let mut b = crossing_vehicle(1, 2);
        b.set_campaign(true);
        b.set_infantry_guard_ticks(26, 35, 26, 36);
        b.configure_mission_houses(Some(0), []);
        b.configure_mission_guards([(1, area)]);
        let shooter = ai(&b, 1);
        let guard = ai(&b, 2);
        b.units[shooter].side = SIDE_PLAYER;
        b.units[guard].side = SIDE_ENEMY;
        b.assign_mission_house(1, 0);
        b.assign_mission_house(2, 1);
        assert!(b.configure(
            2,
            UnitSpec {
                speed: 6,
                ..gunner(10, 15)
            }
        ));
        b.scenario_ground_guard(2, 26);
        b.agents[guard].order = Order::Guard { target: 1 };
        b.retaliate_from_primary(&Flight {
            from_id: 1,
            to_id: 2,
            firer_side: SIDE_PLAYER,
            ..Flight::default()
        });
        assert_eq!(b.agents[guard].order, Order::Attack { target: 1 });
        b.expire_tracked_target(1);
        assert_eq!(b.agents[guard].order, Order::Idle);
        assert_eq!(b.is_area_watch(guard), area);
    }
}

#[test]
fn contact_before_departure_hits_the_sentry_but_only_a_reply_brakes_it() {
    for (spread, passive, human) in [
        (0, false, false),
        (77, false, false),
        (77, true, false),
        (0, false, true),
        (77, false, true),
    ] {
        let mut b = crossing_vehicle(1, 2);
        let ti = ai(&b, 2);
        if !human {
            let shooter = ai(&b, 1);
            b.units[shooter].side = SIDE_PLAYER;
            b.units[ti].side = SIDE_ENEMY;
        }
        let max_hp = hp(&b, 2);
        assert!(b.configure(
            2,
            UnitSpec {
                max_hp,
                speed: 6,
                ..gunner(10, 15)
            }
        ));
        assert!(b.configure_abilities(
            2,
            crate::battle::UnitAbilityBind {
                no_retaliation: passive,
                ..Default::default()
            }
        ));
        b.scenario_area_guard(2);
        b.agents[ti].order = Order::Guard { target: 1 };
        b.agents[ti].firing_goal = Some((2, 3));
        let before = b.surface_position_at(ti);
        let pace = b.agents[ti].motion.track.speed();
        b.detonate_flight(Flight {
            from_id: 1,
            to_id: 2,
            aim_x: 1,
            aim_y: 2,
            rest_contact: true,
            spread_256: spread,
            damage: 3,
            verses: [1000; 11],
            firer_side: if human { SIDE_ENEMY } else { SIDE_PLAYER },
            targets: TARGETS_GROUND,
            ..Flight::default()
        });
        assert_eq!(hp(&b, 2), max_hp - 3);
        let a = &b.agents[ti];
        assert_eq!(b.surface_position_at(ti), before);
        if passive || human {
            assert_eq!(a.order, Order::Guard { target: 1 });
            assert_eq!(a.motion.track.speed(), pace);
            assert_eq!(a.firing_goal, Some((2, 3)));
        } else {
            assert_eq!(a.order, Order::Attack { target: 1 });
            assert!(a.motion.track.speed() < pace);
            assert_eq!(a.firing_goal, None);
        }
    }
}

fn shoot_across_track() -> Battle {
    let mut b = crossing_vehicle(2, 1);
    let tick = b.tick;
    b.shot_buf.push(Shot {
        from: 2,
        to: 1,
        tick,
        x: 3,
        y: 5,
        tx: 2,
        ty: 2,
        flight: 0,
        style: 0,
        anim: [0; 16],
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        beam: None,
        effect: Default::default(),
    });
    assert!(b.fire_shot(0, 1, 0));
    b
}

#[test]
fn live_shell_lands_on_the_crossing_vehicle_after_it_leaves_the_aim_cell() {
    let mut b = shoot_across_track();
    let health = hp(&b, 1);
    let shot = b.shots()[0];
    assert_eq!((shot.tx, shot.ty), (1, 2));
    // The 824-lepton intercept resolves to phase 381 of 8192.
    // A speed of 80 therefore produces a vertical component of 23.0466.
    assert_eq!(shot.effect.arc, Some([-29, -72, 23, 6]));
    assert_eq!(
        b.missile_samples().next().unwrap().position,
        [739, 1208, 117]
    );
    for _ in 0..8 {
        b.tick();
        assert!(b.impacts().is_empty());
        assert_eq!(hp(&b, 1), health);
    }
    b.tick();
    assert_eq!(b.missile_samples().count(), 0);
    let hit = b.impacts()[0];
    assert_eq!(hit.flight, 9);
    assert_eq!((hit.tx, hit.ty), (2, 2));
    assert_eq!(
        hit.effect.projectile_position,
        Some(b.surface_position_at(0).0)
    );
    assert_eq!(hp(&b, 1), health - 35);
}

#[test]
fn missed_shell_keeps_flying_beyond_the_estimate_until_ground_contact() {
    let mut b = shoot_across_track();
    let mut grid = crate::map::terrain::Grid::default();
    grid.resize(10, 8);
    for x in 0..10 {
        for y in 0..8 {
            grid.get_mut(x, y).unwrap().z = 2;
        }
    }
    assert!(b.bind_terrain(grid));
    let mut flight = b.projectiles.flights[0];
    let mut shell = flight.shell.unwrap();
    shell.position = [874, 1174, 308];
    shell.step = [61, -41, 42, 6];
    shell.lead.as_mut().unwrap().fractional_z = true;
    flight.shell = Some(shell);
    flight.aim_x = 6;
    flight.aim_y = 2;
    flight.to_id = 0;
    flight.due_tick = b.tick;
    for n in 1..=21 {
        assert_eq!(
            b.guide_missile(&mut flight),
            guidance::Course::Flying,
            "{n}"
        );
        if n == 19 {
            assert_eq!(flight.shell.unwrap().position, [2033, 395, -33]);
        }
        b.tick += 1;
    }
    assert_eq!(b.guide_missile(&mut flight), guidance::Course::Impact);
    assert_eq!(flight.contact_point, Some([2216, 272, 208]));
    assert_eq!(flight.flight, 21);
    assert_eq!(b.direct_victim(&flight, 9, 1, false), None);
}

#[test]
fn retiring_animation_defers_the_next_shell_without_replacing_its_launch() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 3, 0),
        ],
        open_map(6, 1),
    );
    assert!(b.configure(1, gunner(35, 50)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_ballistics(1, arc_burst(1, [0; 7]), Ballistics::default()));
    let animation = b.admit_animation(1);
    b.attack(&[1], 2);
    b.tick();
    let launch = b.shots()[0];
    assert_eq!(b.impact_age(animation), Some(0));
    assert!(b.round_holds().is_empty());
    b.tick();
    assert_eq!(b.impact_age(animation), None);
    assert_eq!(
        b.round_holds(),
        &[RoundHold {
            launched: launch.tick,
            from: launch.from,
            slot: launch.slot,
            tick: launch.tick + 1,
        }]
    );
    for _ in 1..launch.flight {
        b.tick();
        assert!(b.round_holds().is_empty());
    }
    assert!(b.impacts().is_empty());
    b.tick();
    let impact = b.impacts()[0];
    assert_eq!(impact.flight, launch.flight + 1);
    assert_eq!(impact.tick - u32::from(impact.flight), launch.tick);
}

fn drop_battle(ceiling: i32) -> Battle {
    let mut b = Battle::new(
        8,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 2, 2),
            u(2, SIDE_ENEMY, KIND_TANK, 4, 2),
        ],
        open_map(8, 5),
    );
    assert!(b.configure(1, gunner(35, 100)));
    assert!(b.configure(2, unarmed()));
    let mut gun = Ballistics {
        drop_ceiling: Some(ceiling),
        speed_256: 52,
        gravity: 1,
        ..Default::default()
    };
    gun.mount.flh = [0, 0, 550];
    assert!(b.configure_ballistics(1, gun, Ballistics::default()));
    b.attack(&[1], 2);
    b.tick();
    b
}

#[test]
fn vertical_drop_has_a_physical_sample_until_the_visit_after_surface_crossing() {
    let mut b = drop_battle(549);
    let launch = b.shots()[0];
    assert_eq!((launch.flight, launch.tx, launch.ty), (33, 2, 2));
    assert_eq!(launch.effect.projectile_position, Some([512, 512, 550]));
    assert_eq!(launch.effect.arc, Some([0, 0, 0, 1]));
    let health = hp(&b, 2);
    for n in 1..=33 {
        assert!(b.impacts().is_empty());
        let sample = b.missile_samples().next().unwrap();
        assert_eq!(sample.position, [512, 512, 550 - n * (n + 1) / 2]);
        b.tick();
    }
    assert!(b.missile_samples().next().is_none());
    let hit = b.impacts()[0];
    assert_eq!((hit.tick - launch.tick, hit.tx, hit.ty), (33, 2, 2));
    assert_eq!(hit.effect.projectile_position, Some([512, 512, 0]));
    assert_eq!(hp(&b, 2), health);
}

#[test]
fn voxel_launch_speed_depends_on_the_quantized_bearing() {
    for (x, y, speed) in [(-206, 0, 1), (-233, 112, 0), (-814, 47, 1), (-593, 47, 0)] {
        assert_eq!(guidance::drop_vector(x, y).speed, speed, "{x},{y}");
    }
}

#[test]
fn vertical_voxel_preserves_the_launch_plane_through_descent() {
    for (dx, dy, facing) in [
        (-429, 95, 25),
        (-41, 27, 27),
        (-206, 0, 24),
        (206, 0, 8),
        (0, 64, 0),
    ] {
        let b = drop_battle(549);
        let vector = guidance::drop_vector(dx, dy);
        let (shell, _) = b.vertical_launch([512, 512, 550], 1, 52, vector, false);
        assert_eq!(shell.lead.unwrap().drop_facing, Some(facing));
        assert_eq!(&shell.step[..2], &[0, 0]);
    }
}

#[test]
fn vertical_drop_checks_the_ground_occupant_independently_of_the_ordered_target() {
    for (side, offset, height, contact) in [
        (SIDE_ENEMY, 96, 72, true),
        (SIDE_ENEMY, 96, 100, false),
        (SIDE_ENEMY, 127, 1, true),
        (SIDE_ENEMY, 128, 1, false),
        (SIDE_ALLY, 96, 72, false),
    ] {
        let mut b = Battle::new(
            8,
            5,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 1, 2),
                u(2, SIDE_ENEMY, KIND_TANK, 5, 2),
                u(3, side, KIND_TANK, 3, 2),
            ],
            open_map(8, 5),
        );
        b.ensure_occupancy();
        // The low edge belongs to this cell even at exactly half a cell.
        // The first integration takes a height of one to zero.
        let start = [3 * 256 - offset, 2 * 256, height];
        assert_eq!(lead::cell(start), [3, 2]);
        let (shell, _) = b.vertical_launch(start, 1, 52, Default::default(), false);
        let mut flight = Flight {
            from_id: 1,
            firer_side: SIDE_PLAYER,
            to_id: 2,
            targets: TARGETS_GROUND,
            aim_x: 3,
            aim_y: 2,
            shell: Some(shell),
            style: 1,
            ..Flight::default()
        };
        let expected = if contact {
            guidance::Course::Impact
        } else {
            guidance::Course::Flying
        };
        assert_eq!(b.guide_missile(&mut flight), expected, "{side} {start:?}");
        assert_eq!(
            flight.contact_point,
            contact.then_some([3 * 256, 2 * 256, 0])
        );
    }
}

#[test]
fn a_dropped_payload_spares_its_carrier_until_lift_off() {
    use crate::battle::{JumpjetProfile, MoveZone};
    let mut b = Battle::new(
        8,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 2, 2),
            u(2, SIDE_PLAYER, KIND_TANK, 3, 2),
        ],
        open_map(8, 5),
    );
    for id in [1, 2] {
        assert!(b.configure_jumpjet(
            id,
            JumpjetProfile {
                height: 750,
                climb: 6,
                crash: None,
                speed: 5,
                acceleration: 2,
                turn_rate: 4,
                guard_ticks: 27,
                ground_fire_up: 2,
                fire_frames: 6,
                hover_frames: 6,
                balloon_hover: true,
                deploy_to_land: false,
                deploy_frames: 0,
                deploy_frame_ticks: 0,
                walk_rate: 1,
                idle_rate: 0,
                hover_attack: false,
                turn_to_fire: false,
            }
        ));
    }
    let (shell, _) = b.vertical_launch([512, 512, 1], 1, 52, Default::default(), false);
    let drop = Flight {
        from_id: 1,
        firer_side: SIDE_PLAYER,
        targets: TARGETS_GROUND,
        affects_allies: true,
        shell: Some(shell),
        ..Flight::default()
    };
    let direct = Flight {
        shell: None,
        ..drop
    };
    // The flight reservation of a craft parked over water is not lift-off.
    for (mobility, zone, hurt) in [
        (MOBILITY_LAND, MoveZone::Ground, false),
        (MOBILITY_FLY, MoveZone::Ground, false),
        (MOBILITY_FLY, MoveZone::Air, true),
    ] {
        b.agents[0].mobility = mobility;
        b.agents[0].motion.zone = zone as u8;
        assert_eq!(b.splash_eligible(&drop, 0, false), hurt);
        assert!(!b.splash_eligible(&direct, 0, false));
        // Another craft on the ground has no such protection.
        assert!(b.splash_eligible(&drop, 1, false));
    }
}

#[test]
fn drop_threshold_controls_high_flights_and_keeps_the_last_full_increment() {
    let b = Battle::new(4, 4, vec![], open_map(4, 4));
    let start = [512, 512, 1430];
    for (threshold, ticks, last_speed) in [(52, 54, 52), (0, 53, 53)] {
        let (mut shell, estimate) =
            b.vertical_launch(start, 1, threshold, Default::default(), false);
        assert_eq!(estimate, ticks);
        for _ in 0..ticks {
            assert!(shell.position[2] >= 0);
            assert!(shell.cross_deck(None).is_none());
        }
        assert!(shell.position[2] < 0);
        assert_eq!(shell.step[2], -last_speed);
    }
    let (mut shell, _) = b.vertical_launch(start, 5, 52, Default::default(), false);
    for _ in 0..14 {
        assert!(shell.cross_deck(None).is_none());
    }
    assert_eq!(shell.step[2], -55);
}

#[test]
fn vertical_ceiling_is_checked_after_the_first_step() {
    let b = drop_battle(548);
    assert_eq!(
        b.impacts()[0].effect.projectile_position,
        Some([512, 512, 549])
    );
    assert!(b.missile_samples().next().is_none());
}

#[test]
fn scattered_arc_preserves_aim_for_shroud_and_traces_actual_landing() {
    let mut battle = Battle::new(
        8,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 2),
            u(2, SIDE_ENEMY, KIND_TANK, 4, 2),
        ],
        open_map(8, 5),
    );
    assert!(battle.configure(1, gunner(35, 50)));
    assert!(battle.configure(2, unarmed()));
    assert!(battle.configure_ballistics(1, arc_burst(1, [0; 7]), Ballistics::default()));
    assert!(battle.configure_impact(
        1,
        0,
        ImpactProfile {
            inaccurate: true,
            scatter_256: 256,
            ..Default::default()
        }
    ));
    let hp_before = hp(&battle, 2);
    battle.attack(&[1], 2);
    battle.tick();
    let launch = battle.shots()[0];
    assert_eq!((launch.from, launch.to, launch.x, launch.y), (1, 2, 1, 2));
    assert_eq!(
        launch.effect.contact,
        ShotContact::Redirected {
            intended_x: 4,
            intended_y: 2
        }
    );
    assert_ne!((launch.tx, launch.ty), (4, 2));
    for _ in 0..launch.flight {
        battle.tick();
    }
    let contact = battle.impacts()[0];
    assert_eq!((launch.tx, launch.ty), (contact.tx, contact.ty));
    assert_eq!(hp(&battle, 2), hp_before);
}

#[test]
fn delayed_infantry_hit_uses_the_released_weapon_after_a_slot_change() {
    use crate::battle::{CombatVisualKind, WarheadEffects};

    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
        ],
        open_map(6, 1),
    );
    let round = WarheadEffects {
        infantry_death: 2,
        prone_damage_1000: Some(500),
        ..Default::default()
    };
    b.set_projectile_payloads(&[round, WarheadEffects::default()]);
    assert!(b.configure(1, gunner(2000, 50)));
    assert!(b.configure(2, unarmed()));
    let mut shell = arc_burst(1, [0; 7]);
    shell.payload_id = 1;
    assert!(b.configure_ballistics(1, shell, Ballistics::default()));
    b.attack(&[1], 2);
    b.tick();
    let delay = b.shots()[0].flight;
    assert!(delay > 0);
    shell.payload_id = 2;
    assert!(b.configure_ballistics(1, shell, Ballistics::default()));
    assert_eq!(b.flight_effects(&b.projectiles.flights[0]), round);
    for _ in 0..delay {
        b.tick();
    }
    assert!(b.combat_visuals().iter().any(|event| event.target == 2
        && matches!(event.kind, CombatVisualKind::InfantryDeath { code: 2, .. })));
}

#[test]
fn delayed_contact_keeps_original_profile_and_pre_armor_payload() {
    let mut battle = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 3, 0),
        ],
        open_map(6, 1),
    );
    let mut gun = gunner(90, 50);
    gun.verses = [500; 11];
    assert!(battle.configure(1, gun));
    assert!(battle.configure(2, unarmed()));
    let mut shell = arc_burst(1, [0; 7]);
    shell.impact_id = 7;
    assert!(battle.configure_ballistics(1, shell, Ballistics::default()));
    let hp_before = hp(&battle, 2);
    battle.attack(&[1], 2);
    battle.tick();
    let launch = battle.shots()[0];
    assert_eq!(launch.beam, None);
    assert_eq!((launch.yaw32, launch.hull_yaw32), (270 * 32, 270 * 32));
    assert_eq!(launch.effect.contact, ShotContact::Fired);
    assert_eq!(launch.effect.damage, 90);
    assert!(launch.flight > 0 && battle.impacts().is_empty());
    shell.impact_id = 19;
    assert!(battle.configure_ballistics(1, shell, Ballistics::default()));
    for _ in 0..launch.flight {
        battle.tick();
    }
    assert_eq!(battle.impacts().len(), 1);
    let impact = battle.impacts()[0];
    assert_eq!(impact.effect.profile, 7);
    assert_eq!(impact.effect.damage, 90);
    assert_eq!(impact.effect.contact, ShotContact::Impact);
    assert_eq!(hp(&battle, 2), hp_before - 45);
    battle.tick();
    assert!(battle.impacts().is_empty());
}

#[test]
fn campaign_reload_scales_full_delay_before_jitter_and_tracks_ownership() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 2, 0),
            u(3, SIDE_ALLY, KIND_TANK, 3, 0),
        ],
        open_map(4, 1),
    );
    b.set_campaign(true);
    b.seed_scenario(7);
    b.configure_mission_houses(Some(0), [(0, 2)]);
    b.set_mission_controlled_houses([3]);
    b.assign_mission_house(3, 2);
    b.set_campaign_reload_rates(
        VeteranRate::from_parts(VeteranRate::SCALE * 4 / 5),
        VeteranRate::from_parts(VeteranRate::SCALE * 6 / 5),
    );
    let mut expected = b.scenario_rng.clone();
    let burst = instant_burst(2, [5, 0, 0, 0, 0, 0, 0], [0; 16]);
    b.apply_burst_after_fire(0, 2, &burst, 61);
    assert_eq!(b.agents[0].cooldown, 5);
    assert_eq!(b.scenario_rng, expected);
    b.apply_burst_after_fire(0, 2, &burst, 61);
    assert_eq!(b.agents[0].cooldown, 48 + expected.range(0..=2) as u16);
    for id in [2, 3] {
        assert_eq!(
            b.full_rearm(id, None, 61),
            73 + expected.range(0..=2) as u16
        );
    }
    b.assign_mission_house(3, 3);
    assert_eq!(b.full_rearm(3, None, 61), 48 + expected.range(0..=2) as u16);
    b.set_campaign(false);
    assert_eq!(b.full_rearm(1, None, 61), 61 + expected.range(0..=2) as u16);
    assert_eq!(b.scenario_rng, expected);
}

#[test]
fn campaign_reload_uses_the_passenger_house_not_its_carrier() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_ENEMY, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            u(3, SIDE_PLAYER, KIND_TANK, 3, 0),
        ],
        open_map(4, 1),
    );
    b.set_campaign(true);
    b.set_mission_controlled_houses([4]);
    b.assign_mission_house(2, 4);
    b.set_campaign_reload_rates(
        VeteranRate::from_parts(VeteranRate::SCALE / 2),
        VeteranRate::ONE,
    );
    assert!(b.scenario_board_one(SIDE_ENEMY, 2, 1, 1, 1, 1));
    assert_eq!(b.full_rearm(1, Some(0), 60), 30);
    assert_eq!(b.full_rearm(1, None, 60), 60);
}

#[test]
fn berserk_halves_burst_gaps_and_the_full_reload_including_jitter() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 2, 0),
        ],
        open_map(4, 1),
    );
    b.seed_scenario(3);
    assert!(b.status_berserk_start(0, 600));
    let mut expected = b.scenario_rng.clone();
    let burst = instant_burst(2, [5, 0, 0, 0, 0, 0, 0], [0; 16]);
    for _ in 0..8 {
        b.apply_burst_after_fire(0, 2, &burst, 60);
        assert_eq!(b.agents[0].cooldown, 2);
        assert_eq!(b.scenario_rng, expected);
        b.apply_burst_after_fire(0, 2, &burst, 60);
        assert_eq!(
            b.agents[0].cooldown,
            (60 + expected.range(0..=2) as u16) / 2
        );
        assert_eq!(b.scenario_rng, expected);
    }
}

#[test]
fn sonic_rearm_preserves_random_stream_and_advances_burst_without_rate_modifiers() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 2, 0),
        ],
        open_map(4, 1),
    );
    b.seed_scenario(7);
    assert!(b.status_berserk_start(0, 600));
    let mut expected = b.scenario_rng.clone();
    let mut weapon = instant_burst(3, [5, 0, 0, 0, 0, 0, 0], [0; 16]);
    weapon.sonic_damage = Some(0);
    for left in [2, 1, 0] {
        b.apply_burst_after_fire(0, 2, &weapon, 40);
        assert_eq!(b.agents[0].burst.left, left);
        assert_eq!(b.agents[0].cooldown, 40);
        assert_eq!(b.scenario_rng, expected);
    }
    weapon.sonic_damage = None;
    weapon.burst = 1;
    b.apply_burst_after_fire(0, 2, &weapon, 40);
    assert_eq!(
        b.agents[0].cooldown,
        (40 + expected.range(0..=2) as u16) / 2
    );
    assert_eq!(b.scenario_rng, expected);
}

#[test]
fn sonic_fire_repeats_on_configured_ticks_across_seeds() {
    for seed in [3, 7, 23] {
        let mut b = Battle::new(
            4,
            1,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
                u(2, SIDE_ENEMY, KIND_TANK, 2, 0),
            ],
            open_map(4, 1),
        );
        b.seed_scenario(seed);
        let pulse = Ballistics {
            sonic_damage: Some(1),
            ..splash_ballistics(26)
        };
        assert!(b.configure(1, gunner(1, 37)));
        assert!(b.configure(2, unarmed()));
        assert!(b.configure_ballistics(1, pulse, Ballistics::default()));
        b.attack(&[1], 2);
        let mut fired = Vec::new();
        for _ in 0..90 {
            b.tick();
            if !b.shots().is_empty() {
                fired.push(b.tick_count());
            }
        }
        assert_eq!(fired.len(), 3);
        assert!(fired.windows(2).all(|pair| pair[1] - pair[0] == 37));
    }
}

#[test]
fn seeded_rearm_is_reproducible_and_does_not_extend_burst_gaps() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 2, 0),
        ],
        open_map(4, 1),
    );
    b.seed_scenario(7);
    let mut expected = crate::time::scenario::ScenarioRng::new(7);
    let burst = instant_burst(2, [4, 0, 0, 0, 0, 0, 0], [0; 16]);
    for _ in 0..12 {
        b.apply_burst_after_fire(0, 2, &burst, 40);
        assert_eq!(b.agents[0].cooldown, 4);
        b.apply_burst_after_fire(0, 2, &burst, 40);
        assert_eq!(b.agents[0].cooldown, 40 + expected.range(0..=2) as u16);
    }
}

#[test]
fn burst_zero_or_one_keeps_weapon_rof() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    assert!(b.configure(1, gunner(10, 9)));
    assert!(b.configure(2, unarmed()));
    let anim = *b"SINGLE\0\0\0\0\0\0\0\0\0\0";
    assert!(b.configure_ballistics(
        1,
        instant_burst(1, [3, 0, 0, 0, 0, 0, 0], anim),
        Ballistics::default(),
    ));
    let ti = ai(&b, 2);
    b.units[ti].hp = 200;
    b.attack(&[1], 2);
    b.tick();
    assert_eq!(b.shots().len(), 1);
    assert_eq!(b.shots()[0].anim, anim);
    let i = ai(&b, 1);
    assert!(!b.bursting(i));
    assert_eq!(b.agents[i].cooldown, 9);

    assert!(b.configure_ballistics(
        1,
        instant_burst(0, [3, 0, 0, 0, 0, 0, 0], anim),
        Ballistics::default(),
    ));
    b.agents[i].cooldown = 0;
    b.tick();
    assert_eq!(b.shots().len(), 1);
    assert!(!b.bursting(ai(&b, 1)));
    assert_eq!(b.agents[ai(&b, 1)].cooldown, 9);
}

#[test]
fn fire_once_clears_the_target_on_release_while_preserving_the_first_burst_delay() {
    use crate::orders::{OrderFocus, OrderKind, OrderSpec};

    for ground in [false, true] {
        for once in [false, true] {
            let mut b = Battle::new(
                8,
                4,
                vec![
                    u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
                    u(2, SIDE_ENEMY, KIND_BASE, 3, 1),
                ],
                open_map(8, 4),
            );
            let mut gun = instant_burst(3, [5, 3, 0, 0, 0, 0, 0], [0; 16]);
            gun.fire_once = once;
            assert!(b.configure(1, gunner(10, 20)));
            assert!(b.configure(2, unarmed()));
            assert!(b.configure_ballistics(1, gun, Ballistics::default()));
            if ground {
                let shot =
                    OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x: 3, y: 2 });
                assert_eq!(b.issue_player_orders(&[1], shot), 1);
            } else {
                b.attack(&[1], 2);
            }
            b.tick();
            assert_eq!(b.shots().len(), 1);
            assert_eq!(b.agents[0].order == Order::Idle, once);
            assert_eq!(b.bursting(0), !once);
            assert_eq!(b.agents[0].cooldown, 5);
            b.tick();
            assert_eq!(b.agents[0].cooldown, 4);
        }
    }
}

#[test]
fn burst_three_fires_on_delay_then_restores_rof() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    const ROF: u16 = 20;
    const D0: u8 = 3;
    const D1: u8 = 5;
    assert!(b.configure(1, gunner(10, ROF)));
    assert!(b.configure(2, unarmed()));
    let anim = *b"BURST3\0\0\0\0\0\0\0\0\0\0";
    assert!(b.configure_ballistics(
        1,
        instant_burst(3, [D0, D1, 0, 0, 0, 0, 0], anim),
        Ballistics::default(),
    ));
    let ti = ai(&b, 2);
    b.units[ti].hp = 500;
    b.attack(&[1], 2);

    b.tick();
    assert_eq!(b.shots().len(), 1);
    assert_eq!(b.shots()[0].anim, anim);
    assert_eq!(b.shots()[0].style, 0);
    let t0 = b.tick_count();
    let i = ai(&b, 1);
    assert!(b.bursting(i));
    assert_eq!(b.agents[i].cooldown, u16::from(D0));
    let hp1 = hp(&b, 2);

    for _ in 0..usize::from(D0) {
        b.tick();
    }
    assert_eq!(b.shots().len(), 1);
    assert_eq!(b.tick_count(), t0 + u32::from(D0));
    assert_eq!(b.shots()[0].anim, anim);
    assert_eq!(hp(&b, 2), hp1 - 10);
    assert!(b.bursting(ai(&b, 1)));
    assert_eq!(b.agents[ai(&b, 1)].cooldown, u16::from(D1));
    let t1 = b.tick_count();
    let hp2 = hp(&b, 2);

    for _ in 0..usize::from(D1) {
        b.tick();
    }
    assert_eq!(b.shots().len(), 1);
    assert_eq!(b.tick_count(), t1 + u32::from(D1));
    assert_eq!(b.shots()[0].anim, anim);
    assert_eq!(hp(&b, 2), hp2 - 10);
    assert!(!b.bursting(ai(&b, 1)));
    assert_eq!(b.agents[ai(&b, 1)].cooldown, ROF);
}

#[test]
fn missing_burst_delay_uses_the_scenario_sequence() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    assert!(b.configure(1, gunner(10, 15)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_ballistics(
        1,
        instant_burst(2, [0; 7], *b"RNDDLY\0\0\0\0\0\0\0\0\0\0"),
        Ballistics::default(),
    ));
    b.seed_scenario(3);
    let mut sequence = b.scenario_rng.clone();
    let expected = sequence.range(3..=5) as u16;
    b.attack(&[1], 2);
    b.tick();
    assert!((3..=5).contains(&expected));
    assert_eq!(b.agents[ai(&b, 1)].cooldown, expected);
    assert!(b.bursting(ai(&b, 1)));
    assert_eq!(b.scenario_rng, sequence);
}

#[test]
fn only_unspecified_gaps_and_full_reload_draw_during_long_volleys() {
    let mut b = Battle::new(
        4,
        1,
        vec![u(1, SIDE_PLAYER, KIND_TANK, 0, 0)],
        open_map(4, 1),
    );
    b.seed_scenario(3);
    let mut sequence = b.scenario_rng.clone();
    let weapon = arc_burst(10, [7, 0, 1, 2, 3, 4, 5]);
    assert!(b.configure_burst_tail(1, &[0, 8]));
    for gap in [7, 0, 1, 2, 3, 4, 5, 0, 8] {
        b.apply_burst_after_fire(0, 2, &weapon, 30);
        let expected = if gap == 0 {
            sequence.range(3..=5) as u16
        } else {
            gap
        };
        assert_eq!(b.agents[0].cooldown, expected);
        assert_eq!(b.scenario_rng, sequence);
    }
    b.apply_burst_after_fire(0, 2, &weapon, 30);
    assert_eq!(b.agents[0].cooldown, 30 + sequence.range(0..=2) as u16);
    assert_eq!(b.scenario_rng, sequence);
}

#[test]
fn alternating_sockets_move_both_arc_and_instant_flashes() {
    for mut weapon in [arc_burst(4, [1; 7]), instant_burst(4, [1; 7], [0; 16])] {
        let mut b = Battle::new(
            6,
            1,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
                u(2, SIDE_ENEMY, KIND_TANK, 4, 0),
            ],
            open_map(6, 1),
        );
        weapon.mount.flh = [190, 25, 120];
        if weapon.style == 1 {
            weapon.gravity = 6;
        }
        assert!(b.configure(1, gunner(1, 2)));
        assert!(b.configure(2, unarmed()));
        assert!(b.configure_ballistics(1, weapon, Ballistics::default()));
        b.attack(&[1], 2);
        let mut positions = Vec::new();
        for _ in 0..6 {
            b.tick();
            for shot in b.shots() {
                let [x, y, z] = shot.effect.projectile_position.unwrap();
                assert_eq!((x, z), (190, 120));
                positions.push((shot.tick, y));
                if weapon.style == 1 {
                    let [_, dy, _, _] = shot.effect.arc.unwrap();
                    assert!(dy * y < 0);
                }
            }
        }
        assert_eq!(positions, [(1, -25), (2, 25), (3, -25), (4, 25), (6, -25)]);
        assert_eq!(b.agents[ai(&b, 1)].ballistics[0].mount.flh, [190, 25, 120]);
    }
}

#[test]
fn retiring_muzzle_can_delay_the_next_round_at_its_socket() {
    for (image_lifetime, gap, skip) in [(0, 1, true), (0, 3, false), (4, 1, false), (4, 4, true)] {
        let mut b = Battle::new(
            6,
            1,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
                u(2, SIDE_ENEMY, KIND_TANK, 4, 0),
            ],
            open_map(6, 1),
        );
        let mut weapon = arc_burst(2, [gap; 7]);
        weapon.gravity = 6;
        weapon.mount.flh = [190, 25, 120];
        weapon.muzzle_id = 1;
        b.set_muzzle_timing(vec![vec![Some(image_lifetime)].into_boxed_slice()]);
        assert!(b.configure(1, gunner(1, 40)));
        assert!(b.configure(2, unarmed()));
        assert!(b.configure_ballistics(1, weapon, Ballistics::default()));
        b.attack(&[1], 2);
        b.tick();
        let id = b.shots()[0].effect.animation_id;
        assert_ne!(id, 0);
        assert_eq!(b.impact_age(id), (image_lifetime != 0).then_some(0));
        for _ in 0..gap {
            b.tick();
        }
        assert_eq!(b.shots().len(), 1);
        let launch = b.shots()[0].tick;
        assert_eq!(launch, 1 + u32::from(gap));
        assert_eq!(b.round_holds().len(), usize::from(skip));
        if skip {
            assert_eq!(b.round_holds()[0].launched, launch);
            assert_eq!(b.round_holds()[0].tick, launch);
        }
    }
}

#[test]
fn long_arc_volley_uses_each_gap_and_keeps_its_snapshot() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
        ],
        open_map(6, 1),
    );
    assert!(b.configure(1, gunner(5, 30)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_ballistics(1, arc_burst(10, [2; 7]), Ballistics::default()));
    assert!(b.configure_burst_tail(1, &[9, 7]));
    assert!(!b.configure_burst_tail(99, &[1]));
    let ti = ai(&b, 2);
    b.units[ti].hp = 500;
    b.attack(&[1], 2);
    let mut fired = Vec::new();
    for tick in 1..=31 {
        b.tick();
        if tick == 1 {
            assert_eq!(b.agents[ai(&b, 1)].burst.left, 9);
            // This replacement only applies to the next volley.
            assert!(b.configure_burst_tail(1, &[1, 1]));
        }
        for shot in b.shots() {
            assert_eq!(shot.style, 1);
            assert!(shot.flight > 0);
            fired.push(tick);
        }
    }
    assert_eq!(fired, [1, 3, 5, 7, 9, 11, 13, 15, 24, 31]);
    assert!(!b.bursting(ai(&b, 1)));
    assert_eq!(b.agents[ai(&b, 1)].cooldown, 30);
    assert!(b.configure_burst_tail(1, &[]));
    assert!(b.projectiles.burst_tails.is_empty());
}

#[test]
fn burst_counter_reaches_the_last_representable_gap_without_wrapping() {
    let mut b = Battle::new(
        2,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(2, 1),
    );
    let weapon = arc_burst(u8::MAX, [1; 7]);
    let mut tail = [1; 247];
    tail[246] = 19;
    assert!(b.configure_burst_tail(1, &tail));
    let i = ai(&b, 1);
    for shot in 1..=u8::MAX {
        b.apply_burst_after_fire(i, 2, &weapon, 40);
        let delay = match shot {
            254 => 19,
            255 => 40,
            _ => 1,
        };
        assert_eq!(b.agents[i].cooldown, delay);
        assert_eq!(b.agents[i].burst.left, u8::MAX - shot);
    }
}

#[test]
fn target_death_cancels_remaining_burst_and_applies_rof() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    const ROF: u16 = 18;
    assert!(b.configure(1, gunner(10, ROF)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_ballistics(
        1,
        instant_burst(4, [4, 4, 4, 0, 0, 0, 0], *b"CANCEL\0\0\0\0\0\0\0\0\0\0"),
        Ballistics::default(),
    ));
    let ti = ai(&b, 2);
    b.units[ti].hp = 500;
    b.attack(&[1], 2);
    b.tick();
    assert!(b.bursting(ai(&b, 1)));
    assert_eq!(b.agents[ai(&b, 1)].cooldown, 4);

    // Target dies while inter-shot delay remains — must not free-fire the rest.
    b.units[ti].hp = 0;
    b.tick();
    assert!(b.index_of(2).is_none());
    assert!(!b.bursting(ai(&b, 1)));
    assert_eq!(b.agents[ai(&b, 1)].cooldown, ROF);
    assert_eq!(b.shots().len(), 0);
}

#[test]
fn control_change_preserves_elapsed_reload_without_committing_a_second_salvo() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 2, 0),
        ],
        open_map(6, 1),
    );
    assert!(b.configure(1, gunner(10, 22)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.configure_ballistics(
        1,
        instant_burst(3, [6, 6, 0, 0, 0, 0, 0], [0; 16]),
        Ballistics::default()
    ));
    b.attack(&[1], 2);
    b.tick();
    let i = ai(&b, 1);
    assert!(b.bursting(i));
    let timer = b.agents[i].cooldown;
    assert!(timer > 0 && timer < 22);
    b.transfer_control(2, SIDE_ENEMY, None, 1, i);
    b.check_bursts_in(i..i + 1);
    assert!(!b.bursting(i));
    assert_eq!(b.agents[i].cooldown, timer);
    b.hunt_after_control(1);
    assert!(b.agents[i].hunting);
    assert_eq!(b.agents[i].scan.visit, b.tick_count() + 1);
}

#[test]
fn target_switch_cancels_remaining_burst_and_applies_rof() {
    let mut b = Battle::new(
        5,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
        ],
        open_map(5, 1),
    );
    const ROF: u16 = 22;
    assert!(b.configure(1, gunner(10, ROF)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.configure_ballistics(
        1,
        instant_burst(3, [6, 6, 0, 0, 0, 0, 0], *b"SWITCH\0\0\0\0\0\0\0\0\0\0"),
        Ballistics::default(),
    ));
    let t2 = ai(&b, 2);
    b.units[t2].hp = 500;
    let t3 = ai(&b, 3);
    b.units[t3].hp = 500;
    b.attack(&[1], 2);
    b.tick();
    assert!(b.bursting(ai(&b, 1)));
    assert_eq!(b.agents[ai(&b, 1)].burst.target, 2);

    // Retarget before the next burst shot.
    let i = ai(&b, 1);
    b.agents[i].order = Order::Attack { target: 3 };
    b.tick();
    assert!(!b.bursting(ai(&b, 1)));
    assert_eq!(b.agents[ai(&b, 1)].cooldown, ROF);
}

#[test]
fn launcher_regenerates_independently_of_live_ordnance() {
    // Both rounds deliver the same primary hit. The area round also
    // clips neighboring cells of the 3x2 structure from its actual
    // impact point. Neither receiver count nor spread affects reload.
    check_launcher_regeneration(0, 0);
    check_launcher_regeneration(256, 12);
}

fn check_launcher_regeneration(spread_256: u16, fringe_damage: i32) {
    let mut b = Battle::new(
        14,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 10, 1),
        ],
        open_map(14, 4),
    );
    assert!(b.reserve_structure(2, 3, 2));
    let mut gun = gunner(20, 5);
    gun.range_256 = 12 * 256;
    assert!(b.configure(1, gun));
    assert!(b.configure(2, unarmed()));
    let rules = super::RocketRules {
        count: 1,
        pause: 0,
        tilt: 60,
        initial: 430,
        final_pitch: 1024,
        turn: 65,
        altitude: 768,
        body: 256,
        lazy: true,
        regen: 40,
        alternate: true,
        raise: 0,
        release: 60,
        second_offset: [0; 3],
        strength: 50,
        ..Default::default()
    };
    let shot = Ballistics {
        style: 1,
        speed_256: 38,
        acceleration_q8: 102,
        spread_256,
        edge_1000: 250,
        launch_ticks: 60,
        rocket: Some(rules),
        ..Default::default()
    };
    assert!(b.configure_ballistics(1, Ballistics::default(), shot));
    assert_eq!(b.rocket_rack(1), Some((0, 1, true)));
    for _ in 0..40 {
        b.tick();
    }
    assert_eq!(b.rocket_rack(1), Some((1, 1, true)));
    assert!(b.configure_ballistics(1, shot, Ballistics::default()));
    assert_eq!(b.rocket_rack(1), Some((1, 1, true)));
    b.attack(&[1], 2);
    // The first eligible manager visit designates the target. The next
    // one starts the tilt, without spending the launcher's reload twice.
    for _ in 0..10 {
        b.tick();
        assert!(b.missile_samples().next().is_none());
        assert_eq!(b.rocket_rack(1), Some((1, 1, true)));
    }
    b.tick();
    let start = b.missile_samples().next().unwrap();
    let child = (0..b.units().len())
        .find(|&i| b.rocket_aircraft_at(i))
        .unwrap();
    let aircraft_id = b.units()[child].id;
    assert!(!b.rocket_is_high(child));
    assert!(b.agents[child].search.barred);
    assert_eq!(b.rocket_rack(1), Some((0, 1, true)));
    let health = hp(&b, 2);
    for _ in 0..30 {
        b.tick();
    }
    let tilt = b.missile_samples().next().unwrap();
    assert_eq!(start.position, tilt.position);
    assert!(start.velocity[2] < tilt.velocity[2]);
    b.order_stop(&[1]);
    let mut high = 0;
    for age in 31..=330 {
        b.tick();
        assert_eq!(b.rocket_rack(1), Some((usize::from(age >= 100), 1, true)));
        if !b.impacts().is_empty() {
            break;
        }
        assert!(b.shots().is_empty());
        let sample = b.missile_samples().next().unwrap();
        assert_eq!(sample.motor_age, (age as u32).checked_sub(60));
        assert_eq!(b.units()[child].id, aircraft_id);
        assert_eq!(b.rocket_is_high(child), age > 60);
        assert_eq!(b.agents[child].search.barred, age <= 60);
        high = high.max(sample.position[2]);
    }
    assert!(high >= 768);
    assert_eq!(b.impacts().len(), 1);
    let wounds = b.combat_wounds();
    assert!(wounds.iter().all(|w| w.0 == 2 && w.3 == 1));
    assert_eq!(wounds.iter().filter(|w| w.5 == 20).count(), 1);
    assert_eq!(
        wounds.iter().filter(|w| w.5 < 20).map(|w| w.5).sum::<i32>(),
        fringe_damage
    );
    assert_eq!(hp(&b, 2), health - 20 - fringe_damage);
    assert_eq!(b.rocket_rack(1), Some((1, 1, true)));
    assert!(b.missile_samples().next().is_none());
}

#[test]
fn rocket_lock_snapshots_the_ground_spot_and_keeps_redirected_aims() {
    let mut b = Battle::new(
        8,
        8,
        vec![u(1, SIDE_ENEMY, KIND_INFANTRY, 5, 4)],
        open_map(8, 8),
    );
    assert!(b.configure_locomotor(1, crate::battle::LocomotorKind::Chrono));
    let cell = (5, 4);
    let floor = b.ground_aim_point(5, 4);
    let aim = |b: &Battle| b.rocket_aim_point(Some(0), cell, ImpactCollision::None, false);
    assert!(b.set_unit_sub_cell(1, 2));
    let first = aim(&b);
    assert!(b.set_unit_sub_cell(1, 3));
    assert_eq!(first, [5 * 256 + 64, 4 * 256 - 64, floor[2]]);
    assert_eq!(aim(&b), [5 * 256 - 64, 4 * 256 + 64, floor[2]]);
    assert_eq!(
        b.rocket_aim_point(None, cell, ImpactCollision::None, false),
        floor
    );
    assert_eq!(
        b.rocket_aim_point(Some(0), (3, 4), ImpactCollision::Wall, false),
        b.ground_aim_point(3, 4)
    );
    assert_eq!(
        b.rocket_aim_point(Some(0), (6, 4), ImpactCollision::None, true),
        b.ground_aim_point(6, 4)
    );
    b.units[0].hp = 0;
    assert_eq!(aim(&b), floor);
}

#[test]
fn a_rocket_wins_the_workers_of_a_depot_after_its_launcher_is_gone() {
    let mut b = Battle::new(
        24,
        7,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 2, 2),
            u(2, SIDE_ENEMY, KIND_BASE, 18, 2),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 22, 5),
        ],
        open_map(24, 7),
    );
    b.set_campaign(true);
    b.sync_flight_ids(&mut 30);
    b.assign_mission_house(1, 5);
    b.set_worker(3, true);
    b.watch_worker_depot(2);
    assert!(b.configure(
        1,
        UnitSpec {
            range_256: 20 * 256,
            ..gunner(2000, 500)
        }
    ));
    assert!(b.configure(2, unarmed()));
    let rocket = RocketRules {
        strength: 50,
        count: 1,
        regen: 80,
        initial: 2048,
        final_pitch: 2048,
        turn: 130,
        altitude: 768,
        body: 128,
        raise: 1,
        ..Default::default()
    };
    let gun = Ballistics {
        style: 1,
        speed_256: 51,
        acceleration_q8: 256,
        rocket: Some(rocket),
        ..Default::default()
    };
    assert!(b.configure_ballistics(1, gun, Ballistics::default()));
    b.attack(&[1], 2);
    let mut launched = false;
    for _ in 0..400 {
        b.tick();
        if b.missile_samples().next().is_some() && !launched {
            launched = true;
            b.script_delete(SIDE_PLAYER, &[1]);
            assert!(b.index_of(1).is_none());
        }
        if b.index_of(2).is_none() {
            break;
        }
    }
    assert!(launched && b.index_of(2).is_none());
    b.free_crew(2, [3]);
    let i = b.index_of(3).unwrap();
    assert_eq!(b.units[i].side, SIDE_PLAYER);
    assert_eq!(b.mission_house(3), Some(5));
}

#[test]
fn rocket_interception_uses_aircraft_armor_and_stops_the_original_payload() {
    let run = |verse: i32| {
        let mut b = Battle::new(
            24,
            7,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 2, 2),
                u(2, SIDE_ENEMY, KIND_BASE, 18, 2),
                u(3, SIDE_ENEMY, KIND_BASE, 12, 4),
            ],
            open_map(24, 7),
        );
        b.set_campaign(true);
        let mut next = 30;
        b.sync_flight_ids(&mut next);
        assert!(b.configure(
            1,
            UnitSpec {
                range_256: 20 * 256,
                ..gunner(200, 500)
            }
        ));
        assert!(b.configure(2, unarmed()));
        let mut aa = UnitSpec {
            targets: TARGETS_AIR,
            range_256: 12 * 256,
            damage: 75,
            rof: 55,
            ..unarmed()
        };
        aa.verses[10] = verse;
        assert!(b.configure(3, aa));
        assert!(b.configure_ballistics(
            3,
            Ballistics {
                style: 2,
                turn: 80,
                speed_256: 255,
                arm: 2,
                spread_256: 76,
                edge_1000: 1000,
                mount: GunMount {
                    flh: [0, 0, 180],
                    ..Default::default()
                },
                ..Default::default()
            },
            Ballistics::default()
        ));
        let rocket = RocketRules {
            strength: 50,
            armor: 10,
            count: 1,
            regen: 80,
            release: 80,
            height_gated: true,
            initial: 2048,
            final_pitch: 2048,
            turn: 130,
            altitude: 768,
            body: 128,
            raise: 1,
            pause: 20,
            tilt: 100,
            ..Default::default()
        };
        assert!(b.configure_ballistics(
            1,
            Ballistics {
                style: 1,
                speed_256: 51,
                acceleration_q8: 256,
                spread_256: 384,
                edge_1000: 250,
                launch_ticks: 120,
                rocket: Some(rocket),
                ..Default::default()
            },
            Ballistics::default()
        ));
        for _ in 0..40 {
            b.tick();
        }
        let health = hp(&b, 2);
        b.attack(&[1], 2);
        for _ in 0..10 {
            b.tick();
            assert!(b.missile_samples().next().is_none());
        }
        b.tick();
        assert!(b.missile_samples().next().is_some());
        b.order_stop(&[1]);
        let mut payload = None;
        let mut acquired = false;
        let mut climbed = false;
        let mut history = Vec::new();
        for _ in 0..400 {
            b.tick();
            history.push(b.save_stamp());
            if let Some(i) = b.index_of(30) {
                assert!(b.rocket_aircraft_at(i));
                if !b.rocket_is_high(i) && !acquired {
                    climbed = true;
                }
            }
            for shot in b.shots().iter().filter(|s| s.from == 3) {
                assert_eq!(shot.to, 30);
                assert!(shot.effect.target_air_height >= crate::battle::AIR_TARGET_HEIGHT);
                acquired = true;
            }
            for hit in b.impacts().iter().filter(|s| s.from == 1) {
                assert!(payload.replace(*hit).is_none());
            }
        }
        b.sync_flight_ids(&mut next);
        assert_eq!(next, 31);
        assert!(climbed);
        assert!(b.index_of(30).is_none());
        assert!(b.missile_samples().next().is_none());
        let hit = payload.expect("one payload detonation");
        if verse == 0 {
            assert_eq!(hit.to, 2);
            assert!(hp(&b, 2) < health);
        } else {
            assert!(acquired);
            assert_eq!(hit.to, 0);
            assert!(hit.tx < 18);
            assert!(hit.effect.target_air_height > 0);
            assert_eq!(hp(&b, 2), health);
        }
        history
    };
    let intercepted = run(1000);
    assert_eq!(intercepted, run(1000));
    assert_ne!(intercepted, run(0));
}

#[test]
fn campaign_defense_needs_an_owner_hostility_power_reach_and_a_lethal_intercept() {
    use crate::battle::Special;

    // The defended building and the battery share a display side but
    // have distinct owners. Only the battery's declaration controls fire.
    let run = |owner: Option<u32>, friendly: bool, balance: i32, range: i32, damage: i32| {
        let mut b = Battle::new(
            24,
            7,
            vec![
                u(1, SIDE_ENEMY, KIND_TANK, 2, 2),
                u(2, SIDE_ALLY, KIND_BASE, 18, 2),
                u(3, SIDE_ALLY, KIND_BASE, 12, 4),
            ],
            open_map(24, 7),
        );
        b.set_campaign(true);
        b.configure_mission_houses(Some(0), [(1, 3)]);
        b.assign_mission_house(1, 1);
        b.assign_mission_house(2, 2);
        if let Some(slot) = owner {
            b.assign_mission_house(3, slot);
        }
        if friendly {
            b.set_house_alliance(3, 1, true);
        }
        b.begin_house_grid();
        b.add_house_power(2, 200);
        b.add_house_power(3, balance);
        b.set_passive_search(27, Some(5));
        let mut next = 30;
        b.sync_flight_ids(&mut next);
        assert!(b.configure(
            1,
            UnitSpec {
                range_256: 20 * 256,
                ..gunner(200, 500)
            }
        ));
        assert!(b.configure_guard(1, 0, true));
        assert!(b.configure(2, unarmed()));
        assert!(b.configure(
            3,
            UnitSpec {
                targets: TARGETS_AIR,
                range_256: range * 256,
                damage,
                rof: 55,
                verses: [1000; 11],
                ..unarmed()
            }
        ));
        assert!(b.configure_special(
            3,
            Special {
                powered: true,
                ..Special::default()
            }
        ));
        assert!(b.configure_ballistics(
            3,
            Ballistics {
                style: 2,
                turn: 80,
                speed_256: 255,
                arm: 2,
                spread_256: 76,
                edge_1000: 1000,
                mount: GunMount {
                    flh: [0, 0, 180],
                    ..Default::default()
                },
                ..Default::default()
            },
            Ballistics::default()
        ));
        assert!(b.configure_ballistics(
            1,
            Ballistics {
                style: 1,
                speed_256: 51,
                acceleration_q8: 256,
                spread_256: 384,
                edge_1000: 250,
                launch_ticks: 120,
                rocket: Some(RocketRules {
                    strength: 75,
                    armor: 10,
                    count: 1,
                    regen: 80,
                    release: 80,
                    initial: 2048,
                    final_pitch: 2048,
                    turn: 130,
                    altitude: 768,
                    body: 128,
                    raise: 1,
                    pause: 20,
                    tilt: 100,
                    ..Default::default()
                }),
                ..Default::default()
            },
            Ballistics::default()
        ));
        for _ in 0..40 {
            b.tick();
        }
        let health = hp(&b, 2);
        b.script_attack(SIDE_ENEMY, &[1], 2);
        for _ in 0..10 {
            b.tick();
            assert!(b.missile_samples().next().is_none());
        }
        b.tick();
        assert!(b.missile_samples().next().is_some());
        b.script_stop(SIDE_ENEMY, &[1]);
        let mut launched = false;
        let mut hit = false;
        for _ in 0..400 {
            b.tick();
            launched |= b.shots().iter().any(|s| s.from == 3 && s.to == 30);
            hit |= b
                .combat_wounds()
                .iter()
                .any(|w| w.0 == 30 && w.3 == 3 && w.5 > 0);
            if let Some(payload) = b.impacts().iter().find(|s| s.from == 1) {
                assert_eq!(payload.to == 2, hp(&b, 2) < health);
                return (launched, hit, payload.to == 2);
            }
        }
        panic!("missing payload detonation");
    };
    assert_eq!(run(Some(3), false, 0, 12, 75), (true, true, false));
    assert_eq!(run(Some(3), false, 0, 12, 1), (true, true, true));
    assert_eq!(run(Some(3), true, 0, 12, 75), (false, false, true));
    assert_eq!(run(None, false, 0, 12, 75), (false, false, true));
    assert_eq!(run(Some(3), false, -1, 12, 75), (false, false, true));
    assert_eq!(run(Some(3), false, 0, 1, 75), (false, false, true));
}

#[test]
fn missile_pod_prep_plus_flight_hits_after_94_ticks() {
    // Type=Pod Speed=32, distance 8, Pause+Tilt 20+10 → 64 travel + 30 prep = 94.
    // Damage 200 × 50% verses → 100 HP.
    let mut b = Battle::new(
        10,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 8, 0),
        ],
        open_map(10, 1),
    );
    let mut verses = [1000; 11];
    verses[0] = 500;
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 400,
            targets: TARGETS_GROUND,
            range_256: 10 * 256,
            damage: 200,
            rof: 40,
            speed: 0,
            armor: 0,
            verses,
            secondary: None,
        },
    ));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_ballistics(
        1,
        Ballistics {
            arm: 0,
            turn: 0,
            gravity: 0,
            instant: Default::default(),
            mount: Default::default(),
            laser_id: 0,
            impact_id: 0,
            style: 1,
            speed_256: 32,
            spread_256: 0,
            edge_1000: 1000,
            affects_allies: false,
            anim: *b"POD\0\0\0\0\0\0\0\0\0\0\0\0\0",
            burst: 1,
            burst_delays: [0; 7],
            minimum_256: 0,
            launch_ticks: 30,
            acceleration_q8: 0,
            beam: None,
            ..Default::default()
        },
        Ballistics::default(),
    ));
    let ti = ai(&b, 2);
    b.units[ti].hp = 500;
    let hp0 = hp(&b, 2);
    b.attack(&[1], 2);
    b.tick();
    assert_eq!(b.shots().len(), 1);
    assert_eq!(b.shots()[0].style, 1);
    assert_eq!(b.shots()[0].flight, 94);
    assert_eq!(b.impacts().len(), 0);
    assert_eq!(hp(&b, 2), hp0);
    for _ in 0..93 {
        b.tick();
        assert_eq!(hp(&b, 2), hp0, "must not detonate before due tick");
    }
    b.tick();
    assert_eq!(hp(&b, 2), hp0 - 100);
    assert_eq!(b.impacts().len(), 1);
    assert_eq!(b.impacts()[0].flight, 94);
}

#[test]
fn long_flight_preserves_travel_and_preparation() {
    assert_eq!(flight_ticks(32 * 400, 32, 1, 0), 401);
    assert_eq!(flight_ticks(32 * 400, 32, 0, 0), 400);
    assert_eq!(flight_ticks(32 * 400, 32, 2400, 0), 2800);
    assert_eq!(flight_ticks(8 * 256, 32, 30, 0), 94);
}

#[test]
fn missile_zero_accel_synthetic_speed81_flight56() {
    // Speed=32 → speed_256=floor(32*256/100)=81; accel 0 → immediate cap.
    assert_eq!(flight_ticks(8 * 256, 81, 30, 0), 56);
    assert_eq!(missile_travel_q8(26, 81, 0), u64::from(26u32 * 81 * 256));
    assert!(missile_travel_q8(25, 81, 0) < u64::from(8u32 * 256 * 256));
    assert!(missile_travel_q8(26, 81, 0) >= u64::from(8u32 * 256 * 256));
}

#[test]
fn missile_accel_one_rules_unit_flight94() {
    // Acceleration=1 → acceleration_q8=round(1*256)=256; travel 64 + prep 30 = 94.
    assert_eq!(flight_ticks(8 * 256, 81, 30, 256), 94);
    let need = u64::from(8u32 * 256).saturating_mul(256);
    assert!(missile_travel_q8(63, 81, 256) < need);
    assert!(missile_travel_q8(64, 81, 256) >= need);
}

#[test]
fn missile_slow_accel_needs_more_travel_than_zero_accel() {
    // Tiny ramp stays below the zero-accel ceil path for the same cap.
    let zero = flight_ticks(8 * 256, 81, 30, 0);
    let slow = flight_ticks(8 * 256, 81, 30, 1);
    assert!(slow > zero);
    let expected = u64::from(8u32 * 256 * 256);
    assert!(missile_travel_q8(u64::from(slow - 30), 81, 1) >= expected);
    assert!(missile_travel_q8(u64::from(slow - 31), 81, 1) < expected);
}

#[test]
fn missile_accel_boundary_zero_dist_and_launch_only() {
    assert_eq!(flight_ticks(0, 81, 30, 256), 31); // prep + MIN_FLIGHT
    assert_eq!(flight_ticks(0, 81, 0, 0), 1);
    assert_eq!(accel_travel_ticks(0, 81, 256, 100), 1);
    assert_eq!(flight_ticks(8 * 256, 81, 0, 256), 64);
    assert_eq!(flight_ticks(210 * 256, 1, 0, u16::MAX), 53_760);
    assert_eq!(flight_ticks(210 * 256, 1, 0, 0), 53_760);
    assert_eq!(flight_ticks(300 * 256, 1, 0, u16::MAX), u16::MAX);
    assert_eq!(flight_ticks(300 * 256, 1, 0, 0), u16::MAX);
    assert_eq!(flight_ticks(1, 1, u16::MAX, 1), u16::MAX);
}

#[test]
fn missile_accel_max_values_no_overflow() {
    let far = u32::from(u16::MAX).saturating_mul(256);
    let ticks = flight_ticks(far, u16::MAX, 0, 0);
    assert_eq!(ticks, 256);
    assert_eq!(flight_ticks(u32::MAX, u16::MAX, 0, 0), u16::MAX);
    let missile = flight_ticks(far, u16::MAX, 1, u16::MAX);
    let need = u64::from(far) * 256;
    assert!(missile_travel_q8(u64::from(missile - 1), u16::MAX, u16::MAX) >= need);
    assert!(missile_travel_q8(u64::from(missile - 2), u16::MAX, u16::MAX) < need);
    // Saturating Q8 sum must not panic and must be finite.
    let q8 = missile_travel_q8(1800, u16::MAX, u16::MAX);
    assert!(q8 > 0);
    assert_eq!(q8, missile_travel_q8(1800, u16::MAX, u16::MAX));
    // Cap reached on first tick when accel ≥ speed_256·256.
    assert_eq!(missile_travel_q8(1, 1, u16::MAX), 256);
    assert_eq!(missile_travel_q8(3, 1, u16::MAX), 768);
}

#[test]
fn idle_order_cancels_burst_without_extra_damage() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    const ROF: u16 = 12;
    assert!(b.configure(1, gunner(10, ROF)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_ballistics(
        1,
        instant_burst(3, [5, 5, 0, 0, 0, 0, 0], *b"IDLEOK\0\0\0\0\0\0\0\0\0\0"),
        Ballistics::default(),
    ));
    let ti = ai(&b, 2);
    b.units[ti].hp = 500;
    b.attack(&[1], 2);
    b.tick();
    let after_first = hp(&b, 2);
    assert!(b.bursting(ai(&b, 1)));

    let i = ai(&b, 1);
    b.agents[i].order = Order::Idle;
    b.tick();
    assert!(!b.bursting(ai(&b, 1)));
    assert_eq!(b.agents[ai(&b, 1)].cooldown, ROF);
    assert_eq!(hp(&b, 2), after_first);
    assert!(b.shots().is_empty());
}

fn splash_spec(damage: i32, targets: u8) -> UnitSpec {
    UnitSpec {
        max_hp: 400,
        targets,
        range_256: 6 * 256,
        damage,
        rof: 20,
        speed: 0,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    }
}

fn splash_ballistics(spread_256: u16) -> Ballistics {
    Ballistics {
        arm: 0,
        turn: 0,
        gravity: 0,
        instant: Default::default(),
        mount: Default::default(),
        laser_id: 0,
        impact_id: 0,
        style: 0,
        speed_256: 0,
        spread_256,
        edge_1000: 1000,
        affects_allies: false,
        anim: *b"SPLASH\0\0\0\0\0\0\0\0\0\0",
        burst: 1,
        burst_delays: [0; 7],
        minimum_256: 0,
        launch_ticks: 0,
        acceleration_q8: 0,
        beam: None,
        ..Default::default()
    }
}

#[test]
fn wave_contacts_the_cell_below_a_hovering_hull_without_a_radial_blast() {
    use crate::battle::LocomotorKind;
    for (height, spread, ambient, verse) in [
        (false, 26, 10, 800),
        (true, 26, 10, 1000),
        (true, 0, 15, 800),
        (true, 512, 10, 1000),
        (true, 26, 0, 1000),
    ] {
        let mut b = Battle::new(
            7,
            5,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 5, 1),
                u(2, SIDE_ENEMY, KIND_TANK, 1, 3),
                u(3, SIDE_ENEMY, KIND_TANK, 1, 4),
            ],
            open_map(7, 5),
        );
        b.set_campaign(true);
        for id in 1..=3 {
            b.configure(id, unarmed());
        }
        if height {
            b.set_hover_suspension(120 << 16, (2 << 16) / 5, 36 << 32, 6);
            assert!(b.configure_locomotor(2, LocomotorKind::Hover));
            for _ in 0..32 {
                b.tick();
            }
            assert!(b.hover_clearances().next().unwrap().1 > 26);
        }
        let mut gun = gunner(4, 120);
        gun.verses = [verse; 11];
        b.configure(1, gun);
        let pulse = Ballistics {
            sonic_damage: Some(ambient),
            ..splash_ballistics(spread)
        };
        b.configure_ballistics(1, pulse, Ballistics::default());
        let (initial, other) = (hp(&b, 2), hp(&b, 3));
        b.attack(&[1], 2);
        let mut seen = false;
        let mut hits = 0;
        for _ in 0..48 {
            let before = hp(&b, 2);
            b.tick();
            seen |= b.sonic_waves().next().is_some();
            if hp(&b, 2) < before {
                hits += 1;
                assert_eq!(before - hp(&b, 2), ambient * verse / 1000);
            }
        }
        assert!(seen);
        assert_eq!(hits, if ambient == 0 { 0 } else { 5 });
        assert_eq!(hp(&b, 2), initial - 5 * ambient * verse / 1000);
        assert_eq!(hp(&b, 3), other);
    }
}

#[test]
fn type_immunity_follows_campaign_house_and_live_control_for_direct_and_area_hits() {
    use crate::battle::{Special, UnitAbilityBind};

    let mut b = Battle::new(
        5,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_PLAYER, KIND_TANK, 2, 0),
            u(3, SIDE_ENEMY, KIND_TANK, 4, 0),
        ],
        open_map(5, 1),
    );
    b.set_campaign(true);
    b.configure_mission_houses(Some(4), [(4, 5), (5, 4)]);
    b.assign_mission_house(1, 4);
    b.assign_mission_house(2, 5);
    b.assign_mission_house(3, 7);
    for id in [1, 2] {
        assert!(b.configure(id, unarmed()));
        assert!(b.configure_abilities(
            id,
            UnitAbilityBind {
                type_key: 1,
                type_immune: true,
                ..Default::default()
            }
        ));
    }
    let hit = |b: &mut Battle, spread_256| {
        let before = hp(b, 2);
        b.detonate_flight(Flight {
            from_id: 1,
            to_id: 2,
            aim_x: 2,
            firer_side: SIDE_PLAYER,
            targets: TARGETS_GROUND,
            damage: 10,
            verses: [1000; 11],
            affects_allies: true,
            spread_256,
            edge_1000: 1000,
            ..Default::default()
        });
        before - hp(b, 2)
    };
    // Two allied houses on one tactical side still damage each other.
    assert_eq!(hit(&mut b, 0), 10);
    assert_eq!(hit(&mut b, 128), 10);
    b.assign_mission_house(2, 4);
    assert_eq!(hit(&mut b, 0), 0);
    assert_eq!(hit(&mut b, 128), 0);
    let repair = Flight {
        from_id: 1,
        to_id: 2,
        firer_side: SIDE_PLAYER,
        affects_allies: true,
        targets: TARGETS_GROUND,
        damage: -10,
        ..Default::default()
    };
    assert!(b.splash_eligible(&repair, ai(&b, 2), false));

    assert!(b.configure(3, gunner(1, 12)));
    assert!(b.configure_special(
        3,
        Special {
            capacity: 1,
            ..Default::default()
        }
    ));
    assert!(b.control_fire(ai(&b, 3), ai(&b, 2)));
    assert_eq!(b.mission_house(2), Some(7));
    assert_eq!(hit(&mut b, 0), 10);
    b.detach_scenario_control(&[3]);
    assert_eq!(b.mission_house(2), Some(4));
    assert_eq!(hit(&mut b, 128), 0);
}

#[test]
fn wave_immunity_checks_the_receivers_type_and_owner_without_stopping_the_wave() {
    use crate::battle::UnitAbilityBind;

    for (owner, type_key, immune, affects_allies, loss) in [
        (SIDE_PLAYER, 1, true, true, 0),
        (SIDE_PLAYER, 1, false, true, 150),
        (SIDE_PLAYER, 2, true, true, 150),
        (SIDE_ALLY, 1, true, true, 150),
        (SIDE_ENEMY, 1, true, true, 150),
        (SIDE_PLAYER, 2, false, false, 0),
    ] {
        let mut b = Battle::new(
            7,
            5,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 5, 1),
                Unit {
                    hp: 500,
                    ..u(2, owner, KIND_TANK, 3, 2)
                },
                Unit {
                    hp: 500,
                    ..u(3, SIDE_ENEMY, KIND_TANK, 1, 3)
                },
            ],
            open_map(7, 5),
        );
        b.configure(1, gunner(4, 120));
        b.configure(2, unarmed());
        b.configure(3, unarmed());
        assert!(b.configure_abilities(
            1,
            UnitAbilityBind {
                type_key: 1,
                type_immune: true,
                ..Default::default()
            }
        ));
        assert!(b.configure_abilities(
            2,
            UnitAbilityBind {
                type_key,
                type_immune: immune,
                ..Default::default()
            }
        ));
        let pulse = Ballistics {
            sonic_damage: Some(10),
            gravity: 6,
            affects_allies,
            ..splash_ballistics(26)
        };
        b.configure_ballistics(1, pulse, Ballistics::default());
        b.attack(&[1], 3);
        for _ in 0..48 {
            b.tick();
        }
        assert_eq!(
            500 - hp(&b, 2),
            loss,
            "owner={owner} type={type_key} immune={immune}"
        );
        assert_eq!(500 - hp(&b, 3), 50);
    }
}

#[test]
fn sonic_cell_order_sweeps_each_crossed_foundation_cell_on_every_visit() {
    use crate::orders::{OrderFocus, OrderKind, OrderSpec};
    let mut b = Battle::new(
        7,
        7,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            Unit {
                hp: 500,
                ..u(2, SIDE_ENEMY, KIND_BASE, 1, 1)
            },
        ],
        open_map(7, 7),
    );
    assert!(b.reserve_structure(2, 3, 3));
    let mut gun = gunner(4, 120);
    gun.range_256 = 6 * 256;
    assert!(b.configure(1, gun));
    assert!(b.configure(2, unarmed()));
    let pulse = Ballistics {
        sonic_damage: Some(10),
        gravity: 6,
        ..splash_ballistics(26)
    };
    assert!(b.configure_ballistics(1, pulse, Ballistics::default()));
    let order = OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x: 4, y: 4 });
    assert_eq!(b.issue_player_orders(&[1], order), 1);
    let before = hp(&b, 2);
    let mut visits = [0; 4];
    for _ in 0..32 {
        let previous = hp(&b, 2);
        b.tick();
        if let Some((source, target, span)) = b.sonic_waves().next() {
            assert_eq!((source, target), (1, 0));
            assert_eq!(span.target, [4 * 256, 4 * 256, 0]);
        }
        let loss = previous - hp(&b, 2);
        assert_eq!(loss % 10, 0);
        visits[(loss / 10) as usize] += 1;
    }
    // The diagonal enters the three occupied cells at phases 3, 8
    // and 13. The last damaging visit repeats the full segment.
    assert_eq!(&visits[1..], &[5, 5, 10]);
    assert_eq!(before - hp(&b, 2), 450);
    assert!(b.sonic_waves().next().is_none());
}

#[test]
fn sonic_cell_order_uses_water_rules_and_releases_on_a_different_cell_or_stop() {
    use crate::battle::NavalProfile;
    for stop in [false, true] {
        let mut b = Battle::new(
            7,
            3,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
                u(2, SIDE_ENEMY, KIND_TANK, 4, 0),
            ],
            open_map(7, 3),
        );
        let mut water = vec![true; 21];
        water[6] = false;
        b.set_surfaces(water, vec![false; 21]);
        assert!(b.configure_naval(
            1,
            NavalProfile {
                land: 1,
                sea: 5,
                ..Default::default()
            }
        ));
        assert!(b.configure(1, gunner(4, 120)));
        assert!(b.configure(2, unarmed()));
        let pulse = Ballistics {
            sonic_damage: Some(10),
            ..splash_ballistics(26)
        };
        assert!(b.configure_ballistics(1, pulse, Ballistics::default()));
        assert_eq!(b.ground_attack_reach(&[1], 6, 0), None);
        assert!(b.order_ground_one(1, 5, 0));
        let before = hp(&b, 2);
        for _ in 0..6 {
            b.tick();
        }
        assert_eq!(b.sonic_waves().next().unwrap().2.target, [5 * 256, 0, 0]);
        if stop {
            b.order_stop(&[1]);
        } else {
            assert!(b.order_ground_one(1, 4, 1));
        }
        for _ in 0..20 {
            b.tick();
        }
        assert!(b.sonic_waves().next().is_none());
        assert_eq!(hp(&b, 2), before);
    }
}

fn high_bridge_firing_range() -> Battle {
    let mut b = Battle::new(
        8,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 2),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 7, 4),
        ],
        open_map(8, 5),
    );
    b.set_campaign(true);
    let mut grid = crate::map::terrain::Grid::default();
    grid.resize(8, 5);
    for y in 0..5 {
        for x in [0, 1, 2, 6, 7] {
            grid.get_mut(x, y).unwrap().z = 4;
        }
    }
    assert!(b.bind_terrain(grid));
    b.field_seed_bridges(&[(3, 2, 24, 0), (4, 2, 24, 0), (5, 2, 24, 0)], 1500);
    b.configure_bridge_damage(true, 1);
    assert!(b.configure(1, gunner(90, 12)));
    assert!(b.configure(2, unarmed()));
    b
}

#[test]
fn high_bridge_roof_blocks_direct_fire_until_the_infantry_leaves_cover() {
    check_underpass_fire(false);
    check_underpass_fire(true);
}

fn check_underpass_fire(sentry: bool) {
    use crate::map::terrain::{BridgeDeck, Grid, LandKind};
    let mut b = Battle::new(
        9,
        9,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 4, 5),
            u(2, SIDE_ENEMY, KIND_TANK, 4, 4),
        ],
        open_map(9, 9),
    );
    b.set_campaign(true);
    let mut grid = Grid::default();
    grid.resize(9, 9);
    for y in 0..9 {
        for x in 3..=5 {
            assert!(grid.set_bridge(x, y, BridgeDeck::High, 4, Some(LandKind::Road)));
        }
    }
    assert!(b.bind_terrain(grid));
    assert!(b.configure(1, gunner(15, 25)));
    assert!(b.configure_locomotor(1, crate::battle::LocomotorKind::Foot));
    assert!(b.configure_motion(1, 100));
    b.seed_infantry_spots(&[(1, 2)]);
    assert!(b.configure(2, unarmed()));
    let gun = Ballistics {
        subject_to_cliffs: true,
        ..instant_burst(1, [0; 7], [0; 16])
    };
    assert!(b.configure_ballistics(1, gun, Ballistics::default()));
    assert!(b.has_clear_shot(0, 1, gun));
    assert!(b.set_unit_on_bridge(2, true));
    assert!(!b.has_clear_shot(0, 1, gun));
    assert!(!b.clear_from(0, [4 * 256, 4 * 256, 0], false, 1, gun));
    assert!(!b.clear_to_cell([4 * 256, 5 * 256, 0], false, (4, 4), gun));
    assert!(b.clear_from(0, [4 * 256, 5 * 256, 0], true, 1, gun));
    assert!(b.has_clear_shot(0, 1, Ballistics::default()));
    let before = hp(&b, 2);
    if sentry {
        b.scenario_ground_guard(1, 12);
        b.set_passive_search(27, None);
    } else {
        assert_eq!(b.order_attack(&[1], 2, false), 1);
    }
    for _ in 0..150 {
        b.tick();
        if hp(&b, 2) < before {
            break;
        }
    }
    assert!(hp(&b, 2) < before, "{:?}", b.units[0]);
    assert!(!(3..=5).contains(&b.units[0].x));
}

#[test]
fn high_bridge_cell_orders_land_direct_and_arcing_hits_on_the_deck() {
    for gun in [
        instant_burst(1, [0; 7], [0; 16]),
        Ballistics {
            gravity: 6,
            ..arc_burst(1, [0; 7])
        },
    ] {
        let mut b = high_bridge_firing_range();
        assert!(b.configure_ballistics(1, gun, Ballistics::default()));
        assert!(b.configure_impact(
            1,
            0,
            ImpactProfile {
                wall: true,
                ..Default::default()
            }
        ));
        assert!(b.order_ground_one(1, 4, 2));
        for _ in 0..120 {
            b.tick();
            if !b.field_bridge_overlay(4, 2).unwrap().2 {
                break;
            }
        }
        assert!(!b.field_bridge_overlay(4, 2).unwrap().2);
        assert_eq!(b.cell_aim_point(4, 2)[2], 0);
    }
}

#[test]
fn high_bridge_power_hits_respect_map_and_warhead_then_crack_and_collapse() {
    use crate::combat::debris::Blast;
    let mut b = high_bridge_firing_range();
    let strike = |b: &mut Battle, wall| {
        b.detonate_power(
            SIDE_PLAYER,
            0,
            (4, 2),
            Blast {
                damage: 250,
                wall,
                ..Default::default()
            },
            Default::default(),
        );
    };
    assert_eq!(b.cell_aim_point(4, 2)[2], 416);
    assert_eq!(b.ground_aim_point(4, 2)[2], 0);
    b.configure_bridge_damage(false, 1);
    strike(&mut b, true);
    b.configure_bridge_damage(true, 1);
    strike(&mut b, false);
    strike(&mut b, true);
    assert!(b.field_bridge_overlay(4, 2).unwrap().2);
    strike(&mut b, true);
    assert!(!b.field_bridge_overlay(4, 2).unwrap().2);
}

#[test]
fn sonic_cell_order_uses_deck_height_for_reach_and_emitter_height_for_damage() {
    use crate::map::terrain::{BridgeDeck, Grid, LandKind};
    let mut b = Battle::new(
        7,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 2, 0),
        ],
        open_map(7, 1),
    );
    let mut grid = Grid::default();
    grid.resize(7, 1);
    for cell in grid.cells_mut() {
        cell.z = 2;
    }
    for x in [2, 4, 5] {
        assert!(grid.set_bridge(x, 0, BridgeDeck::High, 4, Some(LandKind::Road)));
    }
    assert!(b.bind_terrain(grid));
    assert!(b.configure(1, gunner(4, 120)));
    assert!(b.configure(2, unarmed()));
    let pulse = Ballistics {
        sonic_damage: Some(10),
        ..splash_ballistics(26)
    };
    assert!(b.configure_ballistics(1, pulse, Ballistics::default()));
    assert_eq!(b.ground_attack_reach(&[1], 5, 0), Some(false));
    assert_eq!(b.ground_attack_reach(&[1], 4, 0), Some(true));
    assert!(b.order_ground_one(1, 4, 0));
    let before = hp(&b, 2);
    b.tick();
    let span = b.sonic_waves().next().unwrap().2;
    assert_eq!(span.origin[2], 2 * 104);
    assert_eq!(span.target[2], 6 * 104);
    for _ in 0..20 {
        b.tick();
    }
    assert!(hp(&b, 2) < before);
}

#[test]
fn wave_and_level_round_share_visits_across_gravity_settings() {
    for (gravity, skipped_visit) in [(3, 16), (6, 12), (12, 8)] {
        let mut b = Battle::new(
            7,
            5,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 5, 1),
                Unit {
                    hp: 500,
                    ..u(2, SIDE_ENEMY, KIND_TANK, 3, 2)
                },
                Unit {
                    hp: 500,
                    ..u(3, SIDE_ENEMY, KIND_TANK, 1, 3)
                },
            ],
            open_map(7, 5),
        );
        b.configure(1, gunner(4, 120));
        b.configure(2, unarmed());
        b.configure(3, unarmed());
        let pulse = Ballistics {
            sonic_damage: Some(10),
            gravity,
            ..splash_ballistics(26)
        };
        b.configure_ballistics(1, pulse, Ballistics::default());
        b.attack(&[1], 3);
        let mut visit = 0;
        let initial = (hp(&b, 2), hp(&b, 3));
        for _ in 0..48 {
            let before = (hp(&b, 2), hp(&b, 3));
            b.tick();
            if visit == 0 && b.sonic_waves().next().is_none() {
                continue;
            }
            visit += 1;
            let crossed = visit >= 7 && visit != skipped_visit;
            assert_eq!(
                before.0 - hp(&b, 2),
                if crossed { 10 } else { 0 },
                "g={gravity} step={visit}"
            );
            assert_eq!(before.1 - hp(&b, 3), if visit >= 18 { 10 } else { 0 });
            if b.sonic_waves().next().is_none() {
                break;
            }
        }
        assert_eq!(visit, 22);
        assert_eq!(initial.0 - hp(&b, 2), 150);
        assert_eq!(initial.1 - hp(&b, 3), 50);
    }
}

#[test]
fn wave_stops_advancing_when_the_firer_retargets() {
    let mut b = Battle::new(
        6,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 5, 1),
            u(3, SIDE_ENEMY, KIND_TANK, 1, 5),
        ],
        open_map(6, 6),
    );
    b.configure(1, gunner(4, 120));
    b.configure(2, unarmed());
    b.configure(3, unarmed());
    let pulse = Ballistics {
        sonic_damage: Some(10),
        ..splash_ballistics(26)
    };
    b.configure_ballistics(1, pulse, Ballistics::default());
    let initial = hp(&b, 2);
    b.attack(&[1], 2);
    for _ in 0..8 {
        b.tick();
    }
    let front = b.sonic_waves().next().unwrap().2.front;
    b.attack(&[1], 3);
    b.tick();
    assert_eq!(b.sonic_waves().next().unwrap().2.front, front + 1);
    b.tick();
    assert!(b.sonic_waves().next().is_none());
    for _ in 0..24 {
        b.tick();
    }
    assert!(b.sonic_waves().next().is_none());
    assert_eq!(hp(&b, 2), initial);
}

#[test]
fn wave_reaches_intervening_hulls_before_its_target_without_direct_damage() {
    let mut b = Battle::new(
        7,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 0),
            u(3, SIDE_ENEMY, KIND_TANK, 4, 0),
            u(4, SIDE_ENEMY, KIND_TANK, 6, 0),
        ],
        open_map(7, 1),
    );
    b.configure(1, gunner(4, 120));
    for id in 2..=4 {
        b.configure(id, unarmed());
    }
    let pulse = Ballistics {
        sonic_damage: Some(10),
        silent_fire: true,
        ..splash_ballistics(26)
    };
    b.configure_ballistics(1, pulse, Ballistics::default());
    let initial = hp(&b, 3);
    b.attack(&[1], 3);
    for _ in 0..7 {
        b.tick();
    }
    assert_eq!(hp(&b, 3), initial);
    assert!(hp(&b, 2) < initial);
    assert_eq!(b.sonic_waves().count(), 1);
    for _ in 0..20 {
        b.tick();
    }
    assert!(hp(&b, 3) < initial);
    assert_eq!(hp(&b, 4), initial);
    assert_eq!(b.sonic_waves().count(), 0);
}

#[test]
fn simultaneous_underwater_wounds_all_trigger_surface() {
    let units = (1..=80)
        .map(|id| u(id, SIDE_PLAYER, KIND_TANK, id as i32, 0))
        .collect();
    let mut b = Battle::new(81, 1, units, open_map(81, 1));
    for id in 1..=80 {
        let profile = super::super::NavalProfile {
            underwater: true,
            cloaking_speed: 1,
            cloak_delay: 18,
            ..Default::default()
        };
        assert!(b.configure_naval(id, profile));
        b.projectiles
            .wounds
            .push((id, SIDE_PLAYER, KIND_TANK, 0, SIDE_ENEMY, 5));
    }
    b.tick_dives();
    assert!((1..=80).all(|id| !b.is_submerged(id)));
}

#[test]
fn arcs_enter_a_live_foundation_from_the_side_only_below_two_levels() {
    let mut b = Battle::new(
        12,
        9,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 3),
            u(2, SIDE_ENEMY, KIND_BASE, 4, 2),
        ],
        open_map(12, 9),
    );
    assert!(b.reserve_structure(2, 5, 3));
    assert_eq!(arc::solve(1002, 128, -100, 6).1, [78, 9, 30, 6]);
    let centre = b.object_center_256(1);
    assert_eq!(lead::cell(centre), [6, 3]);
    for (height, aim_x, hit) in [(207, 6, true), (208, 6, false), (207, 9, false)] {
        let shell = arc::Shell {
            position: [4 * 256 - 140, 3 * 256, height],
            step: [78, 0, -12, 6],
            lead: Some(lead::Travel {
                launched: 0,
                fractional_z: false,
                inaccurate: false,
                vertical_speed: None,
                drop_facing: None,
            }),
        };
        let mut f = Flight {
            to_id: 2,
            aim_x,
            aim_y: 3,
            shell: Some(shell),
            style: 1,
            ..Flight::default()
        };
        let result = b.guide_missile(&mut f);
        assert_eq!(matches!(result, guidance::Course::Impact), hit);
        if hit {
            assert_eq!(b.impact_cell(&f), (4, 3, true));
        }
    }
}

#[test]
fn a_walkable_foundation_takes_hits_even_when_a_vehicle_shares_the_cell() {
    for (x, height, loss, vehicle_loss) in [(8, 144, 58, 0), (8, 0, 58, 58), (9, 0, 0, 0)] {
        let mut b = Battle::new(
            12,
            9,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 11, 3),
                u(2, SIDE_ENEMY, KIND_BASE, 4, 2),
                u(3, SIDE_ENEMY, KIND_TANK, 8, 3),
            ],
            open_map(12, 9),
        );
        assert!(b.reserve_starting_factory(2, 5, 3));
        let building = hp(&b, 2);
        let vehicle = hp(&b, 3);
        b.detonate_flight(Flight {
            from_id: 1,
            firer_side: SIDE_PLAYER,
            to_id: 2,
            aim_x: x,
            aim_y: 3,
            contact_point: Some([x * 256, 3 * 256, height]),
            targets: TARGETS_GROUND,
            style: 1,
            damage: 90,
            verses: [650; 11],
            spread_256: 77,
            edge_1000: 500,
            ..Flight::default()
        });
        assert_eq!(building - hp(&b, 2), loss, "foundation at {x}, z={height}");
        assert_eq!(
            vehicle - hp(&b, 3),
            vehicle_loss,
            "vehicle at {x}, z={height}"
        );
    }
}

#[test]
fn direct_fire_and_subcell_blasts_hit_a_large_building_only_once() {
    for spread in [0, 77, 128] {
        let mut b = Battle::new(
            10,
            8,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
                u(2, SIDE_ENEMY, KIND_BASE, 3, 3),
            ],
            open_map(10, 8),
        );
        assert!(b.reserve_structure(2, 3, 3));
        let before = hp(&b, 2);
        b.detonate_flight(Flight {
            from_id: 1,
            firer_side: SIDE_PLAYER,
            to_id: 2,
            aim_x: 4,
            aim_y: 4,
            contact_point: Some([4 * 256, 4 * 256, 0]),
            targets: TARGETS_GROUND,
            damage: 30,
            verses: [1000; 11],
            spread_256: spread,
            edge_1000: 500,
            ..Flight::default()
        });
        assert_eq!(hp(&b, 2), before - 30);
        assert_eq!(b.combat_wounds().len(), 1);
    }
}

#[test]
fn spread_rings_open_north_east_then_sweep_rows() {
    let mut cells: Vec<_> = (-10..=10)
        .flat_map(|y| (-10..=10).map(move |x| (x, y)))
        .collect();
    cells.sort_unstable_by_key(|&(x, y)| BlastCell::new(x, y));
    assert_eq!(
        &cells[..9],
        &[
            (0, 0),
            (1, -1),
            (0, -1),
            (-1, -1),
            (-1, 0),
            (1, 0),
            (-1, 1),
            (0, 1),
            (1, 1)
        ]
    );
    for (radius, count) in [1, 9, 21, 37, 61, 89, 121, 161, 205, 253, 309]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            cells.partition_point(|&(x, y)| BlastCell::new(x, y).ring <= radius as u32),
            count
        );
    }
}

fn power_wound_order(b: &mut Battle, cell: (i32, i32), radius: u16) -> Vec<u32> {
    b.detonate_power(
        SIDE_PLAYER,
        0,
        cell,
        crate::combat::debris::Blast {
            damage: 10,
            spread_256: radius * 256,
            edge_1000: 1000,
            verses: [1000; 11],
            affects_allies: true,
            ..Default::default()
        },
        Default::default(),
    );
    b.combat_wounds().iter().map(|w| w.0).collect()
}

#[test]
fn area_wounds_follow_body_cells_instead_of_reservations_or_ids() {
    let mut b = crossing_vehicle(2, 1);
    // The moving hull still occupies (1,2), in ring three. Its
    // reservation (2,2) would be ahead of (3,5) in ring two.
    assert_eq!((b.units[0].x, b.units[0].y), (2, 2));
    assert_eq!(power_wound_order(&mut b, (4, 3), 4), [2, 1]);
}

#[test]
fn clustered_infantry_receive_one_wound_each_in_cell_insertion_order() {
    let mut b = Battle::new(
        8,
        8,
        vec![
            u(1, SIDE_ENEMY, KIND_TANK, 3, 4),
            u(2, SIDE_ENEMY, KIND_TANK, 4, 3),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 4, 2),
            u(4, SIDE_ENEMY, KIND_TANK, 3, 3),
            u(5, SIDE_ENEMY, KIND_INFANTRY, 4, 2),
            u(6, SIDE_ENEMY, KIND_INFANTRY, 4, 2),
        ],
        open_map(8, 8),
    );
    b.set_campaign(true);
    let placements = [(5, 0), (3, 2), (6, 3)];
    b.start_object_visits(&placements);
    b.seed_infantry_spots(&placements);
    assert_eq!(power_wound_order(&mut b, (3, 3), 2), [4, 6, 3, 5, 2, 1]);
}

#[test]
fn wide_blast_chooses_a_single_traffic_layer_at_a_high_bridge() {
    use crate::map::terrain::{BridgeDeck, Grid, LandKind};
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_PLAYER, KIND_TANK, 1, 0),
        ],
        vec![false, true, true, false],
    );
    b.set_campaign(true);
    b.set_surfaces(vec![false, true, true, false], vec![false; 4]);
    let mut grid = Grid::default();
    grid.resize(4, 1);
    grid.cells_mut()[0].z = 4;
    grid.cells_mut()[3].z = 4;
    for x in [1, 2] {
        grid.cells_mut()[x as usize].land = LandKind::Water;
        assert!(grid.set_bridge(x, 0, BridgeDeck::High, 4, Some(LandKind::Road)));
    }
    assert!(b.bind_terrain(grid));
    assert!(b.set_mobility(2, super::super::MOBILITY_WATER));
    assert_eq!(b.settle_chrono(1, 1, 0, None), None);
    for (height, expected) in [(0, 2), (129, 2), (208, 2), (209, 1), (416, 1)] {
        b.projectiles.candidates.clear();
        b.collect_spread_candidates(
            &Flight {
                spread_256: 3 * 256,
                contact_point: Some([256, 0, height]),
                targets: TARGETS_ALL,
                ..Default::default()
            },
            1,
            0,
        );
        assert_eq!(b.projectiles.candidates.len(), 1);
        assert_eq!(b.projectiles.candidates[0].id, expected);
    }
}

#[test]
fn demolition_resistance_only_rounds_positive_blast_hits() {
    use crate::battle::Quarters;
    for (resists, spread, edge, verse, loss) in [
        (true, 256, 500, 10, 1),
        (false, 256, 500, 10, 0),
        (true, 256, 500, 0, 0),
        (true, 256, 0, 10, 0),
        (true, 128, 500, 10, 0),
        (true, 256, 500, 1000, 32),
    ] {
        let mut b = Battle::new(
            6,
            6,
            vec![u(1, SIDE_ENEMY, KIND_BASE, 2, 2)],
            open_map(6, 6),
        );
        assert!(b.reserve_structure(1, 1, 1));
        assert!(b.configure_quarters(
            1,
            Quarters {
                resists_demolition: resists,
                ..Default::default()
            }
        ));
        let blast = crate::combat::debris::Blast {
            damage: 65,
            spread_256: spread,
            edge_1000: edge,
            verses: [verse; 11],
            ..Default::default()
        };
        b.ensure_occupancy();
        let hits = b.scripted_hits([256, 512, 0], blast, Default::default());
        assert_eq!(hits.first().copied(), (loss > 0).then_some((1, loss)));
        let before = hp(&b, 1);
        b.detonate_power(SIDE_PLAYER, 0, (1, 2), blast, Default::default());
        assert_eq!(before - hp(&b, 1), loss);
    }
}

#[test]
fn blast_visits_each_occupied_foundation_cell_but_not_the_diagonal_outside_the_radius() {
    let mut b = Battle::new(
        10,
        8,
        vec![
            u(1, SIDE_ENEMY, KIND_BASE, 2, 2),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 2),
        ],
        open_map(10, 8),
    );
    assert!(b.reserve_structure(1, 2, 2));
    let building = hp(&b, 1);
    let tank = hp(&b, 2);
    b.detonate_power(
        SIDE_PLAYER,
        0,
        (2, 2),
        crate::combat::debris::Blast {
            damage: 20,
            spread_256: 256,
            edge_1000: 500,
            verses: [1000; 11],
            ..Default::default()
        },
        Default::default(),
    );
    assert_eq!(hp(&b, 1), building - 20 - 10 - 10);
    assert_eq!(hp(&b, 2), tank - 10);
    let ids: Vec<_> = b.combat_wounds().iter().map(|w| w.0).collect();
    assert_eq!(ids, [1, 2, 1, 1]);
}

#[test]
fn power_splash_crossing_multiple_cells_records_only_one_lethal_hit() {
    let mut b = Battle::new(
        16,
        16,
        vec![
            Unit {
                hp: 750,
                ..u(1, SIDE_ENEMY, KIND_BASE, 8, 8)
            },
            u(2, SIDE_PLAYER, KIND_TANK, 0, 0),
        ],
        open_map(16, 16),
    );
    assert!(b.reserve_structure(1, 2, 2));
    b.detonate_power(
        SIDE_PLAYER,
        2,
        (5, 9),
        crate::combat::debris::Blast {
            damage: 600,
            spread_256: 2560,
            edge_1000: 20,
            verses: [600; 11],
            ..Default::default()
        },
        Default::default(),
    );
    assert!(hp(&b, 1) <= 0);
    assert_eq!(b.combat_wounds().iter().filter(|w| w.0 == 1).count(), 4);
}

#[test]
fn splash_scans_both_layers_and_dedups_by_id() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(9, SIDE_ENEMY, KIND_INFANTRY, 5, 0),
        ],
        open_map(6, 1),
    );
    assert!(b.set_mobility(3, MOBILITY_FLY));
    assert!(b.configure(1, splash_spec(20, TARGETS_ALL)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.configure(9, unarmed()));
    assert!(b.configure_ballistics(1, splash_ballistics(512), Ballistics::default()));
    let g = ai(&b, 2);
    let a = ai(&b, 3);
    b.units[g].hp = 200;
    b.units[a].hp = 200;
    let hp_g = hp(&b, 2);
    let hp_a = hp(&b, 3);
    let hp_far = hp(&b, 9);
    b.attack(&[1], 2);
    b.tick();
    assert_eq!(hp(&b, 2), hp_g - 20, "ground layer candidate");
    assert_eq!(hp(&b, 3), hp_a - 20, "air layer candidate");
    assert_eq!(hp(&b, 9), hp_far, "out of spread untouched");
    let hit_ids: Vec<_> = b.hits().iter().map(|s| s.to).collect();
    assert_eq!(hit_ids, vec![2, 3], "ground contact first, each id once");
}

#[test]
fn instant_rounds_share_one_physical_position_for_damage_and_visuals() {
    for (gravity, lost) in [(0, 60), (6, 58), (12, 57), (24, 54)] {
        let mut b = Battle::new(
            12,
            8,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 2, 4),
                u(2, SIDE_ENEMY, KIND_INFANTRY, 8, 4),
            ],
            open_map(12, 8),
        );
        let mut spec = splash_spec(40, TARGETS_AIR);
        spec.range_256 = 12 * 256;
        spec.verses[0] = 1500;
        assert!(b.set_mobility(2, MOBILITY_FLY));
        assert!(b.set_air_height(2, 500));
        assert!(b.configure(1, spec));
        assert!(b.configure(2, unarmed()));
        let mut shot = splash_ballistics(256);
        shot.edge_1000 = 100;
        shot.gravity = gravity;
        shot.instant = InstantAim::Inaccurate;
        assert!(b.configure_ballistics(1, shot, Ballistics::default()));
        let before = hp(&b, 2);
        b.attack(&[1], 2);
        b.tick();
        let hit = b.impacts()[0];
        assert_eq!(
            hit.effect.projectile_position,
            Some([2048, 1024, 500 - i32::from(gravity)])
        );
        assert_eq!(before - hp(&b, 2), lost);
        let ti = ai(&b, 2);
        let ai = ai(&b, 1);
        let target = b.missile_target(Some(ti), 0, 0);
        shot.instant = InstantAim::ArmedProximity;
        assert_eq!(
            b.flak_aim(ai, Some(ti), (0, 0), shot, (0, 0), 512),
            Some(target)
        );
    }
}

#[test]
fn flak_scatter_drives_same_cell_instant_splash_and_impact_together() {
    let fire = |seed, limit| {
        let mut b = Battle::new(
            12,
            8,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 2, 4),
                u(2, SIDE_ENEMY, KIND_INFANTRY, 8, 4),
            ],
            open_map(12, 8),
        );
        b.seed_scenario(seed);
        let mut spec = splash_spec(40, TARGETS_AIR);
        spec.range_256 = 12 * 256;
        spec.verses[0] = 1500;
        assert!(b.set_mobility(2, MOBILITY_FLY));
        assert!(b.configure(1, spec));
        assert!(b.configure(2, unarmed()));
        let mut shell = splash_ballistics(256);
        shell.edge_1000 = 100;
        assert!(b.configure_ballistics(1, shell, Ballistics::default()));
        assert!(b.configure_impact(
            1,
            0,
            ImpactProfile {
                flak_scatter_256: limit,
                ..Default::default()
            }
        ));
        let before = hp(&b, 2);
        b.attack(&[1], 2);
        b.tick();
        assert_eq!(b.impacts().len(), 1);
        let hit = b.impacts()[0];
        assert_eq!(hit.flight, 0);
        let point = hit.effect.projectile_position.unwrap();
        let target = b.missile_target(Some(ai(&b, 2)), 0, 0);
        let distance = scatter::distance(target, point);
        assert_eq!(hit.tx, (point[0] + 128).div_euclid(256));
        assert_eq!(hit.ty, (point[1] + 128).div_euclid(256));
        if limit == 200 {
            assert_eq!((hit.tx, hit.ty), (8, 4));
            assert!((1..128).contains(&distance));
        } else {
            assert_ne!((hit.tx, hit.ty), (8, 4));
        }
        let applied = before - hp(&b, 2);
        assert_eq!(applied, scatter::damage(40, distance, 256, 100, 1500));
        assert!((1..60).contains(&applied));
        (point, applied)
    };
    // At half range 200 keeps the impact inside the target cell.
    // Wider scatter can land across a boundary and still deal splash.
    assert_eq!(fire(7, 200), fire(7, 200));
    assert_ne!(fire(7, 200), fire(3, 200));
    fire(7, 512);
}

#[test]
fn splash_respects_ag_aa_filters_per_layer() {
    let mut b = Battle::new(
        5,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
        ],
        open_map(5, 1),
    );
    assert!(b.set_mobility(3, MOBILITY_FLY));
    assert!(b.configure(1, splash_spec(15, TARGETS_GROUND)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.configure_ballistics(1, splash_ballistics(256), Ballistics::default()));
    let g = ai(&b, 2);
    let a = ai(&b, 3);
    b.units[g].hp = 200;
    b.units[a].hp = 200;
    let hp_g = hp(&b, 2);
    let hp_a = hp(&b, 3);
    b.attack(&[1], 2);
    b.tick();
    assert_eq!(hp(&b, 2), hp_g - 15);
    assert_eq!(hp(&b, 3), hp_a, "AA-ineligible flyer spared");

    // Retarget with air-only splash from a fresh firer setup.
    let mut b = Battle::new(
        5,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
        ],
        open_map(5, 1),
    );
    assert!(b.set_mobility(3, MOBILITY_FLY));
    assert!(b.configure(1, splash_spec(15, TARGETS_AIR)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.configure_ballistics(1, splash_ballistics(256), Ballistics::default()));
    let g = ai(&b, 2);
    let a = ai(&b, 3);
    b.units[g].hp = 200;
    b.units[a].hp = 200;
    let hp_g = hp(&b, 2);
    let hp_a = hp(&b, 3);
    b.attack(&[1], 3);
    b.tick();
    assert_eq!(hp(&b, 2), hp_g, "AG-ineligible ground spared");
    assert_eq!(hp(&b, 3), hp_a - 15);
}

/// Three-seat skirmish: same-team seat 4 spared; independent hostile damaged.
/// Ally and hostile sit on adjacent cells so ground occupancy does not cover either.
#[test]
fn skirmish_splash_spares_teammate_hurts_hostile() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, 4, KIND_INFANTRY, 3, 0),
        ],
        open_map(6, 1),
    );
    // Player + seat 4 share team 1; seat 1 is independent hostile.
    assert!(b.set_skirmish_teams(&[(0, 1), (1, 0), (4, 1)]));
    assert!(b.configure(1, splash_spec(20, TARGETS_ALL)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.configure_ballistics(1, splash_ballistics(512), Ballistics::default()));
    let ei = ai(&b, 2);
    let mate = ai(&b, 3);
    b.units[ei].hp = 200;
    b.units[mate].hp = 200;
    let hp_enemy = hp(&b, 2);
    let hp_mate = hp(&b, 3);
    // Direct fire_shot: impact on hostile; teammate adjacent inside spread.
    b.shot_buf.push(Shot {
        effect: Default::default(),
        from: 1,
        to: 2,
        x: 0,
        y: 0,
        tx: 2,
        ty: 0,
        tick: 0,
        flight: 0,
        style: 0,
        anim: [0; 16],
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        beam: None,
    });
    assert!(b.fire_shot(0, ai(&b, 1), ei));
    assert_eq!(hp(&b, 2), hp_enemy - 20, "hostile primary takes splash");
    assert_eq!(
        hp(&b, 3),
        hp_mate,
        "same-team seat 4 spared without affects_allies"
    );
    assert!(!b.hits().iter().any(|s| s.to == 3));
}

#[test]
fn skirmish_affects_allies_allows_same_team_splash() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, 4, KIND_INFANTRY, 3, 0),
        ],
        open_map(6, 1),
    );
    assert!(b.set_skirmish_teams(&[(0, 1), (1, 0), (4, 1)]));
    assert!(b.configure(1, splash_spec(20, TARGETS_ALL)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    let mut ballistics = splash_ballistics(512);
    ballistics.affects_allies = true;
    assert!(b.configure_ballistics(1, ballistics, Ballistics::default()));
    let ei = ai(&b, 2);
    let ti = ai(&b, 3);
    b.units[ei].hp = 200;
    b.units[ti].hp = 200;
    let hp_enemy = hp(&b, 2);
    let hp_mate = hp(&b, 3);
    b.shot_buf.push(Shot {
        effect: Default::default(),
        from: 1,
        to: 2,
        x: 0,
        y: 0,
        tx: 2,
        ty: 0,
        tick: 0,
        flight: 0,
        style: 0,
        anim: [0; 16],
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        beam: None,
    });
    assert!(b.fire_shot(0, ai(&b, 1), ei));
    assert_eq!(hp(&b, 2), hp_enemy - 20);
    assert_eq!(
        hp(&b, 3),
        hp_mate - 20,
        "affects_allies explicitly allows teammate splash"
    );
}

#[test]
fn skirmish_hostile_side4_retaliates_allied_primary_does_not() {
    // Hostile seat 4 idle gunner counters a primary hit.
    let mut b = Battle::new(
        5,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, 4, KIND_INFANTRY, 1, 0),
        ],
        open_map(5, 1),
    );
    assert!(b.set_skirmish_teams(&[(0, 0), (4, 0)]));
    assert!(b.configure(1, gunner(10, 9)));
    assert!(b.configure(2, gunner(5, 9)));
    assert!(b.configure_ballistics(
        1,
        instant_burst(1, [0; 7], *b"RET4\0\0\0\0\0\0\0\0\0\0\0\0"),
        Ballistics::default(),
    ));
    assert!(b.configure_ballistics(
        2,
        instant_burst(1, [0; 7], *b"IDLE\0\0\0\0\0\0\0\0\0\0\0\0"),
        Ballistics::default(),
    ));
    let ti = ai(&b, 2);
    b.units[ti].hp = 200;
    b.agents[ti].order = Order::Idle;
    b.shot_buf.push(Shot {
        effect: Default::default(),
        from: 1,
        to: 2,
        x: 0,
        y: 0,
        tx: 1,
        ty: 0,
        tick: 0,
        flight: 0,
        style: 0,
        anim: [0; 16],
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        beam: None,
    });
    assert!(b.fire_shot(0, ai(&b, 1), ti));
    assert!(
        matches!(b.agents[ai(&b, 2)].order, Order::Attack { target: 1 }),
        "hostile seat 4 must counter primary hit"
    );

    // Same-team primary with affects_allies: no counter-fire.
    // Distant independent seat 1 keeps skirmish config valid (not all same team).
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, 4, KIND_INFANTRY, 1, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 5, 0),
        ],
        open_map(6, 1),
    );
    assert!(b.set_skirmish_teams(&[(0, 1), (1, 0), (4, 1)]));
    assert!(b.configure(1, gunner(10, 9)));
    assert!(b.configure(2, gunner(5, 9)));
    assert!(b.configure(3, unarmed()));
    let mut ballistics = instant_burst(1, [0; 7], *b"FF\0\0\0\0\0\0\0\0\0\0\0\0\0\0");
    ballistics.affects_allies = true;
    assert!(b.configure_ballistics(1, ballistics, Ballistics::default()));
    assert!(b.configure_ballistics(
        2,
        instant_burst(1, [0; 7], *b"IDLE\0\0\0\0\0\0\0\0\0\0\0\0"),
        Ballistics::default(),
    ));
    let ti = ai(&b, 2);
    b.units[ti].hp = 200;
    b.agents[ti].order = Order::Idle;
    let hp0 = hp(&b, 2);
    let hp_far = hp(&b, 3);
    b.shot_buf.push(Shot {
        effect: Default::default(),
        from: 1,
        to: 2,
        x: 0,
        y: 0,
        tx: 1,
        ty: 0,
        tick: 0,
        flight: 0,
        style: 0,
        anim: [0; 16],
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        beam: None,
    });
    assert!(b.fire_shot(0, ai(&b, 1), ti));
    assert_eq!(
        hp(&b, 2),
        hp0 - 10,
        "affects_allies still damages allied primary"
    );
    assert_eq!(
        hp(&b, 3),
        hp_far,
        "distant seat 1 stays out of the primary hit"
    );
    // An allied computer sentry can leave the impact area but must
    // neither shoot the ally nor schedule a deferred counterattack.
    let victim = &b.agents[ai(&b, 2)];
    assert!(matches!(victim.order, Order::Move { .. }));
    assert_eq!(
        victim.maneuver,
        crate::battle::maneuvers::Maneuver::GuardMove
    );
    assert!(!victim.retaliate);
    assert!(!b.agents[ai(&b, 1)].retaliate);
}

#[test]
fn firer_side_snapshot_ignores_later_control_or_death() {
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            // Extra player so killing the firer cannot end the match mid-flight.
            u(9, SIDE_PLAYER, KIND_INFANTRY, 7, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
            // Adjacent ally (not same cell) so splash occupancy still sees both.
            u(3, SIDE_ALLY, KIND_INFANTRY, 4, 0),
        ],
        open_map(8, 1),
    );
    assert!(b.configure(1, splash_spec(20, TARGETS_ALL)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.configure(9, unarmed()));
    assert!(b.configure_ballistics(
        1,
        Ballistics {
            arm: 0,
            turn: 0,
            gravity: 0,
            instant: Default::default(),
            mount: Default::default(),
            laser_id: 0,
            impact_id: 0,
            style: 1,
            speed_256: 256,
            spread_256: 512,
            edge_1000: 1000,
            affects_allies: false,
            anim: *b"SNAP\0\0\0\0\0\0\0\0\0\0\0\0",
            burst: 1,
            burst_delays: [0; 7],
            minimum_256: 0,
            launch_ticks: 0,
            acceleration_q8: 0,
            beam: None,
            ..Default::default()
        },
        Ballistics::default(),
    ));
    let ei = ai(&b, 2);
    let ai_ally = ai(&b, 3);
    b.units[ei].hp = 200;
    b.units[ai_ally].hp = 200;
    let hp_enemy = hp(&b, 2);
    let hp_ally = hp(&b, 3);
    b.shot_buf.push(Shot {
        effect: Default::default(),
        from: 1,
        to: 2,
        x: 0,
        y: 0,
        tx: 3,
        ty: 0,
        tick: 0,
        flight: 0,
        style: 0,
        anim: [0; 16],
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        beam: None,
    });
    assert!(b.fire_shot(0, ai(&b, 1), ei));
    assert_eq!(b.projectiles.flights.len(), 1);
    assert_eq!(b.projectiles.flights[0].firer_side, SIDE_PLAYER);
    // Contaminate living firer after commit: flip side then kill.
    let fi = ai(&b, 1);
    b.units[fi].side = SIDE_ENEMY;
    b.units[fi].hp = 0;
    let flight = b.projectiles.flights[0].flight;
    for _ in 0..usize::from(flight) {
        b.tick();
    }
    assert_eq!(
        hp(&b, 2),
        hp_enemy - 20,
        "enemy still hit from fire-time side"
    );
    assert_eq!(
        hp(&b, 3),
        hp_ally,
        "campaign ally still spared via fire-time firer_side"
    );
}

#[test]
fn burst_cancels_when_target_no_longer_hostile() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    const ROF: u16 = 16;
    assert!(b.configure(1, gunner(10, ROF)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_ballistics(
        1,
        instant_burst(3, [4, 4, 0, 0, 0, 0, 0], *b"HOST\0\0\0\0\0\0\0\0\0\0\0\0"),
        Ballistics::default(),
    ));
    let ti = ai(&b, 2);
    b.units[ti].hp = 500;
    b.attack(&[1], 2);
    b.tick();
    assert!(b.bursting(ai(&b, 1)));
    // Target flips to firer side → no longer hostile → remaining burst drops.
    b.units[ti].side = SIDE_PLAYER;
    b.tick();
    assert!(!b.bursting(ai(&b, 1)));
    assert_eq!(b.agents[ai(&b, 1)].cooldown, ROF);
}

#[test]
fn pickup_modifiers_affect_live_weapon_damage_and_movement_without_stacking() {
    use crate::battle::{PowerupKind, PowerupWeight};
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 0),
        ],
        open_map(4, 1),
    );
    assert!(b.configure(1, gunner(30, 8)));
    assert!(b.configure(2, unarmed()));
    let hp = b.units[1].hp;
    let awards = [
        (PowerupKind::Speed, 1200, 1),
        (PowerupKind::Firepower, 2000, 1),
        (PowerupKind::Armor, 1500, 2),
    ];
    b.field_set_powerups(&awards.map(|(kind, data, _)| PowerupWeight {
        kind,
        data,
        shares: 1,
        water_ok: true,
    }));
    for (kind, _, id) in awards {
        assert!(b.field_seed_crate(id as i32 - 1, 0, Some(kind), false, None));
        assert_eq!(b.field_pickup_crate(id), Some(kind));
    }
    assert_eq!(b.veteran_speed_at(0).apply_u16(100), 120);
    assert_eq!(b.veteran_speed_at(1).apply_u16(100), 100);
    assert!(b.field_seed_crate(0, 0, Some(PowerupKind::Speed), false, None));
    assert_eq!(b.field_pickup_crate(1), Some(PowerupKind::Money));
    assert_eq!(b.veteran_speed_at(0).apply_u16(100), 120);
    b.attack(&[1], 2);
    b.tick();
    assert_eq!(b.units[1].hp, hp - 40);
}

#[test]
fn projectile_survivor_takes_cover_unless_fearless() {
    for fearless in [false, true] {
        let mut b = Battle::new(
            4,
            1,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
                u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            ],
            open_map(4, 1),
        );
        assert!(b.configure(1, gunner(10, 8)));
        assert!(b.configure(2, unarmed()));
        b.configure_infantry_posture(2, true, false);
        let victim = ai(&b, 2);
        b.abilities.rows[victim].fearless = fearless;
        b.attack(&[1], 2);
        b.tick();
        assert_eq!(b.combat_wounds().len(), 1);
        assert!(b.units[victim].hp > 0);
        b.tick();
        assert_eq!(
            b.infantry_posture(2).map(|p| p.0),
            (!fearless).then_some(true)
        );
    }
}

#[test]
fn combat_wounds_record_firer_side_even_outside_campaign() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    assert!(!b.campaign);
    assert!(b.configure(1, gunner(40, 8)));
    assert!(b.configure(2, unarmed()));
    let before = b.units[ai(&b, 2)].hp;
    b.attack(&[1], 2);
    b.tick();
    let wounds = b.combat_wounds();
    assert!(
        !wounds.is_empty(),
        "non-campaign battles must still emit wound packets"
    );
    let (vid, vside, _vkind, firer, fside, dmg) = wounds[0];
    assert_eq!(vid, 2);
    assert_eq!(vside, SIDE_ENEMY);
    assert_eq!(firer, 1);
    assert_eq!(fside, SIDE_PLAYER);
    assert!(dmg > 0);
    assert!(b.units[ai(&b, 2)].hp < before);
    // Next combat phase clears prior wounds with hits.
    b.tick();
    // May be empty if no further fire, or replaced — never retain the prior tick alone
    // without a clear; advance_projectiles always clears first.
    let _ = b.combat_wounds();
}

#[test]
fn campaign_house_hits_survive_a_lethal_impact_and_exclude_overkill() {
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
    b.configure_mission_houses(Some(0), []);
    b.assign_mission_house(2, 7);
    assert!(b.configure(1, gunner(80, 8)));
    assert!(b.configure(2, unarmed()));
    b.units[1].hp = 13;
    b.attack(&[1], 2);
    b.tick();
    assert!(b.index_of(2).is_none());
    assert_eq!(b.settled_wounds().len(), 1);
    assert_eq!(b.settled_house_hits(), &[(2, 7, 0, 13)]);
    b.tick();
    assert!(b.settled_house_hits().is_empty());
}

#[test]
fn campaign_house_hits_keep_impact_owners_and_defer_host_damage_once() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_PLAYER, KIND_TANK, 1, 0),
        ],
        open_map(4, 1),
    );
    b.set_campaign(true);
    b.assign_mission_house(1, 4);
    b.assign_mission_house(2, 7);
    assert_eq!(b.power_damage(2, 5, 1, SIDE_PLAYER, true), 5);
    b.assign_mission_house(1, 8);
    b.assign_mission_house(2, 9);
    assert!(b.settled_house_hits().is_empty());
    b.finish_wound_tick();
    assert_eq!(b.settled_house_hits(), &[(2, 7, 4, 5)]);
    assert_eq!(b.power_damage(2, 6, 1, SIDE_PLAYER, true), 6);
    b.assign_mission_house(2, 11);
    b.clear_damage_cues();
    assert_eq!(b.settled_house_hits(), &[(2, 7, 4, 5)]);
    b.begin_wound_tick();
    assert!(b.settled_house_hits().is_empty());
    b.advance_projectiles();
    assert_eq!(b.power_damage(2, 7, 1, SIDE_PLAYER, true), 7);
    b.finish_wound_tick();
    assert_eq!(b.settled_wounds().len(), 2);
    assert_eq!(b.settled_house_hits(), &[(2, 9, 8, 6), (2, 11, 8, 7)]);
    b.begin_wound_tick();
    b.finish_wound_tick();
    assert!(b.settled_house_hits().is_empty());
}

#[test]
fn house_hits_skip_skirmish_missing_sources_and_shared_or_unassigned_houses() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 0),
            u(3, SIDE_ENEMY, KIND_TANK, 2, 0),
        ],
        open_map(4, 1),
    );
    b.assign_mission_house(1, 4);
    b.assign_mission_house(2, 7);
    assert_eq!(b.power_damage(2, 1, 1, SIDE_PLAYER, true), 1);
    b.set_campaign(true);
    assert_eq!(b.power_damage(2, 1, 0, SIDE_PLAYER, true), 1);
    assert_eq!(b.power_damage(2, 1, 99, SIDE_PLAYER, true), 1);
    assert_eq!(b.power_damage(2, 1, 3, SIDE_ENEMY, true), 1);
    assert_eq!(b.power_damage(3, 1, 1, SIDE_PLAYER, true), 1);
    b.assign_mission_house(2, 4);
    assert_eq!(b.power_damage(2, 1, 1, SIDE_PLAYER, true), 1);
    b.finish_wound_tick();
    assert_eq!(b.settled_wounds().len(), 6);
    assert!(b.settled_house_hits().is_empty());
}

#[test]
fn campaign_health_records_lethal_combat_including_splash() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
            u(9, SIDE_PLAYER, KIND_INFANTRY, 5, 0),
        ],
        open_map(6, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, splash_spec(50, TARGETS_ALL)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.configure(9, unarmed()));
    assert!(b.configure_ballistics(1, splash_ballistics(512), Ballistics::default()));
    let g = ai(&b, 2);
    let near = ai(&b, 3);
    b.units[g].hp = 40;
    b.units[near].hp = 40;
    let max2 = b.unit_max_hp(g);
    let max3 = b.unit_max_hp(near);
    b.attack(&[1], 2);
    b.tick();
    // Both victims recorded before cull; lethal after=0 keeps the id.
    let ch = b.campaign_health_changes();
    assert_eq!(ch.len(), 2);
    assert_eq!(ch[0], (2, 40.min(max2), 0, max2, true));
    assert_eq!(ch[1], (3, 40.min(max3), 0, max3, true));
    assert!(b.index_of(2).is_none());
    assert!(b.index_of(3).is_none());
    assert_eq!(b.hits().len(), 2);
}

#[test]
fn campaign_health_continuous_injury_then_clears_with_hits() {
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
    assert!(b.configure(1, gunner(10, 1)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_ballistics(
        1,
        instant_burst(1, [0; 7], *b"HPSEQ\0\0\0\0\0\0\0\0\0\0\0"),
        Ballistics::default(),
    ));
    let ti = ai(&b, 2);
    b.units[ti].hp = 200;
    let max = b.unit_max_hp(ti);
    b.attack(&[1], 2);

    b.tick();
    let ch1 = b.campaign_health_changes();
    assert_eq!(ch1.len(), 1);
    assert_eq!(ch1[0], (2, 200.min(max), 190.min(max), max, true));
    assert_eq!(b.hits().len(), 1);

    b.tick();
    let ch2 = b.campaign_health_changes();
    assert_eq!(ch2.len(), 1, "prior tick events cleared with hits");
    assert_eq!(ch2[0], (2, 190.min(max), 180.min(max), max, true));
    assert_eq!(b.hits().len(), 1);

    // Idle firer: next advance clears readable buffer with no new combat.
    let fi = ai(&b, 1);
    b.agents[fi].order = Order::Idle;
    b.tick();
    assert!(b.campaign_health_changes().is_empty());
    assert!(b.hits().is_empty());
    assert_eq!(hp(&b, 2), 180);
}

/// One splash: each wounded id appears once; lethal and surviving both recorded.
#[test]
fn campaign_health_splash_once_per_wounded_lethal_and_survive() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(9, SIDE_PLAYER, KIND_INFANTRY, 5, 0),
        ],
        open_map(6, 1),
    );
    b.set_campaign(true);
    assert!(b.set_mobility(3, MOBILITY_FLY));
    assert!(b.configure(1, splash_spec(50, TARGETS_ALL)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.configure(9, unarmed()));
    assert!(b.configure_ballistics(1, splash_ballistics(512), Ballistics::default()));
    let g = ai(&b, 2);
    let a = ai(&b, 3);
    b.units[g].hp = 40;
    b.units[a].hp = 200;
    let max2 = b.unit_max_hp(g);
    let max3 = b.unit_max_hp(a);
    b.attack(&[1], 2);
    b.tick();
    let ch = b.campaign_health_changes();
    assert_eq!(ch.len(), 2, "each wounded id once (dual-layer same cell)");
    assert_eq!(ch[0], (2, 40.min(max2), 0, max2, true));
    assert_eq!(ch[1], (3, 200.min(max3), 150.min(max3), max3, true));
    assert!(b.index_of(2).is_none(), "lethal victim culled");
    assert_eq!(hp(&b, 3), 150, "survivor keeps reduced hp");
    assert_eq!(b.hits().len(), 2);
    let ids: Vec<_> = ch.iter().map(|e| e.0).collect();
    assert_eq!(ids, vec![2, 3]);
}

#[test]
fn non_campaign_combat_creates_no_health_events() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    assert!(b.configure(1, gunner(10, 9)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_ballistics(
        1,
        instant_burst(1, [0; 7], *b"NOCAMP\0\0\0\0\0\0\0\0\0\0"),
        Ballistics::default(),
    ));
    let ti = ai(&b, 2);
    b.units[ti].hp = 200;
    let before = hp(&b, 2);
    b.attack(&[1], 2);
    b.tick();
    assert_eq!(hp(&b, 2), before - 10);
    assert_eq!(b.hits().len(), 1, "shots/hits unchanged");
    assert!(
        b.campaign_health_changes().is_empty(),
        "non-campaign must not allocate health events"
    );
    assert!(b.projectiles.health_pending.is_empty());
}

/// Pre-clear combat (overload-shaped) promotes once with warhead; script stays false.
#[test]
fn pre_clear_combat_promotes_with_warhead_script_stays_false_no_replay() {
    let mut b = Battle::new(
        5,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 4, 0),
        ],
        open_map(5, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, gunner(10, 1)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.configure_ballistics(
        1,
        instant_burst(1, [0; 7], *b"PRECLR\0\0\0\0\0\0\0\0\0\0"),
        Ballistics::default(),
    ));
    let mid = ai(&b, 2);
    let far = ai(&b, 3);
    b.units[mid].hp = 80;
    b.units[far].hp = 90;
    let max2 = b.unit_max_hp(mid);
    let max3 = b.unit_max_hp(far);

    // Staged before clear: combat=true must not be lost when advance clears.
    b.units[mid].hp = 50;
    b.push_campaign_health_change_pre_clear(2, mid, 80, 50, true);
    assert!(b.campaign_health_changes().is_empty());
    assert_eq!(b.projectiles.health_pending.len(), 1);

    // Pure script stays false and also stages through pending.
    b.units[far].hp = 70;
    b.push_campaign_health_change(3, far, 90, 70, false);
    assert_eq!(b.projectiles.health_pending.len(), 2);
    assert_eq!(b.damage_cues().len(), 2);
    assert!(b.damage_cues().iter().all(|e| !e.sourced));
    assert_eq!(b.damage_cues()[0].current, 50);
    assert_eq!(b.damage_cues()[1].current, 70);

    b.attack(&[1], 2);
    b.tick();
    let ch = b.campaign_health_changes();
    assert!(
        ch.iter()
            .any(|e| e.0 == 2 && e.1 == 80.min(max2) && e.2 == 50.min(max2) && e.4),
        "pre-clear combat promoted: {ch:?}"
    );
    assert!(
        ch.iter()
            .any(|e| e.0 == 3 && e.1 == 90.min(max3) && e.2 == 70.min(max3) && !e.4),
        "script remains is_combat=false: {ch:?}"
    );
    assert_eq!(
        ch.iter().filter(|e| e.0 == 2 && e.4).count(),
        2,
        "pre-clear combat + same-tick warhead: {ch:?}"
    );
    assert!(
        ch.iter()
            .any(|e| e.0 == 2 && e.1 == 50.min(max2) && e.2 == 40.min(max2) && e.4),
        "warhead combat after pre-clear: {ch:?}"
    );

    let fi = ai(&b, 1);
    b.agents[fi].order = Order::Idle;
    b.tick();
    assert!(
        !b.campaign_health_changes()
            .iter()
            .any(|e| e.0 == 2 && e.1 == 80),
        "pre-clear combat must not replay next tick"
    );
    assert!(b.projectiles.health_pending.is_empty());
}

#[test]
fn lethal_contact_defers_only_the_pieces_shifted_behind_the_cursor() {
    use crate::battle::UnitAbilityBind;
    use crate::combat::debris::{Launch, Profile};

    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 0),
            u(9, SIDE_PLAYER, KIND_INFANTRY, 3, 0),
        ],
        open_map(4, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, gunner(50, 9)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(9, unarmed()));
    assert!(b.configure_abilities(
        2,
        UnitAbilityBind {
            type_key: 6,
            ..Default::default()
        }
    ));
    b.set_loss_profiles(BTreeMap::from([(
        6,
        Profile {
            min: 3,
            max: 4,
            pieces: vec![Launch::shp(25_000, 25_000, 900, None)],
            explosions_ticks: vec![21],
            explosions: 1,
            ..Profile::default()
        },
    )]));
    assert!(b.configure_ballistics(1, instant_burst(1, [0; 7], [0; 16]), Ballistics::default(),));
    let ti = ai(&b, 2);
    b.units[ti].hp = 40;
    b.attack(&[1], 2);
    b.tick();
    let loss = b.vehicle_loss(2).unwrap();
    assert_eq!(loss.pieces.len(), 3);
    let first = loss.first_piece_id;
    assert_ne!(first, 0);
    assert_eq!(b.fragment_sample(first).unwrap().age, 0);
    assert_eq!(b.fragment_sample(first + 1).unwrap().age, 0);
    assert_eq!(b.fragment_sample(first + 2).unwrap().age, 1);
    assert_eq!(b.impact_age(loss.explosion_id), Some(0));
    assert_eq!(b.hits().len(), 1);
    assert_eq!(
        b.campaign_events(),
        &[CampaignEvent::Destroyed { id: 2, attacker: 1 }]
    );
}

#[test]
fn campaign_destroyed_records_direct_kill_with_flight_firer() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            u(9, SIDE_PLAYER, KIND_INFANTRY, 3, 0),
        ],
        open_map(4, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, gunner(50, 9)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(9, unarmed()));
    assert!(b.configure_ballistics(
        1,
        instant_burst(1, [0; 7], *b"KILL1\0\0\0\0\0\0\0\0\0\0\0"),
        Ballistics::default(),
    ));
    let ti = ai(&b, 2);
    b.units[ti].hp = 40;
    b.attack(&[1], 2);
    b.tick();
    assert!(b.index_of(2).is_none());
    assert_eq!(
        b.campaign_events(),
        &[CampaignEvent::Destroyed { id: 2, attacker: 1 }]
    );
    assert_eq!(b.hits().len(), 1);
    assert_eq!(b.hits()[0].from, 1);
    assert_eq!(b.hits()[0].to, 2);
    // Observer clear reuses capacity; next non-lethal must not resurrect Destroyed.
    b.clear_campaign_events();
    assert!(b.campaign_events().is_empty());
}

#[test]
fn campaign_destroyed_splash_uses_firer_not_aim_or_nearest() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
            u(9, SIDE_PLAYER, KIND_INFANTRY, 5, 0),
        ],
        open_map(6, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, splash_spec(50, TARGETS_ALL)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.configure(9, unarmed()));
    assert!(b.configure_ballistics(1, splash_ballistics(512), Ballistics::default()));
    let g = ai(&b, 2);
    let near = ai(&b, 3);
    b.units[g].hp = 40;
    b.units[near].hp = 40;
    b.attack(&[1], 2);
    b.tick();
    // Primary + splash victim both die; attacker is flight.from_id for both.
    assert_eq!(
        b.campaign_events(),
        &[
            CampaignEvent::Destroyed { id: 2, attacker: 1 },
            CampaignEvent::Destroyed { id: 3, attacker: 1 },
        ]
    );
    assert!(b.index_of(2).is_none());
    assert!(b.index_of(3).is_none());
    assert_eq!(b.hits().len(), 2);
    assert!(b.hits().iter().all(|s| s.from == 1));
}

#[test]
fn campaign_destroyed_skips_nonlethal_then_records_once_on_death() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            u(9, SIDE_PLAYER, KIND_INFANTRY, 3, 0),
        ],
        open_map(4, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, gunner(10, 1)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(9, unarmed()));
    assert!(b.configure_ballistics(
        1,
        instant_burst(1, [0; 7], *b"WOUND\0\0\0\0\0\0\0\0\0\0\0"),
        Ballistics::default(),
    ));
    let ti = ai(&b, 2);
    b.units[ti].hp = 25;
    b.attack(&[1], 2);

    b.tick();
    assert_eq!(hp(&b, 2), 15);
    assert!(
        b.campaign_events().is_empty(),
        "non-lethal must not raise Destroyed"
    );
    assert_eq!(b.campaign_health_changes().len(), 1);

    b.tick();
    assert_eq!(hp(&b, 2), 5);
    assert!(b.campaign_events().is_empty());

    b.tick();
    assert!(b.index_of(2).is_none());
    assert_eq!(
        b.campaign_events(),
        &[CampaignEvent::Destroyed { id: 2, attacker: 1 }],
        "exactly one Destroyed on first living→dead"
    );

    // Idle firer: no duplicate Destroyed after cull.
    let fi = ai(&b, 1);
    b.agents[fi].order = Order::Idle;
    b.tick();
    assert_eq!(
        b.campaign_events().len(),
        1,
        "Destroyed accumulates until observer clear; no duplicate kill"
    );
}

#[test]
fn campaign_destroyed_splash_lethal_and_survive_once_each() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(9, SIDE_PLAYER, KIND_INFANTRY, 5, 0),
        ],
        open_map(6, 1),
    );
    b.set_campaign(true);
    assert!(b.set_mobility(3, MOBILITY_FLY));
    assert!(b.configure(1, splash_spec(50, TARGETS_ALL)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.configure(9, unarmed()));
    assert!(b.configure_ballistics(1, splash_ballistics(512), Ballistics::default()));
    let g = ai(&b, 2);
    let a = ai(&b, 3);
    b.units[g].hp = 40;
    b.units[a].hp = 200;
    b.attack(&[1], 2);
    b.tick();
    assert_eq!(
        b.campaign_events(),
        &[CampaignEvent::Destroyed { id: 2, attacker: 1 }],
        "survivor must not get Destroyed"
    );
    assert!(b.index_of(2).is_none());
    assert_eq!(hp(&b, 3), 150);
    assert_eq!(b.hits().len(), 2);
    assert_eq!(b.campaign_health_changes().len(), 2);
}

#[test]
fn non_campaign_combat_creates_no_destroyed_events() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    assert!(b.configure(1, gunner(50, 9)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_ballistics(
        1,
        instant_burst(1, [0; 7], *b"NOCD\0\0\0\0\0\0\0\0\0\0\0\0"),
        Ballistics::default(),
    ));
    let ti = ai(&b, 2);
    b.units[ti].hp = 40;
    b.attack(&[1], 2);
    b.tick();
    assert!(b.index_of(2).is_none(), "lethal still culls");
    assert_eq!(b.hits().len(), 1);
    assert!(
        b.campaign_events().is_empty(),
        "non-campaign must not record Destroyed"
    );
}

#[test]
fn campaign_destroyed_mutual_exclusion_same_victim_one_event() {
    // Two instant splash firers aimed so both wound the same low-HP victim
    // in one tick via fire_shot; only the first lethal application records.
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(4, SIDE_PLAYER, KIND_TANK, 5, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(9, SIDE_PLAYER, KIND_INFANTRY, 4, 0),
        ],
        open_map(6, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, splash_spec(50, TARGETS_ALL)));
    assert!(b.configure(4, splash_spec(50, TARGETS_ALL)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(9, unarmed()));
    assert!(b.configure_ballistics(1, splash_ballistics(512), Ballistics::default()));
    assert!(b.configure_ballistics(4, splash_ballistics(512), Ballistics::default()));
    let ei = ai(&b, 2);
    b.units[ei].hp = 30;
    b.shot_buf.push(Shot {
        effect: Default::default(),
        from: 1,
        to: 2,
        x: 0,
        y: 0,
        tx: 2,
        ty: 0,
        tick: 0,
        flight: 0,
        style: 0,
        anim: [0; 16],
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        beam: None,
    });
    b.shot_buf.push(Shot {
        effect: Default::default(),
        from: 4,
        to: 2,
        x: 5,
        y: 0,
        tx: 2,
        ty: 0,
        tick: 0,
        flight: 0,
        style: 0,
        anim: [0; 16],
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        beam: None,
    });
    assert!(b.fire_shot(0, ai(&b, 1), ei));
    // Victim already dead: second shot must not fire or re-record.
    assert!(!b.fire_shot(1, ai(&b, 4), ei));
    assert_eq!(
        b.campaign_events(),
        &[CampaignEvent::Destroyed { id: 2, attacker: 1 }]
    );
    assert_eq!(
        b.campaign_events()
            .iter()
            .filter(|e| matches!(e, CampaignEvent::Destroyed { id: 2, .. }))
            .count(),
        1
    );
}

#[test]
fn vehicle_area_deploy_rearms_between_visits_and_stop_cancels_it() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 3, 0),
        ],
        open_map(4, 1),
    );
    b.set_campaign(true);
    b.seed_scenario(3);
    b.set_unload_ticks(27);
    assert!(b.configure(1, gunner(10, 20)));
    assert!(b.configure(2, unarmed()));
    b.agents[0].ballistics[0].fire_once = true;
    b.configure_area_deploy(1, Some(0));
    assert!(b.toggle_stance(1));
    assert_eq!(b.agents[0].order, Order::AreaUnload);
    let mut expected = b.scenario_rng.clone();
    let mut visit = 1;
    let mut rearmed = 1;
    let mut fired = Vec::new();
    for tick in 1..=22 {
        if tick == rearmed {
            rearmed = tick + 20 + expected.range(0..=2);
            fired.push(tick);
        }
        if tick == visit {
            visit = tick + 14 + expected.range(0..=2);
        }
        b.tick();
        assert_eq!(b.shots().len(), usize::from(fired.last() == Some(&tick)));
        for shot in b.shots() {
            assert_eq!((shot.x, shot.y), (shot.tx, shot.ty));
        }
        assert_eq!(b.agents[0].scan.visit, visit);
        assert_eq!(b.scenario_rng, expected);
    }
    // Reload completes on tick 22, between the second and third visits.
    assert_eq!(fired, [1, 22]);
    b.order_stop(&[1]);
    for _ in 0..30 {
        b.tick();
        assert!(b.shots().is_empty());
    }
}

#[test]
fn area_fire_uses_cell_centre_to_body_distance_at_the_spread_edge() {
    let mut b = Battle::new(
        10,
        9,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 4, 4),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 7, 4),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 7, 4),
            u(4, SIDE_ENEMY, KIND_INFANTRY, 7, 4),
            u(5, SIDE_ENEMY, KIND_INFANTRY, 1, 5),
            u(6, SIDE_ENEMY, KIND_INFANTRY, 6, 2),
        ],
        open_map(10, 9),
    );
    b.set_campaign(true);
    assert!(b.configure(1, gunner(10, 45)));
    for id in 2..=6 {
        assert!(b.configure(
            id,
            UnitSpec {
                speed: 4,
                ..unarmed()
            }
        ));
    }
    for id in 1..=6 {
        assert!(b.configure_locomotor(id, crate::battle::LocomotorKind::Foot));
        assert!(b.configure_motion(id, 100));
    }
    let placements = [(1, 2), (2, 2), (3, 3), (4, 0), (5, 2), (6, 2)];
    b.start_object_visits(&placements);
    b.seed_infantry_spots(&placements);
    assert_eq!(
        b.surface_position(2).unwrap().0,
        [7 * 256 + 64, 4 * 256 - 64, 0]
    );
    assert!(b.configure_ballistics(
        1,
        Ballistics {
            spread_256: 3 * 256,
            edge_1000: 1000,
            ..Default::default()
        },
        Ballistics::default(),
    ));
    b.configure_area_deploy(1, Some(0));
    let before = b.units.clone();
    assert!(b.toggle_stance(1));
    b.tick();
    // Same cell, outer corner / inner corner / exact boundary. The last
    // two bodies lie across the circle from their own cell centres.
    for (id, loss) in [(2, 0), (3, 10), (4, 10), (5, 10), (6, 0)] {
        let i = ai(&b, id);
        assert_eq!(before[i].hp - b.units[i].hp, loss, "unit {id}");
    }
}

#[test]
fn area_discharge_is_centered_on_firer_and_uses_each_victims_armor() {
    use super::super::control::{Special, WarheadEffects};
    for confusion in [false, true] {
        let mut b = Battle::new(
            10,
            5,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 2, 2),
                u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 2),
                u(3, SIDE_ENEMY, KIND_TANK, 4, 2),
                u(4, SIDE_ENEMY, KIND_INFANTRY, 2, 3),
                u(5, SIDE_ENEMY, KIND_INFANTRY, 7, 2),
                u(6, SIDE_ENEMY, KIND_INFANTRY, 2, 1),
            ],
            open_map(10, 5),
        );
        b.configure(1, gunner(10, 45));
        for id in 2..=6 {
            b.configure(id, unarmed());
        }
        b.configure_status(
            4,
            StatusBind {
                immune_psionics: true,
                ..Default::default()
            },
        );
        // Unit 4 resists control and confusion. Unit 6 resists only pulse damage.
        assert!(b.configure_special(
            6,
            Special {
                immune_psionic_weapons: true,
                ..Default::default()
            }
        ));
        b.configure_warhead(
            1,
            0,
            WarheadEffects {
                psychedelic: confusion,
                psychic_damage: !confusion,
                ..Default::default()
            },
        );
        b.configure_ballistics(
            1,
            Ballistics {
                spread_256: 3 * 256,
                edge_1000: 1000,
                ..Default::default()
            },
            Ballistics::default(),
        );
        b.configure_area_deploy(1, Some(0));
        let before = b.units.clone();
        assert!(b.toggle_stance(1));
        assert!(!b.toggle_stance(1));
        b.tick();
        assert_eq!(b.shots().len(), 1);
        assert_eq!((b.shots()[0].tx, b.shots()[0].ty), (2, 2));
        assert!(!b.can_toggle_stance(1));
        for unit in before {
            let confused = confusion && matches!(unit.id, 2 | 3 | 6);
            assert_eq!(b.is_berserk(unit.id), confused, "unit {}", unit.id);
            let loss = if !confusion && matches!(unit.id, 2..=4) {
                10
            } else {
                0
            };
            assert_eq!(b.units[ai(&b, unit.id)].hp, unit.hp - loss);
        }
    }
}

#[test]
fn moving_area_fire_shares_the_body_cell_across_shot_impact_and_receivers() {
    use super::super::control::WarheadEffects;
    let mut b = crossing_vehicle(2, 1);
    assert_eq!((b.units[0].x, b.units[0].y), (2, 2));
    assert!(b.configure(
        1,
        UnitSpec {
            speed: 6,
            ..gunner(600, 45)
        }
    ));
    assert!(b.configure_warhead(
        1,
        0,
        WarheadEffects {
            psychedelic: true,
            ..Default::default()
        }
    ));
    // (3,5) is inside this radius from the reserved cell but outside
    // from the cell under the body.
    assert!(b.configure_ballistics(
        1,
        Ballistics {
            spread_256: 3 * 256 + 100,
            edge_1000: 1000,
            omni_fire: true,
            ..Default::default()
        },
        Ballistics::default()
    ));
    b.configure_area_deploy(1, Some(0));
    assert!(b.toggle_stance(1));
    b.tick();
    let ([x, y, _], _) = b.surface_position_at(0);
    assert_eq!(((x + 128) / 256, (y + 128) / 256), (1, 2));
    assert_eq!(b.shots().len(), 1);
    assert_eq!(b.impacts().len(), 1);
    for event in [&b.shots()[0], &b.impacts()[0]] {
        assert_eq!((event.x, event.y), (1, 2));
        assert_eq!((event.tx, event.ty), (1, 2));
        assert_eq!(event.tick, b.tick);
    }
    assert!(!b.is_berserk(2));
}

#[test]
fn gas_spread_gates_range_but_duration_uses_full_armour_adjusted_dose() {
    use super::super::control::WarheadEffects;
    let mut b = Battle::new(
        10,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 4, 2),
            u(2, SIDE_ENEMY, KIND_TANK, 7, 2),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 5, 2),
            u(4, SIDE_ENEMY, KIND_TANK, 3, 2),
            u(5, SIDE_ENEMY, KIND_TANK, 8, 2),
        ],
        open_map(10, 5),
    );
    let mut gun = gunner(600, 45);
    gun.verses[1] = 500;
    assert!(b.configure(1, gun));
    for id in 2..=5 {
        assert!(b.configure(
            id,
            UnitSpec {
                armor: u8::from(id != 3),
                ..unarmed()
            }
        ));
    }
    assert!(b.configure_status(
        4,
        StatusBind {
            immune_psionics: true,
            ..Default::default()
        }
    ));
    assert!(b.configure_warhead(
        1,
        0,
        WarheadEffects {
            psychedelic: true,
            ..Default::default()
        }
    ));
    assert!(b.configure_ballistics(
        1,
        Ballistics {
            spread_256: 3 * 256,
            edge_1000: 0,
            omni_fire: true,
            ..Default::default()
        },
        Ballistics::default()
    ));
    b.configure_area_deploy(1, Some(0));
    assert!(b.toggle_stance(1));
    b.tick();
    assert!(!b.is_berserk(4) && !b.is_berserk(5));
    for _ in 0..299 {
        b.tick_status();
    }
    assert!(b.is_berserk(2) && b.is_berserk(3));
    b.tick_status();
    assert!(!b.is_berserk(2) && b.is_berserk(3));
    for _ in 0..299 {
        b.tick_status();
    }
    assert!(b.is_berserk(3));
    b.tick_status();
    assert!(!b.is_berserk(3));
}

#[test]
fn deployed_cloud_repeats_until_stopped_and_confused_guards_hit_their_own_side() {
    use super::super::control::WarheadEffects;
    let mut b = Battle::new(
        10,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 2, 2),
            u(2, SIDE_ENEMY, KIND_TANK, 4, 2),
            u(3, SIDE_ENEMY, KIND_TANK, 4, 3),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 2, 3),
        ],
        open_map(10, 5),
    );
    b.configure(1, gunner(100, 8));
    b.configure_guard(1, 0, true);
    for id in 2..=3 {
        b.configure(id, gunner(4, 6));
    }
    b.configure(4, unarmed());
    b.configure_warhead(
        1,
        0,
        WarheadEffects {
            psychedelic: true,
            ..Default::default()
        },
    );
    b.configure_ballistics(
        1,
        Ballistics {
            spread_256: 3 * 256,
            edge_1000: 1000,
            affects_allies: true,
            omni_fire: true,
            ..Default::default()
        },
        Ballistics::default(),
    );
    b.configure_area_deploy(1, Some(0));
    assert!(b.toggle_stance(1));
    let mut clouds = 0;
    let mut friendly_fire = false;
    for _ in 0..24 {
        b.tick();
        for shot in b.shots() {
            if shot.from == 1 {
                assert_eq!((shot.tx, shot.ty), (2, 2));
                clouds += 1;
            }
            friendly_fire |= matches!((shot.from, shot.to), (2, 3) | (3, 2));
        }
        assert!(!b.is_berserk(4));
    }
    assert!(clouds > 1 && friendly_fire);
    b.order_stop(&[1]);
    for _ in 0..16 {
        b.tick();
        assert!(b.shots().iter().all(|s| s.from != 1));
    }
}

#[test]
fn generator_drain_is_not_refinery_income_and_stop_releases_the_grid() {
    let mut b = Battle::new(
        6,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 2, 1),
        ],
        open_map(6, 3),
    );
    b.configure_status(
        2,
        StatusBind {
            parasiteable: false,
            drainable: true,
            warpable: false,
            ..Default::default()
        },
    );
    b.configure_drain_target(2, false, true);
    let initial = b.credits();
    b.tick = 37;
    assert!(b.drain_attach(1, 2, 2));
    assert_eq!(b.timed_drain_links().next(), Some((1, 2, 0)));
    assert!(b.grid_drained(SIDE_ENEMY));
    assert!(!b.grid_drained(SIDE_PLAYER));
    for _ in 0..64 {
        b.tick = b.tick.saturating_add(1);
        b.tick_status();
    }
    assert_eq!(b.credits(), initial);
    assert!(b.drain_attach(1, 2, 2));
    assert_eq!(b.timed_drain_links().next(), Some((1, 2, 64)));
    assert!(b.drain_stop(1));
    assert_eq!(b.timed_drain_links().next(), None);
    b.tick_status();
    assert!(!b.grid_drained(SIDE_ENEMY));
    assert!(!b.is_drain_victim(2));
    assert!(b.drain_attach(1, 2, 2));
    assert_eq!(b.timed_drain_links().next(), Some((1, 2, 0)));
}

#[test]
fn warhead_hit_consumes_ordinary_splash_hp() {
    use super::super::control::WarheadEffects;
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 0),
        ],
        open_map(4, 1),
    );
    assert!(b.configure(1, gunner(40, 8)));
    assert!(b.configure(2, unarmed()));
    // Psychedelic consumes detonation (no HP) but still goes through fire_shot
    // (unlike mind-control Special.capacity which short-circuits collect).
    assert!(b.configure_warhead(
        1,
        0,
        WarheadEffects {
            psychedelic: true,
            ..WarheadEffects::default()
        },
    ));
    let before = b.units[ai(&b, 2)].hp;
    b.attack(&[1], 2);
    b.tick();
    assert_eq!(
        b.units[ai(&b, 2)].hp,
        before,
        "consuming warhead must skip ordinary HP"
    );
    assert!(b.hits().is_empty(), "no ordinary hit packets");
    assert!(b.is_berserk(2), "psychedelic still applies its special");
}

#[test]
fn impact_wall_absolute_clears_terrain_wall() {
    use crate::combat::ImpactProfile;
    use crate::map::terrain::Grid;
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
        ],
        open_map(4, 1),
    );
    let mut g = Grid::default();
    g.resize(4, 1);
    assert!(g.set_wall(1, 0, 80));
    assert!(b.bind_terrain(g));
    assert!(b.configure(1, gunner(40, 8)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_impact(
        1,
        0,
        ImpactProfile {
            subject_to_walls: true,
            wall: true,
            wall_absolute: true,
            ..ImpactProfile::default()
        },
    ));
    // Arc so the path crosses the wall cell before the target.
    assert!(b.configure_ballistics(
        1,
        Ballistics {
            arm: 0,
            turn: 0,
            gravity: 0,
            instant: Default::default(),
            mount: Default::default(),
            laser_id: 0,
            impact_id: 0,
            style: 1,
            speed_256: 256,
            spread_256: 0,
            edge_1000: 1000,
            affects_allies: false,
            anim: [0; 16],
            burst: 1,
            burst_delays: [0; 7],
            minimum_256: 0,
            launch_ticks: 0,
            acceleration_q8: 0,
            beam: None,
            ..Default::default()
        },
        Ballistics::default(),
    ));
    b.attack(&[1], 2);
    // Flight due next tick(s); advance until impact.
    let mut traced = false;
    for _ in 0..8 {
        b.tick();
        if let Some(shot) = b.shots().first() {
            assert_eq!((shot.from, shot.to, shot.x, shot.y), (1, 2, 0, 0));
            assert_eq!((shot.tx, shot.ty), (1, 0));
            assert_eq!(
                shot.effect.contact,
                ShotContact::Redirected {
                    intended_x: 3,
                    intended_y: 0
                }
            );
            traced = true;
        }
        if b.terrain_grid()
            .and_then(|g| g.get(1, 0))
            .is_some_and(|c| !c.wall || c.wall_hp == 0)
        {
            break;
        }
    }
    let wall_gone = b
        .terrain_grid()
        .and_then(|g| g.get(1, 0))
        .is_some_and(|c| !c.wall || c.wall_hp == 0);
    assert!(traced);
    assert_eq!((b.impacts()[0].tx, b.impacts()[0].ty), (1, 0));
    assert!(wall_gone, "wall-absolute impact must clear the wall cell");
}

#[test]
fn shrapnel_spawns_sourced_child_hits() {
    use crate::combat::ImpactProfile;
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
        ],
        open_map(8, 1),
    );
    assert!(b.configure(1, gunner(10, 8)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    assert!(b.configure_impact(
        1,
        0,
        ImpactProfile {
            shrapnel_count: 2,
            shrapnel_damage: 15,
            shrapnel_range_256: 4 * 256,
            shrapnel_speed_256: 0, // instant children
            shrapnel_targets: TARGETS_ALL,
            ..ImpactProfile::default()
        },
    ));
    let hp3_before = b.units[ai(&b, 3)].hp;
    b.attack(&[1], 2);
    b.tick();
    assert!(
        b.units[ai(&b, 3)].hp < hp3_before,
        "shrapnel must wound a nearby foe with firer-sourced damage"
    );
    assert!(
        b.combat_wounds()
            .iter()
            .any(|&(vid, _, _, firer, _, dmg)| vid == 3 && firer == 1 && dmg > 0),
        "shrapnel wounds stay sourced to the parent firer"
    );
}

#[test]
fn draining_sentry_answers_only_contacts_in_range() {
    for (draining, x, expected) in [
        (true, 3, Order::Guard { target: 3 }),
        (true, 9, Order::Idle),
        (false, 9, Order::Attack { target: 3 }),
    ] {
        let mut b = Battle::new(
            12,
            3,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
                u(2, SIDE_ENEMY, KIND_BASE, 2, 1),
                u(3, SIDE_ENEMY, KIND_TANK, x, 1),
            ],
            open_map(12, 3),
        );
        b.set_campaign(true);
        assert!(b.configure(1, gunner(25, 8)));
        assert!(b.configure(3, gunner(25, 8)));
        if draining {
            assert!(b.drain_attach(1, 2, 2));
        }
        b.retaliate_from_primary(&Flight {
            from_id: 3,
            to_id: 1,
            firer_side: SIDE_ENEMY,
            ..Flight::default()
        });
        assert_eq!(b.agents[0].order, expected);
    }
}

#[test]
fn drain_weapon_attaches_without_hp_damage() {
    let mut b = Battle::new(
        6,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 3, 1),
        ],
        open_map(6, 3),
    );
    assert!(b.configure(1, gunner(25, 8)));
    assert!(b.configure_drain_weapon(1, true, false));
    assert!(b.configure_status(
        2,
        StatusBind {
            parasiteable: false,
            drainable: true,
            warpable: false,
            bombable: false,
            ..Default::default()
        }
    ));
    let ei = ai(&b, 2);
    let hp_before = b.units[ei].hp;
    b.shot_buf.push(Shot {
        effect: Default::default(),
        from: 1,
        to: 2,
        x: 1,
        y: 1,
        tx: 3,
        ty: 1,
        tick: 0,
        flight: 0,
        style: 0,
        anim: [0; 16],
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        beam: None,
    });
    assert!(b.fire_shot(0, ai(&b, 1), ei));
    assert_eq!(b.units[ei].hp, hp_before, "DrainWeapon must not deal HP");
    assert!(b.is_draining(1), "drain_attach must arm the link");
    assert!(b.is_drain_victim(2));
    // The victim stops working but its own supply is not cut.
    assert!(!b.weapon_powered(ei));
    assert_eq!(b.building_operational(2, false), Some(false));
    assert_eq!(b.building_supplied(2, false), Some(true));
    assert_eq!(b.building_supplied(2, true), Some(false), "never captured");
}

#[test]
fn fire_shot_refuses_undetected_cloak() {
    use super::super::abilities::UnitAbilityBind;
    let mut b = Battle::new(
        8,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 1),
        ],
        open_map(8, 3),
    );
    b.abilities.ensure_len(b.units().len());
    assert!(b.configure(1, gunner(40, 8)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_abilities(
        2,
        UnitAbilityBind {
            cloakable: true,
            ..UnitAbilityBind::default()
        },
    ));
    b.tick_abilities();
    assert!(b.is_cloaked(2));
    let ei = ai(&b, 2);
    let hp_before = b.units[ei].hp;
    b.shot_buf.push(Shot {
        effect: Default::default(),
        from: 1,
        to: 2,
        x: 1,
        y: 1,
        tx: 3,
        ty: 1,
        tick: 0,
        flight: 0,
        style: 0,
        anim: [0; 16],
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        beam: None,
    });
    assert!(
        !b.fire_shot(0, ai(&b, 1), ei),
        "undetected cloak must block fire_shot"
    );
    assert_eq!(b.units[ei].hp, hp_before);
}

#[test]
fn bridge_projectile_uses_field_half_collapse_not_fixed_wipe() {
    use super::super::overlay_ids;
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
        ],
        open_map(4, 1),
    );
    assert!(b.field_add_bridge(1, 0, overlay_ids::LOW_WOOD_MIN + 8, 100));
    assert!(b.configure(1, gunner(40, 8)));
    use crate::combat::ImpactProfile;
    assert!(b.configure_impact(
        1,
        0,
        ImpactProfile {
            wall: true,
            ..ImpactProfile::default()
        },
    ));
    // Aim at empty bridge cell via inaccurate? Direct flight aim at bridge.
    let flight = Flight {
        rider_host: 0,
        control: false,
        particle_carrier: false,
        after_unit: 0,
        displaced: false,
        effect_prefix: 0,
        boarding: false,
        rest_contact: false,
        launch_row: None,
        elite: false,
        gunner_mode: None,
        inviso: false,
        cluster: None,
        rocket: 0,
        missile: None,
        shell: None,
        contact_point: None,
        optics: None,
        impact_id: 0,
        payload_id: 0,
        infantry_death: 1,
        due_tick: 0,
        from_id: 1,
        to_id: 2,
        from_x: 0,
        from_y: 0,
        from_air_height: 0,
        aim_x: 1,
        aim_y: 0,
        style: 0,
        flight: 0,
        anim: [0; 16],
        damage: 40,
        verses: [1000; 11],
        firer_side: SIDE_PLAYER,
        targets: TARGETS_ALL,
        spread_256: 0,
        edge_1000: 1000,
        affects_allies: false,
        slot: 0,
        collision: ImpactCollision::None,
        wall: true,
        wall_absolute: false,
        wood: false,
        shrapnel_count: 0,
        shrapnel_damage: 0,
        shrapnel_range_256: 0,
        shrapnel_speed_256: 0,
        shrapnel_targets: TARGETS_ALL,
        is_shrapnel: false,
        rad_level: 0,
        rad_radius_256: 0,
    };
    b.apply_terrain_damage(&flight, 1, 0);
    let pieces = b.field_bridge_pieces();
    let piece = pieces
        .iter()
        .find(|p| p.x == 1 && p.y == 0)
        .expect("bridge piece");
    assert!(piece.hp > 0, "first hit only halves — deck survives");
    assert_eq!(piece.hp, 50, "half of max_hp=100");
    b.apply_terrain_damage(&flight, 1, 0);
    assert!(
        b.field_bridge_pieces()
            .iter()
            .all(|p| !(p.x == 1 && p.y == 0 && p.hp > 0)),
        "second hit collapses via field state"
    );
}

/// Cross-tick: status DoT wound is cleared by advance_projectiles; campaign
/// health promotes once via pre_clear; firer seat stays the living attacker.
#[test]
fn status_dot_cleared_by_advance_health_promotes_seat_kept() {
    use super::super::control::WarheadEffects;
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, unarmed()));
    assert!(b.configure(2, unarmed()));
    let ai_i = ai(&b, 1);
    let ti = ai(&b, 2);
    b.units[ti].hp = 100;
    let max = b.unit_max_hp(ti);
    // Real warhead apply path (poison overlay) — do not widen status_poison.
    let hit = b.warhead_hit(
        ai_i,
        ti,
        30,
        0,
        Some(WarheadEffects {
            poison: true,
            ..WarheadEffects::default()
        }),
    );
    assert!(hit.applied_special, "poison warhead must install DoT");
    // Mid-status: wound present with player seat before projectile clear.
    b.tick_status();
    let mid = b.combat_wounds();
    assert_eq!(mid.len(), 1);
    assert_eq!(mid[0].0, 2);
    assert_eq!(mid[0].3, 1);
    assert_eq!(mid[0].4, SIDE_PLAYER, "DoT keeps living firer seat");
    assert!(mid[0].5 > 0);
    let after_status = hp(&b, 2);
    assert!(after_status < 100);

    // Clear only — no second status tick — so health promotes exactly once.
    b.advance_projectiles();
    assert!(
        b.combat_wounds().is_empty(),
        "prior status wound must not survive advance_projectiles clear"
    );
    let ch = b.campaign_health_changes();
    assert_eq!(ch.len(), 1, "pre-clear DoT health once: {ch:?}");
    assert_eq!(ch[0], (2, 100.min(max), after_status.min(max), max, true));

    // Next advance with no pending: no replay.
    b.advance_projectiles();
    assert!(b.campaign_health_changes().is_empty());
}

/// Source-free (`firer_id == 0`) stays distinct from a living player-0 firer.
#[test]
fn source_free_and_player_zero_firer_seats_differ_by_id() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    assert_eq!(b.wound_firer_side(0), 0, "source-free seat");
    assert_eq!(b.wound_firer_side(1), SIDE_PLAYER, "living player-0 unit");
    assert!(b.power_damage(2, 5, 0, 0, true) > 0);
    let free = b
        .combat_wounds()
        .last()
        .copied()
        .expect("source-free wound");
    assert_eq!(free.3, 0);
    assert_eq!(free.4, 0);
    assert!(b.power_damage(2, 5, 1, SIDE_PLAYER, true) > 0);
    let sourced = b.combat_wounds().last().copied().expect("sourced wound");
    assert_eq!(sourced.3, 1, "player-0 keeps non-zero firer id");
    assert_eq!(sourced.4, SIDE_PLAYER);
    assert_ne!(
        free.3, sourced.3,
        "source-free and player-0 must not collapse"
    );
}

/// Two reveal passes over the same wound buffer stay idempotent (instant-after-reveal).
#[test]
fn damage_cues_record_each_hit_without_consuming_ai_wounds() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    let start = b.units()[1].hp;
    assert_eq!(b.power_damage(2, 0, 1, SIDE_PLAYER, true), 0);
    assert_eq!(b.power_damage(2, 3, 1, SIDE_PLAYER, true), 3);
    b.finish_wound_tick();
    assert_eq!(b.power_damage(2, 2, 0, SIDE_PLAYER, true), 2);
    let hits = b.damage_cues();
    assert_eq!(hits.len(), 2);
    assert_eq!(
        (hits[0].previous, hits[0].current, hits[0].sourced),
        (start, start - 3, true)
    );
    assert_eq!(
        (hits[1].previous, hits[1].current, hits[1].sourced),
        (start - 3, start - 5, false)
    );
    b.clear_damage_cues();
    assert_eq!(b.combat_wounds().len(), 2);
    b.begin_wound_tick();
    assert!(b.damage_cues().is_empty());
    assert_eq!(b.combat_wounds().len(), 1);
    b.power_damage(2, 1, 1, SIDE_PLAYER, true);
    b.finish_wound_tick();
    b.begin_wound_tick();
    assert!(b.damage_cues().is_empty());
}

#[test]
fn combat_wound_reveal_passes_are_idempotent() {
    use super::super::abilities::UnitAbilityBind;
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_abilities(
        2,
        UnitAbilityBind {
            cloakable: true,
            ..UnitAbilityBind::default()
        },
    ));
    // Direct wound + dual reveal (mirrors delayed then instant passes).
    b.push_combat_wound(2, 1, SIDE_PLAYER, 7);
    b.abilities_on_combat_wounds();
    b.abilities_on_combat_wounds();
    assert_eq!(
        b.combat_wounds().len(),
        1,
        "reveal must not duplicate wounds"
    );
    assert_eq!(b.combat_wounds()[0].5, 7);
}

/// Instant fire with RadLevel impact → site at the aimed cell.
#[test]
fn spread_does_not_stop_at_eight_cells() {
    assert_eq!(spread_scan_radius(0), 0);
    assert_eq!(spread_scan_radius(10 * 256), 10);
    assert_eq!(spread_scan_radius(10 * 256 + 1), 11);
    assert_eq!(spread_scan_radius(u16::MAX), 256);
}

#[test]
fn instant_hit_creates_rad_site_from_impact_profile() {
    use crate::combat::ImpactProfile;
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
        ],
        open_map(6, 1),
    );
    assert!(b.configure(1, gunner(10, 5)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_ballistics(1, Ballistics::default(), Ballistics::default()));
    assert!(b.configure_impact(
        1,
        0,
        ImpactProfile {
            rad_level: 120,
            rad_radius_256: 2 * 256,
            ..ImpactProfile::default()
        },
    ));
    assert_eq!(b.rad_site_level_at(3, 0), 0);
    b.attack(&[1], 2);
    b.tick();
    assert!(
        b.rad_site_level_at(3, 0) >= 120,
        "instant hit must seed rad site"
    );
    assert!(b.radiation_active());
}

/// Arc projectile: site appears on impact tick, not at fire time.
#[test]
fn ballistic_hit_creates_rad_site_on_detonation() {
    use crate::combat::ImpactProfile;
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 4, 0),
        ],
        open_map(8, 1),
    );
    assert!(b.configure(1, gunner(10, 5)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_ballistics(
        1,
        Ballistics {
            style: 1,
            speed_256: 64,
            edge_1000: 1000,
            ..Ballistics::default()
        },
        Ballistics::default(),
    ));
    assert!(b.configure_impact(
        1,
        0,
        ImpactProfile {
            rad_level: 90,
            rad_radius_256: 3 * 256,
            ..ImpactProfile::default()
        },
    ));
    b.attack(&[1], 2);
    b.tick();
    // Still in flight — no site yet.
    assert_eq!(b.rad_site_level_at(4, 0), 0, "site waits for detonation");
    for _ in 0..32 {
        b.tick();
        if b.rad_site_level_at(4, 0) >= 90 {
            break;
        }
    }
    assert!(
        b.rad_site_level_at(4, 0) >= 90,
        "arc detonation must create rad site at aim cell"
    );
}

/// The next hit renews the same epicenter with its remaining strength.
#[test]
fn rad_hit_same_cell_combines_remaining_level() {
    use crate::combat::ImpactProfile;
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
        ],
        open_map(6, 1),
    );
    assert!(b.configure(1, gunner(5, 1)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_ballistics(1, Ballistics::default(), Ballistics::default()));
    assert!(b.configure_impact(
        1,
        0,
        ImpactProfile {
            rad_level: 50,
            rad_radius_256: 256,
            ..ImpactProfile::default()
        },
    ));
    let victim = ai(&b, 2);
    b.units[victim].hp = 500;
    b.attack(&[1], 2);
    b.tick();
    assert_eq!(b.rad_site_level_at(2, 0), 50);
    let shooter = ai(&b, 1);
    b.agents[shooter].cooldown = 0;
    b.tick();
    // One of the initial 50 lifetime ticks has elapsed.
    assert_eq!(b.rad_site_level_at(2, 0), 49 + 50);
    assert_eq!(b.rad_sites().len(), 1);
    assert_eq!(b.rad_sites()[0].created_at, b.tick_count());
    assert_eq!(b.rad_sites()[0].duration, 99);
}

/// Zero radius or zero level leaves the map clean.
#[test]
fn rad_hit_skipped_when_level_or_radius_zero() {
    use crate::combat::ImpactProfile;
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(4, 1),
    );
    assert!(b.configure(1, gunner(10, 5)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_ballistics(1, Ballistics::default(), Ballistics::default()));
    assert!(b.configure_impact(
        1,
        0,
        ImpactProfile {
            rad_level: 100,
            rad_radius_256: 0,
            ..ImpactProfile::default()
        },
    ));
    b.attack(&[1], 2);
    b.tick();
    assert_eq!(b.rad_site_level_at(1, 0), 0);
    assert!(!b.radiation_active());
}

#[test]
fn rad_beam_copies_from_fired_weapon_slot_independent_of_rad_level() {
    use crate::combat::ImpactProfile;
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 4, 0),
        ],
        open_map(6, 1),
    );
    // Dual weapons: primary rad-beam, secondary plain (and AA flyer path below).
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 200,
            targets: TARGETS_GROUND,
            range_256: 5 * 256,
            damage: 15,
            rof: 5,
            speed: 0,
            armor: 0,
            verses: [1000; 11],
            secondary: Some(WeaponSpec {
                targets: TARGETS_AIR,
                range_256: 5 * 256,
                damage: 12,
                rof: 5,
                verses: [1000; 11],
            }),
        },
    ));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure(3, unarmed()));
    let primary = Ballistics {
        edge_1000: 1000,
        beam: Some([17, 190, 224]),
        ..Ballistics::default()
    };
    let secondary = Ballistics {
        edge_1000: 1000,
        beam: Some([9, 8, 7]),
        ..Ballistics::default()
    };
    assert!(b.configure_ballistics(1, primary, secondary));
    // No RadLevel site — beam must still appear.
    assert!(b.configure_impact(1, 0, ImpactProfile::default()));
    assert!(b.configure_impact(1, 1, ImpactProfile::default()));

    let shooter = ai(&b, 1);
    let ti = ai(&b, 2);
    b.units[ti].hp = 200;
    let hp0 = hp(&b, 2);
    b.shot_buf.push(Shot {
        effect: Default::default(),
        from: 1,
        to: 2,
        x: 0,
        y: 0,
        tx: 2,
        ty: 0,
        tick: 0,
        flight: 0,
        style: 0,
        anim: [0; 16],
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        beam: None,
    });
    assert!(b.fire_shot(0, shooter, ti));
    assert_eq!(b.shots().len(), 1);
    assert_eq!(b.shots()[0].beam, Some([17, 190, 224]));
    assert_eq!(b.shots()[0].slot, 0, "primary slot recorded");
    // Target east of firer → yaw32 east = 270° × 32 when unbound.
    assert_eq!(b.shots()[0].yaw32, 270 * 32);
    assert!(hp(&b, 2) < hp0, "ballistics damage still applies");
    assert_eq!(b.rad_site_level_at(2, 0), 0);

    // Unrelated (no beam) weapon slot leaves beam None.
    assert!(b.configure_ballistics(
        1,
        Ballistics {
            edge_1000: 1000,
            beam: None,
            ..Ballistics::default()
        },
        secondary,
    ));
    b.agents[shooter].cooldown = 0;
    b.shot_buf.clear();
    let ti3 = ai(&b, 3);
    b.units[ti3].hp = 200;
    b.shot_buf.push(Shot {
        effect: Default::default(),
        from: 1,
        to: 3,
        x: 0,
        y: 0,
        tx: 4,
        ty: 0,
        tick: 0,
        flight: 0,
        style: 0,
        anim: [0; 16],
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        beam: None,
    });
    assert!(b.fire_shot(0, shooter, ti3));
    assert_eq!(b.shots()[0].beam, None);

    // Secondary slot colour when AA engage picks secondary.
    let mut flyer = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
        ],
        open_map(6, 1),
    );
    assert!(flyer.configure(
        1,
        UnitSpec {
            max_hp: 200,
            targets: TARGETS_GROUND,
            range_256: 5 * 256,
            damage: 15,
            rof: 5,
            speed: 0,
            armor: 0,
            verses: [1000; 11],
            secondary: Some(WeaponSpec {
                targets: TARGETS_AIR,
                range_256: 5 * 256,
                damage: 12,
                rof: 5,
                verses: [1000; 11],
            }),
        },
    ));
    assert!(flyer.configure(2, unarmed()));
    assert!(flyer.configure_ballistics(1, primary, secondary));
    assert!(flyer.set_mobility(2, MOBILITY_FLY));
    let fi = flyer.index_of(2).unwrap();
    flyer.units[fi].hp = 200;
    let hp_f = hp(&flyer, 2);
    flyer.shot_buf.push(Shot {
        effect: Default::default(),
        from: 1,
        to: 2,
        x: 0,
        y: 0,
        tx: 2,
        ty: 0,
        tick: 0,
        flight: 0,
        style: 0,
        anim: [0; 16],
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        beam: None,
    });
    assert!(flyer.fire_shot(0, flyer.index_of(1).unwrap(), fi));
    assert_eq!(flyer.shots()[0].beam, Some([9, 8, 7]));
    assert_eq!(flyer.shots()[0].slot, 1, "secondary AA slot recorded");
    assert_eq!(flyer.shots()[0].yaw32, 270 * 32);
    assert!(hp(&flyer, 2) < hp_f);
}

#[test]
fn fire_shot_records_turret_yaw_when_bound() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
        ],
        open_map(4, 1),
    );
    assert!(b.configure(1, gunner(20, 4)));
    assert!(b.configure(2, unarmed()));
    assert!(b.configure_ballistics(
        1,
        Ballistics {
            edge_1000: 1000,
            beam: Some([1, 2, 3]),
            ..Ballistics::default()
        },
        Ballistics::default(),
    ));
    assert!(b.configure_turret(1, 0, [false, false], [true, true]));
    assert!(b.seed_turret(1, 0)); // north
    let shooter = ai(&b, 1);
    let ti = ai(&b, 2);
    b.shot_buf.push(Shot {
        effect: Default::default(),
        from: 1,
        to: 2,
        x: 0,
        y: 0,
        tx: 2,
        ty: 0,
        tick: 0,
        flight: 0,
        style: 0,
        anim: [0; 16],
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        beam: None,
    });
    assert!(b.fire_shot(0, shooter, ti));
    assert_eq!(
        b.shots()[0].yaw32,
        0,
        "bound turret north wins over aim delta"
    );
    assert_eq!(b.shots()[0].slot, 0);
    assert_eq!(b.shots()[0].beam, Some([1, 2, 3]));
}

fn launched_disk() -> Battle {
    let mut battle = Battle::new(
        14,
        9,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 3, 4),
            u(2, SIDE_ENEMY, KIND_TANK, 8, 4),
        ],
        open_map(14, 9),
    );
    assert!(battle.configure(1, gunner(37, 60)));
    assert!(battle.configure(2, unarmed()));
    battle.set_laser_profiles(
        &[crate::battle::LaserProfile {
            disk: true,
            duration: 15,
            color: [190, 20, 210],
            ..Default::default()
        }],
        None,
    );
    let mut optics = instant_burst(1, [0; 7], [0; 16]);
    optics.laser_id = 1;
    optics.mount.flh = [0, 0, 75];
    assert!(battle.configure_ballistics(1, optics, Ballistics::default()));
    battle.agents[0].mobility = MOBILITY_FLY;
    battle.agents[0].motion.air_height = 750;
    battle.collect_shot(0, 2, 8, 4);
    assert!(battle.fire_shot(0, 0, 1));
    battle
}

#[test]
fn disk_discharge_survives_the_unit_visit_and_only_reports_damage_once() {
    let mut b = launched_disk();
    b.set_campaign(true);
    let hp = b.units[1].hp;
    for _ in 0..17 {
        b.tick();
    }
    assert_eq!(b.units[1].hp, hp - 37);
    assert_eq!(b.combat_wounds().len(), 1);
    assert_eq!(b.hits().len(), 1);
    assert_eq!(b.campaign_health_changes().len(), 1);
    assert!(b.pending_health_changes().is_empty());
    b.tick();
    assert!(b.combat_wounds().is_empty());
    assert!(b.hits().is_empty());
    assert!(b.campaign_health_changes().is_empty());
}

#[test]
fn disk_laser_releases_one_payload_when_the_two_fronts_meet() {
    let mut b = launched_disk();
    let hp = b.units[1].hp;
    assert!(b.agents[0].cooldown > 0);
    assert!(b.shots()[0].effect.laser.unwrap().charging);
    assert!(b.shots()[0].effect.report.is_none());
    assert!(b.disk_segments().is_empty());
    b.advance_projectiles();
    assert!(b.disk_segments().is_empty(), "no same-step discharge");
    for step in 1..=16 {
        b.tick += 1;
        b.advance_projectiles();
        assert_eq!(b.units[1].hp, hp);
        assert!(b.impacts().is_empty());
        let arcs = b.disk_segments();
        if step % 2 == 0 {
            assert!(arcs.is_empty());
            continue;
        }
        assert_eq!(arcs.len(), 2);
        let (a, c) = (arcs[0].1, arcs[1].1);
        assert_eq!(a[0][2], 825);
        assert_eq!(a[0] == c[0], step == 1);
        assert_eq!(a[1] == c[1], step == 15);
        assert!(arcs.iter().all(|(s, _)| s.effect.report.is_none()));
        assert_eq!(arcs[0].0.effect.laser.unwrap().starts_charge, step == 1);
        assert!(!arcs[1].0.effect.laser.unwrap().starts_charge);
    }
    b.tick += 1;
    b.advance_projectiles();
    assert_eq!(b.units[1].hp, hp - 37);
    assert!(
        b.impacts().is_empty(),
        "direct damage avoids an impact sprite"
    );
    let [(pulse, endpoints)] = b.disk_segments() else {
        panic!("one discharge")
    };
    assert!(pulse.effect.report.is_some());
    assert_eq!(pulse.effect.laser.unwrap().duration, 15);
    assert!(!pulse.effect.laser.unwrap().starts_charge);
    assert_eq!(endpoints[0], [3 * 256 + 240, 4 * 256, 825]);
    assert_eq!(endpoints[1], [8 * 256, 4 * 256, 0]);
    b.tick += 1;
    b.advance_projectiles();
    assert_eq!(b.units[1].hp, hp - 37);
    assert!(b.disk_segments().is_empty());
}

#[test]
fn disk_laser_cancels_on_departure_loss_and_crash_without_reacquisition() {
    for cause in 0..4 {
        let mut b = launched_disk();
        b.tick += 1;
        b.advance_projectiles();
        assert_eq!(b.disk_segments().len(), 2);
        let saved = [b.units[0], b.units[1]];
        match cause {
            0 => b.units[1].x += 1,
            1 => b.units[1].hp = 0,
            2 => b.units[0].hp = 0,
            _ => b.agents[0].naval.crash_left = 1,
        }
        for _ in 0..2 {
            b.tick += 1;
            b.advance_projectiles();
            assert!(b.disk_segments().is_empty());
        }
        b.units[..2].copy_from_slice(&saved);
        b.agents[0].naval.crash_left = 0;
        for _ in 0..18 {
            b.tick += 1;
            b.advance_projectiles();
            assert!(b.disk_segments().is_empty());
            assert!(b.impacts().is_empty());
        }
        assert_eq!(b.units[1].hp, saved[1].hp);
    }
}

#[test]
fn disk_laser_tracks_live_positions_and_retains_the_launched_weapon() {
    let mut b = launched_disk();
    let hp = b.units[1].hp;
    b.agents[0].order = Order::Idle;
    b.agents[0].spec = Some(gunner(99, 10));
    b.units[0].x += 1;
    b.units[1].x -= 1;
    for _ in 0..17 {
        b.tick += 1;
        b.advance_projectiles();
    }
    assert_eq!(b.units[1].hp, hp - 37);
    let line = b.disk_segments()[0].1;
    assert_eq!(line[0][0], 4 * 256 + 240);
    assert_eq!(line[1][0], 7 * 256);
}

#[test]
fn retiring_object_displaces_only_its_immediate_successor() {
    let mut b = Battle::new(4, 4, vec![], vec![false; 16]);
    b.order_bank.next_activation = 2;
    b.admit_animation(12);
    b.order_bank.next_activation = 4;
    b.admit_animation(12);
    b.projectiles.flights.push(Flight {
        after_unit: 3,
        ..Default::default()
    });
    b.admit_animation(12);
    assert!(!b.projectiles.displace_after(2, 3));
    assert!(b.projectiles.displace_after(2, 4));
    assert!(!b.projectiles.flights[0].displaced);
    b.projectiles.flights.clear();
    b.projectiles.animations.pop();
    b.visit_projectiles(0);
    b.visit_projectiles(0);
    assert_eq!(b.impact_logic_age(1), Some(1));
    assert_eq!(b.impact_logic_age(2), Some(0));
    b.projectiles.flights.clear();
    b.projectiles.animations.clear();
    b.projectiles.flights.push(Flight {
        after_unit: 3,
        ..Default::default()
    });
    b.admit_animation(12);
    assert!(b.projectiles.displace_after(3, 4));
    assert!(b.projectiles.flights[0].displaced);
    assert!(!b.projectiles.animations[0].displaced);
}

fn fire_stream_battle() -> Battle {
    flame_weapon(KIND_TANK)
}

fn flame_weapon(kind: u8) -> Battle {
    let mut b = Battle::new(
        9,
        5,
        vec![
            u(1, SIDE_PLAYER, kind, 1, 2),
            Unit {
                hp: 500,
                ..u(2, SIDE_ENEMY, KIND_TANK, 4, 2)
            },
        ],
        open_map(9, 5),
    );
    b.seed_scenario(7);
    assert!(b.configure(1, gunner(100, 3)));
    assert!(b.configure(2, unarmed()));
    let gun = Ballistics {
        particle_stream: true,
        fire_profile: 1,
        uncertain_hit: true,
        inviso: true,
        ..instant_burst(2, [0; 7], [0; 16])
    };
    assert!(b.configure_ballistics(1, gun, Ballistics::default()));
    b.set_fire_profiles(&[FireProfile {
        image: "FLARE".into(),
        config: FireConfig {
            lifetime: 9,
            spawn_frames: 1,
            velocity_q16: 40 << 16,
            max_ec: 120,
            max_dc: 3,
            damage: 2,
            verses: [1000; 11],
            start_state: 1,
            end_state: 19,
            normalized: true,
            fade25: 10,
            fade50: 15,
            delete_on_limit: true,
            final_damage_state: 14,
            ..Default::default()
        },
    }]);
    b.attack(&[1], 2);
    b
}

#[test]
fn fire_stream_is_the_only_damage_and_holds_rearm_until_the_tail_expires() {
    let mut b = fire_stream_battle();
    let (mut seen, mut faded, mut shots) = (false, false, 0);
    let initial = hp(&b, 2);
    for _ in 0..160 {
        b.tick();
        assert!(b.impacts().is_empty());
        if let Some(shot) = b.shots().first() {
            assert_eq!(shot.effect.damage, 0);
            shots += 1;
            if shots == 2 {
                break;
            }
            assert_eq!(b.agents[0].cooldown, 3);
        }
        let count = b.fire_particles().count();
        if !seen {
            assert_eq!(hp(&b, 2), initial);
        }
        seen |= count > 0;
        assert!(count <= 9);
        for p in b.fire_particles() {
            assert_eq!(p.image, "FLARE");
            assert!((1..19).contains(&(p.frame % 19)));
            faded |= p.translucency != 0;
        }
        if count > 0 {
            assert_eq!(shots, 1);
        }
    }
    assert_eq!(shots, 2);
    assert!(seen && faded);
    assert!(
        (1..100).contains(&(initial - hp(&b, 2))),
        "only repeated child damage"
    );
}

#[test]
fn fire_stream_release_stops_births_but_preserves_travelling_children() {
    for cause in 0..3 {
        let mut b = fire_stream_battle();
        for _ in 0..24 {
            b.tick();
            if b.fire_particles().count() >= 3 {
                break;
            }
        }
        let before = b.fire_particles().count();
        assert!(before >= 3);
        match cause {
            0 => {
                b.order_stop(&[1]);
            }
            1 => b.move_to(&[1], 1, 4),
            _ => {
                b.units[1].hp = 0;
            }
        }
        // Visit just the active projectile pass, without reacquisition.
        b.tick += 1;
        b.visit_projectiles(0);
        assert!(!b.projectiles.fire_linked(1));
        assert_eq!(b.fire_particles().count(), before);
        for _ in 0..90 {
            b.tick += 1;
            b.visit_projectiles(0);
            assert!(b.fire_particles().count() <= before);
        }
        assert_eq!(b.fire_particles().count(), 0);
    }
}

#[test]
fn fire_stream_render_queries_do_not_change_replayed_state() {
    let mut a = fire_stream_battle();
    let mut b = fire_stream_battle();
    let mut frames = 0;
    for _ in 0..100 {
        a.tick();
        frames += a.fire_particles().count();
        frames += a.fire_particles().count();
        b.tick();
        assert_eq!(a.sync_stamp(), b.sync_stamp());
        assert_eq!(a.save_stamp(), b.save_stamp());
        assert_eq!(a.scenario_rng, b.scenario_rng);
    }
    assert!(frames > 0);
}

#[test]
fn fire_stream_without_a_matching_child_never_falls_back_to_impact_damage() {
    let mut b = fire_stream_battle();
    b.set_fire_profiles(&[]);
    let hp_before = hp(&b, 2);
    let mut launches = 0;
    for _ in 0..20 {
        b.tick();
        launches += b.shots().len();
        assert!(b.fire_particles().next().is_none());
    }
    assert!(launches > 1);
    assert_eq!(hp_before, hp(&b, 2));
}

#[test]
fn fire_stream_fixed_mount_fires_then_sweeps_on_rearm_for_cell_and_unit_orders() {
    for ground in [false, true] {
        let mut b = flame_weapon(KIND_BASE);
        assert!(b.configure_body_turn(1, 10 * 45));
        assert!(b.seed_body_yaw(1, 0));
        if ground {
            assert!(b.order_ground_one(1, 4, 2));
        }
        let (mut fired, mut swept) = (false, false);
        let mut positions = Vec::new();
        for _ in 0..17 {
            b.tick();
            if !b.shots().is_empty() {
                assert!(b.body_turn_idle(1));
                fired = true;
            }
            swept |= fired && !b.body_turn_idle(1);
            positions.clear();
            positions.extend(b.fire_particles().map(|p| p.position));
        }
        assert!(fired && swept);
        assert!(b.turret_yaw32(1).is_none());
        assert!(b.body_turn_idle(1));
        // The first drops are north of the beam. Subsequent drops travel
        // to the east. An already emitted drop must never turn with the gun.
        assert!(positions.iter().any(|p| p[1] < 256));
        assert!(positions.iter().any(|p| p[0] > 2 * 256 && p[1] > 256));
    }
}

#[test]
fn fire_stream_contacts_do_not_award_environmental_kills_to_player_zero() {
    let mut b = fire_stream_battle();
    b.set_campaign(true);
    b.units[1].hp = 1;
    for _ in 0..80 {
        b.tick();
        if b.index_of(2).is_none() {
            break;
        }
    }
    assert!(
        b.campaign_events()
            .iter()
            .any(|event| matches!(event, CampaignEvent::Destroyed { id: 2, attacker: 0 }))
    );
    assert_eq!(b.mission_kills(), 0);
}

#[test]
fn fire_stream_stamps_distinguish_a_pending_sweep_and_a_harmless_carrier() {
    let mut b = flame_weapon(KIND_BASE);
    assert!(b.configure_body_turn(1, 10 * 45));
    for _ in 0..8 {
        b.tick();
        if b.fire_particles().next().is_some() {
            break;
        }
    }
    assert!(b.fire_particles().next().is_some());
    let (save, sync) = (b.save_stamp(), b.sync_stamp());
    assert!(b.configure_body_turn(1, 5 * 45));
    assert_ne!(save, b.save_stamp());
    assert_ne!(sync, b.sync_stamp());
    b.projectiles.flights.push(Flight::default());
    let sync = b.sync_stamp();
    b.projectiles.flights.last_mut().unwrap().particle_carrier = true;
    assert_ne!(sync, b.sync_stamp());
}

#[test]
fn fire_stream_blocks_other_slot_without_consuming_it_or_erasing_live_drops() {
    let mut b = fire_stream_battle();
    for _ in 0..8 {
        b.tick();
        if b.fire_particles().next().is_some() {
            break;
        }
    }
    let live = b.fire_particles().count();
    assert!(live > 0);
    let before = b.agents[0].cooldown;
    assert!(b.stream_blocks_weapon(0, 0));
    assert!(b.projectiles.fire_linked(1));
    assert!(b.stream_blocks_weapon(0, 1));
    assert!(!b.projectiles.fire_linked(1));
    assert_eq!(b.weapon_order(0), Order::Idle);
    assert_eq!(b.agents[0].cooldown, before);
    assert_eq!(b.fire_particles().count(), live);
    assert!(!b.stream_blocks_weapon(0, 1));
}

/// A shooter and a target with 500 hit points, both at a spot of their cell,
/// and walls. The shooter has the order to attack.
fn attack_past_wall(
    shooter: (Unit, u8),
    target: (Unit, u8),
    walls: &[(i32, i32)],
    gun: Ballistics,
) -> Battle {
    let foe = Unit {
        hp: 500,
        ..target.0
    };
    let mut b = Battle::new(12, 12, vec![shooter.0, foe], open_map(12, 12));
    let mut grid = crate::map::terrain::Grid::default();
    grid.resize(12, 12);
    for &(x, y) in walls {
        assert!(grid.set_wall(x, y, 1000));
    }
    assert!(b.bind_terrain(grid));
    let idle = UnitSpec {
        speed: 4,
        ..unarmed()
    };
    assert!(b.configure(1, gunner(10, 30)));
    assert!(b.configure(2, idle));
    assert!(b.configure_ballistics(1, gun, Ballistics::default()));
    for (unit, spot) in [shooter, target] {
        if unit.kind == KIND_INFANTRY {
            assert!(b.configure_locomotor(unit.id, crate::battle::LocomotorKind::Foot));
            assert!(b.configure_motion(unit.id, 65));
            assert!(b.set_unit_sub_cell(unit.id, spot));
        }
    }
    b.attack(&[1], 2);
    b
}

fn wall_hp(b: &Battle, (x, y): (i32, i32)) -> u16 {
    b.terrain_grid().unwrap().get(x, y).unwrap().wall_hp
}

/// Steps until the target or the wall is hit.
fn first_contact(b: &mut Battle, wall: (i32, i32)) {
    for _ in 0..300 {
        b.tick();
        if hp(b, 2) < 500 || wall_hp(b, wall) < 1000 {
            return;
        }
    }
    panic!("no hit");
}

fn rifle() -> Ballistics {
    Ballistics {
        inviso: true,
        subject_to_walls: true,
        ..instant_burst(1, [0; 7], [0; 16])
    }
}

/// The wall runs east from the cell next to the shooter. The target stands
/// behind it, three cells east and two cells south. From the northern corner
/// of the cell the end of the wall is in the way. From a southern corner it is not.
#[test]
fn a_soldier_at_the_end_of_a_wall_walks_only_if_his_corner_has_no_clear_shot() {
    let walls: Vec<_> = (3..8).map(|x| (x, 2)).collect();
    for (spot, in_place) in [(2, false), (3, true), (4, true)] {
        let mut b = attack_past_wall(
            (u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2), spot),
            (u(2, SIDE_ENEMY, KIND_INFANTRY, 5, 4), 2),
            &walls,
            rifle(),
        );
        first_contact(&mut b, walls[0]);
        assert!(hp(&b, 2) < 500);
        let place = (b.units()[0].x, b.units()[0].y);
        assert_eq!(place == (2, 2), in_place, "spot {spot} fires at {place:?}");
    }
}

/// A warhead that breaks walls may fire at a target behind one. A bolt is
/// invisible and reaches the target, a shell hits the wall.
#[test]
fn a_bolt_passes_the_wall_that_stops_a_shell() {
    let shell = Ballistics {
        subject_to_walls: true,
        gravity: 6,
        speed_256: 40,
        ..arc_burst(1, [0; 7])
    };
    for (gun, passes) in [(rifle(), true), (shell, false)] {
        let mut b = attack_past_wall(
            (u(1, SIDE_PLAYER, KIND_TANK, 2, 2), 0),
            (u(2, SIDE_ENEMY, KIND_INFANTRY, 6, 2), 2),
            &[(4, 1), (4, 2), (4, 3)],
            Ballistics { wall: true, ..gun },
        );
        first_contact(&mut b, (4, 2));
        assert_eq!(
            (hp(&b, 2) < 500, wall_hp(&b, (4, 2)) < 1000),
            (passes, !passes)
        );
    }
}

/// The check before the shot looks at one point for each cell and misses the
/// corner of the wall at 2,3. The shell flies through it. The wall at 1,3 is
/// next to the line.
#[test]
fn a_shell_hits_the_corner_of_a_wall_on_its_line() {
    let shell = Ballistics {
        subject_to_walls: true,
        wall: true,
        gravity: 6,
        speed_256: 40,
        ..arc_burst(1, [0; 7])
    };
    for (wall, passes) in [((2, 3), false), ((1, 3), true)] {
        let mut b = attack_past_wall(
            (u(1, SIDE_PLAYER, KIND_TANK, 2, 2), 0),
            (u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 4), 2),
            &[wall],
            shell,
        );
        first_contact(&mut b, wall);
        assert_eq!(
            (hp(&b, 2) < 500, wall_hp(&b, wall) < 1000),
            (passes, !passes)
        );
    }
}

#[test]
fn downhill_shot_clears_the_same_wall_during_aim_and_impact() {
    use crate::map::terrain::Grid;
    for (height, can_hit) in [(0, false), (1, false), (2, true)] {
        let mut b = Battle::new(
            5,
            2,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 4, 1),
                u(2, SIDE_ENEMY, KIND_BASE, 0, 0),
            ],
            open_map(5, 2),
        );
        let mut grid = Grid::default();
        grid.resize(5, 2);
        grid.cells_mut()[9].z = height;
        grid.cells_mut()[0].z = 1;
        assert!(grid.set_wall(1, 0, 80));
        assert!(b.bind_terrain(grid));
        let mut weapon = gunner(60, 45);
        weapon.verses[0] = 500;
        assert!(b.configure(1, weapon));
        assert!(b.configure(2, unarmed()));
        let gun = Ballistics {
            subject_to_walls: true,
            ..instant_burst(1, [0; 7], [0; 16])
        };
        assert!(b.configure_ballistics(1, gun, Ballistics::default()));
        assert_eq!(b.has_clear_shot(0, 1, gun), can_hit);
        assert_eq!(
            b.wall_contact([4 * 256, 256, 0], [0; 3], Some(40)),
            (!can_hit).then_some([1, 0])
        );
        assert_eq!(
            b.wall_contact([4 * 256, 256, 0], [256, 0, 0], None),
            Some([1, 0])
        );
        if can_hit {
            let hp = b.units[1].hp;
            b.attack(&[1], 2);
            b.tick();
            assert_eq!(b.units[1].hp, hp - 30);
            assert_eq!(b.terrain_grid().unwrap().get(1, 0).unwrap().wall_hp, 80);
        }
    }
}

#[test]
fn distributed_burst_releases_each_passive_contact_but_directed_fire_keeps_the_pair() {
    for (distribute, directed, releases) in [(true, false, 1), (true, true, 2), (false, false, 2)] {
        let mut b = Battle::new(
            8,
            4,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
                u(2, SIDE_ENEMY, KIND_TANK, 3, 1),
            ],
            open_map(8, 4),
        );
        assert!(b.configure(1, gunner(1, 20)));
        assert!(b.configure(2, unarmed()));
        assert!(b.configure_ballistics(
            1,
            instant_burst(2, [3; 7], [0; 16]),
            Ballistics::default()
        ));
        b.agents[0].distribution = distribute.then(Default::default);
        if directed {
            b.attack(&[1], 2);
        } else {
            b.agents[0].order = Order::Guard { target: 2 };
            b.agents[0].scan.schedule(0, 27, &mut b.scenario_rng);
        }
        let mut count = 0;
        for _ in 0..8 {
            b.tick();
            count += b.shots().iter().filter(|s| s.from == 1).count();
        }
        assert_eq!(
            count, releases,
            "distributed {distribute}, directed {directed}"
        );
        assert!(!b.bursting(0));
        assert!(b.agents[0].cooldown > 0);
        if distribute && !directed {
            assert_eq!(b.agents[0].order, Order::Idle);
        }
    }
}
