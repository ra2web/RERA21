use super::*;
use crate::battle::{FacilityCue, Quarters, Unit, default_hp};
use alloc::vec;

mod depot_owners;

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

fn open(w: i32, h: i32) -> alloc::vec::Vec<bool> {
    vec![false; (w * h) as usize]
}

fn service_fixture() -> Battle {
    service_with_partner(KIND_INFANTRY)
}

fn service_with_partner(partner_kind: u8) -> Battle {
    let mut b = Battle::new(
        14,
        9,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 3, 2),
            u(2, SIDE_PLAYER, KIND_TANK, 8, 3),
            u(3, SIDE_PLAYER, partner_kind, 8, 5),
            u(4, SIDE_ENEMY, KIND_BASE, 11, 5),
        ],
        open(14, 9),
    );
    assert!(b.reserve_structure(1, 3, 3));
    b.enable_production(false);
    b.set_economy(0);
    b.abilities.rows[0].dock.bind(true, false, 14, 8, 150, true);
    b.abilities.rows[1].veteran.cost = 700;
    b.configure_driveway(1, Some(1), None, 0);
    b.units[1].hp -= 13;
    b.ensure_occupancy();
    b
}

#[test]
fn service_rows_allow_only_vehicles_and_restore_the_building_mark() {
    let mut b = service_fixture();
    assert!(b.can_enter(&[2], 1, BuildingUse::Service));
    assert!(!b.can_enter(&[3], 1, BuildingUse::Service));
    assert_eq!(b.facility_entrants(&[3, 2], 1), Some(vec![2]));
    assert!(!b.passable_for(3, 3, 2));
    assert!(b.passable_for(4, 3, 2));
    assert!(!b.passable_for(4, 3, 3));
    b.configure_driveway(1, Some(2), None, 0);
    assert!(!b.passable_for(4, 3, 2));
    assert!(b.passable_for(5, 3, 2));
    b.configure_driveway(1, Some(1), None, 0);
    assert!(b.enter(&[2], 1, BuildingUse::Service));
    let mut announced = 0;
    for _ in 0..80 {
        b.tick();
    }
    let tank = b.units[b.index_of(2).unwrap()];
    assert_eq!((tank.x, tank.y), (4, 3));
    assert_eq!(tank.hp, default_hp(KIND_TANK) - 13);
    assert_eq!(b.cargo_count(1), 0);
    assert_eq!(b.entry_destination(2), Some(1));
    assert!(
        b.facility_cues().is_empty(),
        "an unpaid visit is not announced"
    );
    b.set_economy(100);
    for _ in 0..90 {
        let before = b.units[1].hp;
        b.tick();
        if b.facility_cues().is_empty() {
            continue;
        }
        let [
            FacilityCue::Serviced {
                tick,
                building: 1,
                side: SIDE_PLAYER,
                finished,
                ..
            },
        ] = *b.facility_cues()
        else {
            panic!("{:?}", b.facility_cues())
        };
        // Both fall on a step that added health, the first and the last.
        assert_eq!(tick, b.tick_count());
        assert_eq!(finished, before != default_hp(KIND_TANK) - 13);
        assert!(before < b.units[1].hp);
        assert_eq!(b.units[1].hp == default_hp(KIND_TANK), finished);
        announced += 1;
        b.clear_facility_cues();
    }
    assert_eq!(announced, 2);
    let tank = b.units[b.index_of(2).unwrap()];
    assert_eq!(tank.hp, default_hp(KIND_TANK));
    assert!(b.credits() < 100);
    assert_eq!(b.entry_destination(2), None);
    assert!(!b.on_shelter_footprint(1, 0));
    b.ensure_occupancy();
    assert_eq!(b.layer_mark(b.cell_index(4, 3).unwrap(), MOBILITY_LAND), 1);
}

#[test]
fn service_stops_billing_on_retarget_and_releases_the_pad() {
    let mut b = service_fixture();
    assert!(b.enter(&[2], 1, BuildingUse::Service));
    for _ in 0..80 {
        b.tick();
    }
    b.move_to(&[2], 10, 3);
    b.set_economy(100);
    for _ in 0..80 {
        b.tick();
    }
    assert_eq!(b.entry_destination(2), None);
    assert_eq!(b.credits(), 100);
    let unit = b.units[b.index_of(2).unwrap()];
    assert_eq!((unit.x, unit.y), (10, 3));
    assert_eq!(unit.hp, default_hp(KIND_TANK) - 13);
}

fn tank_bunker_fixture() -> Battle {
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 3, 1),
            u(2, SIDE_PLAYER, KIND_TANK, 2, 1),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 7, 3),
        ],
        open(8, 4),
    );
    assert!(b.configure_quarters(
        1,
        Quarters {
            bunker: true,
            ..Quarters::default()
        },
    ));
    assert!(b.configure_quarters(
        2,
        Quarters {
            bunkerable: true,
            ..Quarters::default()
        },
    ));
    assert!(b.configure_lift(1, 1, 1, 1));
    assert!(b.configure_lift(2, 0, 1, 1));
    b.configure_driveway(1, Some(0), None, 0);
    b
}

