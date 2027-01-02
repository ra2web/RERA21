use super::*;
use crate::battle::{
    KIND_TANK, OrderTarget, SIDE_ENEMY, SIDE_PLAYER, TARGETS_GROUND, Unit, UnitSpec,
};
use crate::orders::{OrderFocus, OrderKind, OrderSpec};
use alloc::vec;

fn battle(distance: i32) -> Battle {
    let mut b = Battle::new(
        32,
        24,
        vec![
            Unit {
                id: 1,
                kind: KIND_BASE,
                side: SIDE_PLAYER,
                hp: 600,
                x: 8,
                y: 10,
            },
            Unit {
                id: 2,
                kind: KIND_TANK,
                side: SIDE_PLAYER,
                hp: 150,
                x: 9,
                y: 10,
            },
            Unit {
                id: 3,
                kind: KIND_TANK,
                side: SIDE_ENEMY,
                hp: 400,
                x: 9 + distance,
                y: 10,
            },
        ],
        vec![false; 32 * 24],
    );
    assert!(b.set_mobility(2, MOBILITY_FLY));
    assert!(b.reserve_structure(1, 3, 2));
    let jet = UnitSpec {
        max_hp: 150,
        targets: TARGETS_GROUND,
        range_256: 6 * 256,
        damage: 150,
        rof: 10,
        speed: 14,
        armor: 3,
        verses: [1000; 11],
        secondary: None,
    };
    let idle = UnitSpec {
        targets: 0,
        damage: 0,
        speed: 0,
        ..jet
    };
    assert!(b.configure(1, idle));
    assert!(b.configure(2, jet));
    assert!(b.configure(3, idle));
    b.configure_airfield(
        1,
        7,
        true,
        &[Some(AirfieldSlot {
            x: 0,
            y: -128,
            z: 0,
        })],
    );
    assert!(b.configure_fixed_wing(
        2,
        FixedWingProfile {
            landing: Default::default(),
            attitude: Default::default(),
            speed: 14,
            turn_step32: 135,
            flight_level: 1500,
            ammo: 1,
            initial_ammo: 1,
            reload_ticks: 6,
            attack_rate_ticks: 14,
            slowdown_distance: 500,
        },
        Some(&[7])
    ));
    assert!(b.seed_body_yaw(2, 64));
    b
}

#[test]
fn production_rejects_occupied_pads_and_respects_inbound_flights() {
    let mut b = battle(6);
    b.seed_scenario(166);
    b.tick();
    assert_eq!(b.open_airfield_slots(SIDE_PLAYER).count(), 0);
    b.attack(&[2], 3);
    let mut inbound = false;
    for _ in 0..240 {
        b.tick();
        let state = &b.airfield.aircraft[&2].state;
        if matches!(state.leg, Leg::Returning | Leg::Landing { .. }) && state.home.is_some() {
            inbound = true;
            assert_eq!(b.open_airfield_slots(SIDE_PLAYER).count(), 0);
        }
        assert_eq!(b.open_airfield_slots(SIDE_ENEMY).count(), 0);
    }
    assert!(inbound);
}

#[test]
fn fixed_wing_salvo_uses_one_round_of_ammo_and_one_reload_draw() {
    use crate::battle::Ballistics;
    for (single, burst, rounds) in [
        (false, 1, 1),
        (false, 2, 2),
        (false, 5, 5),
        (true, 1, 1),
        (true, 2, 1),
        (true, 4, 1),
    ] {
        let mut b = battle(6);
        b.set_aircraft_single_round(single);
        b.seed_scenario(166);
        let i = b.index_of(2).unwrap();
        let craft = b.airfield.aircraft.get_mut(&2).unwrap();
        craft.state.leg = Leg::Release;
        craft.state.height = 1500;
        craft.rule.ammo = 2;
        craft.state.ammo = 2;
        let gun = Ballistics {
            burst,
            ..Default::default()
        };
        assert!(b.configure_ballistics(2, gun, Default::default()));
        let mut expected = b.scenario_rng.clone();
        let reload = 10 + expected.range(0..=2) as u16;
        b.collect_weapon_shot(i, 0, 3, 15, 10);
        b.fire_collected_shots(0);
        assert_eq!(b.shots().len(), rounds);
        assert_eq!(b.aircraft_sight().len(), 1);
        assert_eq!(b.aircraft_sight()[0].viewer, SIDE_PLAYER);
        assert_eq!(b.scenario_rng, expected);
        assert_eq!(b.agents[i].cooldown, reload);
        assert!(!b.bursting(i));
        assert_eq!(b.aircraft_ammo(2), Some((1, 2)));
        assert!(matches!(
            b.airfield.aircraft[&2].state.leg,
            Leg::BreakAway { .. }
        ));
    }
}

