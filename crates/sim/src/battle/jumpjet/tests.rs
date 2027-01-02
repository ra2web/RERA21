use super::*;
use crate::battle::{KIND_TANK, SIDE_ENEMY, SIDE_PLAYER, TARGETS_AIR, Unit, UnitSpec};
use alloc::vec;

pub(super) fn craft() -> JumpjetProfile {
    JumpjetProfile {
        height: 500,
        climb: 10,
        crash: None,
        speed: 30,
        acceleration: 2,
        turn_rate: 4,
        guard_ticks: 27,
        ground_fire_up: 2,
        fire_frames: 6,
        hover_frames: 6,
        balloon_hover: false,
        deploy_to_land: false,
        deploy_frames: 0,
        deploy_frame_ticks: 0,
        walk_rate: 1,
        idle_rate: 0,
        hover_attack: true,
        turn_to_fire: false,
    }
}

#[test]
fn lethal_jumpjet_keeps_thrust_and_terminates_on_the_physical_contact() {
    use crate::battle::{CombatVisualKind, MOBILITY_FLY};
    let mut b = runway(KIND_TANK);
    assert!(b.set_mobility(1, MOBILITY_FLY));
    assert!(b.set_air_height(1, 498));
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            height: 750,
            climb: 6,
            crash: Some(12),
            balloon_hover: true,
            ..craft()
        }
    ));
    b.agents[0].naval.crashable = true;
    b.units[0].hp = 0;
    b.combat_fell(0, 1);
    b.cull_dead();
    b.advance_wrecks();
    assert!(b.units().is_empty());
    assert_eq!(
        b.combat_visuals()[0].kind,
        CombatVisualKind::AirLoss { type_key: 0 }
    );
    for (age, height) in [(0, 498), (1, 492), (2, 474), (27, 24), (28, 6)] {
        while b.tick < age {
            b.tick += 1;
            b.advance_wrecks();
        }
        assert_eq!(b.wreck_poses().next().unwrap().position[2], height);
        assert_eq!(b.combat_visuals().len(), 1);
    }
    b.tick += 1;
    b.advance_wrecks();
    b.advance_wrecks();
    assert_eq!(b.wreck_poses().count(), 0);
    assert_eq!(b.combat_visuals().len(), 2);
    assert_eq!(b.combat_visuals()[1].tick, 29);
    assert!(matches!(
        b.combat_visuals()[1].kind,
        CombatVisualKind::WreckImpact { .. }
    ));
}

#[test]
fn falling_aircraft_releases_one_payload_only_at_the_surface() {
    use crate::battle::{CrashPayload, MOBILITY_FLY, UnitAbilityBind};
    use crate::combat::debris::Blast;
    let mut b = Battle::new(
        6,
        1,
        vec![unit(1, KIND_TANK, 1), unit(2, KIND_TANK, 2)],
        vec![false; 6],
    );
    b.set_campaign(true);
    b.configure_abilities(
        1,
        UnitAbilityBind {
            type_key: 9,
            ..Default::default()
        },
    );
    b.bind_crash_payloads(
        9,
        [Some(CrashPayload {
            blast: Blast {
                damage: 80,
                spread_256: 512,
                edge_1000: 1000,
                verses: [1000; 11],
                ..Default::default()
            },
            ..Default::default()
        }); 2],
    );
    assert!(b.set_mobility(1, MOBILITY_FLY));
    assert!(b.set_air_height(1, 10));
    b.agents[0].naval.crashable = true;
    b.units[0].hp = 0;
    b.combat_fell(0, 1);
    b.cull_dead();
    for height in [9, 7, 4] {
        b.tick += 1;
        b.advance_wrecks();
        assert_eq!(b.wreck_poses().next().unwrap().position[2], height);
        assert_eq!(b.units()[0].hp, 400);
        assert!(b.impacts().is_empty());
    }
    b.tick += 1;
    b.advance_wrecks();
    b.advance_wrecks();
    assert_eq!(b.impacts().len(), 1);
    assert_eq!(b.impacts()[0].tick, 4);
    assert_eq!(b.units()[0].hp, 320);
}

#[test]
fn placed_hover_vehicle_waits_for_orders_then_stays_airborne() {
    let mut b = runway(KIND_TANK);
    assert!(b.set_mobility(1, super::super::MOBILITY_FLY));
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            height: 750,
            climb: 6,
            crash: Some(12),
            balloon_hover: true,
            ..craft()
        }
    ));
    b.scenario_jumpjet_guard(1);
    for _ in 0..135 {
        b.tick();
        assert_eq!(b.air_height(1), 0);
    }
    b.move_to(&[1], 8, 0);
    b.tick();
    assert_eq!(b.air_height(1), 6);
    b.stop(&[1]);
    b.tick();
    assert_eq!(b.air_height(1), 12);
}

#[test]
fn rotor_counter_keeps_its_phase_across_touchdown_and_relaunch() {
    let mut b = runway(KIND_TANK);
    assert!(b.configure_jumpjet(1, craft()));
    b.scenario_jumpjet_guard(1);
    for _ in 0..7 {
        b.tick();
    }
    assert_eq!(b.rotor_pose(1), Some((0, None)));
    b.move_to(&[1], 7, 0);
    b.tick();
    assert_eq!(b.air_height(1), 0);
    assert_eq!(b.rotor_pose(1), Some((1, None)));
    b.tick();
    assert_eq!(b.air_height(1), 10);
    assert_eq!(b.rotor_pose(1), Some((2, None)));
    b.stop(&[1]);
    b.tick();
    assert_eq!(b.air_height(1), 0);
    for _ in 0..8 {
        b.tick();
        assert_eq!(b.rotor_pose(1), Some((3, None)));
    }
    b.move_to(&[1], 8, 0);
    b.tick();
    assert_eq!(b.rotor_pose(1), Some((4, None)));
}

fn unit(id: u32, kind: u8, x: i32) -> Unit {
    Unit {
        id,
        kind,
        side: if id == 1 { SIDE_PLAYER } else { SIDE_ENEMY },
        x,
        y: 0,
        hp: 400,
    }
}

fn runway(kind: u8) -> Battle {
    let mut b = Battle::new(14, 1, vec![unit(1, kind, 1)], vec![false; 14]);
    b.set_campaign(true);
    assert!(b.configure_motion(1, 100));
    b
}

#[test]
fn damage_scatter_reserves_a_jumpjet_spot_before_the_first_climb() {
    let mut b = runway(KIND_INFANTRY);
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            speed: 30,
            climb: 20,
            balloon_hover: true,
            ..craft()
        }
    ));
    assert!(b.configure_body_turn(1, 4));
    b.scenario_jumpjet_guard(1);
    b.set_combat_damage(crate::battle::CombatDamage {
        player_scatter: true,
        ..Default::default()
    });
    b.tick = 57;
    b.scatter_on_wound(0, 0, SIDE_ENEMY);
    assert_eq!(b.air_height(1), 0);
    assert!(matches!(b.agents[0].order, Order::Move { .. }));
    let spot = b.agents[0].motion.jet_leg.to_spot;
    assert!((2..=4).contains(&spot));
    let cursor = b.scenario_rng.clone();
    assert!(b.advance_jumpjet(0));
    assert_eq!(b.air_height(1), 20);
    assert_eq!(b.agents[0].motion.jet_leg.to_spot, spot);
    assert_eq!(b.scenario_rng, cursor);
}

fn helicopter() -> Battle {
    let mut vehicle = unit(1, KIND_TANK, 12);
    vehicle.y = 10;
    let mut b = Battle::new(28, 24, vec![vehicle], vec![false; 28 * 24]);
    b.set_campaign(true);
    assert!(b.configure_motion(1, 100));
    assert!(b.configure_jumpjet(1, craft()));
    assert!(b.configure_body_turn(1, craft().turn_rate * 45));
    assert!(b.seed_body_yaw(1, 64));
    b
}

fn position(b: &Battle) -> (i32, i32) {
    let u = b.units[0];
    let (dx, dy) = b.drive_offsets_256(1).map_or((0, 0), |s| s[0]);
    (
        (u.x - 12) * 256 + i32::from(dx),
        (u.y - 10) * 256 + i32::from(dy),
    )
}

fn armed_balloon(x: i32, y: i32) -> Battle {
    let mut b = helicopter();
    b.set_rotor_hunt_ticks(14);
    b.set_passive_search(27, Some(14));
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 400,
            targets: crate::battle::TARGETS_GROUND,
            range_256: 384,
            damage: 8,
            rof: 50,
            speed: 5,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            height: 750,
            climb: 6,
            speed: 5,
            crash: Some(12),
            balloon_hover: true,
            ..craft()
        }
    ));
    let mut target = unit(2, KIND_TANK, x);
    target.y = y;
    assert!(b.reinforce_exact(target, MOBILITY_LAND));
    b.scenario_sleep(&[2]);
    b
}

fn vertical_bomber(x: i32) -> Battle {
    use crate::battle::Ballistics;
    let mut b = armed_balloon(x, 10);
    let bomb = Ballistics {
        cell_rangefinding: true,
        omni_fire: true,
        drop_ceiling: Some(i32::MAX),
        speed_256: 52,
        gravity: 1,
        ..Default::default()
    };
    assert!(b.configure_ballistics(1, bomb, Ballistics::default()));
    b
}

#[test]
fn an_airship_fires_on_approach_then_finishes_at_its_firing_cell() {
    // Ground distances after the approach are six cells along an axis
    // and four cells along each axis on the diagonal. A shorter weapon
    // selects a different station. A shot already in range needs no move.
    for (dx, dy, range, station) in [
        (10, 0, 7, (4, 0)),
        (-8, -8, 7, (-4, -4)),
        (0, 10, 5, (0, 6)),
        (6, 0, 7, (0, 0)),
    ] {
        let mut b = armed_balloon(12 + dx, 10 + dy);
        b.agents[0].spec.as_mut().unwrap().range_256 = range * 256;
        b.agents[0].ballistics[0].omni_fire = true;
        assert!(b.configure_jumpjet(
            1,
            JumpjetProfile {
                speed: 16,
                climb: 8,
                ..b.jet_profile(0)
            }
        ));
        assert_eq!(b.order_attack(&[1], 2, false), 1);
        let mut release = None;
        for _ in 0..360 {
            b.tick();
            if b.shots().iter().any(|s| s.from == 1 && s.to == 2) {
                release.get_or_insert(position(&b));
            }
        }
        let stop = (station.0 * 256, station.1 * 256);
        assert_eq!(position(&b), stop, "approach ({dx}, {dy})");
        let first = release.expect("airship never fired");
        assert_eq!(first == stop, station == (0, 0));
        assert_eq!(b.agents[0].order, Order::Attack { target: 2 });
    }
}

#[test]
fn an_airships_committed_firing_cell_affects_the_sync_check() {
    let mut b = armed_balloon(22, 10);
    let saved = b.save_stamp();
    let idle = b.sync_stamp();
    b.agents[0].firing_goal = Some((16, 10));
    let committed = b.sync_stamp();
    assert_ne!(idle, committed);
    b.agents[0].firing_goal = Some((16, 11));
    assert_ne!(committed, b.sync_stamp());
    assert_eq!(saved, b.save_stamp());
}

#[test]
fn an_airship_leaves_its_firing_cell_when_the_contact_moves() {
    let mut b = armed_balloon(22, 10);
    b.agents[0].spec.as_mut().unwrap().range_256 = 7 * 256;
    assert!(b.configure_motion(2, 100));
    assert_eq!(b.order_attack(&[1], 2, false), 1);
    for _ in 0..20 {
        b.tick();
    }
    assert_eq!(b.agents[0].firing_goal, Some((16, 10)));
    b.script_move(SIDE_ENEMY, &[2], 22, 19);
    for _ in 0..30 {
        b.tick();
        if b.locomotion_active(2) {
            b.tick();
            assert_eq!(b.agents[0].firing_goal, None);
            assert_eq!(b.agents[0].order, Order::Attack { target: 2 });
            return;
        }
    }
    panic!("the contact never started moving");
}

#[test]
fn vertical_attack_keeps_flying_after_the_first_release() {
    let mut b = vertical_bomber(8);
    assert_eq!(b.order_attack(&[1], 2, false), 1);
    let mut releases = 0;
    for _ in 0..450 {
        b.tick();
        if let Some(shot) = b.shots().iter().find(|shot| shot.from == 1) {
            let [x, y, z] = shot.effect.projectile_position.unwrap();
            assert!(z > 0);
            if releases == 0 {
                // Range permits release before the airframe reaches the target.
                assert!(x > 8 * 256);
            }
            releases += 1;
            if (x, y) == (8 * 256, 10 * 256) {
                assert!(releases > 1);
                assert_eq!(position(&b), (-4 * 256, 0));
                return;
            }
        }
    }
    panic!(
        "no overhead drop after {releases} releases at {:?}",
        position(&b)
    );
}

#[test]
fn stationary_release_waits_for_hover_despite_omnidirectional_aim() {
    let mut b = vertical_bomber(8);
    b.agents[0].ballistics[0].stationary_fire = true;
    assert_eq!(b.order_attack(&[1], 2, false), 1);
    for _ in 0..400 {
        b.tick();
        if b.shots().iter().any(|shot| shot.from == 1) {
            assert_eq!(position(&b), (-4 * 256, 0));
            return;
        }
    }
    panic!("no release after reaching hover");
}

#[test]
fn vertical_hunter_releases_from_rest_then_climbs_over_nearby_contact() {
    let mut b = vertical_bomber(11);
    b.scenario_hunt(&[1]);
    b.tick();
    let first = b.shots().iter().find(|shot| shot.from == 1).unwrap();
    assert_eq!(first.effect.source_air_height, 0);
    assert_eq!((first.tx, first.ty), (12, 10));
    b.tick();
    assert_eq!(b.air_height(1), b.jet_profile(0).climb);
    for _ in 0..250 {
        b.tick();
        if position(&b) == (-256, 0)
            && b.shots()
                .iter()
                .any(|s| s.from == 1 && s.effect.source_air_height > 0 && (s.tx, s.ty) == (11, 10))
        {
            return;
        }
    }
    panic!("no airborne release over the contact");
}