fn tank_starting_lift() -> Battle {
    let mut b = tank_bunker_fixture();
    assert!(b.can_enter(&[2], 1, BuildingUse::TankBunker));
    assert!(b.enter(&[2], 1, BuildingUse::TankBunker));
    assert!(!b.is_carried(2));
    for _ in 0..100 {
        b.tick();
        if b.vehicle_between_walls(2) {
            break;
        }
    }
    assert_eq!(b.bunker_wall_pose(1).unwrap().vehicle, 2);
    assert_eq!(b.bunker_vehicle(1), None);
    assert_eq!(b.bunker_host(2), None);
    assert!(b.unit_mobile(b.index_of(2).unwrap()));
    assert!(!b.can_exit_facility(1));
    assert_eq!(b.quarters(1).unwrap().facility_start, Some(b.tick_count()));
    b
}

#[test]
fn allied_takeover_during_lift_releases_the_pad_and_vehicle() {
    let mut b = tank_starting_lift();
    b.set_campaign(true);
    b.configure_mission_houses(Some(5), [(5, 6), (6, 5)]);
    b.assign_mission_house(1, 5);
    b.assign_mission_house(2, 5);
    b.tick();
    assert!(b.entry_pending_unit(2));
    assert!(b.vehicle_between_walls(2));

    b.assign_mission_house(1, 6);
    b.tick();
    assert!(!b.entry_pending_unit(2));
    assert!(!b.vehicle_between_walls(2));
    assert!(b.bunker_wall_pose(1).is_none());
    assert_eq!(b.quarters(1).unwrap().facility_start, None);
    assert_eq!(b.quarters(2).unwrap().facility_start, None);
    assert!(!b.can_enter(&[2], 1, BuildingUse::TankBunker));

    b.assign_mission_house(1, 5);
    assert!(b.enter(&[2], 1, BuildingUse::TankBunker));
    assert!(b.entry_pending_unit(2));
}

#[test]
fn move_during_lift_cancels_both_sides_of_the_pending_berth() {
    let mut b = tank_starting_lift();
    b.move_to(&[2], 7, 1);
    assert!(!b.vehicle_between_walls(2));
    assert_eq!(b.bunker_wall_pose(1), None);
    assert_eq!(b.quarters(1).unwrap().facility_start, None);
    for _ in 0..=TICKS_PER_SECOND {
        b.tick();
    }
    assert_eq!(b.bunker_host(2), None);
}

#[test]
fn tank_bunker_parks_a_live_vehicle_and_releases_it_after_lowering() {
    let mut b = tank_starting_lift();
    let lift = b.tick_count();
    for _ in 1..TICKS_PER_SECOND {
        b.tick();
        assert_eq!(b.bunker_host(2), None);
        assert!(b.vehicle_between_walls(2));
    }
    b.tick();
    assert_eq!(b.bunker_host(2), Some(1));
    assert!(!b.is_carried(2));
    assert!(!b.can_exit_facility(1));
    assert!(!b.unit_mobile(b.index_of(2).unwrap()));
    b.move_to(&[2], 7, 1);
    assert!(matches!(
        b.agents[b.index_of(2).unwrap()].order,
        Order::Idle
    ));
    assert!(b.tick_count() >= 4 * TICKS_PER_SECOND);
    assert_eq!(b.quarters(1).unwrap().facility_start, Some(lift));
    assert_eq!(b.bunker_vehicle(1).unwrap().vehicle, 2);
    assert!(b.exit_building(1));
    assert!(!b.exit_building(1));
    b.tick();
    assert_eq!(b.bunker_lowering(1), Some(0));
    assert_eq!(b.bunker_host(2), None);
    assert!(b.vehicle_between_walls(2));
    assert_eq!(b.departing_vehicle(1).unwrap().vehicle, 2);
    for _ in 0..TICKS_PER_SECOND {
        b.tick();
    }
    assert!(!b.vehicle_between_walls(2));
    assert!(b.departing_vehicle(1).is_none());
    assert!(b.bunker_vehicle(1).is_none());
    assert!(!b.is_carried(2));
}

#[test]
fn grinder_consumes_and_refunds_player() {
    let mut b = Battle::new(
        6,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 2, 1),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 5, 2),
        ],
        open(6, 3),
    );
    b.set_economy(1000);
    assert!(b.configure_quarters(
        1,
        Quarters {
            grinding: true,
            ..Quarters::default()
        },
    ));
    assert!(b.configure_quarters(
        2,
        Quarters {
            refund: 50,
            ..Quarters::default()
        },
    ));
    assert!(b.enter(&[2], 1, BuildingUse::Grinder));
    b.tick_entries();
    assert!(b.units().iter().any(|u| u.id == 2 && u.hp <= 0));
    assert_eq!(b.credits(), 1050);
    assert_eq!(b.quarters(1).unwrap().facility_start, Some(b.tick_count()));
    assert_eq!(
        b.building_pulses(),
        &[BuildingPulse::Recycled {
            actor: 2,
            side: SIDE_PLAYER,
            refund: 50,
            grinding: true,
        }]
    );
}