#[test]
fn pad_fighter_waits_for_orders_then_returns_and_reloads_at_its_slot() {
    // Exercise both the alternate approach and an initially out-of-range
    // direct approach that has to retry before it can release.
    for (distance, seed, fire_age, position, yaw, weapon_yaw, arrival) in [
        (6, 166, 17, (239, 238), 6480, 6480, 174),
        (8, 1537, 49, (1216, -462), 11436, 6880, 226),
        (6, 56, 18, (249, 271), 6328, 6328, 175),
        (8, 685, 51, (902, 1042), 5100, 10908, 225),
    ] {
        let mut b = battle(distance);
        b.seed_scenario(seed);
        for _ in 0..40 {
            b.tick();
            assert_eq!(b.air_height(2), 0);
            assert!(b.shots().is_empty());
        }
        assert_eq!(b.body_yaw32(2), Some(8640));
        b.attack(&[2], 3);
        let (mut launches, mut top, mut landed) = (0, 0, false);
        for age in 1..=320 {
            let craft = b.units[b.index_of(2).unwrap()];
            let (dx, dy) = b.aircraft_offset_256(2).unwrap();
            let mount = [
                craft.x * CELL + i32::from(dx),
                craft.y * CELL + i32::from(dy),
                b.air_height(2) as i32,
            ];
            b.tick();
            let (launch_position, launch_yaw, _) = b.airfield.previous_launch(2).unwrap();
            assert_eq!(launch_position, mount);
            let released = b.shots().iter().any(|s| s.from == 2);
            assert_eq!(b.aircraft_sight().len(), usize::from(released));
            if let Some(sample) = b.aircraft_sight().first() {
                assert_eq!(
                    sample.origin,
                    [
                        (mount[0] + CELL / 2).div_euclid(CELL),
                        (mount[1] + CELL / 2).div_euclid(CELL),
                        mount[2],
                    ]
                );
            }
            let height = b.air_height(2);
            top = top.max(height);
            if age <= 2 {
                assert_eq!(height, age * CLIMB);
                assert_eq!(b.aircraft_offset_256(2), Some((0, 0)));
            }
            if let Some(shot) = b.shots().iter().find(|s| s.from == 2) {
                launches += 1;
                assert_eq!(age, fire_age);
                assert_eq!(shot.effect.source_air_height, height);
                assert_eq!(b.body_yaw32(2), Some(shot.hull_yaw32));
                assert_eq!(shot.hull_yaw32, yaw, "body, seed {seed}");
                assert_eq!(launch_yaw, weapon_yaw, "mount, seed {seed}");
                let craft = b.units[b.index_of(2).unwrap()];
                let (dx, dy) = b.aircraft_offset_256(2).unwrap();
                let dx = (craft.x - 9) * CELL + i32::from(dx);
                let dy = (craft.y - 10) * CELL + i32::from(dy);
                assert_eq!((dx, dy), position, "position, seed {seed}");
                assert_eq!(b.aircraft_ammo(2), Some((0, 1)));
            }
            assert_eq!(b.script_team_ready(&[2]), launches == 0);
            if launches > 0 && !b.aircraft_airborne(2) {
                assert!(
                    age.abs_diff(arrival) <= 1,
                    "seed {seed} docked at age {age}"
                );
                landed = true;
                break;
            }
        }
        assert_eq!((launches, top, landed), (1, 1500, true));
        let craft = b.units[b.index_of(2).unwrap()];
        assert_eq!((craft.x, craft.y, b.air_height(2)), (9, 10, 0));
        assert_eq!(b.aircraft_offset_256(2), Some((0, 0)));
        assert_eq!(b.units[b.index_of(3).unwrap()].hp, 250);
        for _ in 0..5 {
            b.tick();
            assert_eq!(b.aircraft_ammo(2), Some((0, 1)));
        }
        b.tick();
        assert_eq!(b.aircraft_ammo(2), Some((1, 1)));
        let i = b.index_of(2).unwrap();
        let previous = b.agents[i].air_membership.entered;
        b.attack(&[2], 3);
        b.tick();
        assert!(b.aircraft_airborne(2));
        let departure = b.agents[i].air_membership.entered;
        assert!(departure > previous);
        assert_eq!(departure, b.tick);
        b.tick();
        assert_eq!(b.agents[i].air_membership.entered, departure);
    }
}

#[test]
fn creation_free_pose_and_reserved_pad_use_their_own_heading_units() {
    let mut b = battle(6);
    let rule = b.airfield.aircraft.remove(&2).unwrap().rule;
    b.set_aircraft_pose_dir(5);
    assert!(b.configure_fixed_wing(2, rule, Some(&[7])));
    assert_eq!(b.airframe_yaw32(2), Some(11_520 - 5 * 45));
    let mut f = b.airfield.aircraft[&2].state;
    f.leg = Leg::Egress { remaining: 3 };
    f.approach = Some((9 * CELL, 10 * CELL));
    let position = (9 * CELL, 10 * CELL);
    let still = FixedWingProfile {
        turn_step32: 0,
        ..rule
    };
    b.turn_airframe(&mut f, position, None, &still);
    assert_eq!(f.mount.raw(), 5 << 13);
    b.seed_airport_heading(1, 64);
    f.leg = Leg::Returning;
    f.home = Some(b.airfield.airports[&1].slots[0].berth);
    b.turn_airframe(&mut f, position, None, &still);
    assert_eq!(f.mount.raw(), 64 << 8);
}

