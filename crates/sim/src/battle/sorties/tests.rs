use super::*;
use crate::battle::{
    KIND_INFANTRY, KIND_TANK, MOBILITY_FLY, SIDE_ENEMY, SIDE_PLAYER, TARGETS_ALL, TARGETS_GROUND,
    Unit, UnitSpec, WeaponSpec,
};
use alloc::vec;

fn open_map(w: i32, h: i32) -> alloc::vec::Vec<bool> {
    alloc::vec![false; (w as usize) * (h as usize)]
}

fn u(id: u32, side: u8, kind: u8, x: i32, y: i32) -> Unit {
    Unit {
        id,
        side,
        x,
        y,
        hp: 100,
        kind,
    }
}

fn gun() -> UnitSpec {
    UnitSpec {
        max_hp: 100,
        targets: TARGETS_GROUND,
        range_256: 5 * 256,
        damage: 20,
        rof: 8,
        speed: 4,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    }
}

fn dual_wing_primary() -> UnitSpec {
    UnitSpec {
        max_hp: 200,
        targets: TARGETS_GROUND,
        range_256: 6 * 256,
        damage: 15,
        rof: 12,
        speed: 0,
        armor: 2,
        verses: [1000; 11],
        secondary: Some(WeaponSpec {
            targets: TARGETS_ALL,
            range_256: 6 * 256,
            damage: 10,
            rof: 10,
            verses: [1000; 11],
        }),
    }
}

#[test]
fn airstrike_exclusions_use_the_gun_and_keep_a_positive_demolition_resistant_hit() {
    use crate::battle::{KIND_BASE, MemberAction, Quarters};
    let mut b = Battle::new(
        6,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 3, 1),
        ],
        open_map(6, 3),
    );
    let mut dual = dual_wing_primary();
    dual.damage = 65;
    dual.verses = [10; 11];
    let marker = dual.secondary.as_mut().unwrap();
    marker.damage = 1;
    marker.verses = [10; 11];
    assert!(b.configure(1, dual));
    assert!(b.configure_wing(1, WING_SECONDARY));
    b.agents[0].ballistics[1].designate = true;
    b.agents[0].ballistics[1].mig_attack_cursor = true;
    assert!(b.configure_c4(2, None, true));
    assert_eq!(b.attack_slot(1, 2), Some(1));
    assert_eq!(b.hit_damage(0, 1), 0);
    assert!(b.can_force_attack(&[1], 2));
    assert_eq!(b.group_pointer(&[1], 2), Some(MemberAction::Airstrike));
    assert!(b.configure_quarters(
        2,
        Quarters {
            gathering_destination: true,
            ..Default::default()
        }
    ));
    assert_eq!(b.attack_slot(1, 2), Some(0));
    assert_eq!(b.hit_damage(0, 1), 0);
    assert_eq!(b.group_pointer(&[1], 2), Some(MemberAction::Fire));
    assert!(b.configure_c4(2, None, false));
    assert!(b.configure_quarters(
        2,
        Quarters {
            resists_demolition: true,
            ..Default::default()
        }
    ));
    assert_eq!(b.attack_slot(1, 2), Some(0));
    assert_eq!(b.group_pointer(&[1], 2), Some(MemberAction::Fire));
    assert_eq!(b.armor_damage(1, 0, 10), 0);
    assert_eq!(b.armor_damage(1, 65, 0), 0);
    assert_eq!(b.armor_damage(1, 65, 500), 32);
    assert_eq!(b.hit_damage(0, 1), 1);
    assert!(b.can_force_attack(&[1], 2));
    b.attack(&[1], 2);
    for _ in 0..6 {
        b.tick();
        assert!(b.air_launches().is_empty());
        if b.units[1].hp < 100 {
            break;
        }
    }
    assert_eq!(b.units[1].hp, 99);
}