#[test]
fn recycling_consumes_only_aboard_passengers_and_emits_one_arrival() {
    let mut b = Battle::new(
        8,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
            u(3, SIDE_PLAYER, KIND_TANK, 1, 2),
            u(4, SIDE_PLAYER, KIND_BASE, 2, 2),
            u(5, SIDE_PLAYER, KIND_INFANTRY, 3, 1),
            u(6, SIDE_PLAYER, KIND_TANK, 4, 1),
            u(9, SIDE_ENEMY, KIND_INFANTRY, 7, 4),
        ],
        open(8, 5),
    );
    b.set_campaign(true);
    b.set_economy(1000);
    for (id, refund) in [(1, 100), (2, 75), (3, 500), (5, 40)] {
        assert!(b.configure_quarters(
            id,
            Quarters {
                refund,
                ..Default::default()
            }
        ));
    }
    assert!(b.configure_quarters(
        4,
        Quarters {
            grinding: true,
            ..Default::default()
        }
    ));
    assert!(b.board(&[(1, 1), (2, 1)], 3, 5, 1));
    assert!(b.board(&[(5, 1)], 6, 5, 1));
    assert!(b.enter(&[3], 4, BuildingUse::Grinder));
    assert_eq!(b.credits(), 1675);
    assert!(!b.enter(&[3], 4, BuildingUse::Grinder));
    assert_eq!(b.cargo_count(3), 0);
    assert_eq!(b.cargo_count(6), 1);
    assert!(matches!(
        b.facility_cues(),
        [crate::battle::FacilityCue::Recycled {
            tick: 0,
            building: 4,
            actor: 3,
            grinding: true,
            x: 1,
            y: 2,
            ..
        }]
    ));
    b.tick();
    assert_eq!(b.facility_cues().len(), 1);
    b.tick();
    assert!(b.facility_cues().is_empty());
    assert!(!b.units().iter().any(|u| u.id <= 3));
    assert!(b.is_carried(5));
}

#[test]
fn walking_recycle_waits_for_contact_and_cancellation_restores_occupancy() {
    use crate::battle::{LocomotorKind, UnitSpec};
    for cancel in [false, true] {
        let mut b = Battle::new(
            9,
            7,
            vec![
                u(1, SIDE_PLAYER, KIND_INFANTRY, 3, 3),
                u(2, SIDE_PLAYER, KIND_BASE, 4, 3),
                u(3, SIDE_ENEMY, KIND_BASE, 8, 6),
            ],
            open(9, 7),
        );
        b.set_campaign(true);
        b.set_economy(100);
        assert!(b.configure(
            1,
            UnitSpec {
                max_hp: 100,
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
        assert!(b.configure_locomotor(1, LocomotorKind::Foot));
        assert!(b.configure_motion(1, 100));
        assert!(b.reserve_structure(2, 2, 2));
        assert!(b.configure_quarters(
            1,
            Quarters {
                refund: 25,
                ..Default::default()
            }
        ));
        assert!(b.configure_quarters(
            2,
            Quarters {
                cloning: true,
                ..Default::default()
            }
        ));
        assert!(b.facility_kind(2).is_none());
        assert!(!b.enter(&[1], 2, BuildingUse::Grinder));
        b.set_clone_recycling(true);
        assert_eq!(b.facility_kind(2), Some(BuildingUse::Grinder));
        assert!(b.enter(&[1], 2, BuildingUse::Grinder));
        b.tick();
        assert!(b.facility_cues().is_empty());
        assert_eq!(b.credits(), 100);
        if cancel {
            b.move_to(&[1], 2, 1);
        }
        for _ in 0..80 {
            b.tick();
            if !b.facility_cues().is_empty() {
                break;
            }
        }
        assert_eq!(b.credits(), if cancel { 100 } else { 125 });
        assert_eq!(b.index_of(1).is_some(), cancel);
        assert!(b.quarters(2).unwrap().facility_start.is_none());
        if !cancel {
            assert!(matches!(
                b.facility_cues(),
                [crate::battle::FacilityCue::Recycled {
                    actor: 1,
                    grinding: false,
                    x: 4,
                    ..
                }]
            ));
        }
        assert_eq!(b.entry_destination(1), None);
        assert!(!b.spawn_cell_open(4, 3, MOBILITY_LAND));
    }
}

#[test]
fn hospital_treats_in_steps_then_exits_at_the_front_corner() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 3, 1),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 7, 3),
        ],
        open(8, 4),
    );
    assert!(b.configure_quarters(
        1,
        Quarters {
            hospital: true,
            course_ticks: 7,
            ..Quarters::default()
        },
    ));
    assert!(b.configure_lift(1, 1, 1, 1));
    let ui = b.index_of(2).unwrap();
    let max = b.unit_max_hp(ui);
    b.abilities.globals.repair.i_repair_step = 10;
    b.abilities.globals.repair.i_repair_period = 2;
    b.units[ui].hp = max - 21;
    assert!(b.enter(&[2], 1, BuildingUse::Hospital));
    b.tick_entries();
    assert!(b.is_carried(2));
    for tick in 1..12 {
        b.tick = tick;
        b.tick_entries();
        assert!(b.is_carried(2));
        let hp = b.cargo_repair_view(2).unwrap().hp;
        assert_eq!(
            hp,
            if tick < 8 {
                max - 21
            } else if tick < 10 {
                max - 11
            } else {
                max - 1
            }
        );
    }
    b.tick = 12;
    b.tick_entries();
    assert!(!b.is_carried(2));
    let ui = b.index_of(2).unwrap();
    assert_eq!(b.units[ui].hp, max);
    assert_eq!((b.units[ui].x, b.units[ui].y), (2, 2));
}