#[test]
fn descent_follows_the_existing_entry_clock() {
    // Arrival in different parts of the poll interval must not reset it.
    for (first_descent, centering) in [(8, 11), (9, 14), (10, 14), (11, 14)] {
        let mut f = Flight {
            leg: Leg::Returning,
            enter_check: 2,
            ..Flight::default()
        };
        for tick in 1..centering {
            if f.leg == Leg::Returning {
                f.poll_entry(tick, tick >= first_descent);
            }
            assert!(!matches!(f.leg, Leg::Landing { center_at } if tick >= center_at));
        }
        assert_eq!(
            f.leg,
            Leg::Landing {
                center_at: centering
            }
        );
    }
}

#[test]
fn service_departure_does_not_eject_a_parked_fighter_on_a_shared_pad() {
    let mut b = battle(6);
    b.set_economy(100);
    b.configure_building_guard(1, false, true, 3);
    b.abilities.rows[0].dock.bind(true, true, 14, 8, 150, true);
    b.configure_driveway(1, Some(1), None, 71);
    b.units[1].hp = 128;
    b.airfield.aircraft.get_mut(&2).unwrap().state.ammo = 0;
    assert!(!b.can_enter(&[2], 1, crate::battle::BuildingUse::Service));
    for _ in 0..100 {
        b.tick();
        assert_eq!(b.air_height(2), 0);
        assert_eq!(b.entry_destination(2), None);
        assert!(b.facility_cues().is_empty());
    }
    assert_eq!(b.aircraft_ammo(2), Some((1, 1)));
    assert_eq!((b.units[1].x, b.units[1].y), (9, 10));
    assert_eq!(b.credits(), 100);
}

fn landed_fighter(repair: bool, hp: i32, credits: u32) -> Battle {
    let mut b = battle(6);
    b.seed_scenario(166);
    b.set_economy(credits);
    b.configure_building_guard(1, false, repair, 14);
    b.abilities.rows[0]
        .dock
        .bind(repair, true, 14, 8, 150, true);
    b.configure_driveway(1, Some(1), None, 71);
    b.abilities.rows[1].veteran.cost = 1200;
    b.units[1].hp = hp;
    b.attack(&[2], 3);
    for _ in 0..320 {
        b.tick();
        if !b.aircraft_airborne(2) && b.aircraft_ammo(2) == Some((0, 1)) {
            assert_eq!((b.units[1].hp, b.credits()), (hp, credits));
            return b;
        }
    }
    panic!("fighter did not land after its firing pass");
}

#[test]
fn landing_at_a_repair_pad_bills_each_step_and_queues_a_flight_exit() {
    let mut b = landed_fighter(true, 128, 100);
    let mut payments = vec![];
    for age in 1..=105 {
        let before = b.credits();
        b.tick();
        assert_eq!(b.air_height(2), 0);
        assert_eq!(b.aircraft_ammo(2), Some((0, 1)));
        if before != b.credits() {
            payments.push((age, b.units[1].hp, b.credits()));
        }
    }
    assert_eq!(payments, [(5, 136, 91), (90, 144, 82), (105, 150, 73)]);
    assert_eq!(b.agents[1].order, Order::Move { x: 8, y: 12 });
    assert_eq!(b.entry_destination(2), None);
    b.tick();
    assert_eq!(b.air_height(2), CLIMB);
    assert_eq!(b.credits(), 73);
}

#[test]
fn repair_pad_debits_the_aircraft_house_and_stops_when_funds_run_out() {
    let mut b = landed_fighter(true, 128, 100);
    b.set_campaign(true);
    b.configure_mission_houses(Some(10), []);
    b.assign_mission_house(1, 20);
    b.assign_mission_house(2, 20);
    let mut available = 9;
    for _ in 0..105 {
        b.tick_with_accounts(&|_, _, _| true, |_| {
            |account, cost| {
                assert_eq!(account, crate::battle::RepairAccount::CampaignHouse(20));
                if available < cost {
                    return false;
                }
                available -= cost;
                true
            }
        });
    }
    assert_eq!((b.units[1].hp, b.credits(), available), (136, 100, 0));
    assert_eq!(b.air_height(2), 0);
}

#[test]
fn a_reload_only_pad_fills_the_magazine_then_repairs_without_launching() {
    let mut b = landed_fighter(false, 128, 100);
    let craft = b.airfield.aircraft.get_mut(&2).unwrap();
    craft.rule.ammo = 2;
    let mut payments = vec![];
    for age in 1..=60 {
        let before = b.credits();
        b.tick();
        assert_eq!(b.aircraft_ammo(2), Some(((age / 6).min(2), 2)));
        assert_eq!(b.air_height(2), 0);
        assert!(b.facility_cues().is_empty());
        assert!(b.airfield_slot_reserved(1, 0));
        if before != b.credits() {
            payments.push((age, b.units[1].hp, b.credits()));
        }
    }
    assert_eq!(payments, [(19, 136, 91), (25, 144, 82), (31, 150, 73)]);
    assert_eq!(b.airfield.aircraft[&2].state.service, PadService::Idle);
}

