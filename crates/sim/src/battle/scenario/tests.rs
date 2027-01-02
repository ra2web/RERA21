use super::super::{
    CampaignEvent, KIND_BASE, KIND_INFANTRY, KIND_TANK, Order, Quarters, SIDE_ALLY, SIDE_ENEMY,
    SIDE_NEUTRAL, SIDE_PLAYER, Unit, UnitSpec, default_hp,
};
use super::{
    FACILITY_BATTLE_BUNKER, FACILITY_BIO_REACTOR, FACILITY_GRINDER, MISSION_AREA_GUARD,
    MISSION_GUARD, MISSION_HUNT, MISSION_SLEEP,
};
use crate::battle::Battle;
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
    vec![false; (w as usize).saturating_mul(h as usize)]
}

fn gun(range_cells: i32, damage: i32) -> UnitSpec {
    UnitSpec {
        max_hp: 100,
        targets: 1,
        range_256: range_cells.saturating_mul(256),
        damage,
        rof: 8,
        speed: 5,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    }
}

#[test]
fn script_assign_guard_area_hunt_and_gates() {
    let mut b = Battle::new(
        12,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 10, 0),
            u(4, SIDE_ALLY, KIND_INFANTRY, 5, 0),
        ],
        open_map(12, 1),
    );
    assert!(b.configure(1, gun(3, 20)));
    assert!(b.configure(2, gun(3, 20)));
    assert!(b.configure(3, gun(3, 20)));
    assert!(b.configure(4, gun(3, 20)));

    // Non-campaign / neutral side ignored.
    b.script_assign(SIDE_PLAYER, &[1], MISSION_HUNT);
    assert!(b.order_idle(1));
    b.set_campaign(true);
    b.script_assign(SIDE_NEUTRAL, &[1], MISSION_HUNT);
    assert!(b.order_idle(1));

    // Guard: only the in-range foe (id 2), never the distant one.
    b.script_assign(SIDE_PLAYER, &[1], MISSION_GUARD);
    assert!(matches!(
        b.agents[b.index_of(1).unwrap()].order,
        Order::Guard { target: 2 }
    ));
    b.script_stop(SIDE_PLAYER, &[1]);
    assert!(b.order_idle(1));

    // AreaGuard uses Attack so chase is allowed.
    b.script_assign(SIDE_PLAYER, &[1], MISSION_AREA_GUARD);
    assert!(matches!(
        b.agents[b.index_of(1).unwrap()].order,
        Order::Attack { target: 2 }
    ));
    b.script_stop(SIDE_PLAYER, &[1]);

    // Hunt reaches the nearest foe even when another is farther.
    b.script_assign(SIDE_PLAYER, &[1], MISSION_HUNT);
    assert!(matches!(
        b.agents[b.index_of(1).unwrap()].order,
        Order::Attack { target: 2 }
    ));

    // Ally stays passive under Hunt; Sleep clears aggression.
    b.script_stop(SIDE_PLAYER, &[1]);
    b.script_assign(SIDE_ALLY, &[4], MISSION_HUNT);
    assert!(b.order_idle(4));
    let idx = b.index_of(1).unwrap();
    b.agents[idx].order = Order::Attack { target: 2 };
    // Busy units are skipped.
    b.script_assign(SIDE_PLAYER, &[1], MISSION_SLEEP);
    assert!(matches!(
        b.agents[b.index_of(1).unwrap()].order,
        Order::Attack { target: 2 }
    ));
    b.script_stop(SIDE_PLAYER, &[1]);
    b.script_assign(SIDE_PLAYER, &[1], MISSION_SLEEP);
    assert!(b.order_idle(1));

    b.end_campaign(SIDE_PLAYER);
    b.script_assign(SIDE_ENEMY, &[2], MISSION_HUNT);
    assert!(b.order_idle(2), "ended campaign rejects assign");
}