#[test]
fn hospital_walks_patients_inside_then_returns_each_id_from_the_same_door() {
    use crate::battle::{LocomotorKind, UnitSpec};
    let mut b = Battle::new(
        24,
        24,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 5, 9),
            u(2, SIDE_PLAYER, KIND_BASE, 8, 8),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 5, 10),
            u(4, SIDE_ENEMY, KIND_BASE, 23, 23),
        ],
        open(24, 24),
    );
    b.set_campaign(true);
    for id in [1, 3] {
        assert!(b.configure(
            id,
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
        assert!(b.configure_locomotor(id, LocomotorKind::Foot));
        assert!(b.configure_motion(id, 100));
        let ui = b.index_of(id).unwrap();
        b.units[ui].hp = 62;
    }
    b.seed_infantry_spots(&[(1, 0), (3, 0)]);
    assert!(b.reserve_structure(2, 6, 4));
    assert!(b.configure_quarters(
        2,
        Quarters {
            hospital: true,
            course_ticks: 71,
            ..Default::default()
        }
    ));
    b.abilities.globals.repair.i_repair_period = 1;
    b.abilities.globals.repair.i_repair_step = 20;
    assert!(b.enter(&[1, 3], 2, BuildingUse::Hospital));
    let mut seen = Vec::new();
    let mut last = None;
    for _ in 0..640 {
        b.tick();
        assert!(b.cargo_count(2) <= 1);
        if let Some(id) = last
            && !b.is_carried(id)
        {
            let ui = b.index_of(id).unwrap();
            let unit = b.units[ui];
            assert_eq!((unit.x, unit.y, unit.hp), (7, 12, 125));
            assert!(b.agents[ui].move_cooldown > 0);
            seen.push(id);
            last = None;
        }
        if last.is_none() {
            last = [1, 3].into_iter().find(|&id| b.is_carried(id));
            if let Some(id) = last {
                let patient = b.passengers().find(|(_, u)| u.id == id).unwrap().1;
                assert!((8..14).contains(&patient.x) && (8..12).contains(&patient.y));
                assert!(patient.x == 8 || patient.x == 13 || patient.y == 8 || patient.y == 11);
            }
        }
        if seen.len() == 2 {
            break;
        }
    }
    assert_eq!(seen, [1, 3]);
    assert_eq!(b.cargo_count(2), 0);
    assert!(!b.spawn_cell_open(11, 10, MOBILITY_LAND));
}

#[test]
fn building_death_clears_pending_approach() {
    let mut b = Battle::new(
        10,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 6, 1),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 9, 3),
        ],
        open(10, 4),
    );
    assert!(b.configure_quarters(
        1,
        Quarters {
            grinding: true,
            ..Quarters::default()
        },
    ));
    assert!(b.configure_quarters(
        2,
        Quarters {
            refund: 10,
            ..Quarters::default()
        },
    ));
    assert!(b.enter(&[2], 1, BuildingUse::Grinder));
    assert!(!b.entries.pending.is_empty());
    let bi = b.index_of(1).unwrap();
    b.units[bi].hp = 0;
    b.clear_entries_for_building(1);
    b.cull_dead();
    assert!(b.entries.pending.is_empty());
    assert!(b.units().iter().any(|u| u.id == 2 && u.hp > 0));
}

/// Distant approach must survive tick validation (own pending seat is not a cancel).
#[test]
fn remote_enter_keeps_pending_through_ticks() {
    let mut b = Battle::new(
        12,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 9, 1),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 11, 3),
        ],
        open(12, 4),
    );
    assert!(b.configure_quarters(
        1,
        Quarters {
            grinding: true,
            ..Quarters::default()
        },
    ));
    assert!(b.configure_quarters(
        2,
        Quarters {
            refund: 25,
            ..Quarters::default()
        },
    ));
    assert!(b.enter(&[2], 1, BuildingUse::Grinder));
    assert_eq!(b.entries.pending.len(), 1, "far unit reserves approach");
    for _ in 0..3 {
        b.tick_entries();
        assert_eq!(
            b.entries.pending.len(),
            1,
            "own queue must not cancel remote approach"
        );
        assert!(b.units().iter().any(|u| u.id == 2 && u.hp > 0));
    }
}

/// Timer heal applies even when every perimeter cell is occupied; patient stays cargo.
#[test]
fn hospital_keeps_heal_when_exit_blocked() {
    let mut b = Battle::new(
        5,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 2, 1),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 4, 2),
        ],
        open(5, 3),
    );
    assert!(b.configure_quarters(
        1,
        Quarters {
            hospital: true,
            course_ticks: 7,
            ..Quarters::default()
        },
    ));
    assert!(b.configure_lift(1, 1, 1, 1));
    let ui = b.index_of(2).unwrap();
    let max = b.unit_max_hp(ui);
    b.abilities.globals.repair.i_repair_step = 10;
    b.abilities.globals.repair.i_repair_period = 2;
    b.units[ui].hp = max - 21;
    assert!(b.enter(&[2], 1, BuildingUse::Hospital));
    b.tick_entries();
    assert!(b.is_carried(2));
    // Fill every perimeter cell so evacuate cannot place the patient.
    let blockers = [
        (1, 0),
        (2, 0),
        (3, 0),
        (1, 1),
        (3, 1),
        (1, 2),
        (2, 2),
        (3, 2),
    ];
    let mut next_id = 10u32;
    for &(x, y) in &blockers {
        assert!(b.reinforce(u(next_id, SIDE_PLAYER, KIND_TANK, x, y)));
        next_id = next_id.saturating_add(1);
    }
    for _ in 0..12 {
        b.tick = b.tick.saturating_add(1);
        b.tick_entries();
    }
    assert!(b.is_carried(2), "blocked exit keeps patient inside");
    let cargo_hp = b
        .passengers()
        .find(|(_, u)| u.id == 2)
        .map(|(_, u)| u.hp)
        .expect("patient still limbo");
    assert_eq!(cargo_hp, max, "heal retained while exit blocked");
    assert!(
        b.building_pulses()
            .iter()
            .any(|p| matches!(p, BuildingPulse::Healed { actor: 2, .. })),
        "heal pulse fires once even without exit"
    );
    assert_eq!(b.entries.hospital.len(), 1, "job waits for a free cell");
}