#[test]
fn a_damaged_fighter_returning_with_full_ammo_still_waits_for_the_reload_cycle() {
    let mut b = battle(6);
    b.set_economy(100);
    b.abilities.rows[0].dock.bind(false, true, 14, 8, 150, true);
    b.abilities.rows[1].veteran.cost = 1200;
    b.units[1].hp = 128;
    assert_eq!(b.order_move(&[2], 19, 12, false), 1);
    assert!(fly_home(&mut b).is_empty());
    for _ in 0..12 {
        b.tick();
        assert_eq!(b.aircraft_ammo(2), Some((1, 1)));
        assert_eq!((b.units[1].hp, b.credits()), (128, 100));
    }
    b.tick();
    assert_eq!((b.units[1].hp, b.credits()), (136, 91));
}

#[test]
fn airfield_repairs_charge_the_current_house_only_on_funded_reload_visits() {
    let mut b = landed_fighter(false, 128, 100);
    b.set_campaign(true);
    b.configure_mission_houses(Some(10), []);
    for id in [1, 2] {
        b.assign_mission_house(id, 20);
    }
    let mut balance = 8;
    let mut charges = vec![];
    for age in 1..=27 {
        if age == 14 {
            balance += 1;
        }
        if age == 20 {
            for id in [1, 2] {
                b.assign_mission_house(id, 10);
            }
        }
        b.tick_with_accounts(&|_, _, _| true, |_| {
            |account, cost| {
                assert_eq!(account, crate::battle::RepairAccount::CampaignHouse(20));
                charges.push((age, cost));
                if balance < cost {
                    return false;
                }
                balance -= cost;
                true
            }
        });
        let expected = match age {
            ..19 => (128, 100),
            19..25 => (136, 100),
            _ => (144, 91),
        };
        assert_eq!((b.units[1].hp, b.credits()), expected);
    }
    assert_eq!(charges, [(13, 9), (19, 9)]);
    assert_eq!(balance, 0);
}

#[test]
fn airfield_repairs_require_a_live_contact_at_the_time_of_payment() {
    for launch in [false, true] {
        let mut b = landed_fighter(false, 128, 100);
        for _ in 0..12 {
            b.tick();
        }
        if launch {
            b.attack(&[2], 3);
        } else {
            b.set_campaign(true);
            b.configure_mission_houses(Some(10), []);
            b.assign_mission_house(1, 20);
            b.assign_mission_house(2, 10);
        }
        for _ in 0..10 {
            b.tick();
            assert_eq!((b.units[1].hp, b.credits()), (128, 100));
            assert_eq!(b.airfield.aircraft[&2].state.service, PadService::Idle);
            assert!(!b.airfield_slot_reserved(1, 0));
        }
    }
}

#[test]
fn a_placed_aircraft_can_reload_but_cannot_buy_repairs_without_a_contact() {
    let mut b = battle(6);
    b.set_economy(100);
    b.abilities.rows[0].dock.bind(false, true, 14, 8, 150, true);
    b.units[1].hp = 128;
    b.airfield.aircraft.get_mut(&2).unwrap().state.ammo = 0;
    for _ in 0..30 {
        b.tick();
    }
    assert!(!b.airfield_slot_reserved(1, 0));
    assert_eq!(b.aircraft_ammo(2), Some((1, 1)));
    assert_eq!((b.units[1].hp, b.credits()), (128, 100));
}

#[test]
fn healthy_return_uses_an_available_exit_without_a_charge() {
    let mut b = landed_fighter(true, 150, 100);
    b.playable = vec![true; b.cell_count()];
    let first = b.cell_index(8, 12).unwrap();
    b.playable[first] = false;
    for _ in 0..5 {
        b.tick();
        assert_eq!(b.air_height(2), 0);
        assert!(b.facility_cues().is_empty());
    }
    assert_eq!(b.agents[1].order, Order::Move { x: 9, y: 12 });
    b.tick();
    assert_eq!(b.air_height(2), CLIMB);
    assert_eq!(b.credits(), 100);
}

#[test]
fn aircraft_repair_waits_for_funds_and_cancels_on_loss_of_the_pad() {
    let mut b = landed_fighter(true, 128, 8);
    for _ in 0..75 {
        b.tick();
        assert_eq!((b.units[1].hp, b.credits(), b.air_height(2)), (128, 8, 0));
    }
    b.grant(10);
    b.tick();
    assert_eq!((b.units[1].hp, b.credits()), (136, 9));
    b.units[0].side = SIDE_ENEMY;
    for _ in 0..90 {
        b.tick();
    }
    assert_eq!((b.units[1].hp, b.credits()), (136, 9));
    assert_eq!(b.airfield.aircraft[&2].state.service, PadService::Idle);
}