#[test]
fn script_delete_spares_buildings_and_others() {
    let mut b = Battle::new(
        6,
        2,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            u(3, SIDE_ENEMY, KIND_BASE, 3, 0),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 5, 0),
        ],
        open_map(6, 2),
    );
    b.set_campaign(true);
    assert!(b.reserve_structure(3, 2, 1));
    let before = b.units().len();
    b.script_delete(SIDE_ENEMY, &[1, 3, 4]);
    // Building 3 and foreign 4 spared; only id 1 removed.
    assert!(b.units().iter().any(|u| u.id == 2 && u.hp > 0));
    assert!(b.units().iter().any(|u| u.id == 3 && u.hp > 0));
    assert!(b.units().iter().any(|u| u.id == 4 && u.hp > 0));
    assert!(!b.units().iter().any(|u| u.id == 1));
    assert_eq!(b.units().len(), before - 1);
    assert!(b.building_covers(3, 3, 0));
    assert!(b.building_covers(3, 4, 0));
    assert!(!b.building_covers(3, 5, 0));
    // Kind default infantry damage before configure.
    assert_eq!(b.script_threat(2), 12);
    assert!(b.configure(2, gun(2, 40)));
    assert_eq!(b.script_threat(2), 40);
    assert_eq!(b.script_threat(99), 0);
}

#[test]
fn script_assign_enemy_guard_versus_area_guard() {
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 0, 0),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 2, 0),
        ],
        open_map(8, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, gun(4, 15)));
    assert!(b.configure(2, gun(4, 15)));
    b.script_assign(SIDE_ENEMY, &[1], MISSION_GUARD);
    assert!(matches!(
        b.agents[b.index_of(1).unwrap()].order,
        Order::Guard { target: 2 }
    ));
    b.script_stop(SIDE_ENEMY, &[1]);
    b.script_assign(SIDE_ENEMY, &[1], MISSION_AREA_GUARD);
    assert!(matches!(
        b.agents[b.index_of(1).unwrap()].order,
        Order::Attack { target: 2 }
    ));
}

#[test]
fn script_transport_vacancies_boarded_only_and_team_any() {
    let mut b = Battle::new(
        8,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 2, 0), // kind default; not a carrier
            u(10, SIDE_PLAYER, KIND_TANK, 4, 0),
        ],
        open_map(8, 2),
    );
    b.set_campaign(true);
    assert!(b.configure_lift(1, 0, 1, 1));
    assert!(b.configure_lift(2, 0, 1, 1));
    assert!(b.configure_lift(10, 2, 1, 1));
    // Non-carrier / missing / dead → 0.
    assert_eq!(b.script_transport_vacancies(3), 0);
    assert_eq!(b.script_transport_vacancies(99), 0);
    assert_eq!(b.script_transport_vacancies(10), 2);
    assert!(b.script_any_transport_vacancies(&[1, 10]));
    assert!(!b.script_any_transport_vacancies(&[1, 2, 3]));

    // Instant Full preload fills seats; vacancies drop to zero.
    assert!(b.script_load(SIDE_PLAYER, &[1, 2, 10], true));
    assert_eq!(b.script_transport_vacancies(10), 0);
    assert!(!b.script_any_transport_vacancies(&[1, 2, 10]));
    // Dead carrier reports 0 even if lift was configured.
    let ci = b.index_of(10).unwrap();
    b.units[ci].hp = 0;
    assert_eq!(b.script_transport_vacancies(10), 0);
}