#[test]
fn airstrike_flare_rearms_once_on_release_independently_of_cursor_and_slot() {
    use crate::battle::VeteranRate;
    for slot in 0..=1u8 {
        for designates in [false, true] {
            let mut b = Battle::new(
                4,
                1,
                vec![
                    u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
                    u(2, SIDE_ENEMY, KIND_TANK, 2, 0),
                ],
                open_map(4, 1),
            );
            b.set_campaign(true);
            b.seed_scenario(7);
            let rate = VeteranRate::from_parts(VeteranRate::SCALE / 2);
            b.set_campaign_reload_rates(rate, rate);
            assert!(b.configure(1, dual_wing_primary()));
            assert!(b.configure_wing(1, 1 << slot));
            let shot = &mut b.agents[0].ballistics[usize::from(slot)];
            shot.designate = designates;
            shot.mig_attack_cursor = !designates;
            let mut expected = b.scenario_rng.clone();
            b.agents[0].wing_command = WingCommand::Admitted;
            assert!(b.dispatch_air_launch(0, Some(1), slot, 60));
            assert_eq!(b.agents[0].cooldown, 0);
            assert!(b.air_launches().is_empty());
            assert_eq!(b.scenario_rng, expected);
            b.agents[0].wing_command.admit();
            assert!(b.dispatch_air_launch(0, Some(1), slot, 60));
            let interval = if designates {
                30 + expected.range(0..=2) as u16
            } else {
                60
            };
            assert_eq!(b.agents[0].cooldown, interval);
            assert_eq!(b.air_launches(), &[AirLaunch { host: 1, target: 2 }]);
            assert_eq!(b.scenario_rng, expected);
            b.stop(&[1]);
            assert_eq!(b.agents[0].cooldown, interval);
        }
    }
}

#[test]
fn wing_fire_emits_launch_not_shot_and_applies_rof() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
        ],
        open_map(4, 1),
    );
    assert!(b.configure(1, dual_wing_primary()));
    assert!(b.configure_wing(1, WING_PRIMARY));
    b.attack(&[1], 2);
    b.tick();
    assert!(b.air_launches().is_empty());
    assert!(b.shots().is_empty());
    assert!(b.admitting_wing_order(1));
    assert_eq!(b.agents[0].cooldown, 0);
    b.attack(&[1], 2);
    b.tick();
    assert_eq!(b.air_launches(), &[AirLaunch { host: 1, target: 2 }]);
    assert!(b.shots().is_empty(), "wing slot must not emit Shot");
    let enemy_hp = b.units().iter().find(|x| x.id == 2).unwrap().hp;
    assert_eq!(enemy_hp, 100, "host wing fire deals no direct damage");
    let cd = b.agents[b.index_of(1).unwrap()].cooldown;
    assert_eq!(cd, 12);
    // Still cooling: no second launch.
    b.tick();
    assert!(b.air_launches().is_empty());
}

#[test]
fn force_fire_designates_a_cell_without_firing_the_parent_weapon() {
    use crate::orders::{OrderFocus, OrderKind, OrderSpec};
    let mut b = Battle::new(
        12,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 3, 4),
            u(2, SIDE_ENEMY, KIND_TANK, 11, 7),
        ],
        open_map(12, 8),
    );
    assert!(b.configure(1, dual_wing_primary()));
    assert!(b.configure_wing(1, WING_PRIMARY));
    let aim = OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x: 6, y: 4 });
    assert_eq!(b.issue_player_orders(&[1], aim), 1);
    b.tick();
    assert!(b.air_launches().is_empty());
    assert!(b.admitting_wing_order(1));
    b.tick();
    assert_eq!(b.air_launches(), &[AirLaunch { host: 1, target: 0 }]);
    assert_eq!(b.wing_ground_target(1), Some((6, 4)));
    assert!(b.shots().iter().all(|s| s.from != 1));
    b.stop(&[1]);
    assert!(!b.wing_order_active(1, 0));
    assert!(b.wing_ground_target(1).is_none());
}