#[test]
fn parked_fighters_wait_for_a_friendly_service_visit() {
    let mut b = battle(6);
    b.configure_building_guard(1, false, false, 3);
    b.airfield.aircraft.get_mut(&2).unwrap().state.ammo = 0;
    let depot = b.index_of(1).unwrap();
    b.agents[depot].scan.visit = 9;
    for _ in 1..=8 {
        b.tick();
        assert_eq!(b.airfield.aircraft[&2].state.service, PadService::Idle);
    }
    b.tick();
    assert_eq!(b.airfield.aircraft[&2].state.service, PadService::Reload(0));
    for _ in 0..6 {
        b.tick();
    }
    assert_eq!(b.aircraft_ammo(2), Some((1, 1)));
    let pad = b.index_of(1).unwrap();
    b.units[pad].side = SIDE_ENEMY;
    b.airfield.aircraft.get_mut(&2).unwrap().state.ammo = 0;
    for _ in 0..24 {
        b.tick();
        assert_eq!(b.aircraft_ammo(2), Some((0, 1)));
        assert_eq!(b.airfield.aircraft[&2].state.service, PadService::Idle);
    }
}

#[test]
fn landing_uses_the_reserved_pad_and_the_next_sortie_keeps_that_facing() {
    for (pad, parked) in [(0, 0), (64, 8640), (79, 8640), (80, 7200), (250, 0)] {
        let mut b = battle(6);
        b.seed_scenario(166);
        b.seed_airport_heading(1, pad);
        b.attack(&[2], 3);
        let mut descent = false;
        let mut previous = 0;
        let mut aimed = false;
        for _ in 0..320 {
            b.tick();
            let z = b.air_height(2);
            if z < previous && z > 0 {
                descent = true;
                if z < 400 {
                    assert_eq!(b.airframe_yaw32(2), Some(parked));
                }
            }
            if z == 1500 && b.airframe_yaw32(2) != b.body_yaw32(2) {
                let f = b.airfield.aircraft[&2].state;
                if f.leg == Leg::Returning {
                    aimed = true;
                }
            }
            if descent && !b.aircraft_airborne(2) {
                break;
            }
            previous = z;
        }
        assert!(aimed && descent);
        assert_eq!(b.air_height(2), 0);
        for _ in 0..10 {
            b.tick();
            assert_eq!(b.airframe_yaw32(2), Some(parked));
        }
        b.attack(&[2], 3);
        b.tick();
        assert_eq!(b.air_height(2), CLIMB);
        assert_eq!(b.body_yaw32(2), Some(parked));
    }
}

#[test]
fn a_new_approach_is_steered_on_the_next_step() {
    let mut b = battle(8);
    b.seed_scenario(1340);
    b.attack(&[2], 3);
    for _ in 0..49 {
        b.tick();
    }
    let shot = b.shots().iter().find(|s| s.from == 2).unwrap();
    let unit = b.units[b.index_of(2).unwrap()];
    let (dx, dy) = b.aircraft_offset_256(2).unwrap();
    assert_eq!((unit.x - 9) * CELL + i32::from(dx), 1406);
    assert_eq!((unit.y - 10) * CELL + i32::from(dy), 143);
    assert_eq!(shot.hull_yaw32, 6957);
    assert_eq!(b.airfield.previous_launch(2).unwrap().1, 6404);
}

#[test]
fn approach_distance_is_quantized_before_the_speed_change() {
    assert_eq!(separation(0, 0), 0);
    assert_eq!(separation(-315, 1), 314);
    assert_eq!(separation(256, 0), 256);
    assert_eq!(separation(i32::MIN, i32::MIN), i32::MAX);
}

#[test]
fn attack_ring_is_seeded_and_rejects_cells_beyond_the_map() {
    let mut b = battle(6);
    let target = (15 * CELL, 10 * CELL);
    let from = (9 * CELL, 10 * CELL);
    for (seed, y) in [(2, 10), (166, 12)] {
        b.seed_scenario(seed);
        assert_eq!(b.firing_cell(target, from, 6 * CELL), (10 * CELL, y * CELL));
        let before = b.scenario_rng.clone();
        assert_eq!(b.firing_cell(target, from, CELL), target);
        assert_eq!(b.scenario_rng, before);
        let (x, y) = b.firing_cell((CELL, CELL), (0, 0), 6 * CELL);
        assert!(b.in_bounds(x / CELL, y / CELL));
    }
}

#[test]
fn missing_pad_never_rearms_or_teleports_a_spent_fighter() {
    let mut b = battle(6);
    b.attack(&[2], 3);
    for _ in 0..20 {
        b.tick();
    }
    assert_eq!(b.aircraft_ammo(2), Some((0, 1)));
    b.units[0].hp = 0;
    for _ in 0..260 {
        b.tick();
        assert!(b.aircraft_airborne(2));
        assert!(b.locomotion_active(2));
        assert_eq!(b.aircraft_ammo(2), Some((0, 1)));
        assert!(b.shots().is_empty());
    }
}