#[test]
fn absorber_preserves_the_indoor_destination_until_the_first_foundation_landing() {
    use crate::battle::{LocomotorKind, UnitSpec};
    let mut b = Battle::new(
        64,
        80,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 51, 67),
            u(2, SIDE_PLAYER, KIND_BASE, 53, 71),
            u(3, SIDE_ENEMY, KIND_BASE, 63, 79),
        ],
        open(64, 80),
    );
    b.set_campaign(true);
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 100,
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
    assert!(b.configure_locomotor(1, LocomotorKind::Foot));
    assert!(b.configure_motion(1, 100));
    b.seed_infantry_spots(&[(1, 2)]);
    assert!(b.reserve_structure(2, 2, 2));
    assert!(b.configure_quarters(
        2,
        Quarters {
            infantry_absorb: true,
            ..Default::default()
        }
    ));
    assert!(b.configure_lift(2, 2, 1, 1));
    assert!(b.enter(&[1], 2, BuildingUse::BioReactor));
    let mut path = Vec::new();
    for _ in 0..220 {
        b.tick();
        if b.is_carried(1) {
            break;
        }
        let walker = b.units[b.index_of(1).unwrap()];
        let at = (walker.x, walker.y);
        if path.last() != Some(&at) {
            path.push(at);
        }
        assert!(!b.combat_visuals().iter().any(|v| matches!(
            v.kind,
            crate::battle::CombatVisualKind::ReactorTransfer { .. }
        )));
    }
    assert_eq!(path, [(51, 68), (51, 69), (52, 70), (53, 71)]);
    assert!(b.is_carried(1));
    assert!(!b.spawn_cell_open(53, 71, MOBILITY_LAND));
    assert_eq!(
        b.combat_visuals()
            .iter()
            .filter(|v| matches!(
                v.kind,
                crate::battle::CombatVisualKind::ReactorTransfer { entering: true, .. }
            ))
            .count(),
        1
    );
}

fn busy_reactor() -> Battle {
    reactor_visits(&[])
}