#[test]
fn script_delete_records_deleted_only_for_silent_removals() {
    let mut b = Battle::new(
        8,
        2,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            u(3, SIDE_ENEMY, KIND_BASE, 3, 0),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 5, 0),
            u(5, SIDE_ENEMY, KIND_INFANTRY, 6, 0),
        ],
        open_map(8, 2),
    );
    // Non-campaign: silent delete is a no-op and records nothing.
    b.script_delete(SIDE_ENEMY, &[1, 2]);
    assert!(b.campaign_events().is_empty());
    assert!(b.units().iter().any(|u| u.id == 1 && u.hp > 0));

    b.set_campaign(true);
    // Building 3 + foreign 4 skipped; only living same-side non-bases deleted.
    b.script_delete(SIDE_ENEMY, &[1, 3, 4, 2, 99]);
    assert_eq!(
        b.campaign_events(),
        &[
            CampaignEvent::Deleted { id: 1 },
            CampaignEvent::Deleted { id: 2 },
        ]
    );
    assert!(!b.units().iter().any(|u| u.id == 1));
    assert!(!b.units().iter().any(|u| u.id == 2));
    assert!(b.units().iter().any(|u| u.id == 3 && u.hp > 0));
    assert!(b.units().iter().any(|u| u.id == 4 && u.hp > 0));
    assert!(b.units().iter().any(|u| u.id == 5 && u.hp > 0));
    assert!(
        !b.campaign_events()
            .iter()
            .any(|e| matches!(e, CampaignEvent::Destroyed { .. })),
        "script silent delete must not look like combat death"
    );

    b.clear_campaign_events();
    // scenario_destroy is a different production entry — unsourced Destroyed, never Deleted.
    b.scenario_destroy(&[5]);
    assert_eq!(
        b.campaign_events(),
        &[CampaignEvent::Destroyed { id: 5, attacker: 0 }],
        "scenario_destroy records unsourced Destroyed, not silent Deleted"
    );
    assert!(
        !b.campaign_events()
            .iter()
            .any(|e| matches!(e, CampaignEvent::Deleted { .. })),
        "script silent delete must stay exclusive to script_delete"
    );
    assert!(!b.units().iter().any(|u| u.id == 5));
}

#[test]
fn script_grind_consume_adjacent_records_consumed() {
    let mut b = Battle::new(
        8,
        2,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            u(10, SIDE_ENEMY, KIND_BASE, 2, 0),
        ],
        open_map(8, 2),
    );
    b.set_campaign(true);
    assert!(b.reserve_structure(10, 1, 1));
    // bit0 = grinding
    assert!(b.script_facility_ok(1, 10, FACILITY_GRINDER, 1));
    assert!(b.script_facility_enter(SIDE_ENEMY, 1, 10, FACILITY_GRINDER, 1));
    assert!(b.script_facility_adjacent(1, 10));
    assert!(b.script_grind_consume(SIDE_ENEMY, 1, 10));
    assert!(!b.units().iter().any(|u| u.id == 1));
    assert!(
        b.campaign_events()
            .iter()
            .any(|e| matches!(e, CampaignEvent::Consumed { id: 1 }))
    );
}

#[test]
fn script_facility_board_into_absorb_building() {
    let mut b = Battle::new(
        8,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
            u(10, SIDE_PLAYER, KIND_BASE, 2, 0),
        ],
        open_map(8, 2),
    );
    b.set_campaign(true);
    assert!(b.reserve_structure(10, 1, 1));
    assert!(b.configure_lift(10, 2, 1, 1));
    assert!(b.configure_lift(1, 0, 1, 1));
    // bit2 = infantry absorb
    assert!(b.script_facility_enter(SIDE_PLAYER, 1, 10, FACILITY_BIO_REACTOR, 4));
    assert!(b.is_carried(1) || b.script_facility_adjacent(1, 10));
}

#[test]
fn script_absorber_walkers_reserve_then_enter_without_a_second_script_order() {
    let mut b = Battle::new(
        10,
        10,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 3, 4),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 4, 3),
            u(3, SIDE_ENEMY, KIND_BASE, 4, 4),
            u(4, SIDE_PLAYER, KIND_BASE, 9, 9),
        ],
        open_map(10, 10),
    );
    b.set_campaign(true);
    for id in [1, 2] {
        assert!(b.configure(id, gun(1, 0)));
        assert!(b.configure_locomotor(id, crate::battle::LocomotorKind::Foot));
        assert!(b.configure_motion(id, 100));
        b.assign_mission_house(id, 5);
    }
    b.seed_infantry_spots(&[(1, 2), (2, 2)]);
    assert!(b.reserve_structure(3, 2, 2));
    assert!(b.configure_quarters(
        3,
        Quarters {
            infantry_absorb: true,
            ..Default::default()
        }
    ));
    assert!(b.configure_lift(3, 1, 1, 1));
    b.assign_mission_house(3, 6);
    assert!(!b.script_facility_ok(1, 3, FACILITY_BIO_REACTOR, 4));
    b.assign_mission_house(3, 5);
    assert!(b.script_facility_enter(SIDE_ENEMY, 1, 3, FACILITY_BIO_REACTOR, 4));
    assert!(b.entry_pending_unit(1));
    assert!(!b.is_carried(1));
    assert!(!b.script_facility_ok(2, 3, FACILITY_BIO_REACTOR, 4));
    for _ in 0..100 {
        b.tick();
        if b.is_carried(1) {
            break;
        }
    }
    assert!(b.is_carried(1));
    assert!(!b.entry_pending_unit(1));
}