#[test]
fn pad_offsets_use_foundation_center_and_ordered_fallback() {
    let slot = |x, y| Some(AirfieldSlot { x, y, z: 0 });
    assert_eq!(AirfieldSlot::offset(3, 2, 0, slot(0, -128)), (256, 0));
    assert_eq!(AirfieldSlot::offset(3, 2, 1, slot(0, 128)), (256, 256));
    assert_eq!(AirfieldSlot::offset(3, 2, 2, slot(256, -128)), (512, 0));
    assert_eq!(AirfieldSlot::offset(3, 2, 3, slot(256, 128)), (512, 256));
    assert_eq!(AirfieldSlot::offset(3, 2, 3, None), (0, 256));
}

#[test]
fn airport_transfer_includes_only_parked_contacts() {
    let mut b = battle(6);
    b.set_campaign(true);
    b.tick();
    assert_eq!(b.scenario_transfer(&[1, 1], SIDE_ENEMY), [1, 2]);
    assert_eq!(b.units[b.index_of(2).unwrap()].side, SIDE_ENEMY);

    let mut b = battle(6);
    b.set_campaign(true);
    b.tick();
    b.attack(&[2], 3);
    b.tick();
    assert_eq!(b.scenario_transfer(&[1], SIDE_ENEMY), [1]);
    assert_eq!(b.units[b.index_of(2).unwrap()].side, SIDE_PLAYER);

    let mut b = battle(6);
    b.set_campaign(true);
    b.tick();
    b.assign_mission_house(1, 4);
    b.assign_mission_house(2, 6);
    assert_eq!(b.scenario_transfer(&[1], SIDE_ENEMY), [1]);
}

/// The player's order to fire at a cell.
fn bomb(b: &mut Battle, (x, y): (i32, i32)) -> u32 {
    let spec = OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x, y });
    b.issue_player_orders(&[2], spec)
}

fn track(b: &Battle) -> (i32, i32, Option<(i16, i16)>, u32) {
    let craft = b.units[b.index_of(2).unwrap()];
    (craft.x, craft.y, b.aircraft_offset_256(2), b.air_height(2))
}

/// Run until the fighter is on its pad. Returns the target of each shot.
fn fly_home(b: &mut Battle) -> Vec<(u32, i32, i32)> {
    let mut hits = Vec::new();
    for _ in 0..600 {
        b.tick();
        let shots = b.shots().iter().filter(|s| s.from == 2);
        hits.extend(shots.map(|s| (s.to, s.tx, s.ty)));
        if !b.aircraft_airborne(2) {
            assert_eq!(track(b), (9, 10, Some((0, 0)), 0));
            return hits;
        }
    }
    panic!("the fighter did not land");
}

#[test]
fn an_attack_on_a_cell_flies_like_an_attack_on_an_object() {
    for seed in [166, 56] {
        let mut twins = [battle(6), battle(6)];
        for b in &mut twins {
            b.seed_scenario(seed);
            for _ in 0..40 {
                b.tick();
            }
        }
        let [object, cell] = &mut twins;
        object.attack(&[2], 3);
        assert_eq!(bomb(cell, (15, 10)), 1);
        let mut released = false;
        for _ in 0..60 {
            object.tick();
            cell.tick();
            assert_eq!(track(object), track(cell), "seed {seed}");
            let fired = |b: &Battle| b.shots().iter().any(|s| s.from == 2);
            assert_eq!(fired(object), fired(cell), "seed {seed}");
            if fired(cell) {
                released = true;
                break;
            }
        }
        assert!(released);
        // The shot keeps the cell. It does not lock on to the unit there.
        let shot = cell.shots().iter().find(|s| s.from == 2).unwrap();
        assert_eq!((shot.to, shot.tx, shot.ty), (0, 15, 10));
        assert_eq!(cell.aircraft_ammo(2), Some((0, 1)));
        assert!(fly_home(cell).is_empty());
        assert_eq!(cell.player_order_target(2), None);
        // New ammunition does not start the attack again.
        for _ in 0..60 {
            cell.tick();
            assert!(!cell.aircraft_airborne(2));
        }
        assert_eq!(cell.aircraft_ammo(2), Some((1, 1)));
        // The next order starts a new sortie.
        assert_eq!(bomb(cell, (15, 10)), 1);
        cell.tick();
        assert!(cell.aircraft_airborne(2));
        assert_eq!(fly_home(cell), [(0, 15, 10)]);
    }
}

#[test]
fn a_stop_cancels_an_attack_on_a_cell() {
    let mut b = battle(6);
    b.seed_scenario(166);
    b.tick();
    assert_eq!(bomb(&mut b, (15, 10)), 1);
    b.order_stop(&[2]);
    for _ in 0..40 {
        b.tick();
        assert!(!b.aircraft_airborne(2));
    }

    assert_eq!(bomb(&mut b, (15, 10)), 1);
    for _ in 0..8 {
        b.tick();
    }
    assert!(b.aircraft_airborne(2));
    assert!(b.airfield.aircraft[&2].state.engaged());
    b.order_stop(&[2]);
    b.tick();
    let f = &b.airfield.aircraft[&2].state;
    assert!(f.leg.unordered() && !f.engaged());
    assert!(fly_home(&mut b).is_empty());
    assert_eq!(b.aircraft_ammo(2), Some((1, 1)));
}