#[test]
fn navigation_keeps_only_a_committed_deck_assignment() {
    let mut b = embarked_flight();
    assert!(b.configure(
        1,
        UnitSpec {
            speed: 4,
            ..dual_wing_primary()
        }
    ));
    assert!(b.configure_wing(1, WING_PRIMARY));
    b.attack(&[1], 2);
    b.move_to(&[1], 12, 12);
    assert!(matches!(
        b.agents[b.index_of(1).unwrap()].order,
        Order::Move { .. }
    ));
    assert!(!b.wing_order_active(1, 2));
    b.attack(&[1], 2);
    b.accept_wing_mission(1, 2);
    b.move_to(&[1], 12, 12);
    assert!(matches!(
        b.agents[b.index_of(1).unwrap()].order,
        Order::Move { .. }
    ));
    assert!(b.wing_order_active(1, 2));
    assert!(!b.wing_order_active(1, 3));
    let before = b.sync_stamp();
    let mission = b.wing_missions.remove(&1).unwrap();
    assert_ne!(before, b.sync_stamp());
    b.wing_missions.insert(1, mission);
    b.stop(&[1]);
    assert!(!b.wing_order_active(1, 2));
}

#[test]
fn committed_cell_follows_neither_host_nor_occupant() {
    use crate::orders::{OrderFocus, OrderKind, OrderSpec};
    let mut b = embarked_flight();
    assert!(b.configure(
        1,
        UnitSpec {
            speed: 4,
            ..dual_wing_primary()
        }
    ));
    assert!(b.configure_wing(1, WING_PRIMARY));
    let force = OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x: 23, y: 21 });
    assert_eq!(b.issue_player_orders(&[1], force), 1);
    b.accept_wing_mission(1, 0);
    b.move_to(&[1], 12, 12);
    assert!(matches!(
        b.agents[b.index_of(1).unwrap()].order,
        Order::Move { .. }
    ));
    assert_eq!(b.wing_ground_target(1), Some((23, 21)));
    b.attack(&[1], 2);
    assert!(b.wing_ground_target(1).is_none());
    b.accept_wing_mission(1, 2);
    b.move_to(&[1], 13, 13);
    assert!(b.wing_order_active(1, 2));
    let i = b.index_of(1).unwrap();
    b.assign_side(i, SIDE_ENEMY);
    assert!(!b.wing_order_active(1, 2));
}

#[test]
fn redirect_uses_the_ready_flight_without_resetting_reload() {
    let mut b = embarked_flight();
    assert!(b.configure(
        1,
        UnitSpec {
            speed: 4,
            ..dual_wing_primary()
        }
    ));
    assert!(b.configure_wing(1, WING_PRIMARY));
    assert!(b.reinforce_as(
        u(4, SIDE_ENEMY, KIND_TANK, 23, 21),
        crate::battle::MOBILITY_LAND
    ));
    assert!(b.reinforce_as(
        u(5, SIDE_ENEMY, KIND_TANK, 41, 21),
        crate::battle::MOBILITY_LAND
    ));
    b.attack(&[1], 2);
    b.accept_wing_mission(1, 2);
    let i = b.index_of(1).unwrap();
    b.agents[i].cooldown = 12;
    b.attack(&[1], 5);
    assert!(b.wing_redirect(1, 2).is_none());
    b.attack(&[1], 4);
    assert_eq!(b.wing_redirect(1, 2), Some(4));
    b.accept_wing_mission(1, 4);
    assert!(b.wing_redirect(1, 4).is_none());
    assert_eq!(b.agents[i].cooldown, 12);
    b.move_to(&[1], 12, 12);
    assert!(!b.wing_order_active(1, 2));
    assert!(b.wing_order_active(1, 4));
}

fn embarked_flight() -> Battle {
    embarked_flight_with_facing(None)
}