#[test]
fn script_iron_pulse_arms_invulnerability_without_heal() {
    let mut b = Battle::new(
        6,
        1,
        vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)],
        open_map(6, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, gun(2, 10)));
    let i = b.index_of(1).unwrap();
    b.units[i].hp = 10;
    b.script_iron_pulse(&[1], 30);
    assert_eq!(
        b.units()[b.index_of(1).unwrap()].hp,
        10,
        "iron must not heal"
    );
    assert!(b.status_invulnerable(1));
}

#[test]
fn script_chronoshift_refuses_teleport_substitute() {
    let mut b = Battle::new(
        12,
        12,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_BASE, 8, 8),
        ],
        open_map(12, 12),
    );
    b.set_campaign(true);
    assert!(b.reserve_structure(2, 2, 2));
    let (dx, dy) = b.script_chrono_destination(2).unwrap();
    let moved = b.script_chronoshift(&[1], dx, dy);
    assert!(
        moved.is_empty(),
        "sim must not single-teleport; Support owns chrono"
    );
    let u = b.units().iter().find(|u| u.id == 1).unwrap();
    assert_eq!((u.x, u.y), (0, 0));
}

#[test]
fn script_facility_grinder_rejects_unmarked_own_building() {
    let mut b = Battle::new(
        8,
        2,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            u(10, SIDE_ENEMY, KIND_BASE, 2, 0),
        ],
        open_map(8, 2),
    );
    b.set_campaign(true);
    assert!(b.reserve_structure(10, 1, 1));
    assert!(
        !b.script_facility_ok(1, 10, FACILITY_GRINDER, 0),
        "unmarked own building must not count as grinder"
    );
    assert!(b.script_facility_ok(1, 10, FACILITY_GRINDER, 1));
}

#[test]
fn script_battle_bunker_rejects_map_garrison_shelter() {
    let mut b = Battle::new(
        8,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
            u(10, SIDE_PLAYER, KIND_BASE, 3, 0),
        ],
        open_map(8, 2),
    );
    b.set_campaign(true);
    let mut q = Quarters {
        capacity: 3,
        occupier: true,
        map_garrison: true,
        ..Quarters::default()
    };
    assert!(b.configure_quarters(10, q));
    q.occupier = true;
    assert!(b.configure_quarters(1, q));
    // bit4 = battle bunker mark; map_garrison quarters still reject.
    assert!(!b.script_facility_ok(1, 10, FACILITY_BATTLE_BUNKER, 16));
}

#[test]
fn regroup_routes_distant_members_to_the_open_mean_in_either_order() {
    for ids in [[1, 2], [2, 1]] {
        let mut b = Battle::new(
            24,
            16,
            vec![
                u(1, SIDE_ALLY, KIND_TANK, 4, 5),
                u(2, SIDE_ALLY, KIND_TANK, 10, 5),
            ],
            open_map(24, 16),
        );
        b.set_campaign(true);
        assert!(!b.script_regroup(SIDE_ALLY, &ids, 512));
        for id in ids {
            assert_eq!(
                b.agents[b.index_of(id).unwrap()].order,
                Order::Move { x: 7, y: 5 }
            );
        }
    }
}