/// A map-placed bomber at rest with a contact on one side, a friendly
/// vehicle on the other, and a payload whose blast reaches all three.
fn parked_bomber(side: u8) -> Battle {
    let mut b = vertical_bomber(13);
    let mut friend = unit(3, KIND_TANK, 12);
    friend.y = 11;
    assert!(b.reinforce_exact(friend, MOBILITY_LAND));
    b.scenario_sleep(&[3]);
    let foe = if side == SIDE_PLAYER {
        SIDE_ENEMY
    } else {
        SIDE_PLAYER
    };
    for (i, side) in [side, foe, side].into_iter().enumerate() {
        b.units[i].side = side;
    }
    let profile = JumpjetProfile {
        hover_attack: false,
        ..b.jet_profile(0)
    };
    assert!(b.configure_jumpjet(1, profile));
    let bomb = &mut b.agents[0].ballistics[0];
    bomb.spread_256 = 512;
    bomb.edge_1000 = 500;
    bomb.affects_allies = true;
    b.scenario_jumpjet_guard(1);
    b
}

#[test]
fn a_parked_bomber_guards_from_the_ground_without_hurting_itself() {
    for side in [SIDE_PLAYER, SIDE_ENEMY] {
        let mut b = parked_bomber(side);
        let mut drops = 0;
        for step in 1..=300 {
            b.tick();
            drops += b.shots().iter().filter(|s| s.from == 1).count();
            assert_eq!(b.air_height(1), 0, "side {side} step {step}");
            assert_eq!(b.move_zone_of(1), MoveZone::Ground);
            assert_eq!(b.units[0].hp, 400, "side {side} step {step}");
        }
        assert!(drops >= 4, "side {side}: {drops} drops");
        assert!(b.units[1].hp < 400);
        assert!(b.units[2].hp < 400);
    }
}

#[test]
fn a_parked_vehicle_can_answer_but_a_settled_flight_keeps_move_until_reordered() {
    use crate::battle::{CombatDamage, MissionResponses, RecruitMission};
    let mut b = vertical_bomber(19);
    b.scenario_jumpjet_guard(1);
    assert_eq!(
        b.agents[0].maneuver,
        crate::battle::maneuvers::Maneuver::None
    );
    assert_eq!(b.retaliation_source(0, 2, SIDE_ENEMY), Some(1));
    b.move_to(&[1], 14, 10);
    for _ in 0..400 {
        b.tick();
        if b.order_idle(1) {
            break;
        }
    }
    assert!(b.order_idle(1) && b.air_height(1) > 0);
    assert_eq!(b.retaliation_source(0, 2, SIDE_ENEMY), None);
    b.set_combat_damage(CombatDamage {
        player_return_fire: true,
        ..Default::default()
    });
    assert_eq!(b.retaliation_source(0, 2, SIDE_ENEMY), Some(1));
    b.set_combat_damage(CombatDamage {
        player_return_fire: true,
        mission_responses: MissionResponses::default().with(RecruitMission::Move, true, false),
        ..Default::default()
    });
    assert_eq!(b.retaliation_source(0, 2, SIDE_ENEMY), None);
    b.stop(&[1]);
    assert_eq!(b.retaliation_source(0, 2, SIDE_ENEMY), Some(1));
}

#[test]
fn losing_a_hover_contact_keeps_move_until_guard_takes_over() {
    for delay in [0, 27] {
        let mut b = vertical_bomber(19);
        b.move_to(&[1], 14, 10);
        assert!((0..400).any(|_| {
            b.tick();
            b.order_idle(1)
        }));
        b.set_passive_search(delay, None);
        b.watch_new_contact(0, 2);
        b.agents[0].order = Order::Guard { target: 2 };
        b.expire_tracked_target(2);
        assert!(b.order_idle(1));
        assert_eq!(b.retaliation_source(0, 2, SIDE_ENEMY), None);
        b.script_assign(SIDE_PLAYER, &[1], 5);
        assert_eq!(b.retaliation_source(0, 2, SIDE_ENEMY), Some(1));
    }
}

#[test]
fn a_team_wait_preserves_the_waypoint_flights_damage_response_until_reassigned() {
    use crate::battle::{CombatDamage, MissionResponses, RecruitMission};
    let mut b = vertical_bomber(1);
    b.set_infantry_guard_ticks(26, 35, 26, 36);
    b.script_move(SIDE_PLAYER, &[1], 22, 10);
    assert!((0..400).any(|_| {
        b.tick();
        b.units[0].x >= 14 && b.agents[0].motion.jet_leg.velocity != 0
    }));
    b.script_guard(SIDE_PLAYER, &[1]);
    assert!(b.centering_guard(0));
    assert_eq!(b.retaliation_source(0, 2, SIDE_ENEMY), None);
    b.set_combat_damage(CombatDamage {
        player_return_fire: true,
        ..Default::default()
    });
    assert_eq!(b.retaliation_source(0, 2, SIDE_ENEMY), Some(1));
    b.set_combat_damage(CombatDamage {
        player_return_fire: true,
        mission_responses: MissionResponses::default().with(RecruitMission::Move, true, false),
        ..Default::default()
    });
    assert_eq!(b.retaliation_source(0, 2, SIDE_ENEMY), None);
    assert!((0..400).any(|_| {
        b.tick();
        b.order_idle(1)
    }));
    assert_eq!(b.retaliation_source(0, 2, SIDE_ENEMY), None);
    b.script_assign(SIDE_PLAYER, &[1], 5);
    assert_eq!(b.retaliation_source(0, 2, SIDE_ENEMY), Some(1));
}

#[test]
fn a_new_waypoint_interrupts_guard_centering_before_the_next_visit() {
    let mut b = vertical_bomber(1);
    b.set_infantry_guard_ticks(26, 35, 26, 36);
    b.script_move(SIDE_PLAYER, &[1], 22, 10);
    assert!((0..400).any(|_| {
        b.tick();
        b.units[0].x >= 14 && b.agents[0].motion.jet_leg.velocity != 0
    }));
    b.script_guard(SIDE_PLAYER, &[1]);
    assert!(b.centering_guard(0));
    b.script_move(SIDE_PLAYER, &[1], 15, 12);
    assert!(!b.centering_guard(0));
    b.tick();
    assert_eq!(b.agents[0].order, Order::Move { x: 15, y: 12 });
}

#[test]
fn a_script_guard_centering_a_moving_airship_can_still_answer_fire() {
    let mut b = vertical_bomber(1);
    b.set_infantry_guard_ticks(26, 35, 26, 36);
    b.move_to(&[1], 22, 10);
    assert!((0..400).any(|_| {
        b.tick();
        b.units[0].x >= 14 && b.agents[0].motion.jet_leg.velocity != 0
    }));
    b.script_guard(SIDE_PLAYER, &[1]);
    assert!(matches!(b.agents[0].order, Order::Move { .. }));
    assert!((0..400).any(|_| {
        b.tick();
        b.order_idle(1)
    }));
    assert_eq!(b.retaliation_source(0, 2, SIDE_ENEMY), Some(1));
}

#[test]
fn an_ordered_bomber_climbs_and_shares_its_first_blast() {
    let mut b = parked_bomber(SIDE_PLAYER);
    assert_eq!(b.order_attack(&[1], 2, false), 1);
    let mut height = 0;
    for _ in 0..40 {
        b.tick();
        assert!(b.air_height(1) >= height);
        height = b.air_height(1);
    }
    assert!(height > 0);
    assert!(b.units[0].hp < 400);
    assert!(b.units[1].hp < 400);
}

#[test]
fn a_destination_lifts_a_parked_bomber_out_of_an_engagement() {
    for attack_move in [false, true] {
        let mut b = parked_bomber(SIDE_PLAYER);
        assert!((0..60).any(|_| {
            b.tick();
            b.shots().iter().any(|s| s.from == 1)
        }));
        assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
        assert_eq!(b.air_height(1), 0);
        let accepted = if attack_move {
            b.order_attack_move(&[1], 18, 10, false)
        } else {
            b.order_move(&[1], 18, 10, false)
        };
        assert_eq!(accepted, 1);
        for _ in 0..10 {
            b.tick();
        }
        assert!(b.air_height(1) > 0, "attack move: {attack_move}");
        assert_eq!(b.move_zone_of(1), MoveZone::Air);
    }
}

#[test]
fn stopping_a_bomb_run_leaves_the_released_round_on_course() {
    let mut b = vertical_bomber(8);
    assert_eq!(b.order_attack(&[1], 2, false), 1);
    let release = (0..350)
        .find_map(|_| {
            b.tick();
            b.shots().iter().find(|s| s.from == 1).copied()
        })
        .unwrap();
    let [x, y, z] = release.effect.projectile_position.unwrap();
    assert!(z > 0);
    assert_eq!(b.order_stop(&[1]), 1);
    for _ in 0..50 {
        b.tick();
        assert_eq!(b.player_order_target(1), None);
        assert!(!b.shots().iter().any(|s| s.from == 1));
        if let Some(hit) = b.impacts().iter().find(|s| s.from == 1) {
            assert_eq!(hit.effect.projectile_position, Some([x, y, 0]));
            return;
        }
    }
    panic!("stop cancelled a released round");
}

#[test]
fn stopping_a_balloon_after_a_move_does_not_arm_a_new_bomb_run() {
    for campaign in [true, false] {
        let mut b = vertical_bomber(23);
        b.set_campaign(campaign);
        b.set_base_ai(!campaign);
        b.set_infantry_guard_ticks(26, 35, 26, 36);
        assert_eq!(b.order_move(&[1], 8, 10, false), 1);
        for _ in 0..220 {
            b.tick();
        }
        assert!(b.air_height(1) > 0);
        assert_eq!(b.order_stop(&[1]), 1);
        let mut arriving = unit(3, KIND_TANK, b.units[0].x + 1);
        arriving.y = b.units[0].y;
        assert!(b.reinforce_exact(arriving, MOBILITY_LAND));
        b.agents[2].sleeping = true;
        for _ in 0..180 {
            b.tick();
            assert_eq!(b.agents[0].order, Order::Idle);
            assert!(!b.shots().iter().any(|s| s.from == 1));
        }
    }
}

#[test]
fn stopping_a_bomb_run_guards_the_stop_cell_without_resuming_pursuit() {
    for passive in [true, false] {
        let mut b = vertical_bomber(8);
        b.agents[0].no_passive = !passive;
        assert_eq!(b.order_attack(&[1], 2, false), 1);
        assert!((0..350).any(|_| {
            b.tick();
            b.shots().iter().any(|shot| shot.from == 1)
        }));
        let before = position(&b);
        let cell = (b.units[0].x, b.units[0].y);
        let center = ((cell.0 - 12) * 256, (cell.1 - 10) * 256);
        assert_ne!(cell, (8, 10));
        assert_ne!(before, center);
        let reload = b.agents[0].cooldown;
        assert!(reload > 0);
        assert_eq!(b.order_stop(&[1]), 1);
        assert_eq!(position(&b), before);
        assert_eq!(b.agents[0].cooldown, reload);
        let mut released = false;
        let mut guarded_in_flight = false;
        for _ in 0..120 {
            b.tick();
            assert_eq!(b.player_order_target(1), None);
            if b.agents[0].order == (Order::Guard { target: 2 }) {
                guarded_in_flight |= position(&b) != center;
            }
            released |= b.shots().iter().any(|shot| shot.from == 1);
        }
        assert_eq!(guarded_in_flight, passive);
        assert_eq!(released, passive);
        assert_eq!(position(&b), center);
    }
}

#[test]
fn a_new_move_replaces_the_stop_cell_during_a_bomb_run() {
    let mut b = vertical_bomber(8);
    assert_eq!(b.order_attack(&[1], 2, false), 1);
    assert!((0..350).any(|_| {
        b.tick();
        b.shots().iter().any(|shot| shot.from == 1)
    }));
    assert_eq!(b.order_stop(&[1]), 1);
    b.tick();
    assert_eq!(b.order_move(&[1], 13, 10, false), 1);
    for _ in 0..350 {
        b.tick();
    }
    assert_eq!(position(&b), (256, 0));
}

#[test]
fn pursuing_balloon_keeps_course_and_thrust_through_interception() {
    let mut b = armed_balloon(8, 9);
    b.scenario_hunt(&[1]);
    assert!(!b.locomotion_active(1));
    for (tick, offset) in [
        (1, (0, 0)),
        (64, (0, 0)),
        (65, (1, -1)),
        (66, (4, -2)),
        (70, (20, -12)),
        (75, (33, -34)),
        (80, (34, -59)),
        (84, (26, -79)),
    ] {
        while b.tick < tick {
            b.tick();
            assert!(b.locomotion_active(1), "visit {}", b.tick);
            assert_eq!(b.stride_ticks(1), 0);
        }
        assert_eq!(b.air_height(1), (tick - 1) * 6);
        assert_eq!(position(&b), offset, "visit {tick}");
    }
    b.agents[0].naval.crashable = true;
    b.units[0].hp = 0;
    b.combat_fell(0, 1);
    b.cull_dead();
    b.advance_wrecks();
    assert!(!b.locomotion_active(1));
    for (tick, dx, dy, z) in [(85, 23, -84, 492), (98, 25, -148, 258), (112, 80, -161, 6)] {
        while b.tick < tick {
            b.tick += 1;
            b.advance_wrecks();
        }
        let point = b.wreck_poses().next().unwrap().position;
        assert_eq!(point, [12 * 256 + dx, 10 * 256 + dy, z], "visit {tick}");
    }
    b.tick += 1;
    b.advance_wrecks();
    assert_eq!(b.wreck_poses().count(), 0);
}

#[test]
fn flight_infantry_turns_while_climbing_and_holds_the_ordered_subcell() {
    let mut flyer = unit(1, KIND_INFANTRY, 12);
    flyer.y = 10;
    let mut b = Battle::new(
        28,
        24,
        vec![flyer, unit(2, KIND_TANK, 25)],
        vec![false; 28 * 24],
    );
    let profile = JumpjetProfile {
        climb: 20,
        balloon_hover: true,
        ..craft()
    };
    assert!(b.configure_motion(1, 100));
    assert!(b.configure_jumpjet(1, profile));
    assert!(b.configure_body_turn(1, profile.turn_rate * 45));
    assert!(b.seed_body_yaw(1, 192));
    // The samples are measured from the centre of the cell.
    b.infantry_release_at(1, 12, 10);
    assert_eq!(b.infantry_claim_at(1, 12, 10, Some(0)), Some(0));
    b.scenario_rng = crate::time::scenario::ScenarioRng::new(0);
    let mut rng = b.scenario_rng.clone();
    assert_eq!(rng.range(0..=3), 3);
    b.move_to(&[1], 5, 10);
    assert_eq!(b.agents[0].order, Order::Move { x: 5, y: 10 });
    let samples = [
        (0, 0, 0, 16_384),
        (7, 0, 0, 16_384),
        (8, 0, 0, 17_455),
        (13, 0, 0, 22_695),
        (14, 1, 1, 23_743),
        (24, 19, 117, 34_299),
        (36, -229, 330, 47_405),
        (80, -1489, 103, 50_670),
        (100, -1728, 64, 49_153),
    ];
    for tick in 0..=100 {
        assert!(b.advance_jumpjet(0));
        assert!(b.advance_rotor_move(0), "step {tick}");
        assert_eq!(b.air_height(1), (tick * 20).min(500));
        if tick == 0 || tick == 80 {
            assert!(b.locomotion_active(1));
        }
        if let Some(&(_, x, y, raw)) = samples.iter().find(|s| s.0 == tick) {
            assert_eq!(position(&b), (x, y), "step {tick}");
            assert_eq!(
                b.agents[0].motion.jet_leg.station.raw_heading(),
                raw,
                "step {tick}"
            );
            assert_eq!(
                b.body_yaw32(1),
                Some(super::super::turret::DriveTurn::yaw_from_raw(raw))
            );
        }
    }
    assert_eq!(b.agents[0].order, Order::Idle);
    assert_eq!(b.scenario_rng, rng);
    assert_eq!(b.layer_mark(10 * 28 + 5, MOBILITY_FLY), 1);
    assert!(!b.locomotion_active(1), "holding at the reserved spot");
}