fn embarked_flight_with_facing(facing: Option<u8>) -> Battle {
    let mut b = Battle::new(
        52,
        46,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 26, 22),
            u(2, SIDE_ENEMY, KIND_TANK, 22, 24),
        ],
        open_map(52, 46),
    );
    for id in [1, 2] {
        assert!(b.configure(
            id,
            UnitSpec {
                damage: 0,
                targets: 0,
                ..gun()
            }
        ));
    }
    if let Some(raw) = facing {
        assert!(b.configure_body_turn(1, 45));
        assert!(b.seed_body_yaw(1, raw));
    }
    assert!(b.reinforce_as(u(3, SIDE_PLAYER, KIND_TANK, 26, 22), MOBILITY_FLY));
    assert!(b.configure(3, gun()));
    assert!(b.bind_sortie(3, 1));
    assert!(b.configure_craft(3, 1, 1, true));
    assert!(b.start_deck_flight(
        3,
        crate::battle::FixedWingProfile {
            landing: Default::default(),
            attitude: Default::default(),
            speed: 12,
            turn_step32: 135,
            flight_level: 1500,
            initial_ammo: 0,
            ammo: 0,
            reload_ticks: 0,
            slowdown_distance: 500,
            attack_rate_ticks: 14,
        }
    ));
    assert!(b.sortie_attack(3, 1, 2));
    b
}

#[test]
fn a_turning_ship_launches_along_the_hull() {
    let mut b = embarked_flight_with_facing(Some(32));
    assert_eq!(b.body_yaw32(3), b.body_yaw32(1));
    assert_ne!(b.body_yaw32(3), Some(0));
    let i = b.index_of(3).unwrap();
    b.agents[i].order = Order::Idle;
    b.assemble_deck_flight(3);
    for _ in 0..4 {
        b.tick();
    }
    let position = b.surface_position(3).unwrap().0;
    let deck = b.surface_position(1).unwrap().0;
    assert!(position[0] > deck[0] && position[1] < deck[1]);
}

#[test]
fn deck_flights_inherit_the_launch_house_even_on_a_shared_side() {
    let hull = |id, x| u(id, SIDE_ENEMY, KIND_TANK, x, 3);
    let mut b = Battle::new(10, 8, vec![hull(1, 2), hull(2, 7)], open_map(10, 8));
    b.set_campaign(true);
    for (ship, slot) in [(1, 7), (2, 4)] {
        b.assign_mission_house(ship, slot);
        let plane = ship + 2;
        assert!(b.place_deck_flight(hull(plane, 0), ship));
        assert!(b.bind_sortie(plane, ship));
        assert_eq!(b.mission_house(plane), Some(slot));
    }
    assert_eq!(b.population_units().count(), 2);
}

#[test]
fn a_second_launch_uses_the_ship_column_while_the_first_is_climbing() {
    let mut b = embarked_flight();
    b.tick();
    let own = u(4, SIDE_PLAYER, KIND_TANK, 26, 22);
    assert!(!b.place_deck_flight(own, 2));
    assert!(b.place_deck_flight(own, 1));
    assert_eq!(b.surface_position(4), b.surface_position(1));
    assert_eq!(b.surface_position(3), b.surface_position(1));
    let at = b.cell_index(26, 22).unwrap();
    assert!(b.air_transit.contains_key(&at));
    assert!(b.reinforce_as(u(5, SIDE_PLAYER, KIND_TANK, 26, 22), MOBILITY_FLY));
    assert_ne!(b.surface_position(5), b.surface_position(1));
    assert!(b.bind_sortie(4, 1));
    b.dock_sorties(&[4]);
    b.ensure_occupancy();
    assert!(!b.air_transit.contains_key(&at));
    assert_eq!(
        b.layer_mark(at, MOBILITY_FLY),
        b.index_of(3).unwrap() as u32 + 1
    );
}