#[test]
fn blocked_regroup_uses_the_first_field_member_and_keeps_patrol_routes() {
    let mut b = Battle::new(
        24,
        16,
        vec![
            u(1, SIDE_ALLY, KIND_TANK, 4, 4),
            u(2, SIDE_ALLY, KIND_TANK, 7, 5),
            u(3, SIDE_ALLY, KIND_TANK, 9, 5),
        ],
        open_map(24, 16),
    );
    b.set_campaign(true);
    let order = |b: &Battle, id| b.agents[b.index_of(id).unwrap()].order;
    assert!(!b.script_regroup(SIDE_ALLY, &[3, 1, 2], 512));
    assert_eq!(order(&b, 1), Order::Move { x: 8, y: 4 });
    assert_eq!(order(&b, 2), Order::Idle);
    assert_eq!(order(&b, 3), Order::Idle);
    assert!(b.script_regroup(SIDE_ALLY, &[3, 1, 2], 512));
    assert!(b.script_gather(SIDE_ALLY, &[1, 2, 3], (18, 10), 512, false, false));
    assert_eq!(order(&b, 1), Order::Move { x: 8, y: 4 });
    assert_eq!(order(&b, 3), Order::Move { x: 18, y: 10 });
    b.script_stop(SIDE_ALLY, &[1]);
    assert!(b.script_gather(SIDE_ALLY, &[1, 2, 3], (18, 10), 512, false, false));
    assert_eq!(order(&b, 1), Order::Move { x: 18, y: 10 });
    b.script_stop(SIDE_ALLY, &[1, 2, 3]);
    assert!(b.script_regroup(SIDE_ALLY, &[3, 1, 2], 6 * 256));
    assert!(b.script_regroup(SIDE_ALLY, &[1], 512));
}

#[test]
fn drop_guard_uses_stray_and_leaves_sleep_and_active_movement_alone() {
    let mut b = Battle::new(
        24,
        16,
        vec![
            u(1, SIDE_ALLY, KIND_TANK, 4, 5),
            u(2, SIDE_ALLY, KIND_TANK, 10, 5),
        ],
        open_map(24, 16),
    );
    b.set_campaign(true);
    let released = [1, 2];
    b.units[1].side = SIDE_ENEMY;
    b.maintain_drop_guard(SIDE_ALLY, &released, &[1, 2], 2 * 256);
    assert!(b.order_idle(1) && b.order_idle(2));
    b.units[1].side = SIDE_ALLY;
    b.maintain_drop_guard(SIDE_ALLY, &released, &[1, 2], 3 * 256);
    assert!(b.order_idle(1) && b.order_idle(2));
    b.scenario_sleep(&[2]);
    b.agents[0].move_cooldown = 1;
    b.maintain_drop_guard(SIDE_ALLY, &released, &[1, 2], 2 * 256);
    assert!(b.order_idle(1) && b.agents[1].sleeping && b.order_idle(2));
    b.agents[0].move_cooldown = 0;
    b.maintain_drop_guard(SIDE_ALLY, &released, &[1, 2], 2 * 256);
    assert_eq!(b.agents[0].order, Order::Move { x: 7, y: 5 });
    b.agents[0].move_cooldown = 2;
    b.agents[0].cooldown = 11;
    b.maintain_drop_guard(SIDE_ALLY, &released, &[1, 2], 3 * 256);
    assert!(b.order_idle(1));
    assert_eq!(b.agents[0].move_cooldown, 2);
    assert_eq!(b.agents[0].cooldown, 11);
    b.agents[0].move_cooldown = 0;
    b.script_move(SIDE_ALLY, &[1], 1, 5);
    b.agents[0].outside_source = super::super::MoveSource::Player;
    b.maintain_drop_guard(SIDE_ALLY, &released, &[1, 2], 3 * 256);
    assert_eq!(b.agents[0].order, Order::Move { x: 1, y: 5 });
    b.script_move(SIDE_ALLY, &[1], 1, 5);
    b.maintain_drop_guard(SIDE_ALLY, &released, &[1, 2], 2 * 256);
    assert_eq!(b.agents[0].order, Order::Move { x: 1, y: 5 });
    assert!(b.agents[1].sleeping && b.order_idle(2));
}