#[test]
fn a_new_cell_replaces_the_target_in_flight() {
    let mut b = battle(6);
    b.seed_scenario(166);
    b.tick();
    assert_eq!(bomb(&mut b, (15, 10)), 1);
    for _ in 0..8 {
        b.tick();
    }
    assert_eq!(bomb(&mut b, (15, 15)), 1);
    assert_eq!(
        b.player_order_target(2),
        Some(OrderTarget::AttackGround { x: 15, y: 15 })
    );
    assert_eq!(fly_home(&mut b), [(0, 15, 15)]);
}

#[test]
fn an_attack_on_a_cell_waits_for_ammunition_on_the_pad() {
    let mut b = battle(6);
    b.seed_scenario(166);
    b.tick();
    b.airfield.aircraft.get_mut(&2).unwrap().state.ammo = 0;
    assert_eq!(bomb(&mut b, (15, 10)), 1);
    let mut waited = 0;
    while !b.aircraft_airborne(2) {
        assert!(waited < 60);
        waited += 1;
        b.tick();
    }
    assert!(waited > 1);
    assert_eq!(b.aircraft_ammo(2), Some((1, 1)));
    assert_eq!(fly_home(&mut b), [(0, 15, 10)]);
}

#[test]
fn an_attack_on_a_tree_ends_when_the_tree_is_gone() {
    use crate::combat::debris::Blast;
    use crate::map::terrain::{Grid, TerrainObject};

    for fell in [false, true] {
        let mut b = battle(6);
        let mut grid = Grid::default();
        grid.resize(32, 24);
        assert!(grid.place_object(TerrainObject {
            x: 15,
            y: 14,
            width: 1,
            height: 1,
            mask: 4,
            hp: 40,
            armor: 6,
            immune: false,
            legal_target: false,
        }));
        assert!(b.bind_terrain(grid));
        b.seed_scenario(166);
        b.tick();
        assert_eq!(bomb(&mut b, (15, 14)), 1);
        for _ in 0..8 {
            b.tick();
        }
        assert!(b.aircraft_airborne(2));
        if fell {
            let blast = Blast {
                damage: 400,
                verses: [1000; 11],
                spread_256: 128,
                edge_1000: 1000,
                wood: true,
                ..Blast::default()
            };
            b.detonate_power(0, 1, (15, 14), blast, Default::default());
            assert!(!b.has_scenery(15, 14));
        }
        let hits = fly_home(&mut b);
        assert_eq!(hits.len(), usize::from(!fell));
        assert!(hits.iter().all(|&hit| hit == (0, 15, 14)));
        assert_eq!(b.player_order_target(2), None);
    }
}

#[test]
fn only_a_registered_aircraft_without_a_route_takes_a_cell() {
    let mut b = battle(6);
    assert!(b.ground_attack_reach(&[2], 15, 10).is_some());
    b.airfield.aircraft.get_mut(&2).unwrap().state.strike = true;
    assert_eq!(b.ground_attack_reach(&[2], 15, 10), None);
    let f = &mut b.airfield.aircraft.get_mut(&2).unwrap().state;
    f.strike = false;
    f.leg = Leg::Airlift(AirliftStage::Inbound);
    assert_eq!(b.ground_attack_reach(&[2], 15, 10), None);
    assert_eq!(bomb(&mut b, (15, 10)), 0);
    b.airfield.aircraft.remove(&2);
    assert_eq!(b.ground_attack_reach(&[2], 15, 10), None);
}

#[test]
fn airfield_loss_distinguishes_factory_delivery_from_scenario_placement() {
    use crate::battle::CampaignEvent;
    for produced in [false, true] {
        let mut b = battle(6);
        b.set_campaign(true);
        let profile = b.airfield.aircraft.remove(&2).unwrap().rule;
        if produced {
            b.dock_new_aircraft(2, 1);
        }
        assert!(b.configure_fixed_wing(2, profile, Some(&[7])));
        b.tick();
        // A fresh binding of the same pad must leave an active link intact.
        b.configure_airfield(
            1,
            7,
            true,
            &[Some(AirfieldSlot {
                x: 0,
                y: -128,
                z: 0,
            })],
        );
        assert_eq!(b.airfield_slot_reserved(1, 0), produced);
        let tick = b.tick_count();
        b.scenario_destroy(&[1]);
        assert_eq!(b.tick_count(), tick);
        assert_eq!(b.index_of(2).is_none(), produced);
        assert_eq!(
            b.campaign_events()
                .iter()
                .filter(|e| matches!(e, CampaignEvent::Destroyed { id: 2, attacker: 0 }))
                .count(),
            usize::from(produced)
        );
    }
}