#[test]
fn formation_throttle_follows_move_visits_before_the_attack_order() {
    fn northward_travel(interval: u32) -> i32 {
        let mut b = embarked_flight();
        // A point beside a ship in open water is not a landing site.
        b.set_surfaces(vec![true; 52 * 46], vec![]);
        assert!(b.configure_wing(1, 1));
        b.set_ground_move_ticks(interval);
        let i = b.index_of(3).unwrap();
        b.agents[i].order = Order::Idle;
        for step in 1..=20 {
            b.tick();
            if step == 10 {
                b.assemble_deck_flight(3);
            }
            assert!(b.shots().is_empty());
        }
        b.surface_position(1).unwrap().0[1] - b.surface_position(3).unwrap().0[1]
    }
    // A delayed revisit leaves the formation goal active throughout
    // acceleration. A timely visit first brakes toward the ship itself.
    assert_eq!(northward_travel(30), 123);
    assert!(matches!(northward_travel(14), 99 | 111 | 119));
}

#[test]
fn weapon_tracks_the_objective_while_the_flight_clears_a_missed_pass() {
    let mut b = embarked_flight();
    let mut tracked_independently = false;
    for _ in 0..360 {
        b.tick();
        let course = b.airfield.yaw(3).unwrap();
        let sight = b.airframe_yaw32(3).unwrap();
        let delta = course.abs_diff(sight);
        tracked_independently |= delta.min(360 * 32 - delta) > 45 * 32;
        if let Some(shot) = b.shots().iter().find(|s| s.from == 3) {
            assert!(tracked_independently);
            assert_eq!(shot.to, 2);
            return;
        }
    }
    panic!("missed approach never acquired a release bearing");
}

#[test]
fn a_deck_aircraft_clears_the_target_and_returns_to_its_own_berth() {
    let mut b = embarked_flight();
    let mut released = false;
    let mut flew_past = false;
    let mut docked = false;
    for _ in 0..800 {
        b.tick();
        for shot in b.shots() {
            assert_eq!(shot.from, 3);
            assert!(!released);
        }
        if !b.shots().is_empty() {
            assert!(b.air_height(3) > 0);
            assert_ne!(b.surface_position(3), b.surface_position(1));
            assert_eq!(b.spend_craft_ammo(3, 1), 1);
            released = true;
        }
        if released {
            let pos = b.surface_position(3).unwrap().0;
            flew_past |= pos[1] < 22 * 256 || pos[0] < 22 * 256;
            if b.recover_deck_flight(3) {
                docked = true;
                break;
            }
        }
    }
    assert!(released && flew_past && docked);
    assert_eq!(b.air_height(3), 0);
    assert_eq!(b.surface_position(3), b.surface_position(1));
}

#[test]
fn overflight_keeps_both_aircraft_indexed_and_does_not_block_the_wing() {
    let mut b = embarked_flight();
    let i = b.index_of(3).unwrap();
    b.agents[i].order = Order::Idle;
    b.assemble_deck_flight(3);
    assert!(b.reinforce_as(u(4, SIDE_PLAYER, KIND_TANK, 26, 21), MOBILITY_FLY));
    assert!(b.configure(
        4,
        UnitSpec {
            damage: 0,
            targets: 0,
            ..gun()
        }
    ));
    let cell = b.cell_index(26, 21).unwrap();
    let parked = b.index_of(4).unwrap() as u32 + 1;
    let mut shared = false;
    for _ in 0..30 {
        b.tick();
        shared |= b.air_transit.contains_key(&cell);
        assert_eq!(b.layer_mark(cell, MOBILITY_FLY), parked);
    }
    assert!(shared);
    assert!(!b.air_transit.contains_key(&cell));
    assert!(b.units[b.index_of(3).unwrap()].y < 21);
}