#[test]
fn a_first_lift_off_rises_from_the_soldiers_own_spot() {
    for (spot, offset) in [(0, (0, 0)), (2, (64, -64)), (3, (-64, 64)), (4, (64, 64))] {
        let mut flyer = unit(1, KIND_INFANTRY, 12);
        flyer.y = 10;
        let units = vec![flyer, unit(2, KIND_TANK, 25)];
        let mut b = Battle::new(28, 24, units, vec![false; 28 * 24]);
        let profile = JumpjetProfile {
            climb: 20,
            balloon_hover: true,
            ..craft()
        };
        assert!(b.configure_motion(1, 100));
        assert!(b.configure_jumpjet(1, profile));
        assert!(b.configure_body_turn(1, profile.turn_rate * 45));
        b.infantry_release_at(1, 12, 10);
        assert_eq!(b.infantry_claim_at(1, 12, 10, Some(spot)), Some(spot));
        b.move_to(&[1], 5, 10);
        for step in 0..8 {
            assert!(b.advance_jumpjet(0) && b.advance_rotor_move(0));
            assert_eq!(position(&b), offset, "spot {spot}, step {step}");
        }
    }
}

#[test]
fn grounded_flight_gunner_keeps_aim_after_releasing_the_shot() {
    let mut b = runway(KIND_INFANTRY);
    assert!(b.reinforce_exact(unit(2, KIND_TANK, 5), MOBILITY_LAND));
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            balloon_hover: true,
            ..craft()
        }
    ));
    assert!(b.configure_body_turn(1, 180));
    assert!(b.seed_body_yaw(1, 192));
    assert_eq!(b.infantry_body_yaw32(1), None);
    b.agents[0].order = Order::Guard { target: 2 };
    b.agents[0].cooldown = 26;
    assert_eq!(b.infantry_fire_stage(1), None);
    assert_eq!(b.scripted_body_yaw32(1), None);
    assert_eq!(b.infantry_body_yaw32(1), Some(270 * 32));
    assert_eq!(b.air_height(1), 0);
}

#[test]
fn flight_infantry_faces_a_live_target_without_turning_its_course_or_firing() {
    let mut b = runway(KIND_INFANTRY);
    assert!(b.reinforce_exact(unit(2, KIND_TANK, 5), MOBILITY_LAND));
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            balloon_hover: true,
            ..craft()
        }
    ));
    assert!(b.configure_body_turn(1, 180));
    assert!(b.seed_body_yaw(1, 192));
    let a = &mut b.agents[0];
    a.motion.air_height = 500;
    a.motion.jet_leg = FlightLeg {
        station: station::Approach::cruise(JetHeading::new(22_637), 30),
        cruise: 30,
        to_spot: 4,
        ..Default::default()
    };
    let course = JetHeading::new(22_637).yaw();
    assert_eq!(b.body_yaw32(1), Some(course));
    for order in [Order::Guard { target: 2 }, Order::Attack { target: 2 }] {
        b.agents[0].order = order;
        assert!(b.body_yaw32(1).unwrap().abs_diff(270 * 32) < 720);
        assert_eq!(b.agents[0].body.unwrap().yaw32, 90 * 32);
        assert_eq!(b.infantry_fire_stage(1), None);
    }
    b.units[1].hp = 0;
    assert_eq!(b.body_yaw32(1), Some(course));
}

#[test]
fn balloon_leaves_on_door_axis_before_rally_and_respects_redirects() {
    use super::super::KIND_BASE;
    for redirect in [false, true] {
        let mut factory = unit(1, KIND_BASE, 1);
        factory.y = 1;
        let mut b = Battle::new(14, 12, vec![factory], vec![false; 168]);
        b.set_campaign(true);
        assert!(b.reserve_structure(1, 5, 3));
        assert!(b.set_factory_apron(1));
        let mut craft_unit = unit(2, KIND_TANK, 3);
        craft_unit.side = SIDE_PLAYER;
        craft_unit.y = 2;
        assert!(b.spawn_factory_aircraft(craft_unit, 1, 1, 2, (6, 3)));
        b.configure_motion(2, 100);
        b.configure_jumpjet(
            2,
            JumpjetProfile {
                balloon_hover: true,
                ..craft()
            },
        );
        b.configure_body_turn(2, 180);
        b.face_factory_exit(2);
        for _ in 0..19 {
            b.tick();
        }
        assert_eq!(b.body_yaw32(2), Some(270 * 32));
        assert!(b.air_height(2) > 0 && b.air_height(2) < craft().height / 2);
        let destination = if redirect {
            b.move_to(&[2], 9, 7);
            (9, 7)
        } else {
            (6, 3)
        };
        for _ in 0..200 {
            b.tick();
        }
        let u = b.units[b.index_of(2).unwrap()];
        assert_eq!((u.x, u.y), destination);
        assert!(!b.factory_roof_open(1));
    }
}

#[test]
fn balloon_reversal_uses_continuous_heading_and_holds_altitude_at_arrival() {
    let mut b = helicopter();
    b.configure_jumpjet(
        1,
        JumpjetProfile {
            balloon_hover: true,
            turn_rate: 2,
            ..craft()
        },
    );
    b.configure_body_turn(1, 90);
    let mut last = b.body_yaw32(1).unwrap();
    let mut changes = 0;
    b.move_to(&[1], 5, 10);
    for _ in 0..260 {
        b.tick();
        let yaw = b.body_yaw32(1).unwrap();
        let delta = yaw.abs_diff(last);
        // Whole visits divide the arc. The last visit can absorb a partial step.
        assert!(delta.min(360 * 32 - delta) <= 2 * 90, "{last} -> {yaw}");
        changes += usize::from(yaw != last);
        last = yaw;
    }
    assert!(changes > 24);
    assert_eq!(position(&b), (-7 * 256, 0));
    assert!(b.air_height(1) > 400);
    assert_eq!(b.layer_mark(10 * 28 + 5, MOBILITY_FLY), 1);
}

#[test]
fn reversing_helicopter_turns_during_climb_and_flies_its_bearing() {
    let mut b = helicopter();
    b.move_to(&[1], 5, 10);
    b.tick();
    assert_eq!((position(&b), b.air_height(1)), ((0, 0), 0));
    for age in 1..=142 {
        b.tick();
        let (x, y) = position(&b);
        if age < 14 {
            assert_eq!(b.body_yaw32(1), Some(270 * 32));
        }
        if age <= 25 {
            assert_eq!((x, y), (0, 0));
        } else if age == 26 {
            assert_eq!((x, y, b.air_height(1)), (0, -2, 260));
        } else if age == 36 {
            assert!(x.abs_diff(-59) < 12 && y.abs_diff(-119) < 12);
            assert!(b.body_yaw32(1).unwrap().abs_diff(45 * 32) <= 5 * 32);
        } else if age == 43 {
            assert!(x.abs_diff(-244) < 12 && y.abs_diff(-187) < 12);
        } else if age == 84 {
            assert!(x.abs_diff(-1471) < 16 && y.abs_diff(-54) < 16);
            assert_eq!(b.air_height(1), 490);
        } else if age == 105 {
            assert_eq!((x, y), (-1792, 0));
            assert!(b.air_height(1).abs_diff(335) <= 10);
        }
    }
    assert_eq!((position(&b), b.air_height(1)), ((-1792, 0), 0));
    assert_eq!(b.layer_mark(10 * 28 + 5, MOBILITY_LAND), 1);
    assert_eq!(b.layer_mark(10 * 28 + 5, MOBILITY_FLY), 0);
}

#[test]
fn level_approach_holds_horizontal_position_until_the_roof_is_clear() {
    let mut b = Battle::new(
        20,
        2,
        vec![unit(1, KIND_INFANTRY, 1), unit(2, KIND_BASE, 6)],
        vec![false; 40],
    );
    b.set_campaign(true);
    assert!(b.reserve_structure(2, 4, 2));
    b.set_structure_roof(2, 10);
    assert!(b.configure_motion(1, 100));
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            climb: 20,
            balloon_hover: true,
            ..craft()
        }
    ));
    assert!(b.configure_body_turn(1, 4));
    b.scenario_sleep(&[2]);
    b.move_to(&[1], 14, 0);
    let (mut peak, mut held) = (0, 0);
    for _ in 0..260 {
        let (p, h) = (position(&b), b.air_height(1));
        b.tick();
        let z = b.air_height(1);
        peak = peak.max(z);
        if z > h && (500..10 * super::super::LEVEL_HEIGHT + 250).contains(&h) {
            assert_eq!(position(&b), p);
            held += 1;
        }
    }
    assert!(held > 0);
    assert_eq!(peak, 10 * super::super::LEVEL_HEIGHT + 500);
    assert_eq!((b.units[0].x, b.air_height(1)), (14, 500));
}

#[test]
fn walkable_apron_retains_the_roof_until_the_owner_leaves() {
    let mut b = Battle::new(12, 3, vec![unit(1, KIND_BASE, 2)], vec![false; 36]);
    assert!(b.reserve_structure(1, 5, 3));
    b.set_structure_roof(1, 4);
    assert!(b.set_factory_apron(1));
    let edge = b.cell_index(6, 1).unwrap();
    assert_eq!(b.layer_mark(edge, MOBILITY_LAND), 0);
    assert_eq!(b.flight_roof_at(edge), 4 * super::super::LEVEL_HEIGHT);
    assert_eq!(b.flight_roof_at(edge + 1), 0);
    b.units[0].hp = 0;
    b.cull_dead();
    assert_eq!(b.flight_roof_at(edge), 0);
    assert!(b.apron_cells.is_empty());
}

#[test]
fn air_column_survives_compaction_rebuild_and_crossing_departure() {
    let mut b = Battle::new(
        12,
        1,
        (1..=4).map(|id| unit(id, KIND_TANK, id as i32)).collect(),
        vec![false; 12],
    );
    for id in 2..=4 {
        assert!(b.configure_jumpjet(id, craft()));
        assert!(b.set_mobility(id, MOBILITY_FLY));
        b.release_air_mark(id as usize, id);
        b.units[id as usize - 1].x = 5;
        b.claim_air_mark(5, id);
    }
    let occupants = |battle: &Battle| {
        let mut ids = vec![];
        battle.collect_layers_at_cell(5, 0, &mut ids);
        ids.sort_unstable();
        ids
    };
    assert_eq!(occupants(&b), [2, 3, 4]);
    b.units[0].hp = 0;
    b.cull_dead();
    assert_eq!(b.air_transit[&5], [1, 2]);
    assert_eq!(occupants(&b), [2, 3, 4]);
    b.rebuild_occupancy();
    assert_eq!(b.air_transit[&5], [1, 2]);
    assert_eq!(occupants(&b), [2, 3, 4]);
    b.release_air_mark(5, 2);
    assert_eq!(occupants(&b), [2, 4]);
    b.release_air_mark(5, 3);
    assert_eq!(occupants(&b), [2]);
    assert!(b.air_transit.is_empty());
}

#[test]
fn mid_stride_redirect_preserves_position_and_takes_only_one_step() {
    let mut b = helicopter();
    b.move_to(&[1], 22, 10);
    for _ in 0..53 {
        b.tick();
    }
    let before = position(&b);
    assert!(before.0 > 0);
    b.move_to(&[1], 7, 14);
    b.tick();
    let after = position(&b);
    assert!(after.0.abs_diff(before.0) <= 30 && after.1.abs_diff(before.1) <= 30);
    assert_ne!(b.body_yaw32(1), Some(270 * 32));
    for _ in 0..240 {
        b.tick();
    }
    assert_eq!((position(&b), b.air_height(1)), ((-5 * 256, 4 * 256), 0));
}

#[test]
fn helicopter_climbs_before_travel_and_lands_after_the_last_stride() {
    let mut b = runway(KIND_TANK);
    assert!(b.configure_jumpjet(1, craft()));
    assert!(b.configure_body_turn(1, 6 * 45));
    assert!(b.seed_body_yaw(1, 64));
    b.tick();
    assert_eq!(b.air_height(1), 0);
    b.move_to(&[1], 10, 0);
    b.tick();
    assert_eq!(b.air_height(1), 0);
    for tick in 1..=25 {
        b.tick();
        assert_eq!(b.air_height(1), tick * 10);
        assert_eq!(b.units[0].x, 1);
    }
    b.tick();
    assert_eq!(b.air_height(1), 260);
    // Occupy the physical column while accelerating, including when
    // pointing straight at the destination from takeoff.
    assert_eq!(b.units[0].x, 1);
    assert_eq!(b.layer_mark(1, MOBILITY_FLY), 1);
    assert_eq!(b.layer_mark(2, MOBILITY_FLY), 0);
    assert_eq!(b.stride_ticks(1), 0);
    assert_eq!(b.drive_offsets_256(1).unwrap()[0], (2, 0));
    b.tick();
    assert_eq!(b.drive_offsets_256(1).unwrap()[0], (6, 0));
    for _ in 27..50 {
        b.tick();
    }
    assert_eq!(b.air_height(1), 500);
    for _ in 0..160 {
        b.tick();
    }
    assert_eq!(b.units[0].x, 10);
    assert_eq!(b.air_height(1), 0);
    assert_eq!(b.move_zone_of(1), MoveZone::Ground);
    assert_eq!(b.layer_mark(10, MOBILITY_LAND), 1);
    assert_eq!(b.layer_mark(10, MOBILITY_FLY), 0);
}