#[test]
fn destruction_hits_inbound_and_serviced_aircraft_but_not_an_active_sortie() {
    for wanted in [Leg::Outbound, Leg::Returning, Leg::Parked] {
        let mut b = battle(6);
        b.dock_new_aircraft(2, 1);
        assert_eq!(b.order_move(&[2], 19, 12, false), 1);
        for _ in 0..320 {
            b.tick();
            if b.airfield.aircraft[&2].state.leg == wanted {
                break;
            }
        }
        assert_eq!(b.airfield.aircraft[&2].state.leg, wanted);
        if wanted == Leg::Returning {
            assert_ne!((b.units[1].x, b.units[1].y), (9, 10));
        }
        assert_eq!(b.airfield_slot_reserved(1, 0), wanted != Leg::Outbound);
        assert!(b.power_destroy(1, 0));
        assert_eq!(b.units[1].hp == 0, wanted != Leg::Outbound);
    }
}

#[test]
fn sale_clears_the_pad_once_then_the_fighter_diverts_or_falls() {
    for spare in [false, true] {
        let mut b = landed_fighter(false, 128, 100);
        b.set_campaign(true);
        b.agents[1].naval.crashable = true;
        if spare {
            assert!(b.reinforce_exact(
                Unit {
                    id: 4,
                    x: 17,
                    y: 16,
                    ..b.units[0]
                },
                crate::battle::MOBILITY_LAND
            ));
            b.configure_airfield(4, 7, true, &[None]);
        }
        assert!(b.begin_buildup(1, 50));
        let rng = b.scenario_rng.clone();
        b.evacuate_airfield(1);
        assert!(!b.airfield_slot_reserved(1, 0));
        assert_eq!(b.scenario_rng, rng);
        b.tick();
        assert!(b.air_height(2) > 0);
        assert_eq!(b.scenario_sell(&[1]), [1]);
        assert_eq!(b.scenario_rng, rng);
        for _ in 0..450 {
            b.tick();
            if b.index_of(2).is_none() || !b.aircraft_airborne(2) {
                break;
            }
        }
        assert_eq!(b.index_of(2).is_some(), spare);
        if spare {
            assert_eq!(b.air_height(2), 0);
            assert!(b.airfield_slot_reserved(4, 0));
        }
    }
}

#[test]
fn a_sale_leaves_an_uncontacted_guard_alone() {
    let mut b = battle(6);
    b.set_campaign(true);
    b.tick();
    let rng = b.scenario_rng.clone();
    assert_eq!(b.scenario_sell(&[1]), [1]);
    assert_eq!(b.scenario_rng, rng);
    b.tick();
    assert_eq!(b.air_height(2), 0);
    assert!(b.order_idle(2));
}

#[test]
fn airfield_link_is_synchronized_and_ends_on_a_new_move() {
    let mut b = battle(6);
    b.tick();
    let unlinked = b.sync_stamp();
    b.dock_new_aircraft(2, 1);
    assert_ne!(unlinked, b.sync_stamp());
    assert_eq!(b.order_move(&[2], 19, 12, false), 1);
    for _ in 0..250 {
        b.tick();
        if b.airfield_slot_reserved(1, 0) {
            break;
        }
    }
    assert!(b.airfield_slot_reserved(1, 0));
    assert!(b.aircraft_airborne(2));
    assert_eq!(b.order_move(&[2], 5, 16, false), 1);
    b.tick();
    assert!(!b.airfield_slot_reserved(1, 0));
    assert!(b.power_destroy(1, 0));
    assert_eq!(b.units[1].hp, 150);
}

#[test]
fn a_parked_fighter_changes_owners_without_losing_its_link() {
    let mut b = battle(6);
    b.set_campaign(true);
    b.dock_new_aircraft(2, 1);
    b.tick();
    assert_eq!(b.scenario_transfer(&[1], SIDE_ENEMY), [1, 2]);
    assert_eq!(b.units[1].side, SIDE_ENEMY);
    assert!(b.airfield_slot_reserved(1, 0));
    assert!(b.power_destroy(1, 0));
    assert_eq!(b.units[1].hp, 0);
}

#[test]
fn only_completed_airports_of_the_fighters_house_can_accept_returns() {
    let mut b = battle(6);
    b.set_campaign(true);
    b.configure_mission_houses(Some(3), [(3, 4), (4, 3)]);
    b.assign_mission_house(1, 4);
    b.assign_mission_house(2, 3);
    let home = b.airfield.airports[&1].slots[0].berth;
    assert!(!b.valid_berth(1, home));
    assert_eq!(b.available_berth(1, home.x, home.y, None), None);
    b.assign_mission_house(1, 3);
    assert!(b.begin_buildup_for(1, 2));
    b.tick();
    assert!(!b.valid_berth(1, home));
    assert_eq!(b.available_berth(1, home.x, home.y, None), None);
    b.tick();
    assert!(b.valid_berth(1, home));
    assert_eq!(b.available_berth(1, home.x, home.y, None), Some(home));
    assert!(!b.airfield_slot_reserved(1, 0));
}