#[test]
fn an_armed_return_can_rejoin_a_live_mission_without_a_second_takeoff() {
    let mut b = embarked_flight();
    assert!(b.configure(1, dual_wing_primary()));
    assert!(b.configure_wing(1, WING_PRIMARY));
    assert!(b.reinforce_as(
        u(4, SIDE_ENEMY, KIND_TANK, 23, 21),
        crate::battle::MOBILITY_LAND
    ));
    b.attack(&[1], 2);
    b.accept_wing_mission(1, 2);
    for _ in 0..12 {
        b.tick();
    }
    b.stop(&[1]);
    assert!(!b.recover_deck_flight(3));
    assert!(
        !b.sortie_attack(3, 1, 2),
        "a cancelled mission cannot revive itself"
    );
    b.tick();
    let before = (b.object_center(3), b.body_yaw32(3), b.airframe_yaw32(3));
    let i = b.index_of(3).unwrap();
    b.agents[i].cooldown = 7;
    b.attack(&[1], 4);
    b.accept_wing_mission(1, 4);
    assert!(b.sortie_attack(3, 1, 4));
    assert_eq!(
        (b.object_center(3), b.body_yaw32(3), b.airframe_yaw32(3)),
        before
    );
    assert_eq!(b.agents[i].cooldown, 7);
    assert_eq!(b.craft_ammo(3), Some(1));
    for _ in 0..360 {
        b.tick();
        if let Some(shot) = b.shots().iter().find(|s| s.from == 3) {
            assert_eq!(shot.to, 4);
            return;
        }
    }
    panic!("the surviving aircraft never attacked its new objective");
}

#[test]
fn a_guard_contact_can_divert_a_return_that_never_released_a_shot() {
    let mut b = embarked_flight();
    assert!(b.configure(1, dual_wing_primary()));
    assert!(b.configure_wing(1, WING_PRIMARY));
    assert!(b.reinforce(u(4, SIDE_ENEMY, KIND_TANK, 23, 21)));
    b.attack(&[1], 2);
    b.accept_wing_mission(1, 2);
    for _ in 0..12 {
        b.tick();
    }
    assert!(!b.recover_deck_flight(3));
    b.agents[0].order = Order::Guard { target: 4 };
    b.accept_wing_mission(1, 4);
    assert!(b.wing_can_launch(1, 4));
    assert_eq!(b.craft_ammo(3), Some(1));
    assert!(b.sortie_attack(3, 1, 4));
}

#[test]
fn a_spent_sortie_cannot_be_recalled_into_combat() {
    let mut b = embarked_flight();
    assert!(b.configure(1, dual_wing_primary()));
    assert!(b.configure_wing(1, WING_PRIMARY));
    b.attack(&[1], 2);
    b.accept_wing_mission(1, 2);
    b.tick();
    assert_eq!(b.spend_craft_ammo(3, 1), 1);
    assert!(!b.recover_deck_flight(3));
    assert!(!b.sortie_attack(3, 1, 2));
    assert!(b.order_idle(3));
    assert_eq!(b.craft_ammo(3), Some(0));
}

#[test]
fn recalling_a_sortie_before_release_preserves_its_ammunition() {
    let mut b = embarked_flight();
    b.tick();
    assert!(!b.recover_deck_flight(3));
    for _ in 0..200 {
        b.tick();
        assert!(b.shots().is_empty());
        if b.recover_deck_flight(3) {
            assert_eq!(b.spend_craft_ammo(3, 1), 1);
            return;
        }
    }
    panic!("recalled craft never docked");
}

#[test]
fn only_the_current_forced_order_can_authorize_a_non_hostile_sortie() {
    use crate::orders::{OrderFocus, OrderKind, OrderSpec};
    let mut b = embarked_flight();
    assert!(b.configure(
        1,
        UnitSpec {
            speed: 4,
            ..dual_wing_primary()
        }
    ));
    assert!(b.configure_wing(1, WING_PRIMARY));
    assert!(b.reinforce_as(
        u(4, SIDE_PLAYER, KIND_TANK, 23, 21),
        crate::battle::MOBILITY_LAND
    ));
    assert!(!b.sortie_attack(3, 1, 4));
    let force = OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Unit { id: 4 });
    assert_eq!(b.issue_player_orders(&[1], force), 1);
    assert!(b.wing_forced_target(1, 4));
    assert!(b.sortie_attack(3, 1, 4));
    let craft = b.index_of(3).unwrap();
    let victim = b.index_of(4).unwrap();
    assert!(b.directed_fire(craft, victim));
    b.accept_wing_mission(1, 4);
    b.move_to(&[1], 12, 12);
    assert!(matches!(
        b.agents[b.index_of(1).unwrap()].order,
        Order::Move { .. }
    ));
    assert!(b.directed_fire(craft, victim));
    assert!(!b.wing_forced_target(1, 3));
    b.units[victim].side = SIDE_NEUTRAL;
    assert!(!b.directed_fire(craft, victim));
    b.units[victim].side = SIDE_PLAYER;
    b.stop(&[1]);
    assert!(!b.directed_fire(craft, victim));
    assert!(!b.sortie_attack(3, 1, 4));
    assert!(b.sortie_attack(3, 1, 2));
}