fn reactor_visits(placements: &[(u32, u8)]) -> Battle {
    use crate::battle::{LocomotorKind, UnitSpec};
    let mut b = Battle::new(
        12,
        12,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 6),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 2, 4),
            u(3, SIDE_PLAYER, KIND_BASE, 6, 6),
            u(4, SIDE_ENEMY, KIND_BASE, 11, 11),
            u(5, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        ],
        open(12, 12),
    );
    b.set_campaign(true);
    b.set_ground_move_ticks(14);
    b.set_ingress_ticks(14, 14);
    for id in [1, 2, 5] {
        assert!(b.configure(
            id,
            UnitSpec {
                max_hp: 100,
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
        assert!(b.configure_locomotor(id, LocomotorKind::Foot));
        assert!(b.configure_motion(id, 100));
    }
    b.seed_infantry_spots(&[(1, 0), (2, 0), (5, 0)]);
    assert!(b.reserve_structure(3, 2, 2));
    assert!(b.configure_quarters(
        3,
        Quarters {
            infantry_absorb: true,
            ..Default::default()
        }
    ));
    assert!(b.configure_lift(3, 2, 1, 1));
    if !placements.is_empty() {
        b.start_object_visits(placements);
    }
    b.tick = 32;
    assert!(b.enter(&[1], 3, BuildingUse::BioReactor));
    for _ in 0..30 {
        b.tick();
    }
    let before = b.scenario_rng.clone();
    assert!(b.enter(&[2], 3, BuildingUse::BioReactor));
    assert_eq!(b.scenario_rng, before);
    b
}

#[test]
fn transfer_advances_past_the_shifted_slot_only_when_the_walker_leaves_play() {
    for (order, cancelled, displaced) in [
        ([1, 2, 5], false, Some(2)),
        ([2, 1, 5], false, Some(5)),
        ([1, 2, 5], true, None),
    ] {
        let mut b = reactor_visits(&order.map(|id| (id, 0)));
        for _ in 0..250 {
            let ui = b.index_of(1).unwrap();
            if b.agents[ui].move_cooldown == 1 && b.on_shelter_footprint(ui, b.index_of(3).unwrap())
            {
                break;
            }
            b.tick();
        }
        let ui = b.index_of(1).unwrap();
        assert_eq!(b.agents[ui].move_cooldown, 1);
        if cancelled {
            b.cancel_entry(&[1]);
        }
        let before = [2, 5].map(|id| b.agents[b.index_of(id).unwrap()].move_cooldown);
        b.tick();
        assert_eq!(b.is_carried(1), !cancelled);
        for (id, remaining) in [2, 5].into_iter().zip(before) {
            assert_eq!(b.missed_contact_visit(id), Some(id) == displaced);
            if remaining > 1 {
                let a = &b.agents[b.index_of(id).unwrap()];
                assert_eq!(
                    a.move_cooldown,
                    remaining - u16::from(Some(id) != displaced)
                );
            }
        }
        b.tick();
        assert!(b.entries.displaced.is_empty());
    }
}

#[test]
fn busy_reactor_parks_the_next_walker_until_the_contact_is_free() {
    let mut b = busy_reactor();
    let i = b.index_of(2).unwrap();
    assert_eq!(b.agents[i].order, Order::Move { x: 8, y: 6 });
    assert_eq!(b.agents[i].maneuver, Maneuver::WalkMove);
    assert_eq!(b.agents[i].facility_ingress, None);
    assert_eq!(b.entry_destination(2), Some(3));
    assert_eq!(
        b.facility_room(b.index_of(3).unwrap(), BuildingUse::BioReactor),
        Some(0)
    );
    let mut transferred = 0;
    for _ in 0..300 {
        b.tick();
        transferred += b
            .combat_visuals()
            .iter()
            .filter(|v| {
                matches!(
                    v.kind,
                    crate::battle::CombatVisualKind::ReactorTransfer { entering: true, .. }
                )
            })
            .count();
        if b.is_carried(2) {
            break;
        }
        let i = b.index_of(2).unwrap();
        if !b.is_carried(1) {
            assert_eq!(b.agents[i].facility_ingress, None);
            assert!(!b.on_shelter_footprint(i, b.index_of(3).unwrap()));
        }
    }
    assert_eq!(b.cargo_count(3), 2);
    assert_eq!(transferred, 2);
    assert!(b.entries.pending.is_empty());
}

#[test]
fn only_waiting_walkers_compete_in_roster_order_for_the_next_contact() {
    let mut b = busy_reactor();
    b.cancel_entry(&[1, 2]);
    assert!(b.configure_lift(3, 3, 1, 1));
    for id in [2, 5, 1] {
        assert!(b.enter(&[id], 3, BuildingUse::BioReactor));
    }
    assert_eq!(b.agents[b.index_of(2).unwrap()].facility_ingress, Some(3));
    assert!(b.entries.pending.iter().map(|p| p.unit).eq([2, 1, 5]));
}

#[test]
fn cancelled_reactor_contact_hands_off_without_interrupting_a_stride() {
    let mut b = busy_reactor();
    b.tick();
    let i = b.index_of(2).unwrap();
    assert!(b.agents[i].move_cooldown > 0);
    let arrival = b.agents[i].motion.walk_arrival;
    b.cancel_entry(&[1]);
    b.tick_entries();
    assert_eq!(b.agents[i].facility_ingress, None);
    assert_eq!(b.agents[i].motion.walk_arrival, arrival);
    for _ in b.tick..arrival {
        b.tick();
    }
    assert_eq!(b.agents[i].facility_ingress, Some(3));
    assert_eq!(b.agents[i].maneuver, Maneuver::None);
    assert_eq!(b.cargo_count(3), 0);
}

#[test]
fn reactor_release_reserves_the_walk_on_exit_and_visits_guard_after_landing() {
    let mut b = busy_reactor();
    b.set_unload_ticks(14);
    for _ in 0..300 {
        if b.cargo_count(3) == 2 {
            break;
        }
        b.tick();
    }
    assert_eq!(b.cargo_count(3), 2);
    assert!(b.exit_building(3));
    let mut release_at = b.tick + 1;
    let mut landings = Vec::new();
    for id in [2, 1] {
        while b.tick < release_at {
            assert!(b.is_carried(id));
            b.tick();
        }
        let i = b.index_of(id).unwrap();
        let u = b.units[i];
        assert_eq!((u.x, u.y), (4, 8));
        assert_eq!(b.agents[i].maneuver, Maneuver::WalkMove);
        assert_eq!(b.agents[i].order, Order::Move { x: u.x, y: u.y });
        let ([x, y, _], _) = b.surface_position(id).unwrap();
        assert_eq!(((x + 128) / 256, (y + 128) / 256), (5, 7));
        let spot = b.unit_sub_cell(id).unwrap();
        assert_eq!(b.occ_subs.sub_slots(u.x, u.y).unwrap().get(spot), Some(id));
        let duration = b.stride_ticks(id);
        assert!(duration > 1);
        assert_eq!(b.stride_age(id), 0);
        let arrival = release_at + u32::from(duration);
        assert_eq!(b.agents[i].motion.walk_arrival, arrival);
        landings.push((arrival, id, spot));
        b.scenario_ground_guard(id, 26);
        if id == 2 {
            release_at = b.entries.unloading[0].next;
            assert!(release_at < arrival);
        }
        let next = b.walk_samples(i)[1];
        b.tick();
        assert_eq!(b.stride_age(id), 1);
        assert_eq!(b.walk_samples(b.index_of(id).unwrap())[0], next);
    }
    assert_ne!(landings[0].2, landings[1].2);
    landings.sort_unstable();
    for (arrival, id, spot) in landings {
        while b.tick < arrival {
            b.tick();
        }
        let i = b.index_of(id).unwrap();
        assert_eq!(b.unit_sub_cell(id), Some(spot));
        assert_eq!(b.agents[i].order, Order::Idle);
        assert_eq!(b.agents[i].scan.visit, arrival + 1);
        b.tick();
        assert!((26..=28).contains(&(b.agents[i].scan.visit - b.tick)));
    }
}

#[test]
fn reactor_unloads_only_the_head_then_walks_outward_and_sounds_once_per_transfer() {
    use crate::battle::CombatVisualKind;
    let mut b = Battle::new(
        10,
        10,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 3, 4),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 4, 3),
            u(3, SIDE_PLAYER, KIND_BASE, 4, 4),
            u(4, SIDE_ENEMY, KIND_BASE, 9, 9),
        ],
        open(10, 10),
    );
    assert!(b.reserve_structure(3, 2, 2));
    assert!(b.configure_quarters(
        3,
        Quarters {
            infantry_absorb: true,
            ..Default::default()
        }
    ));
    assert!(b.configure_lift(3, 5, 1, 1));
    b.set_unload_ticks(10);
    assert!(b.enter(&[1, 2], 3, BuildingUse::BioReactor));
    assert_eq!(b.cargo_count(3), 2);
    assert!(b.exit_building(3));
    assert!(b.exit_building(3));
    b.tick_entries();
    assert_eq!(b.cargo_count(3), 1);
    assert!(b.is_carried(1));
    let i = b.index_of(2).unwrap();
    assert_eq!((b.units[i].x, b.units[i].y), (3, 5));
    assert!(matches!(b.agents[i].order, Order::Move { x: 2, y: 6 }));
    let next = b.entries.unloading[0].next;
    assert!((10..=12).contains(&next));
    b.tick = next - 1;
    b.tick_entries();
    assert_eq!(b.cargo_count(3), 1);
    b.tick = next;
    b.tick_entries();
    assert_eq!(b.cargo_count(3), 0);
    let transfers = b
        .combat_visuals()
        .iter()
        .filter_map(|event| match event.kind {
            CombatVisualKind::ReactorTransfer { entering, .. } => Some(entering),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(transfers, [true, true, false, false]);
    assert!(b.entries.unloading.is_empty());
}

/// Bio-reactor exit unloads cargo and drops leftover hospital rows for that carrier.
#[test]
fn bio_reactor_exit_clears_cargo() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 3, 1),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 7, 3),
        ],
        open(8, 4),
    );
    assert!(b.configure_quarters(
        1,
        Quarters {
            infantry_absorb: true,
            ..Quarters::default()
        },
    ));
    assert!(b.configure_lift(1, 2, 1, 1));
    assert!(b.enter(&[2], 1, BuildingUse::BioReactor));
    b.tick_entries();
    assert!(b.is_carried(2));
    assert!(b.exit_building(1));
    assert!(b.is_carried(2), "the command queues an unload mission");
    b.tick_entries();
    assert!(!b.is_carried(2), "exit clears bio cargo");
    assert!(b.entries.hospital.is_empty());
}