#[test]
fn helicopter_finishes_climb_before_the_three_cell_approach_and_touchdown() {
    let mut b = helicopter();
    b.move_to(&[1], 15, 10);
    for t in 1..=103 {
        b.tick();
        let expected_z = match t {
            1..=51 => (t - 1) * 10,
            52..=53 => 500,
            _ => (103 - t) * 10,
        };
        let expected_x = match t {
            1..=26 => 0,
            27..=41 => (t - 26) * (t - 25),
            42..=53 => 240 + (t - 41) * 30,
            54..=62 => [627, 651, 672, 690, 705, 720, 732, 741, 747][(t - 54) as usize],
            _ => 768,
        };
        assert_eq!(position(&b), ((expected_x as i32), 0), "step {t}");
        assert_eq!(b.air_height(1), expected_z, "step {t}");
    }
    assert_eq!(b.move_zone_of(1), MoveZone::Ground);
    assert_eq!(b.layer_mark(10 * 28 + 15, MOBILITY_LAND), 1);
    assert_eq!(b.layer_mark(10 * 28 + 15, MOBILITY_FLY), 0);
}

#[test]
fn departing_gunship_reaches_a_neighbor_while_still_climbing() {
    let mut b = helicopter();
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            deploy_to_land: true,
            ..craft()
        }
    ));
    b.tick = 236;
    assert_eq!(b.open_hover_cell(0), Some((0, 1)));
    b.tick = 245;
    assert_eq!(b.open_hover_cell(0), Some((1, -1)));
    b.move_to(&[1], 12, 11);
    b.tick();
    assert_eq!(b.air_height(1), 0);
    for age in 1..=60 {
        b.tick();
        let height = if age <= 36 { age } else { age - 1 };
        assert_eq!(b.air_height(1), (height * 10).min(500), "step {age}");
        let y = match age {
            1..=25 => 0,
            26..=43 => [
                1, 4, 10, 18, 28, 40, 54, 70, 88, 108, 130, 154, 175, 193, 208, 220, 229, 235,
            ][(age - 26) as usize],
            _ => 256,
        };
        assert_eq!(position(&b), (0, y), "step {age}");
    }
    assert_eq!(b.move_zone_of(1), MoveZone::Air);
}

#[test]
fn parked_map_rotor_does_not_displace_an_existing_ground_unit() {
    let mut b = runway(KIND_TANK);
    assert!(b.set_mobility(1, MOBILITY_FLY));
    let ground = Unit {
        side: SIDE_PLAYER,
        ..unit(2, KIND_TANK, 1)
    };
    assert!(b.reinforce_exact(ground, MOBILITY_LAND));
    assert!(b.configure_jumpjet(1, craft()));
    b.scenario_jumpjet_guard(1);
    for _ in 0..8 {
        b.tick();
        assert_eq!(b.air_height(1), 0);
        assert!(!b.air_target(0));
        assert_eq!(b.rotor_pose(1), Some((0, None)));
        assert_eq!(b.layer_mark(1, MOBILITY_LAND), 2);
        assert_eq!(b.layer_mark(1, MOBILITY_FLY), 1);
    }
    b.move_to(&[1], 8, 0);
    b.tick();
    assert_eq!(b.air_height(1), 0);
    b.tick();
    assert_eq!(b.air_height(1), 10);
    assert_eq!(b.layer_mark(1, MOBILITY_LAND), 2);
}

#[test]
fn straight_water_approach_keeps_the_destination_until_a_new_order() {
    let mut b = helicopter();
    let mut water = vec![false; 28 * 24];
    water[10 * 28 + 16] = true;
    b.set_surfaces(water, vec![]);
    b.move_to(&[1], 16, 10);
    for step in 1..=80 {
        b.tick();
        let x = match step {
            27 => 2,
            55 => 660,
            56 => 687,
            73 => 960,
            74 => 975,
            75 => 987,
            76 => 996,
            77 => 1002,
            78..=80 => 1024,
            _ => continue,
        };
        assert_eq!(position(&b), (x, 0), "step {step}");
        assert_eq!(b.air_height(1), ((step - 1) * 10).min(500));
        if step < 78 {
            assert_eq!(b.agents[0].order, Order::Move { x: 16, y: 10 });
        } else {
            assert!(b.order_idle(1));
            assert!(b.agents[0].motion.jet_leg.landing.is_some());
        }
    }
    b.move_to(&[1], 19, 10);
    for _ in 0..150 {
        b.tick();
    }
    assert_eq!(position(&b), (1792, 0));
    assert_eq!(b.air_height(1), 0);
    assert_eq!(b.layer_mark(10 * 28 + 19, MOBILITY_LAND), 1);
}

#[test]
fn player_stop_during_liftoff_finishes_the_climb_and_diverts_to_a_neighbor() {
    let cases = [
        (59, 64, (13, 10), 97, (156, 0), 360, 8640, 138),
        (60, 74, (11, 11), 103, (-168, 212), 410, 3713, 144),
    ];
    for (start, stop, dest, level_tick, offset, height, yaw, touchdown) in cases {
        let mut b = helicopter();
        b.tick = start;
        assert_eq!(b.order_move(&[1], 16, 7, false), 1);
        while b.tick < stop {
            b.tick();
        }
        let z = b.air_height(1);
        assert_eq!(b.order_stop(&[1]), 1);
        assert_eq!(b.unit_order_depth(1), 0);
        b.tick();
        assert_eq!(b.air_height(1), z + 10);
        while b.tick < level_tick - 1 {
            b.tick();
        }
        assert_eq!(b.air_height(1), height);
        b.tick();
        assert_eq!(b.air_height(1), height);
        assert_eq!(position(&b), offset);
        assert_eq!(b.body_yaw32(1), Some(yaw));
        while b.tick < touchdown {
            assert_ne!(b.air_height(1), 0, "early touchdown at {}", b.tick);
            b.tick();
        }
        assert_eq!((b.units[0].x, b.units[0].y), dest);
        assert_eq!(b.air_height(1), 0);
        assert!(b.order_idle(1));
    }
}

#[test]
fn arriving_over_water_releases_the_next_queued_leg() {
    let mut b = helicopter();
    let mut water = vec![false; 28 * 24];
    water[7 * 28 + 16] = true;
    b.set_surfaces(water, vec![]);
    assert_eq!(b.order_move(&[1], 16, 7, false), 1);
    assert_eq!(b.order_move(&[1], 19, 7, true), 1);
    for _ in 0..88 {
        b.tick();
    }
    assert_eq!(position(&b), (1024, -768));
    assert_eq!(b.air_height(1), 500);
    for _ in 0..180 {
        b.tick();
    }
    assert_eq!(b.unit_order_depth(1), 0);
    assert_eq!(position(&b), (1792, -768));
    assert_eq!(b.air_height(1), 0);
    assert_eq!(b.layer_mark(7 * 28 + 19, MOBILITY_LAND), 1);
}

#[test]
fn an_empty_hold_does_not_immediately_make_a_landed_carrier_idle() {
    use crate::battle::RecruitMission;
    for (rate, interrupt) in [(4, false), (19, false), (4, true)] {
        let mut b = helicopter();
        assert!(b.reinforce_exact(
            Unit {
                side: SIDE_PLAYER,
                y: 9,
                ..unit(2, KIND_INFANTRY, 12)
            },
            MOBILITY_LAND
        ));
        b.set_unload_ticks(rate);
        assert!(b.configure_lift(1, 1, 1, 1));
        assert!(b.configure_lift(2, 0, 1, 1));
        assert!(b.script_load(SIDE_PLAYER, &[1, 2], true));
        assert!(b.unload_all(1));
        for _ in 0..60 {
            if !b.is_carried(2) {
                break;
            }
            b.tick();
        }
        assert!(!b.is_carried(2));
        assert!(b.script_unload(SIDE_PLAYER, &[1, 2]));
        if interrupt {
            b.script_move(SIDE_PLAYER, &[1], 16, 10);
            assert!(b.recruit_mission(1, false) == Some(RecruitMission::Move));
            b.tick();
            assert!(b.recruit_mission(1, false) != Some(RecruitMission::Unload));
            continue;
        }
        let start = b.tick_count();
        while b.recruit_mission(1, false) == Some(RecruitMission::Unload) {
            assert!(b.tick_count() - start <= 2 * (rate + 2));
            b.tick();
        }
        assert!((2 * rate..=2 * (rate + 2)).contains(&(b.tick_count() - start)));
        assert!(b.recruit_mission(1, false) == Some(RecruitMission::Guard));
    }
}

#[test]
fn landed_transport_rejects_airborne_exit_and_recovers_after_terrain_clears() {
    use crate::battle::CampaignEvent;
    let mut b = Battle::new(
        14,
        10,
        vec![
            Unit {
                y: 5,
                ..unit(1, KIND_TANK, 3)
            },
            Unit {
                side: SIDE_PLAYER,
                y: 4,
                ..unit(2, KIND_INFANTRY, 3)
            },
        ],
        vec![false; 140],
    );
    b.set_campaign(true);
    assert!(b.set_mobility(1, MOBILITY_FLY));
    assert!(b.configure_jumpjet(1, craft()));
    assert!(b.campaign_events().is_empty(), "initial ground placement");
    assert!(b.configure_motion(1, 100));
    assert!(b.configure_body_turn(1, 180));
    assert!(b.configure_lift(1, 1, 1, 1));
    assert!(b.configure_lift(2, 0, 1, 1));
    assert!(b.script_load(SIDE_PLAYER, &[1, 2], true));
    let mut water = vec![false; 140];
    water[5 * 14 + 8] = true;
    b.set_surfaces(water, vec![]);
    b.script_move(SIDE_PLAYER, &[1], 8, 5);
    for _ in 0..200 {
        b.tick();
        assert!(!b.script_unload(SIDE_PLAYER, &[1, 2]));
        assert!(!b.unload_all(1));
    }
    assert!(b.order_idle(1));
    assert!(!b.script_move_settled(1));
    assert!(b.is_carried(2));
    assert!(b.campaign_events().is_empty());
    b.set_surfaces(vec![false; 140], vec![]);
    for _ in 0..100 {
        b.tick();
        if b.script_move_settled(1) {
            break;
        }
    }
    assert_eq!(
        b.campaign_events(),
        &[CampaignEvent::Touchdown { id: 1, x: 8, y: 5 }]
    );
    assert!(b.script_move_settled(1));
    assert!(b.unload_all(1));
    b.tick();
    b.script_move(SIDE_PLAYER, &[1], 5, 5);
    for _ in 0..200 {
        b.tick();
    }
    assert!(b.is_carried(2), "a new flight cancels the previous unload");
    assert_eq!(b.campaign_events().len(), 2);
    assert!(b.unload_all(1));
    for _ in 0..6 {
        b.tick();
    }
    assert!(!b.is_carried(2));
    assert_eq!(b.campaign_events().len(), 2, "no duplicate while parked");
}

#[test]
fn landed_transport_settlement_excludes_permanent_hover_and_deploy_to_land() {
    for (balloon_hover, deploy_to_land) in [(true, false), (false, true)] {
        let mut b = runway(KIND_TANK);
        assert!(b.set_mobility(1, MOBILITY_FLY));
        assert!(b.set_air_height(1, 500));
        assert!(b.configure_jumpjet(
            1,
            JumpjetProfile {
                balloon_hover,
                deploy_to_land,
                ..craft()
            }
        ));
        b.tick();
        assert!(b.script_move_settled(1));
        assert_eq!(b.air_height(1), 500);
        assert!(b.campaign_events().is_empty());
    }
}

#[test]
fn helicopter_brakes_before_water_and_retains_the_last_physical_bearing() {
    let mut b = helicopter();
    let mut water = vec![false; 28 * 24];
    water[7 * 28 + 16] = true;
    b.set_surfaces(water, vec![]);
    b.move_to(&[1], 16, 7);
    for step in 1..=85 {
        b.tick();
        if step == 85 {
            assert_eq!(position(&b), (1000, -755));
        }
    }
    for (x, y, yaw) in [
        (1002, -757, 9544),
        (1004, -759, 9473),
        (1024, -768, 9399),
        (1024, -768, 9284),
    ] {
        b.tick();
        assert_eq!(position(&b), (x, y));
        assert_eq!(b.body_yaw32(1), Some(yaw));
        assert_eq!(b.air_height(1), 500);
    }
    let held = b.rotor_pose(1).unwrap().0;
    for t in 1..=12_u32 {
        if t == 3 || t == 8 {
            assert_eq!(b.order_move(&[1], 16, 7, false), 1);
        }
        b.tick();
        assert!(b.order_idle(1));
        assert_eq!(b.air_height(1), 500);
        assert_eq!(b.rotor_pose(1).unwrap().0 - held, t.div_ceil(2));
    }
}

#[test]
fn diagonal_hover_uses_quantized_bearings_through_the_braking_step() {
    let mut b = helicopter();
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            deploy_to_land: true,
            ..craft()
        }
    ));
    b.move_to(&[1], 13, 9);
    b.tick();
    let samples = [
        (1, -2),
        (3, -5),
        (7, -10),
        (12, -16),
        (19, -23),
        (27, -32),
        (37, -42),
        (48, -54),
        (61, -67),
        (75, -81),
        (90, -97),
        (107, -114),
        (125, -132),
        (145, -152),
        (166, -173),
        (186, -192),
        (203, -209),
        (218, -223),
        (231, -235),
        (256, -256),
    ];
    for age in 1..=51 {
        b.tick();
        let height = if age <= 39 { age } else { age - 1 };
        assert_eq!(b.air_height(1), height * 10, "step {age}");
        let point = match age {
            1..=25 => (0, 0),
            26..=45 => samples[(age - 26) as usize],
            _ => (256, -256),
        };
        assert_eq!(position(&b), point, "step {age}");
        if age == 45 {
            assert_eq!(b.body_yaw32(1), Some(9910));
        } else if age > 45 {
            assert_eq!(b.body_yaw32(1), Some(9856));
        }
    }
}