#[test]
fn no_wing_slots_keeps_ordinary_shot_path() {
    let mut b = Battle::new(
        3,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        ],
        open_map(3, 1),
    );
    assert!(b.configure(1, gun()));
    // wing_slots stays 0 — fast path must not intercept.
    b.attack(&[1], 2);
    b.tick();
    assert!(b.air_launches().is_empty());
    assert_eq!(b.shots().len(), 1);
    assert!(b.units().iter().find(|x| x.id == 2).unwrap().hp < 100);
}

#[test]
fn sortie_bind_return_dock_and_home_query() {
    let mut b = Battle::new(
        6,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(4, SIDE_PLAYER, KIND_TANK, 2, 0),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
            u(9, SIDE_ENEMY, KIND_INFANTRY, 4, 0),
        ],
        open_map(6, 2),
    );
    assert!(b.configure(3, gun()));
    assert!(b.set_mobility(3, MOBILITY_FLY));
    assert!(b.sortie_attack(3, 1, 9));
    assert_eq!(b.sortie_home(3), Some(1));
    assert!(b.agents[b.index_of(3).unwrap()].worker);
    // Same home may re-order; another living same-side unit as home is rejected.
    assert!(b.sortie_attack(3, 1, 9));
    assert!(!b.sortie_attack(3, 4, 9), "already bound to another home");
    assert_eq!(b.sortie_home(3), Some(1));
    assert!(matches!(
        b.agents[b.index_of(3).unwrap()].order,
        Order::Attack { target: 9 }
    ));
    assert!(b.sortie_return(3));
    assert!(matches!(
        b.agents[b.index_of(3).unwrap()].order,
        Order::Move { x: 0, y: 0 }
    ));
    // Dock only the sortie craft; carrier and enemy remain.
    b.dock_sorties(&[3]);
    assert!(b.units().iter().all(|x| x.id != 3));
    assert!(b.units().iter().any(|x| x.id == 1 && x.hp > 0));
    assert!(b.units().iter().any(|x| x.id == 9 && x.hp > 0));
    assert_eq!(b.sortie_home(3), None);
}

#[test]
fn carrier_death_clears_orphans_before_winner() {
    let mut b = Battle::new(
        5,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
            u(8, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
        ],
        open_map(5, 1),
    );
    assert!(b.configure(2, gun()));
    assert!(b.set_mobility(2, MOBILITY_FLY));
    assert!(b.sortie_attack(2, 1, 8));
    assert!(b.agents[b.index_of(2).unwrap()].worker);
    // Kill carrier; craft must not remain to decide the skirmish.
    let hi = b.index_of(1).unwrap();
    b.units[hi].hp = 0;
    b.cull_dead();
    b.cull_sorties();
    assert!(b.units().iter().all(|x| x.id != 2), "orphan craft removed");
    b.refresh_winner();
    assert_eq!(b.winner(), Some(SIDE_ENEMY));
}