fn armory_fixture(stock: u32) -> Battle {
    let mut b = Battle::new(
        12,
        9,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 3, 3),
            u(2, SIDE_PLAYER, KIND_BASE, 4, 3),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 3, 4),
            u(4, SIDE_PLAYER, KIND_TANK, 4, 5),
            u(5, SIDE_ENEMY, KIND_INFANTRY, 11, 8),
        ],
        open(12, 9),
    );
    b.set_campaign(true);
    assert!(b.reserve_structure(2, 1, 1));
    assert!(b.configure_quarters(
        2,
        Quarters {
            armory: Some(stock),
            course_ticks: 7,
            ..Default::default()
        }
    ));
    b
}

#[test]
fn armory_spends_once_on_entry_and_returns_the_same_soldier_without_healing() {
    use crate::battle::VeteranLevel;
    for (rank, result) in [
        (-25, VeteranLevel::Veteran),
        (0, VeteranLevel::Elite),
        (100, VeteranLevel::Elite),
    ] {
        let mut b = armory_fixture(1);
        b.place_veterancy(1, rank);
        b.units[0].hp = 13;
        assert!(!b.can_enter(&[4], 2, BuildingUse::Armory));
        assert!(!b.script_enter(SIDE_ENEMY, 5, 2, BuildingUse::Armory));
        assert!(b.enter(&[1], 2, BuildingUse::Armory));
        assert!(b.is_carried(1));
        assert_eq!(b.quarters(2).unwrap().courses_used, 1);
        assert!(!b.can_enter(&[3], 2, BuildingUse::Armory));
        b.tick += 6;
        b.tick_entries();
        assert!(b.is_carried(1));
        b.tick += 1;
        b.tick_entries();
        assert_eq!(b.veteran_level(1), Some(result));
        let graduate = b.units[b.index_of(1).unwrap()];
        assert_eq!(b.unit_sub_cell(1), Some(0));
        assert_eq!((graduate.x, graduate.y, graduate.hp), (4, 3, 13));
        assert!(!b.is_carried(1));
        assert!(b.building_pulses().is_empty());
        b.tick += 500;
        b.tick_entries();
        assert_eq!(b.quarters(2).unwrap().courses_used, 1);
        assert_eq!(b.facility_kind(2), None);
    }
}