#[test]
fn guarding_maintains_local_posts_without_resetting_weapon_clocks_or_other_orders() {
    let mut b = Battle::new(
        24,
        16,
        vec![
            u(1, SIDE_ALLY, KIND_TANK, 4, 4),
            u(2, SIDE_ALLY, KIND_TANK, 12, 4),
        ],
        open_map(24, 16),
    );
    b.set_campaign(true);
    b.script_guard(SIDE_ALLY, &[1, 2]);
    let step = Order::Move { x: 5, y: 4 };
    b.agents[0].order = step;
    b.agents[0].maneuver = super::Maneuver::GuardMove;
    b.agents[0].cooldown = 13;
    b.agents[0].scan.visit = 27;
    b.maintain_script_guard(SIDE_ALLY, &[1, 2], 2 * 256);
    assert_eq!(b.agents[0].order, step);
    b.maintain_script_guard(SIDE_ALLY, &[1], 2 * 256);
    assert_eq!(b.agents[0].order, Order::Idle);
    assert_eq!(b.agents[0].cooldown, 13);
    assert_eq!(b.agents[0].scan.visit, 27);
    b.agents[0].order = step;
    b.maintain_script_guard(SIDE_ALLY, &[1], 2 * 256);
    assert_eq!(b.agents[0].order, step);
    b.scenario_area_guard(1);
    b.agents[0].order = step;
    b.agents[0].maneuver = super::Maneuver::GuardMove;
    b.maintain_script_guard(SIDE_ALLY, &[1], 2 * 256);
    assert_eq!(b.agents[0].order, step);
}

#[test]
fn scripted_hunt_rechecks_the_final_owner_without_losing_a_hostile_contact() {
    for (lost, change_hunter) in [(true, false), (false, false), (false, true)] {
        let mut b = Battle::new(
            8,
            4,
            vec![
                u(1, SIDE_ENEMY, KIND_TANK, 1, 1),
                u(2, SIDE_PLAYER, KIND_TANK, 6, 1),
            ],
            open_map(8, 4),
        );
        b.set_campaign(true);
        assert!(b.configure(1, gun(3, 20)));
        b.configure_mission_houses(Some(1), [(2, 4), (4, 2)]);
        b.assign_mission_house(1, 2);
        b.assign_mission_house(2, 1);
        // A previous loss may have built the contact index before this Hunt.
        if lost {
            b.expire_tracked_target(2);
        }
        b.script_assign(SIDE_ENEMY, &[1], MISSION_HUNT);
        assert!(b.agents[0].hunting);
        assert_eq!(b.agents[0].order, Order::Attack { target: 2 });
        b.agents[0].firing_goal = Some((3, 1));
        assert_eq!(b.scenario_transfer_to_house(&[2], SIDE_ALLY, Some(3)), [2]);
        assert!(b.hostile_contact(0, 1));
        assert_eq!(b.agents[0].order, Order::Attack { target: 2 });
        assert_eq!(b.agents[0].firing_goal, Some((3, 1)));
        if change_hunter {
            assert_eq!(
                b.scenario_transfer_to_house(&[1], SIDE_PLAYER, Some(1)),
                [1]
            );
            assert_eq!(b.agents[0].order, Order::Idle);
            assert_eq!(b.agents[0].firing_goal, None);
            assert!(!b.agents[0].hunting);
            continue;
        }
        if lost {
            b.expire_tracked_target(2);
        } else {
            assert_eq!(b.scenario_transfer_to_house(&[2], SIDE_ALLY, Some(4)), [2]);
            assert!(!b.hostile_contact(0, 1));
        }
        assert!(!matches!(b.agents[0].order, Order::Attack { .. }));
        assert_eq!(b.agents[0].firing_goal, None);
        assert!(b.agents[0].hunting);
    }
}