#[test]
fn side_change_orphans_sortie_craft() {
    let mut b = Battle::new(
        5,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
            u(8, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
        ],
        open_map(5, 1),
    );
    assert!(b.configure(2, gun()));
    assert!(b.set_mobility(2, MOBILITY_FLY));
    assert!(b.sortie_attack(2, 1, 8));
    // Carrier flips side → craft is orphaned.
    let hi = b.index_of(1).unwrap();
    b.units[hi].side = SIDE_ENEMY;
    b.cull_sorties();
    assert!(b.units().iter().all(|x| x.id != 2));
}

#[test]
fn sortie_attack_rejects_illegal_target_and_missing_home() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 2, 0),
            u(9, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
        ],
        open_map(4, 1),
    );
    assert!(b.configure(2, gun()));
    assert!(
        !b.sortie_attack(2, 1, 9),
        "non-fly craft cannot bind as sortie"
    );
    assert!(b.set_mobility(2, MOBILITY_FLY));
    assert!(!b.sortie_attack(2, 1, 3), "same-side target illegal");
    assert!(!b.sortie_attack(2, 99, 3), "missing home");
    assert!(!b.sortie_attack(2, 0, 9), "home == 0 illegal");
    assert!(!b.sortie_attack(2, 2, 9), "id == home illegal");
    assert_eq!(b.sortie_home(2), None);
    assert!(!b.configure_wing(99, WING_PRIMARY));
    assert!(!b.sortie_return(2));
    b.dock_sorties(&[2]); // unbound: no-op
    assert!(b.units().iter().any(|x| x.id == 2 && x.hp > 0));
}

#[test]
fn bind_sortie_then_illegal_attack_keeps_dockable_craft() {
    let mut b = Battle::new(
        5,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 2, 0),
            u(4, SIDE_PLAYER, KIND_TANK, 3, 0),
            u(9, SIDE_ENEMY, KIND_INFANTRY, 4, 0),
        ],
        open_map(5, 1),
    );
    assert!(b.configure(2, gun()));
    assert!(!b.bind_sortie(2, 1), "non-fly cannot bind");
    assert!(b.set_mobility(2, MOBILITY_FLY));
    assert!(!b.bind_sortie(2, 0), "home == 0");
    assert!(!b.bind_sortie(2, 2), "id == home");
    assert!(!b.bind_sortie(2, 99), "missing home");
    assert!(b.bind_sortie(2, 1));
    assert_eq!(b.sortie_home(2), Some(1));
    assert!(b.agents[b.index_of(2).unwrap()].worker);
    // Same home is idempotent; other home rejected while bound.
    assert!(b.bind_sortie(2, 1));
    assert!(!b.bind_sortie(2, 4), "already bound to another home");
    assert_eq!(b.sortie_home(2), Some(1));
    // Illegal target must not attack; binding stays so dock can clear ghosts.
    assert!(
        !b.sortie_attack(2, 1, 3),
        "same-side target illegal after bind"
    );
    assert_eq!(b.sortie_home(2), Some(1));
    assert!(b.units().iter().any(|x| x.id == 2 && x.hp > 0));
    b.dock_sorties(&[2]);
    assert!(b.units().iter().all(|x| x.id != 2), "bound craft docked");
    assert!(b.units().iter().any(|x| x.id == 1 && x.hp > 0));
    assert_eq!(b.sortie_home(2), None);
}

#[test]
fn secondary_wing_bit_only_when_secondary_selected() {
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
        ],
        open_map(4, 1),
    );
    // Primary hits ground; mark only secondary as wing — ground engage uses primary.
    let mut spec = dual_wing_primary();
    spec.secondary = Some(WeaponSpec {
        targets: TARGETS_GROUND,
        range_256: 6 * 256,
        damage: 10,
        rof: 10,
        verses: [1000; 11],
    });
    assert!(b.configure(1, spec));
    assert!(b.configure_wing(1, WING_SECONDARY));
    b.attack(&[1], 2);
    b.tick();
    // Primary selected → ordinary shot, not launch.
    assert!(b.air_launches().is_empty());
    assert_eq!(b.shots().len(), 1);
}