#[test]
fn airborne_hunt_visits_follow_placement_across_climb_and_retained_contact() {
    use crate::battle::TARGETS_GROUND;

    let mut b = runway(KIND_TANK);
    b.seed_scenario(3);
    b.set_rotor_hunt_ticks(14);
    b.set_passive_search(45, Some(14));
    let mut ally = unit(2, KIND_INFANTRY, 2);
    ally.side = SIDE_PLAYER;
    assert!(b.reinforce_exact(ally, MOBILITY_LAND));
    assert!(b.reinforce_exact(unit(3, KIND_TANK, 12), MOBILITY_LAND));
    for id in [1, 2] {
        assert!(b.configure(
            id,
            UnitSpec {
                max_hp: 400,
                targets: TARGETS_GROUND,
                range_256: 256,
                damage: 8,
                rof: 40,
                speed: 12,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        assert!(b.configure_jumpjet(
            id,
            JumpjetProfile {
                balloon_hover: true,
                ..craft()
            }
        ));
    }
    b.configure_ground_hunt(14, 1, &[(2, 0), (1, 0)]);
    b.scenario_sleep(&[3]);
    let mut expected = b.scenario_rng.clone();
    b.scenario_hunt(&[1, 2]);
    assert!(b.agents[..2].iter().all(|a| a.order == Order::Idle));
    let mut due = [1, 1];
    for t in 1..=43 {
        b.tick();
        for i in [1, 0] {
            if t == due[i] {
                expected.range(0..=2);
                due[i] = t + 14 + expected.range(0..=2);
            }
            assert_eq!(b.agents[i].order, Order::Attack { target: 3 });
            assert_eq!(b.agents[i].scan.visit, due[i]);
            assert!(b.agents[i].firing_goal.is_none());
        }
        assert_eq!(b.scenario_rng, expected, "step {t}");
    }
}

#[test]
fn hunting_rotorcraft_keeps_momentum_across_the_first_shot() {
    use crate::battle::TARGETS_GROUND;

    for deploy in [false, true] {
        let mut b = runway(KIND_TANK);
        b.set_rotor_hunt_ticks(14);
        b.set_passive_search(27, Some(14));
        assert!(b.configure(
            1,
            UnitSpec {
                max_hp: 400,
                targets: TARGETS_GROUND,
                range_256: 6 * 256,
                damage: 8,
                rof: 40,
                speed: 12,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        assert!(b.configure_jumpjet(
            1,
            JumpjetProfile {
                deploy_to_land: deploy,
                ..craft()
            }
        ));
        assert!(b.reinforce_exact(unit(2, KIND_TANK, 9), MOBILITY_LAND));
        b.scenario_sleep(&[2]);
        b.scenario_hunt(&[1]);
        let mut expected = b.scenario_rng.clone();
        let mut due = 1;
        for t in 1..=64 {
            if t == due {
                expected.range(0..=2);
                due += 14 + expected.range(0..=2);
            }
            b.tick();
            if t < 51 {
                assert_eq!(b.scenario_rng, expected, "step {t}");
                assert_eq!(b.agents[0].scan.visit, due);
            }
            assert_eq!(b.air_height(1), ((t - 1) * 10).min(500));
            assert_eq!(b.shots().iter().any(|s| s.from == 1), t == 51, "step {t}");
            if t >= 50 {
                let expected_x = [
                    510, 540, 570, 600, 627, 651, 672, 690, 705, 720, 732, 741, 747, 768, 768,
                ][(t - 50) as usize];
                let dx = b.drive_offsets_256(1).map_or(0, |s| i32::from(s[0].0));
                assert_eq!((b.units[0].x - 1) * 256 + dx, expected_x, "step {t}");
            }
        }
    }
}

#[test]
fn airborne_loss_keeps_the_final_hover_station_and_the_following_contact_draw() {
    // Moving, hovering and stationary sentries at the lethal hit. The
    // first value is the scenario stream position before order cleanup.
    for (cursor, speed, spot, next) in [
        (812, 30, 3, 160_942_496),
        (912, 30, 2, 241_453_066),
        (868, 0, 3, 191_783_866),
    ] {
        let mut b = runway(KIND_INFANTRY);
        let jet = JumpjetProfile {
            speed,
            climb: 20,
            crash: Some(25),
            balloon_hover: true,
            ..craft()
        };
        assert!(b.configure_jumpjet(1, jet));
        for _ in 0..25 {
            b.tick();
        }
        b.scenario_rng = crate::time::scenario::ScenarioRng::new(3);
        for _ in 0..cursor {
            b.scenario_rng.next_u32();
        }
        let before = b.infantry_fall(0).unwrap();
        b.units[0].hp = 0;
        b.combat_fell(0, 3);
        let station = b.agents[0].motion.guard_station.unwrap();
        assert_eq!((station.dx, station.dy, station.spot), (0, 0, spot));
        assert!(!station.pending);
        assert_eq!(b.scenario_rng.next_u32(), next);
        let crate::battle::CombatVisualKind::AirborneInfantryDeath(loss) =
            b.combat_visuals()[0].kind
        else {
            panic!("missing airborne loss")
        };
        assert_eq!(loss, before);
    }
}

#[test]
fn airborne_loss_releases_the_unit_but_retains_the_descent() {
    let mut battle = runway(KIND_INFANTRY);
    let jet = JumpjetProfile {
        climb: 20,
        crash: Some(25),
        balloon_hover: true,
        ..craft()
    };
    assert!(battle.configure_jumpjet(1, jet));
    assert!(battle.infantry_fall(0).is_none());
    for _ in 0..25 {
        battle.tick();
    }
    battle.set_infantry_blast_ticks(8);
    battle.units[0].hp = 0;
    battle.combat_fell(0, 0);
    battle.cull_dead();
    assert!(battle.index_of(1).is_none());
    let crate::battle::CombatVisualKind::AirborneInfantryDeath(mut loss) =
        battle.combat_visuals()[0].kind
    else {
        panic!("missing airborne loss")
    };
    assert_ne!(loss.blast_id, 0);
    assert_eq!(battle.impact_age(loss.blast_id), Some(0));
    assert_eq!(loss.touchdown(), 12);
    assert_eq!(
        [0, 1, 2, 11, 12].map(|age| loss.height_at(age)),
        [500, 475, 430, 25, 0]
    );
    assert!(!loss.intercept_deck(5));
    assert!(loss.intercept_deck(4));
    assert_eq!((loss.height_at(0), loss.touchdown()), (84, 3));
}

#[test]
fn defeated_jumpjet_uses_its_flight_pose_and_normal_blast_clock() {
    let mut b = Battle::new(
        14,
        1,
        vec![unit(1, KIND_INFANTRY, 1), unit(2, KIND_TANK, 10)],
        vec![false; 14],
    );
    assert!(b.set_skirmish_teams(&[(0, 0), (1, 0)]));
    assert!(b.set_mobility(1, crate::battle::MOBILITY_FLY));
    assert!(b.set_air_height(1, 370));
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            climb: 20,
            crash: Some(25),
            balloon_hover: true,
            ..craft()
        }
    ));
    b.set_infantry_blast_ticks(8);
    let mut expected = b.infantry_fall(0).unwrap();
    b.eliminate_skirmish_owner(SIDE_PLAYER, &[]);
    assert!(b.index_of(1).is_none());
    let crate::battle::CombatVisualKind::AirborneInfantryDeath(fall) = b.combat_visuals()[0].kind
    else {
        panic!("missing airborne loss")
    };
    assert_ne!(fall.blast_id, 0);
    assert_eq!(b.impact_age(fall.blast_id), Some(0));
    expected.blast_id = fall.blast_id;
    assert_eq!(fall, expected);
    assert_eq!(fall.height_at(0), 370);
}

#[test]
fn a_climbing_casualty_finishes_the_vertical_step_before_dropping() {
    let mut battle = runway(KIND_INFANTRY);
    assert!(battle.configure_jumpjet(
        1,
        JumpjetProfile {
            height: 1000,
            climb: 20,
            crash: Some(10),
            balloon_hover: true,
            ..craft()
        }
    ));
    for _ in 0..42 {
        battle.tick();
    }
    let loss = battle.infantry_fall(0).unwrap();
    assert_eq!(
        [0, 1, 2, 29, 30].map(|age| loss.height_at(age)),
        [840, 850, 820, 10, 0]
    );
    assert_eq!(loss.touchdown(), 30);
    assert!(battle.configure_jumpjet(1, craft()));
    assert!(battle.infantry_fall(0).is_none());
}

#[test]
fn hovering_infantry_releases_ground_and_reaches_cruise_in_25_steps() {
    let mut b = runway(KIND_INFANTRY);
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            climb: 20,
            balloon_hover: true,
            ..craft()
        }
    ));
    for tick in 1..=25 {
        b.tick();
        assert_eq!(b.air_height(1), tick * 20);
    }
    b.tick();
    assert_eq!(b.air_height(1), 500);
    assert_eq!(b.layer_mark(1, MOBILITY_LAND), 0);
    assert_eq!(b.layer_mark(1, MOBILITY_FLY), 1);
    assert!(b.reinforce_exact(unit(2, KIND_TANK, 1), MOBILITY_LAND));
    assert!(b.configure_jumpjet(1, craft()));
    b.tick();
    assert_eq!(b.air_height(1), 500);
    assert_eq!(b.layer_mark(1, MOBILITY_LAND), 2);
    assert_eq!(b.layer_mark(1, MOBILITY_FLY), 1);
}

#[test]
fn mapped_flight_infantry_keep_their_ground_anchor_through_liftoff() {
    for (raw, slot, offset) in [
        (0, 0, (0, 0)),
        (1, 0, (0, 0)),
        (2, 2, (64, -64)),
        (3, 3, (-64, 64)),
        (4, 4, (64, 64)),
    ] {
        let mut b = runway(KIND_INFANTRY);
        let previous = b.unit_sub_cell(1);
        assert!(!b.seed_jumpjet_spot(1, raw));
        assert_eq!(b.unit_sub_cell(1), previous);
        assert!(b.configure_jumpjet(
            1,
            JumpjetProfile {
                climb: 20,
                ..craft()
            }
        ));
        assert!(b.seed_jumpjet_spot(1, raw));
        assert!(!b.seed_jumpjet_spot(1, 5));
        assert_eq!(b.unit_sub_cell(1), Some(slot));
        assert_eq!(b.drive_offsets_256(1).unwrap_or_default(), [offset; 2]);
        b.move_to(&[1], 8, 0);
        for _ in 0..12 {
            b.tick();
            assert_eq!(b.drive_offsets_256(1).unwrap_or_default(), [offset; 2]);
        }
        assert_eq!(b.air_height(1), 240);
        assert!(!b.seed_jumpjet_spot(1, raw));
        b.tick();
        assert_eq!(b.units[0].x, 2);
        assert_eq!(
            b.drive_offsets_256(1).unwrap()[0],
            (offset.0 - 256, offset.1)
        );
    }
}

#[test]
fn map_guard_and_sleep_wait_on_the_ground_then_hover_after_a_move() {
    for sleep in [false, true] {
        let mut b = runway(KIND_INFANTRY);
        assert!(b.configure_jumpjet(
            1,
            JumpjetProfile {
                climb: 20,
                balloon_hover: true,
                ..craft()
            }
        ));
        if sleep {
            b.scenario_sleep(&[1]);
        } else {
            b.scenario_jumpjet_guard(1);
        }
        for _ in 0..130 {
            b.tick();
        }
        assert_eq!(b.air_height(1), 0);
        b.move_to(&[1], 8, 0);
        b.tick();
        assert_eq!(b.air_height(1), 20);
        for _ in 1..12 {
            b.tick();
        }
        assert_eq!(b.units[0].x, 1);
        b.tick();
        // At clearance the next cell is reserved, but the first sample
        // remains at the takeoff point. Only the following tick moves.
        assert_eq!(b.air_height(1), 260);
        assert_eq!(b.units[0].x, 2);
        assert_eq!(b.drive_offsets_256(1), Some([(-256, 0), (-254, 0)]));
        b.tick();
        assert_eq!(b.air_height(1), 280);
        assert_eq!(b.units[0].x, 2);
        assert_eq!(b.drive_offsets_256(1), Some([(-254, 0), (-250, 0)]));
        for _ in 0..150 {
            b.tick();
        }
        assert_eq!(b.units[0].x, 8);
        assert_eq!(b.air_height(1), 500);
    }
}

#[test]
fn ground_sentry_decides_before_guard_jitter_and_drawing_is_passive() {
    let mut b = runway(KIND_INFANTRY);
    b.scenario_rng = crate::time::scenario::ScenarioRng::new(3);
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            guard_ticks: 26,
            ..craft()
        }
    ));
    b.configure_sentry_idle(1, 135 << 16);
    assert_eq!(b.sentry_idle(1), None);
    b.scenario_jumpjet_guard(1);
    b.tick = 1;
    b.poll_jumpjet_guard(0);
    assert_eq!(b.agents[0].scan.visit, 28);
    assert_eq!(b.sentry_idle(1).unwrap().0, 0);
    b.tick = 28;
    b.poll_jumpjet_guard(0);
    assert_eq!(b.sentry_idle(1), Some((1, 0)));
    assert_eq!(b.agents[0].scan.visit, 54);
    let rng = b.scenario_rng.clone();
    b.tick = 40;
    for _ in 0..3 {
        assert_eq!(b.sentry_idle(1), Some((1, 12)));
    }
    assert_eq!(b.scenario_rng, rng);
    b.move_to(&[1], 8, 0);
    assert_eq!(b.sentry_idle(1), None);
}

fn flying_sentry(distance: i32) -> Battle {
    let mut b = runway(KIND_INFANTRY);
    b.seed_scenario(3);
    b.set_passive_search(27, None);
    b.set_infantry_guard_ticks(27, 36, 27, 36);
    assert!(b.configure_body_turn(1, craft().turn_rate * 45));
    assert!(b.reinforce_exact(unit(2, KIND_TANK, 1 + distance), MOBILITY_LAND));
    b.scenario_sleep(&[2]);
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 400,
            targets: crate::battle::TARGETS_GROUND,
            range_256: 5 * 256,
            damage: 8,
            rof: 30,
            speed: 9,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            climb: 20,
            balloon_hover: true,
            ..craft()
        }
    ));
    b.scenario_jumpjet_guard(1);
    b
}

fn idle_hover(kind: u8) -> Battle {
    let mut b = runway(kind);
    b.seed_scenario(3);
    b.set_passive_search(27, None);
    b.set_infantry_guard_ticks(26, 35, 26, 36);
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 400,
            targets: crate::battle::TARGETS_GROUND,
            range_256: 5 * 256,
            damage: 25,
            rof: 15,
            speed: 9,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(b.configure_body_turn(1, craft().turn_rate * 45));
    assert!(b.set_mobility(1, MOBILITY_FLY));
    assert!(b.set_air_height(1, 500));
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            balloon_hover: true,
            ..craft()
        }
    ));
    b
}