#[test]
fn armory_rejects_elites_and_does_not_charge_cancelled_walkers() {
    let mut b = armory_fixture(2);
    b.place_veterancy(1, 200);
    assert_eq!(b.facility_entrants(&[4, 3, 1, 3], 2), Some(vec![3]));
    assert!(b.configure(
        3,
        crate::battle::UnitSpec {
            max_hp: 100,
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
    assert!(b.configure_locomotor(3, crate::battle::LocomotorKind::Foot));
    assert!(b.configure_motion(3, 100));
    assert!(b.enter(&[3], 2, BuildingUse::Armory));
    assert_eq!(b.entry_destination(3), Some(2));
    b.cancel_entry(&[3]);
    assert_eq!(b.entry_destination(3), None);
    assert!(b.agents[b.index_of(3).unwrap()].facility_ingress.is_none());
    assert_eq!(b.quarters(2).unwrap().courses_used, 0);
    assert!(b.script_enter(SIDE_PLAYER, 3, 2, BuildingUse::Armory));
    for _ in 0..120 {
        b.tick();
        if b.veteran_level(3) == Some(crate::battle::VeteranLevel::Elite) {
            break;
        }
    }
    assert_eq!(b.veteran_level(3), Some(crate::battle::VeteranLevel::Elite));
    assert_eq!(b.quarters(2).unwrap().courses_used, 1);
    assert!(!b.can_enter(&[3], 2, BuildingUse::Armory));
}

#[test]
fn armory_group_uses_one_course_and_does_not_auto_train_the_rest() {
    let mut b = armory_fixture(4);
    assert!(b.enter(&[3, 1], 2, BuildingUse::Armory));
    assert!(b.is_carried(1));
    assert!(!b.can_enter(&[3], 2, BuildingUse::Armory));
    assert_eq!(b.entry_destination(3), None);
    for _ in 0..40 {
        b.tick_entries();
        b.tick += 1;
    }
    assert_eq!(b.quarters(2).unwrap().courses_used, 1);
    assert_eq!(b.veteran_level(1), Some(crate::battle::VeteranLevel::Elite));
    assert_eq!(b.veteran_level(3), Some(crate::battle::VeteranLevel::None));
    assert!(b.can_enter(&[3], 2, BuildingUse::Armory));
}

#[test]
fn a_depot_loss_only_hits_a_linked_vehicle_inside_one_cell() {
    for (x, linked, expected_loss) in [(4, true, true), (5, true, false), (4, false, false)] {
        let mut b = service_fixture();
        b.set_campaign(true);
        if linked {
            assert!(b.enter(&[2], 1, BuildingUse::Service));
        }
        b.units[1].x = x;
        b.rebuild_occupancy();
        b.scenario_destroy(&[1]);
        assert_eq!(b.index_of(2).is_none(), expected_loss);
    }
}

#[test]
fn selling_a_depot_ends_the_visit_without_harming_the_vehicle() {
    let mut b = service_fixture();
    b.set_campaign(true);
    assert!(b.enter(&[2], 1, BuildingUse::Service));
    for _ in 0..80 {
        b.tick();
    }
    assert_eq!(b.entry_destination(2), Some(1));
    let before = b.units[b.index_of(2).unwrap()].hp;
    assert_eq!(b.scenario_sell(&[1]), [1]);
    assert_eq!(b.entry_destination(2), None);
    assert_eq!(b.units[b.index_of(2).unwrap()].hp, before);
}

#[test]
fn interrupted_reverse_construction_does_not_restore_repair_contact() {
    let mut b = service_fixture();
    b.set_campaign(true);
    assert!(b.enter(&[2], 1, BuildingUse::Service));
    for _ in 0..80 {
        b.tick();
    }
    assert_eq!(b.entry_destination(2), Some(1));
    assert!(b.begin_buildup(1, 20));
    b.scenario_destroy(&[1]);
    assert!(b.index_of(2).is_some());
}

/// Unit 2 stands in bunker 1 after an ordinary entry.
fn sheltered_tank() -> Battle {
    let mut b = tank_starting_lift();
    for _ in 0..TICKS_PER_SECOND {
        b.tick();
    }
    assert_eq!(b.bunker_host(2), Some(1));
    b
}

#[test]
fn radiation_reaches_a_vehicle_only_outside_its_bunker() {
    let health = |b: &Battle| b.index_of(2).map_or(0, |i| b.units[i].hp);
    for (penetrates, leave) in [(false, false), (true, false), (false, true)] {
        let mut b = sheltered_tank();
        let full = health(&b);
        b.set_rad_site_warhead([1000; 11], true, penetrates);
        if leave {
            assert!(b.exit_building(1));
        }
        assert!(b.create_rad_site(3, 1, 200, 3));
        for _ in 0..2 * TICKS_PER_SECOND {
            b.tick();
        }
        assert_eq!(health(&b) < full, penetrates || leave);
    }
}

#[test]
fn a_power_hurts_one_half_of_an_occupied_bunker() {
    let health = |b: &Battle| [1, 2].map(|id| b.units[b.index_of(id).unwrap()].hp);
    for penetrates in [false, true] {
        let mut b = sheltered_tank();
        let full = health(&b);
        b.detonate_power(
            SIDE_ENEMY,
            0,
            (3, 1),
            crate::combat::debris::Blast {
                damage: 50,
                verses: [1000; 11],
                spread_256: 512,
                edge_1000: 1000,
                ..Default::default()
            },
            crate::battle::WarheadEffects {
                penetrates_bunker: penetrates,
                ..Default::default()
            },
        );
        let left = health(&b);
        assert_eq!(
            [left[0] < full[0], left[1] < full[1]],
            [!penetrates, penetrates]
        );
    }
}