#[test]
fn idle_jumpjets_search_again_after_a_move_an_attack_or_reinforcement() {
    for kind in [KIND_INFANTRY, KIND_TANK] {
        for command in ["move", "advance", "attack", "arrival"] {
            let mut b = idle_hover(kind);
            match command {
                "move" => assert_eq!(b.order_move(&[1], 5, 0, false), 1),
                "advance" => assert_eq!(b.order_attack_move(&[1], 5, 0, false), 1),
                "attack" => {
                    assert!(b.reinforce_exact(
                        Unit {
                            hp: 1,
                            ..unit(2, KIND_TANK, 3)
                        },
                        MOBILITY_LAND
                    ));
                    b.scenario_sleep(&[2]);
                    assert_eq!(b.order_attack(&[1], 2, false), 1);
                }
                _ => {}
            }
            for _ in 0..180 {
                b.tick();
            }
            assert!(b.script_move_settled(1), "{kind} {command}");
            assert!(b.air_height(1) > 0);
            assert!(b.index_of(2).is_none_or(|i| b.units[i].hp <= 0));
            let x = b.units[0].x;
            assert!(b.reinforce_exact(unit(3, KIND_TANK, x + 3), MOBILITY_LAND));
            b.scenario_sleep(&[3]);
            assert!(
                (0..90).any(|_| {
                    b.tick();
                    b.shots().iter().any(|s| s.from == 1 && s.to == 3)
                }),
                "{kind} {command}"
            );
        }
    }
}

#[test]
fn stopping_before_the_first_vertical_step_keeps_a_hovering_unit_quiet() {
    for (kind, opportunity) in [
        (KIND_INFANTRY, false),
        (KIND_TANK, false),
        (KIND_TANK, true),
    ] {
        let mut b = idle_hover(kind);
        b.agents[0].opportunity_fire = opportunity;
        assert!(b.set_air_height(1, 0));
        b.scenario_jumpjet_guard(1);
        assert_eq!(b.order_move(&[1], 8, 0, false), 1);
        assert_eq!(b.air_height(1), 0);
        assert_eq!(b.order_stop(&[1]), 1);
        for _ in 0..80 {
            b.tick();
        }
        assert!(b.air_height(1) > 0);
        assert!(b.reinforce_exact(unit(2, KIND_TANK, 4), MOBILITY_LAND));
        b.scenario_sleep(&[2]);
        let fired = (0..180).any(|_| {
            b.tick();
            b.shots().iter().any(|s| s.from == 1 && s.to == 2)
        });
        assert_eq!(fired, opportunity);
    }
}

#[test]
fn a_guard_line_during_flight_keeps_its_watch_after_centering() {
    for kind in [KIND_INFANTRY, KIND_TANK] {
        let mut b = idle_hover(kind);
        b.set_script_members(&[1]);
        b.script_move(SIDE_PLAYER, &[1], 11, 0);
        for _ in 0..180 {
            b.tick();
            if b.units[0].x >= 5 {
                break;
            }
        }
        let x = b.units[0].x;
        assert!((5..11).contains(&x));
        b.script_guard(SIDE_PLAYER, &[1]);
        assert!(matches!(b.agents[0].order, Order::Move { .. }));
        for _ in 0..180 {
            b.tick();
        }
        assert!(b.order_idle(1));
        assert_eq!(b.units[0].x, x);
        assert!(b.is_local_watch(0));
        assert!(b.reinforce_exact(unit(2, KIND_TANK, x + 2), MOBILITY_LAND));
        b.scenario_sleep(&[2]);
        assert!((0..180).any(|_| {
            b.tick();
            b.shots().iter().any(|s| s.from == 1 && s.to == 2)
        }));
    }
}

#[test]
fn timed_team_guard_keeps_hover_search_after_the_team_disbands() {
    for kind in [KIND_INFANTRY, KIND_TANK] {
        for disband in [false, true] {
            let mut b = idle_hover(kind);
            b.set_campaign(true);
            b.set_script_members(&[1]);
            b.script_guard(SIDE_PLAYER, &[1]);
            if disband {
                b.set_script_members(&[]);
            }
            assert!(b.reinforce_exact(unit(2, KIND_TANK, 4), MOBILITY_LAND));
            b.scenario_sleep(&[2]);
            assert!((0..240).any(|_| {
                b.tick();
                b.shots().iter().any(|s| s.from == 1 && s.to == 2)
            }));
        }
    }
}

#[test]
fn stop_silences_local_hover_until_a_new_order() {
    for campaign in [true, false] {
        for (kind, opportunity) in [
            (KIND_INFANTRY, false),
            (KIND_TANK, false),
            (KIND_TANK, true),
        ] {
            let mut b = idle_hover(kind);
            b.agents[0].opportunity_fire = opportunity;
            // Keep both sides in the skirmish before the close contact arrives.
            assert!(b.reinforce_exact(unit(2, KIND_TANK, 12), MOBILITY_LAND));
            b.scenario_sleep(&[2]);
            b.set_campaign(campaign);
            b.set_base_ai(!campaign);
            for _ in 0..60 {
                b.tick();
            }
            assert_eq!(b.order_stop(&[1]), 1);
            assert!(b.reinforce_exact(unit(3, KIND_TANK, 4), MOBILITY_LAND));
            b.agents[2].sleeping = true;
            let fired = (0..350).any(|_| {
                b.tick();
                b.shots().iter().any(|s| s.from == 1 && s.to == 3)
            });
            assert_eq!(fired, opportunity, "campaign={campaign}, kind={kind}");
            if !opportunity {
                assert_eq!(b.order_guard(&[1], false), 1);
                assert!((0..90).any(|_| {
                    b.tick();
                    b.shots().iter().any(|s| s.from == 1 && s.to == 3)
                }));
            }
        }
    }
}

#[test]
fn area_order_replaces_parked_poll_without_resetting_search_or_extending_reach() {
    let mut b = flying_sentry(7);
    assert!(b.agents[0].motion.parked_guard);
    for _ in 0..55 {
        b.tick();
    }
    assert_eq!(b.order_guard(&[1], false), 1);
    assert!(!b.agents[0].motion.parked_guard);
    assert!(b.is_area_watch(0));
    // The last passive scan is still cooling down. Accepting a post
    // must not buy a second search on the first mission visit.
    b.tick();
    assert_eq!(b.agents[0].order, Order::Idle);
    let revisit = b.agents[0].scan.visit;
    assert!(revisit > b.tick);
    while b.tick + 1 < revisit {
        b.tick();
        assert_eq!(b.air_height(1), 0);
        assert_eq!(b.agents[0].order, Order::Idle);
    }
    for _ in 0..200 {
        b.tick();
        if b.units[1].hp < 400 {
            break;
        }
    }
    assert!(b.air_height(1) > 0);
    assert!(b.units[0].x > 1);
    assert!(b.units[1].hp < 400);
    assert_eq!(b.order_guard(&[1], false), 1);
    assert!(b.is_area_watch(0));
    assert_eq!(b.order_move(&[1], 0, 0, false), 1);
    assert!(!b.is_area_watch(0));
}

#[test]
fn stop_redirects_an_airborne_sentry_without_losing_the_post_or_snapping_to_a_subcell() {
    let mut b = flying_sentry(8);
    assert_eq!(b.order_guard(&[1], false), 1);
    for _ in 0..180 {
        b.tick();
        if b.infantry_flight_leg(0) && b.agents[0].motion.jet_leg.velocity >= 12 {
            break;
        }
    }
    assert!(b.infantry_flight_leg(0));
    assert!(b.agents[0].motion.jet_leg.velocity >= 12);
    let deadline = b.agents[0].scan.visit;
    let initial = position(&b);
    b.order_stop(&[1]);
    assert!(b.is_area_watch(0));
    assert!(b.order_idle(1));
    assert_eq!(deadline, b.agents[0].scan.visit);
    b.tick();
    let next = position(&b);
    let speed = u32::from(b.jet_profile(0).speed);
    assert!(next.0.abs_diff(initial.0).max(next.1.abs_diff(initial.1)) <= speed);
    assert_ne!(initial, next);
    for _ in 0..300 {
        b.tick();
        if b.units[1].hp < 400 {
            break;
        }
    }
    assert!(b.units[1].hp < 400);
    assert_eq!(b.order_move(&[1], 0, 0, false), 1);
    assert!(!b.is_area_watch(0));
}

#[test]
fn jumpjet_post_uses_configured_radius_and_does_not_admit_airfield_flights() {
    let mut b = flying_sentry(7);
    b.agents[0].guard_range_256 = 3 * 256;
    b.scenario_area_guard(1);
    assert!(b.is_area_watch(0));
    for _ in 0..180 {
        b.tick();
    }
    assert_eq!(b.agents[0].order, Order::Idle);
    assert_eq!(b.air_height(1), 0);
    assert_eq!(b.units[1].hp, 400);

    let mut plane = runway(KIND_TANK);
    assert!(plane.set_mobility(1, MOBILITY_FLY));
    plane.scenario_area_guard(1);
    assert!(!plane.is_area_watch(0));
}

#[test]
fn parked_sentry_polls_independently_of_fire_and_direct_attack() {
    for direct in [false, true] {
        let mut b = runway(KIND_INFANTRY);
        assert!(b.reinforce_exact(unit(2, KIND_TANK, 3), MOBILITY_LAND));
        b.scenario_sleep(&[2]);
        assert!(b.configure(
            1,
            UnitSpec {
                max_hp: 400,
                targets: crate::battle::TARGETS_GROUND,
                range_256: 5 * 256,
                damage: 8,
                rof: 30,
                speed: 9,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        assert!(b.configure_jumpjet(
            1,
            JumpjetProfile {
                climb: 20,
                balloon_hover: true,
                guard_ticks: 90,
                ..craft()
            }
        ));
        b.scenario_jumpjet_guard(1);
        if direct {
            b.attack(&[1], 2);
        }
        b.tick();
        assert_eq!(b.air_height(1), if direct { 20 } else { 0 });
        if direct {
            for stage in 0..=2 {
                if stage > 0 {
                    b.tick();
                }
                assert_eq!(b.infantry_fire_stage(1), Some(stage));
                assert_eq!(b.shots().iter().any(|s| s.from == 1), stage == 2);
            }
            b.tick();
            assert_eq!(b.infantry_fire_stage(1), None);
            continue;
        }
        let visit = b.agents[0].scan.visit;
        assert!((91..=93).contains(&visit));
        for step in 2..=visit {
            b.tick();
            let fired = b.shots().iter().find(|s| s.from == 1);
            if (46..=48).contains(&step) || (78..=80).contains(&step) {
                let stage = if step < 78 { step - 46 } else { step - 78 };
                assert_eq!(b.infantry_fire_stage(1), Some(stage as u16));
            }
            assert_eq!(fired.is_some(), matches!(step, 48 | 80));
            if let Some(shot) = fired {
                assert_eq!(shot.effect.source_air_height, 0);
            }
            assert_eq!(b.air_height(1), 0);
        }
        assert!(b.units[1].hp < 400);
        b.tick();
        assert_eq!(b.air_height(1), 20);
    }
}

#[test]
fn hover_fire_uses_subcells_and_the_building_centre() {
    let mut target = unit(2, KIND_BASE, 1);
    target.y = 1;
    let mut b = Battle::new(
        10,
        4,
        vec![unit(1, KIND_INFANTRY, 6), target],
        vec![false; 40],
    );
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 400,
            targets: crate::battle::TARGETS_GROUND,
            range_256: 5 * 256,
            damage: 8,
            rof: 30,
            speed: 9,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(b.configure_jumpjet(1, craft()));
    assert!(b.set_mobility(1, MOBILITY_FLY));
    b.agents[0].motion.air_height = 500;
    b.agents[0].motion.jet_leg.to_spot = 4;
    let (distance, allowance) = b.jet_range(0, 1, false);
    assert_eq!((distance.isqrt(), allowance), (1357, 128));
    let actual = b.surface_position_at(0);
    let cell = 1280_u64.pow(2) + 256_u64.pow(2);
    assert_eq!(b.jet_range(0, 1, true), (cell, 128));
    b.agents[0].ballistics[0].cell_rangefinding = true;
    b.agents[0].ballistics[0].minimum_256 = 1306;
    assert!(b.below_weapon_minimum(0, 1, 5));
    assert!(!b.in_attack_range(0, 1, 5));
    b.agents[0].ballistics[0].minimum_256 = 1305;
    assert!(b.in_attack_range(0, 1, 5));
    assert_eq!(b.surface_position_at(0), actual);
    b.agents[0].ballistics[0].cell_rangefinding = false;
    b.agents[0].ballistics[0].minimum_256 = 0;
    assert!(b.in_attack_range(0, 1, 5));
    b.agents[0].ballistics[0].style = 1;
    assert!(!b.in_attack_range(0, 1, 5));
    b.agents[0].ballistics[0].style = 0;
    b.agents[0].ballistics[0].minimum_256 = 1358;
    assert!(!b.in_attack_range(0, 1, 5));
    b.agents[0].ballistics[0].minimum_256 = 1357;
    assert!(b.in_attack_range(0, 1, 5));

    assert!(b.reserve_structure(2, 3, 2));
    let square = 1088_u64.pow(2) + 320_u64.pow(2);
    assert_eq!(b.jet_range(0, 1, false), (square, 320));
    b.agents[0].motion.air_height = 96;
    assert_eq!(b.jet_range(0, 1, false), (square + 96 * 96, 320));
}

#[test]
fn only_the_defending_hover_guard_reselects_on_a_return_shot() {
    let mut b = Battle::new(
        10,
        1,
        vec![unit(1, KIND_INFANTRY, 1), unit(2, KIND_INFANTRY, 5)],
        vec![false; 10],
    );
    b.set_campaign(true);
    b.set_infantry_attack_ticks(14);
    for id in [1, 2] {
        assert!(b.configure_jumpjet(id, craft()));
        assert!(b.set_mobility(id, MOBILITY_FLY));
        let a = &mut b.agents[(id - 1) as usize];
        a.motion.air_height = 500;
        a.ground_guard = Some(crate::battle::targeting::GroundGuard::new(26));
        a.order = Order::Guard { target: 3 - id };
        a.scan.visit = 124;
        a.cooldown = 7;
    }
    b.tick = 117;
    let mut expected = b.scenario_rng.clone();
    b.answer_hover_fire(0, 2);
    b.answer_hover_fire(1, 3);
    assert_eq!(b.scenario_rng, expected);
    assert_eq!(b.agents[0].order, Order::Guard { target: 2 });
    for _ in 0..2 {
        let spot = [2, 2, 3, 4][expected.range(0..=3) as usize];
        b.answer_hover_fire(1, 1);
        assert_eq!(b.agents[1].order, Order::Attack { target: 1 });
        assert_eq!(b.agents[1].motion.jet_leg.to_spot, spot);
        assert_eq!(b.agents[1].scan.visit, 124);
        assert_eq!(b.scenario_rng, expected);
        assert_eq!(b.jumpjet_samples(1).unwrap()[0], (0, 0));
    }
    b.tick = 124;
    b.visit_ground_guard(1);
    assert_eq!(b.agents[1].scan.visit, 138 + expected.range(0..=2));
    assert_eq!(b.scenario_rng, expected);
}

#[test]
fn guard_rechecks_on_rearm_without_delaying_liftoff() {
    let mut b = runway(KIND_INFANTRY);
    assert!(b.reinforce_exact(unit(2, KIND_TANK, 3), MOBILITY_LAND));
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            guard_ticks: 26,
            ..craft()
        }
    ));
    b.scenario_jumpjet_guard(1);
    b.agents[0].order = Order::Guard { target: 2 };
    b.agents[0].cooldown = 24;
    b.tick = 54;
    b.poll_jumpjet_guard(0);
    assert_eq!(b.agents[0].scan.visit, 78);
    b.advance_jumpjet(0);
    assert_eq!(b.air_height(1), 0);
    b.tick += 1;
    b.advance_jumpjet(0);
    assert_eq!(b.air_height(1), 10);
    b.tick = 78;
    b.agents[0].cooldown = 0;
    let mut expected = b.scenario_rng.clone();
    let next = b.tick + 26 + expected.range(0..=2);
    b.visit_ground_guard(0);
    assert_eq!(b.agents[0].scan.visit, next);
    assert_eq!(b.scenario_rng, expected);
}

#[test]
fn guard_cell_follows_frame_order_and_only_subcell_consumes_a_draw() {
    let mut guard = unit(1, KIND_INFANTRY, 4);
    guard.y = 4;
    let mut b = Battle::new(9, 9, vec![guard], vec![false; 81]);
    for (tick, expected) in [(53, (1, -1)), (54, (1, 1)), (56, (1, 0))] {
        b.tick = tick;
        let mut expected_rng = b.scenario_rng.clone();
        let spot = [2, 2, 3, 4][expected_rng.range(0..=3) as usize];
        let station = b.open_hover_station(0).unwrap();
        assert_eq!((station.dx, station.dy), expected);
        assert_eq!(station.spot, spot);
        assert_eq!(b.scenario_rng, expected_rng);
    }
}

#[test]
fn flight_fire_requires_a_continuous_action_on_the_same_target() {
    let mut b = runway(KIND_INFANTRY);
    assert!(b.configure_jumpjet(1, craft()));
    b.agents[0].motion.jet_leg.cruise = 30;
    b.agents[0].motion.jet_leg.velocity = 4;
    assert!(!b.flight_infantry_ready(0, 2, (0, 0)));
    assert_eq!(b.infantry_fire_stage(1), None);
    b.agents[0].motion.jet_leg.velocity = 3;
    assert!(!b.flight_infantry_ready(0, 2, (0, 0)));
    assert_eq!(b.infantry_fire_stage(1), Some(0));
    b.tick += 1;
    assert!(!b.flight_infantry_ready(0, 3, (2, 2)));
    assert_eq!(b.infantry_fire_stage(1), Some(0));
    b.tick += 1;
    assert!(!b.flight_infantry_ready(0, 3, (3, 3)));
    assert_eq!(b.infantry_fire_stage(1), Some(1));
    b.tick += 1;
    assert!(b.flight_infantry_ready(0, 3, (3, 3)));
    assert_eq!(b.infantry_fire_stage(1), Some(2));
}

#[test]
fn airborne_guard_takes_one_seeded_free_station_and_holds_its_quarter_cell() {
    fn run(seed: u32, speed: u16, water: bool) -> (i32, i32, i16, i16) {
        let mut guard = unit(1, KIND_INFANTRY, 4);
        guard.y = 4;
        let mut target = unit(2, KIND_TANK, 6);
        target.y = 4;
        let mut b = Battle::new(9, 9, vec![guard, target], vec![false; 81]);
        b.set_campaign(true);
        if water {
            b.set_surfaces(vec![true; 81], vec![false; 81]);
            assert!(b.set_mobility(1, MOBILITY_FLY));
        }
        b.seed_scenario(seed);
        b.scenario_sleep(&[2]);
        assert!(b.configure_motion(1, 100));
        assert!(b.configure(
            1,
            UnitSpec {
                max_hp: 400,
                targets: crate::battle::TARGETS_GROUND,
                range_256: 5 * 256,
                damage: 8,
                rof: 30,
                speed: 9,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        assert!(b.configure_jumpjet(
            1,
            JumpjetProfile {
                climb: 20,
                speed,
                balloon_hover: true,
                ..craft()
            }
        ));
        b.scenario_jumpjet_guard(1);
        if water {
            assert_eq!(b.layer_mark(40, MOBILITY_FLY), 1);
            assert_eq!(b.layer_mark(40, MOBILITY_LAND), 0);
            assert_eq!(b.air_height(1), 0);
            assert!(!b.air_target(0));
        }
        let mut first_lift = 0;
        let mut releases = 0;
        for step in 1..=140 {
            b.tick();
            assert_eq!(
                b.air_target(0),
                b.air_height(1) >= crate::battle::AIR_TARGET_HEIGHT
            );
            if b.air_height(1) > 0 && first_lift == 0 {
                first_lift = step;
            }
            if b.shots().iter().any(|s| s.from == 1) {
                assert_eq!(b.infantry_fire_stage(1), Some(2));
                let leg = b.agents[0].motion.jet_leg;
                assert!(leg.velocity * 10 <= leg.cruise);
                releases += 1;
            }
            let u = b.units[0];
            let offset = b.drive_offsets_256(1).unwrap_or([(0, 0); 2]);
            if first_lift == 0 || step < first_lift + 13 || speed == 0 {
                assert_eq!(
                    (
                        u.x * 256 + i32::from(offset[0].0),
                        u.y * 256 + i32::from(offset[0].1)
                    ),
                    (4 * 256, 4 * 256),
                    "seed {seed} speed {speed} lift {first_lift} step {step}: {:?}",
                    b.agents[0].motion.jet_leg
                );
            }
            if first_lift != 0 && step == first_lift + 13 && speed != 0 {
                assert_ne!(offset[0], offset[1]);
                assert_eq!(b.layer_mark(40, MOBILITY_FLY), 0);
                assert_eq!(
                    b.layer_mark(b.cell_index(u.x, u.y).unwrap(), MOBILITY_FLY),
                    1
                );
            }
        }
        assert!((56..=60).contains(&first_lift));
        assert!(releases >= 2);
        assert_eq!(b.air_height(1), 500);
        assert!(b.air_target(0));
        assert_eq!(b.move_zone_of(1), MoveZone::Air);
        let u = b.units[0];
        let samples = b.drive_offsets_256(1).unwrap_or([(0, 0); 2]);
        assert_eq!(samples[0], samples[1]);
        if speed != 0 {
            assert_eq!((u.x - 4).abs().max((u.y - 4).abs()), 1);
            assert_eq!((samples[0].0.abs(), samples[0].1.abs()), (64, 64));
        }
        (u.x, u.y, samples[0].0, samples[0].1)
    }
    assert_eq!(run(3, 30, false), run(3, 30, false));
    run(3, 30, true);
    // Two distinct draws can legally select the same subcell.
    let stations: alloc::collections::BTreeSet<_> =
        (0..16).map(|seed| run(seed, 30, false)).collect();
    assert!(stations.len() >= 3);
    assert!(!stations.iter().any(|&(_, _, x, y)| (x, y) == (-64, -64)));
    assert_eq!(run(3, 0, false), (4, 4, 0, 0));
}

#[test]
fn occupied_air_cell_blocks_lift_without_moving_or_cancelling_the_order() {
    let mut b = runway(KIND_TANK);
    assert!(b.configure_jumpjet(1, craft()));
    assert!(b.reinforce_exact(unit(2, KIND_TANK, 1), MOBILITY_FLY));
    b.move_to(&[1], 8, 0);
    assert!(!b.update_air_ground(1));
    b.resolve_movement();
    assert_eq!(b.move_zone_of(1), MoveZone::Ground);
    assert_eq!(b.air_height(1), 0);
    assert_eq!(b.units[0].x, 1);
    assert!(matches!(b.agents[0].order, Order::Move { .. }));
}

#[test]
fn deployment_uses_the_ground_weapon_only_after_touchdown() {
    use crate::battle::{TARGETS_GROUND, WeaponSpec};
    let mut b = runway(KIND_TANK);
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 400,
            targets: TARGETS_GROUND,
            range_256: 5 * 256,
            damage: 8,
            rof: 4,
            speed: 12,
            armor: 0,
            verses: [1000; 11],
            secondary: Some(WeaponSpec {
                targets: TARGETS_GROUND,
                range_256: 12 * 256,
                damage: 100,
                rof: 15,
                verses: [1000; 11]
            }),
        }
    ));
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            deploy_to_land: true,
            ..craft()
        }
    ));
    assert!(b.configure_stance(1, true));
    b.scenario_jumpjet_guard(1);
    for _ in 0..32 {
        b.tick();
        assert_eq!(b.air_height(1), 0);
    }
    b.move_to(&[1], 7, 0);
    b.tick();
    b.tick();
    assert_eq!(b.air_height(1), 10);
    b.stop(&[1]);
    for _ in 1..50 {
        b.tick();
    }
    assert!(b.toggle_stance(1));
    b.tick();
    assert_eq!(b.air_height(1), 490);
    assert!(!b.is_deployed(1));
    assert_eq!(b.agents[0].spec.unwrap().damage, 8);
    b.stop(&[1]);
    b.tick();
    assert_eq!(b.air_height(1), 500);
    assert!(b.toggle_stance(1));
    for _ in 0..49 {
        b.tick();
    }
    assert!(!b.is_deployed(1));
    assert_eq!(b.air_height(1), 10);
    b.tick();
    assert!(b.is_deployed(1));
    assert_eq!(b.air_height(1), 0);
    assert_eq!(b.agents[0].spec.unwrap().damage, 100);
    b.move_to(&[1], 7, 0);
    assert!(!b.is_deployed(1));
    assert_eq!(b.agents[0].spec.unwrap().damage, 8);
    b.tick();
    assert_eq!(b.air_height(1), 0);
    b.tick();
    assert_eq!(b.air_height(1), 10);
}

#[test]
fn anti_air_tracks_live_layer_and_freezes_event_heights() {
    let mut b = Battle::new(
        5,
        1,
        vec![unit(1, KIND_TANK, 1), unit(2, KIND_INFANTRY, 3)],
        vec![false; 5],
    );
    b.set_campaign(true);
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 400,
            targets: TARGETS_AIR,
            range_256: 5 * 256,
            damage: 10,
            rof: 4,
            speed: 0,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(b.configure_jumpjet(
        2,
        JumpjetProfile {
            climb: 20,
            balloon_hover: true,
            ..craft()
        }
    ));
    assert!(!b.can_engage_target(0, 1));
    assert!(b.update_air_ground(2));
    assert_eq!(b.agents[1].mobility, MOBILITY_FLY);
    assert!(!b.can_engage_target(0, 1));
    assert!(b.set_air_height(2, 207));
    assert!(!b.can_engage_target(0, 1));
    assert!(b.set_air_height(2, 208));
    assert!(b.can_engage_target(0, 1));
    assert!(b.set_mobility(1, MOBILITY_FLY));
    assert!(b.set_air_height(1, 320));
    b.attack(&[1], 2);
    b.tick();
    let shot = b.shots().iter().find(|s| s.from == 1).unwrap();
    assert_eq!(shot.effect.source_air_height, 320);
    assert_eq!(shot.effect.target_air_height, 228);
    let impact = b.impacts().iter().find(|s| s.from == 1).unwrap();
    assert_eq!(impact.effect.target_air_height, 228);
    assert!(b.set_air_height(1, 420));
    assert!(b.update_air_ground(2));
    assert_eq!(b.air_height(2), 248);
    assert_eq!(
        b.shots()
            .iter()
            .find(|s| s.from == 1)
            .unwrap()
            .effect
            .source_air_height,
        320
    );
    assert_eq!(
        b.impacts()
            .iter()
            .find(|s| s.from == 1)
            .unwrap()
            .effect
            .target_air_height,
        228
    );
}

#[test]
fn fixed_cell_fire_survives_takeoff_retarget_and_stop() {
    use crate::battle::OrderTarget;
    use crate::orders::{OrderFocus, OrderKind, OrderSpec};
    let attack = |x| OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x, y: 0 });
    for deploy_to_land in [false, true] {
        let mut b = runway(KIND_TANK);
        assert!(b.configure_jumpjet(
            1,
            JumpjetProfile {
                deploy_to_land,
                ..craft()
            }
        ));
        b.scenario_jumpjet_guard(1);
        assert_eq!(b.air_height(1), 0);
        assert_eq!(b.issue_player_orders(&[1], attack(3)), 1);
        let mut fired_in_air = false;
        for _ in 0..80 {
            b.tick();
            assert_eq!(
                b.player_order_target(1),
                Some(OrderTarget::AttackGround { x: 3, y: 0 })
            );
            fired_in_air |= b.air_height(1) > 0
                && b.shots()
                    .iter()
                    .any(|s| (s.from, s.to, s.tx, s.ty) == (1, 0, 3, 0));
        }
        assert_eq!(b.air_height(1), craft().height);
        assert!(fired_in_air);
        assert_eq!(b.issue_player_orders(&[1], attack(4)), 1);
        assert_eq!(
            b.player_order_target(1),
            Some(OrderTarget::AttackGround { x: 4, y: 0 })
        );
        b.order_stop(&[1]);
        for _ in 0..80 {
            b.tick();
            assert!(!b.shots().iter().any(|s| s.from == 1));
        }
        assert_eq!(
            b.air_height(1),
            if deploy_to_land { craft().height } else { 0 }
        );
    }
}

#[test]
fn rotor_approach_uses_a_neighbor_without_replacing_the_force_fire_cell() {
    use crate::battle::OrderTarget;
    use crate::orders::{OrderFocus, OrderKind, OrderSpec};
    for enabled in [false, true] {
        let mut b = helicopter();
        assert!(b.configure_jumpjet(
            1,
            JumpjetProfile {
                hover_attack: enabled,
                ..craft()
            }
        ));
        b.scenario_jumpjet_guard(1);
        let order = OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x: 14, y: 10 });
        assert_eq!(b.issue_player_orders(&[1], order), 1);
        let mut fired = false;
        for step in 0..100 {
            b.tick();
            if step == 0 {
                assert_eq!(b.air_height(1), 0);
                let turn = b.agents[0].motion.jet_leg.turn;
                assert_eq!(turn.is_some(), enabled);
                if let Some(nav) = turn {
                    assert_eq!(nav.heading, JetHeading::takeoff());
                    assert_eq!(b.agents[0].body.unwrap().yaw32, nav.heading.yaw());
                }
            }
            assert_eq!(
                b.player_order_target(1),
                Some(OrderTarget::AttackGround { x: 14, y: 10 })
            );
            fired |= b
                .shots()
                .iter()
                .any(|s| (s.from, s.to, s.tx, s.ty) == (1, 0, 14, 10));
        }
        assert!(fired);
        assert_eq!(b.air_height(1), if enabled { craft().height } else { 0 });
        let (x, y) = position(&b);
        assert_eq!(x.abs().max(y.abs()), if enabled { 256 } else { 0 });
    }
}

#[test]
fn balloon_guard_over_water_launches_from_rest_and_climbs_at_the_roof_edge() {
    use crate::battle::MOBILITY_FLY;
    let mut b = Battle::new(
        28,
        24,
        vec![
            Unit {
                y: 10,
                ..unit(1, KIND_TANK, 12)
            },
            Unit {
                y: 13,
                side: crate::battle::SIDE_NEUTRAL,
                ..unit(2, KIND_BASE, 11)
            },
        ],
        vec![false; 28 * 24],
    );
    b.set_campaign(true);
    b.set_surfaces(vec![true; 28 * 24], vec![false; 28 * 24]);
    assert!(b.reserve_starting_site(2, 3, 5));
    b.set_structure_roof(2, 20);
    b.scenario_sleep(&[2]);
    assert!(b.set_mobility(1, MOBILITY_FLY));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            height: 750,
            climb: 6,
            speed: 5,
            acceleration: 2,
            turn_rate: 4,
            balloon_hover: true,
            ..craft()
        }
    ));
    assert!(b.configure_body_turn(1, 4 * 45));
    assert!(b.seed_body_yaw(1, 192));
    b.scenario_jumpjet_guard(1);
    for _ in 0..90 {
        b.tick();
        assert_eq!(
            b.air_height(1),
            0,
            "tick {}, order {:?}, parked {}",
            b.tick,
            b.agents[0].order,
            b.agents[0].motion.parked_guard
        );
        assert_eq!(b.layer_mark(10 * 28 + 12, MOBILITY_FLY), 1);
    }
    assert_eq!(b.order_move(&[1], 12, 20, false), 1);
    b.tick();
    assert_eq!(b.air_height(1), 0);
    for age in 1..=1150 {
        b.tick();
        let z = b.air_height(1);
        assert_eq!(b.agents[0].motion.zone, MoveZone::Air as u8);
        match age {
            1..=125 => assert_eq!(z, age * 6),
            126..=164 => assert_eq!(z, 750),
            165..=510 => assert_eq!(z, 750 + (age - 164) * 6),
            511..=770 => assert_eq!(z, 2830),
            _ => {}
        }
        if age == 64 {
            assert_eq!(position(&b), (1, 0));
        }
        if age == 165 {
            let (x, y) = position(&b);
            assert_eq!((x, y), (21, 385));
        }
    }
    assert_eq!((position(&b), b.air_height(1)), ((0, 2560), 750));
}

#[test]
fn flight_clearance_counts_a_ground_stack_but_excludes_the_craft_itself() {
    let mut b = flying_sentry(7);
    b.ensure_occupancy();
    assert_eq!(b.flight_surface(0, 1, 0), Some((0, 0)));
    assert_eq!(b.flight_surface(0, 8, 0), Some((0, 85)));
    assert!(b.configure_jumpjet(1, craft()));
    assert_eq!(b.flight_surface(0, 8, 0), Some((0, 85)));
    assert!(b.set_mobility(2, MOBILITY_FLY));
    b.ensure_occupancy();
    assert_eq!(b.flight_surface(0, 8, 0), Some((0, 0)));
}

#[test]
fn flight_clearance_follows_the_retiring_infantry_visit() {
    for (body_visit, final_height) in [(10, 0), (30, 85)] {
        let mut b = Battle::new(
            10,
            1,
            vec![unit(1, KIND_TANK, 1), unit(2, KIND_INFANTRY, 5)],
            vec![false; 10],
        );
        b.set_campaign(true);
        b.sync_binding_rows();
        b.agents[0].activation = 20;
        b.agents[1].activation = body_visit;
        b.abilities.rows[1].type_key = 4;
        b.set_infantry_end_frames(4, [2, 6, 0, 0]);
        b.units[1].hp = 0;
        b.combat_fell(1, 2);
        b.cull_dead();
        b.ensure_occupancy();
        b.combat_visuals.clear();
        assert_eq!(b.units().len(), 1);
        assert_eq!(b.layer_mark(5, MOBILITY_LAND), 0);
        for step in 1..=7 {
            b.tick += 1;
            b.advance_infantry_ends();
            let height = match step {
                1..=5 => 85,
                6 => final_height,
                _ => 0,
            };
            assert_eq!(b.retiring_infantry().count(), usize::from(step < 6));
            assert_eq!(b.flight_surface(0, 5, 0), Some((0, height)));
        }
    }
}

#[test]
fn flight_clearance_tracks_the_contact_cell_and_excludes_upper_decks() {
    let mut b = runway(KIND_TANK);
    assert!(b.reinforce_exact(unit(2, KIND_INFANTRY, 8), MOBILITY_LAND));
    b.sync_binding_rows();
    b.abilities.rows[1].type_key = 2;
    b.set_infantry_end_frames(2, [3, 7, 0, 0]);
    b.start_infantry_end(1, 1, [4 * 256, 0, 0], true);
    assert_eq!(b.flight_surface(0, 4, 0), Some((0, 0)));
    b.start_infantry_end(1, 2, [6 * 256, 0, 0], false);
    assert_eq!(b.flight_surface(0, 6, 0), Some((0, 85)));
    b.tick += 4;
    b.advance_infantry_ends();
    assert_eq!(b.flight_surface(0, 6, 0), Some((0, 85)));
    b.tick += 4;
    b.advance_infantry_ends();
    b.tick += 1;
    b.advance_infantry_ends();
    assert_eq!(b.flight_surface(0, 6, 0), Some((0, 0)));
}

#[test]
fn tracking_steers_back_to_the_contact_without_changing_the_reserved_spot() {
    let mut b = flying_sentry(7);
    let mut profile = b.jet_profile(0);
    profile.turn_to_fire = true;
    assert!(b.configure_jumpjet(1, profile));
    b.scenario_jumpjet_guard(1);
    assert_eq!(b.order_guard(&[1], false), 1);
    let mut moving = false;
    for _ in 0..300 {
        b.tick();
        if b.air_height(1) >= profile.height && b.infantry_flight_leg(0) {
            moving = true;
        }
        if b.units[1].hp < 400 {
            assert!(moving);
            assert!(b.is_area_watch(0));
            return;
        }
    }
    panic!("steering must not bypass the firing station");
}

#[test]
fn a_grounded_hunter_only_takes_off_to_close_distance() {
    for (range, height) in [(7, 0), (2, 10)] {
        let mut b = helicopter();
        b.set_rotor_hunt_ticks(14);
        b.set_passive_search(27, Some(14));
        assert!(b.configure(
            1,
            UnitSpec {
                max_hp: 400,
                targets: crate::battle::TARGETS_GROUND,
                range_256: range * 256,
                damage: 8,
                rof: 50,
                speed: 5,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        assert!(b.configure_jumpjet(
            1,
            JumpjetProfile {
                balloon_hover: true,
                ..craft()
            }
        ));
        let mut target = unit(2, KIND_TANK, 8);
        target.y = 10;
        assert!(b.reinforce_exact(target, MOBILITY_LAND));
        b.scenario_sleep(&[2]);
        b.scenario_hunt(&[1]);
        b.tick();
        b.tick();
        assert_eq!(b.air_height(1), height, "range {range}");
        if height == 0 {
            for _ in 0..40 {
                if b.units[1].hp < 400 {
                    break;
                }
                b.tick();
                assert_eq!(b.air_height(1), 0);
            }
            assert!(b.units[1].hp < 400, "a grounded hunter must still fire");
            b.units[1].hp = 0;
            let mut replacement = unit(3, KIND_TANK, 7);
            replacement.y = 10;
            assert!(b.reinforce_exact(replacement, MOBILITY_LAND));
            b.scenario_sleep(&[3]);
            for _ in 0..80 {
                b.tick();
                assert_eq!(b.air_height(1), 0, "lost contact is not a flight order");
                if b.units.last().unwrap().hp < 400 {
                    break;
                }
            }
            assert!(b.units.last().unwrap().hp < 400, "reacquire on the ground");
            b.move_to(&[1], 5, 10);
            for _ in 0..4 {
                b.tick();
            }
            assert!(b.air_height(1) > 0);
        }
    }
}

fn tower_flight(kind: u8, balloon: bool, deploy: bool) -> Battle {
    let mut b = Battle::new(
        26,
        16,
        vec![
            Unit {
                y: 7,
                ..unit(1, kind, 3)
            },
            Unit {
                y: 6,
                side: SIDE_PLAYER,
                ..unit(2, KIND_BASE, 11)
            },
            Unit {
                y: 7,
                hp: 5000,
                ..unit(3, KIND_BASE, 17)
            },
        ],
        vec![false; 26 * 16],
    );
    b.set_campaign(true);
    b.seed_scenario(159);
    assert!(b.reserve_structure(2, 4, 4));
    assert!(b.reserve_structure(3, 2, 2));
    b.set_structure_roof(2, 17);
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 400,
            targets: crate::battle::TARGETS_GROUND,
            range_256: 5 * 256,
            damage: 10,
            rof: 30,
            speed: 10,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    // Structures have no sleep mission. Explicitly disarm both buildings.
    for i in 1..=2 {
        assert!(b.configure(
            b.units[i].id,
            UnitSpec {
                max_hp: b.units[i].hp,
                damage: 0,
                targets: 0,
                speed: 0,
                ..b.agents[0].spec.unwrap()
            }
        ));
    }
    assert!(b.configure_motion(1, 100));
    assert!(b.configure_jumpjet(
        1,
        JumpjetProfile {
            climb: 20,
            balloon_hover: balloon,
            deploy_to_land: deploy,
            ..craft()
        }
    ));
    assert!(b.configure_body_turn(1, craft().turn_rate * 45));
    assert!(b.seed_body_yaw(1, 64));
    b
}

#[test]
fn hover_move_resolves_a_clear_station_while_airships_keep_the_roof() {
    for (kind, balloon, deploy, expected) in [
        (KIND_INFANTRY, true, false, 500),
        (KIND_TANK, false, false, 0),
        (KIND_TANK, false, true, 500),
        (
            KIND_TANK,
            true,
            false,
            500 + 17 * super::super::LEVEL_HEIGHT,
        ),
    ] {
        let mut b = tower_flight(kind, balloon, deploy);
        b.units[2].side = SIDE_PLAYER;
        b.move_to(&[1], 13, 7);
        for _ in 0..500 {
            b.tick();
        }
        let u = b.units[0];
        let roof = kind == KIND_TANK && balloon;
        assert_eq!((u.x, u.y) == (13, 7), roof, "{u:?}");
        assert_eq!(b.hover_ground_open(0, u.x, u.y), !roof);
        assert_eq!(b.air_height(1), expected, "{u:?}");
    }
}

#[test]
fn hover_attack_reaches_a_clear_station_beyond_an_occupied_range_boundary() {
    for (kind, balloon, deploy) in [
        (KIND_INFANTRY, true, false),
        (KIND_TANK, false, false),
        (KIND_TANK, false, true),
    ] {
        let mut b = tower_flight(kind, balloon, deploy);
        assert_eq!(b.order_attack(&[1], 3, false), 1);
        for _ in 0..500 {
            b.tick();
        }
        let u = b.units[0];
        assert!(b.hover_ground_open(0, u.x, u.y), "{u:?}");
        assert_eq!(b.air_height(1), 500, "{u:?}");
        assert!(b.units[2].hp < 5000, "{u:?}");
        assert_eq!(b.agents[0].order, Order::Attack { target: 3 });
    }
}

#[test]
fn hover_station_rechecks_parked_units_trees_and_walls() {
    use crate::map::terrain::Grid;
    let mut b = helicopter();
    let mut g = Grid::default();
    g.resize(28, 24);
    g.get_mut(16, 10).unwrap().terrain_object = true;
    assert!(b.bind_terrain(g));
    assert!(b.set_terrain_wall(17, 10, 100));
    assert!(b.reinforce_exact(
        Unit {
            y: 10,
            ..unit(2, KIND_TANK, 18)
        },
        MOBILITY_LAND
    ));
    for x in 16..=18 {
        b.move_to(&[1], x, 10);
        b.tick();
        assert_ne!(b.agents[0].order, Order::Move { x, y: 10 });
    }
    assert!(b.damage_terrain_wall(17, 10, 100));
    b.move_to(&[1], 17, 10);
    b.tick();
    assert_eq!(b.agents[0].order, Order::Move { x: 17, y: 10 });
}

#[test]
fn flight_arrivals_climb_over_water_before_steering_even_with_a_late_destination() {
    use crate::battle::MOBILITY_FLY;
    let mut b = Battle::new(
        28,
        24,
        vec![Unit {
            y: 10,
            ..unit(1, KIND_TANK, 12)
        }],
        vec![false; 28 * 24],
    );
    b.set_campaign(true);
    b.set_surfaces(vec![true; 28 * 24], vec![false; 28 * 24]);
    let profile = JumpjetProfile {
        height: 620,
        climb: 10,
        speed: 6,
        acceleration: 2,
        turn_rate: 4,
        balloon_hover: true,
        ..craft()
    };
    assert!(b.configure_body_turn(1, 180));
    assert!(b.set_mobility(1, MOBILITY_FLY));
    assert!(b.configure_jumpjet_start(1, profile, JumpjetStart::Reinforcement));
    assert!(b.configure_motion(1, 65));
    assert_eq!(b.air_height(1), 0);
    assert_eq!(b.layer_mark(10 * 28 + 12, MOBILITY_FLY), 1);
    b.tick();
    assert_eq!(b.air_height(1), profile.climb);
    assert!(b.configure_jumpjet(1, profile));
    assert_eq!(b.air_height(1), profile.climb);
    assert_eq!(b.order_move(&[1], 5, 10, false), 1);
    while b.air_height(1) <= profile.height / 2 {
        assert_eq!(position(&b), (0, 0));
        b.tick();
        assert!(b.tick <= profile.height);
    }
    for _ in 0..5 {
        b.tick();
    }
    assert!(position(&b).0 > 0, "turn begins at launch bearing");
    for _ in 0..60 {
        b.tick();
    }
    assert_eq!(b.air_height(1), profile.height);
    assert!(position(&b).0 < 0);
}
