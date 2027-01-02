use super::*;
use crate::battle::Special;
use BuildingUse::Service;

fn controlled_tank() -> Battle {
    let mut b = service_fixture();
    b.set_economy(100);
    b.assign_side(1, SIDE_ENEMY);
    assert_eq!(b.facility_entrants(&[2], 1), None);
    assert!(!b.enter(&[2], 1, Service));
    assert!(b.configure_special(
        3,
        Special {
            capacity: 1,
            ..Default::default()
        }
    ));
    assert!(b.control_fire(2, 1));
    assert!(b.is_controlled(2));
    assert_eq!(b.facility_entrants(&[3, 2], 1), Some(vec![2]));
    assert!(b.enter(&[2], 1, Service));
    b
}

#[test]
fn repairs_bill_the_current_owner_and_preserve_the_control_link() {
    let mut b = controlled_tank();
    for _ in 0..125 {
        b.tick();
    }
    // The last five hit points still cost a full repair step.
    assert_eq!((b.units[1].hp, b.credits()), (default_hp(KIND_TANK), 94));
    assert!(!b.entry_pending_unit(2));
    assert!(b.is_controlled(2));
}

#[test]
fn losing_control_on_approach_releases_the_reservation() {
    let mut b = controlled_tank();
    assert_eq!(b.entry_destination(2), Some(1));
    b.release_controlled_target(2);
    assert_eq!(b.units[1].side, SIDE_ENEMY);
    assert!(!b.entry_pending_unit(2));
    assert!(!b.can_enter(&[2], 1, Service));
    assert_eq!(b.credits(), 100);
}

fn shared_command() -> Battle {
    let mut b = service_fixture();
    b.set_campaign(true);
    b.configure_mission_houses(Some(10), [(10, 20), (20, 10), (10, 30), (30, 10)]);
    b.transfer_owner(0, SIDE_ALLY, Some((30, SIDE_ALLY)));
    b.transfer_owner(1, SIDE_ALLY, Some((20, SIDE_ALLY)));
    b.set_mission_controlled_houses([20]);
    assert!(b.player_controls(2));
    b
}

#[test]
fn the_depot_decides_whether_to_admit_the_vehicle_house() {
    let mut b = shared_command();
    // Neither sharing a tactical side nor both being allied to the player suffices.
    assert_eq!(b.facility_entrants(&[2], 1), None);
    assert!(!b.enter(&[2], 1, Service));
    b.configure_mission_houses(Some(10), [(20, 30)]);
    assert!(!b.can_enter(&[2], 1, Service));
    b.configure_mission_houses(Some(10), [(30, 20)]);
    assert_eq!(b.facility_entrants(&[2], 1), Some(vec![2]));
    assert!(b.enter(&[2], 1, Service));
    b.set_house_alliance(30, 20, false);
    b.tick();
    assert!(!b.entry_pending_unit(2));
}

fn unarmed(kind: u8) -> crate::battle::UnitSpec {
    crate::battle::UnitSpec {
        max_hp: default_hp(kind),
        targets: 0,
        range_256: 0,
        damage: 0,
        rof: 0,
        speed: 4,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    }
}

fn allied_service_order() -> Battle {
    let mut b = service_fixture();
    b.set_campaign(true);
    b.configure_mission_houses(Some(10), [(10, 20), (20, 10)]);
    b.transfer_owner(0, SIDE_ALLY, Some((20, SIDE_ALLY)));
    // Neither base carries a weapon that can add damage during the visit.
    for id in [1, 4] {
        assert!(b.configure(id, unarmed(KIND_BASE)));
    }
    assert!(b.configure(2, unarmed(KIND_TANK)));
    b.set_owner_only_depots(true);
    b.set_economy(100);
    assert!(b.enter(&[2], 1, Service));
    b
}

#[test]
fn an_accepted_repair_survives_a_broken_alliance_until_departure() {
    for on_pad in [false, true] {
        let mut b = allied_service_order();
        if on_pad {
            for _ in 0..80 {
                b.tick();
                if b.credits() < 100 {
                    break;
                }
            }
            assert_eq!(b.credits(), 97);
        }
        b.set_house_alliance(20, 10, false);
        for _ in 0..125 {
            b.tick();
        }
        assert_eq!((b.units[1].hp, b.credits()), (default_hp(KIND_TANK), 94));
        assert!(!b.entry_pending_unit(2));
        assert!(!b.cell_on_shelter(0, b.units[1].x, b.units[1].y));
        b.units[1].hp -= 1;
        assert!(!b.enter(&[2], 1, Service));
    }
}

#[test]
fn cancelling_or_losing_a_depot_invalidates_the_agreement() {
    let mut b = allied_service_order();
    b.set_house_alliance(20, 10, false);
    b.stop(&[2]);
    assert!(!b.entry_pending_unit(2));
    assert!(!b.enter(&[2], 1, Service));

    let mut b = allied_service_order();
    // Even a new friendly owner did not accept the original repair.
    b.transfer_owner(0, SIDE_PLAYER, Some((10, SIDE_PLAYER)));
    b.tick();
    assert!(!b.entry_pending_unit(2));
    assert_eq!(b.credits(), 100);

    let mut b = allied_service_order();
    b.units[0].hp = 0;
    b.tick();
    assert!(!b.entry_pending_unit(2));
    assert_eq!(b.credits(), 100);

    let mut b = shared_command();
    b.transfer_owner(0, SIDE_PLAYER, Some((10, SIDE_PLAYER)));
    b.agents[0].special.powered = true;
    b.set_control_power(true);
    assert!(b.enter(&[2], 1, Service));
    b.set_control_power(false);
    b.tick();
    assert!(!b.entry_pending_unit(2));
}

#[test]
fn a_second_house_can_use_its_own_depot_until_command_is_revoked() {
    let mut b = shared_command();
    b.set_house_alliance(10, 20, false);
    for i in [0, 1] {
        b.transfer_owner(i, SIDE_ENEMY, Some((20, SIDE_ENEMY)));
    }
    assert_eq!(b.facility_entrants(&[2], 1), Some(vec![2]));
    assert!(b.enter(&[2], 1, Service));
    b.tick();
    assert_eq!(b.entry_destination(2), Some(1));
    b.set_mission_controlled_houses([]);
    b.tick();
    assert!(!b.entry_pending_unit(2));
    assert!(!b.can_enter(&[2], 1, Service));
}

#[test]
fn a_missing_house_account_neither_heals_for_free_nor_charges_the_player() {
    let mut b = shared_command();
    b.set_house_alliance(30, 20, true);
    b.set_economy(100);
    let hp = b.units[1].hp;
    assert!(b.enter(&[2], 1, Service));
    for _ in 0..125 {
        b.tick();
    }
    assert_eq!((b.units[1].x, b.units[1].y), b.service_pad(0));
    assert_eq!(b.entry_destination(2), Some(1));
    assert_eq!((b.units[1].hp, b.credits()), (hp, 100));
}

#[test]
fn scripted_service_checks_vehicle_side_and_treaty_without_a_player_grant() {
    let mut b = shared_command();
    b.set_mission_controlled_houses([]);
    assert!(!b.script_enter(SIDE_ALLY, 2, 1, Service));
    b.set_house_alliance(30, 20, true);
    assert!(!b.can_enter(&[2], 1, Service));
    assert!(!b.script_enter(SIDE_PLAYER, 2, 1, Service));
    assert!(b.script_enter(SIDE_ALLY, 2, 1, Service));
    b.tick();
    assert!(b.entry_pending_unit(2));
    assert_eq!(b.entry_destination(2), None);
    b.set_house_alliance(30, 20, false);
    b.tick();
    assert!(!b.entry_pending_unit(2));
}

#[test]
fn additional_command_rights_do_not_grant_training_or_recycling() {
    let mut b = armory_fixture(1);
    b.configure_mission_houses(Some(10), [(10, 20), (20, 10)]);
    b.set_mission_controlled_houses([20]);
    b.transfer_owner(0, SIDE_ALLY, Some((20, SIDE_ALLY)));
    assert!(b.player_controls(1));
    assert_eq!(b.facility_entrants(&[1, 3], 2), Some(vec![3]));
    assert!(!b.enter(&[1], 2, BuildingUse::Armory));
    assert!(b.configure_quarters(
        2,
        Quarters {
            grinding: true,
            ..Default::default()
        }
    ));
    for id in [1, 3] {
        assert!(b.configure_quarters(
            id,
            Quarters {
                refund: 50,
                ..Default::default()
            }
        ));
    }
    assert_eq!(b.facility_entrants(&[1, 3], 2), Some(vec![3]));
    assert!(!b.enter(&[1], 2, BuildingUse::Grinder));
}

#[test]
fn guest_repairs_follow_the_issuing_seat_after_returning_to_host_controls() {
    for allied in [true, false] {
        let mut b = service_fixture();
        b.assign_side(3, 4);
        b.assign_side(1, SIDE_ENEMY);
        let seats = |team| {
            [
                (SIDE_PLAYER, 1, false),
                (SIDE_ENEMY, team, false),
                (4, 2, false),
            ]
        };
        assert!(b.set_skirmish_seats(seats(1)));
        assert!(b.register_human_bank(SIDE_ENEMY, 100));
        assert!(!b.can_enter(&[2], 1, Service));
        assert!(b.select_human(SIDE_ENEMY));
        assert!(b.enter(&[2], 1, Service));
        assert!(b.select_human(SIDE_PLAYER));
        if !allied {
            assert!(b.set_skirmish_seats(seats(0)));
        }
        b.tick();
        assert_eq!(b.entry_pending_unit(2), allied);
        if !allied {
            assert_eq!(b.human_credits(SIDE_ENEMY), Some(100));
            continue;
        }
        for _ in 0..125 {
            b.tick();
        }
        assert_eq!(b.units[1].hp, default_hp(KIND_TANK));
        assert_eq!(b.human_credits(SIDE_ENEMY), Some(94));
        assert_eq!(b.credits(), 0);
    }
}

#[test]
fn a_one_way_invitation_admits_but_cannot_bill_the_vehicle() {
    let mut b = shared_command();
    b.configure_mission_houses(Some(10), [(30, 20)]);
    let hp = b.units[1].hp;
    assert!(b.enter(&[2], 1, Service));
    let mut spent = 0;
    let mut visit = |b: &mut Battle| {
        b.tick_with_accounts(&|_, _, _| true, |_| {
            |account, amount| {
                assert_eq!(account, crate::battle::RepairAccount::CampaignHouse(20));
                spent += amount;
                true
            }
        });
    };
    for _ in 0..75 {
        visit(&mut b);
    }
    assert_eq!((b.units[1].x, b.units[1].y), b.service_pad(0));
    assert_eq!(b.units[1].hp, hp);
    b.set_house_alliance(20, 30, true);
    for _ in 0..125 {
        visit(&mut b);
    }
    assert_eq!(b.units[1].hp, default_hp(KIND_TANK));
    assert_eq!(spent, 6);
}

#[test]
fn a_depot_rechecks_ownership_on_arrival_and_before_charging() {
    let mut b = shared_command();
    b.set_house_alliance(30, 20, true);
    b.set_owner_only_depots(true);
    assert!(!b.enter(&[2], 1, Service));
    b.transfer_owner(0, SIDE_ALLY, Some((20, SIDE_ALLY)));
    assert!(b.enter(&[2], 1, Service));
    b.tick();
    assert!(b.entry_pending_unit(2));
    b.transfer_owner(0, SIDE_ALLY, Some((30, SIDE_ALLY)));
    b.tick();
    assert!(!b.entry_pending_unit(2));
}

#[test]
fn a_computer_vehicle_draws_only_on_its_own_seat() {
    let mut b = service_fixture();
    b.assign_side(0, SIDE_ENEMY);
    b.assign_side(1, SIDE_ENEMY);
    assert!(b.commit_enter_batch(&[2], 1, Service, SIDE_ENEMY, false));
    let mut available = 3;
    for _ in 0..90 {
        b.tick_with_accounts(&|_, _, _| true, |_| {
            |account, cost| {
                assert_eq!(
                    account,
                    crate::battle::RepairAccount::ComputerSeat(SIDE_ENEMY)
                );
                if available < cost {
                    return false;
                }
                available -= cost;
                true
            }
        });
    }
    assert_eq!(available, 0);
    assert_eq!(b.units[1].hp, default_hp(KIND_TANK) - 5);
    assert!(b.entry_pending_unit(2));
}

#[test]
fn rejected_friendlies_approach_the_perimeter_without_a_reservation() {
    let mut b = shared_command();
    b.configure_mission_houses(Some(10), [(20, 30)]);
    assert_eq!(b.facility_entrants(&[2], 1), None);
    assert_eq!(
        b.group_pointer(&[2], 1),
        Some(crate::battle::MemberAction::Approach)
    );
    assert_eq!(b.order_group_target(vec![2], 1), [2]);
    let start = (b.units[1].x, b.units[1].y);
    for _ in 0..70 {
        b.tick();
    }
    let end = (b.units[1].x, b.units[1].y);
    assert_ne!(start, end);
    assert!(!b.cell_on_shelter(0, end.0, end.1));
    assert!(!b.entry_pending_unit(2));
}

#[test]
fn a_one_way_invitation_only_moves_an_unarmed_driver() {
    for owner_only in [false, true] {
        let mut b = shared_command();
        b.configure_mission_houses(Some(10), [(30, 20)]);
        b.set_owner_only_depots(owner_only);
        assert!(b.configure(2, unarmed(KIND_TANK)));
        let hp = b.units[1].hp;
        assert!(b.enter(&[2], 1, Service));
        assert!(!b.entry_pending_unit(2));
        b.set_house_alliance(20, 30, true);
        for _ in 0..80 {
            b.tick();
        }
        let pos = (b.units[1].x, b.units[1].y);
        if owner_only {
            assert_eq!(pos, b.service_pad(0));
        } else {
            assert!(b.adjacent_to_capture_target(1, 0));
            assert!(!b.cell_on_shelter(0, pos.0, pos.1));
        }
        assert_eq!(b.units[1].hp, hp);
    }
}

#[test]
fn a_refused_unarmed_driver_keeps_its_position() {
    let mut b = shared_command();
    b.configure_mission_houses(Some(10), [(20, 30)]);
    assert!(b.configure(2, unarmed(KIND_TANK)));
    for owner_only in [false, true] {
        b.set_owner_only_depots(owner_only);
        assert!(b.facility_entrants(&[2], 1).is_none());
        assert_eq!(b.group_pointer(&[2], 1), None);
        assert!(b.order_group_target(vec![2], 1).is_empty());
    }
}

#[test]
fn a_mixed_convoy_splits_service_and_approach_in_both_selection_orders() {
    use crate::battle::MemberAction;

    for ids in [vec![2, 3], vec![3, 2, 3]] {
        let mut b = service_with_partner(KIND_TANK);
        b.set_campaign(true);
        // Keep the nearby base from firing on the convoy during the repair.
        b.assign_side(3, SIDE_PLAYER);
        b.set_economy(100);
        b.set_owner_only_depots(true);
        b.configure_mission_houses(Some(10), [(10, 20), (20, 10)]);
        b.set_mission_controlled_houses([20]);
        b.units[2].hp = b.units[1].hp;
        b.transfer_owner(2, SIDE_ALLY, Some((20, SIDE_ALLY)));
        let guest = b.units[2];
        assert_eq!(b.group_pointer(&ids, 1), Some(MemberAction::EnterFacility));
        let mut accepted = b.order_group_target(ids, 1);
        accepted.sort_unstable();
        assert_eq!(accepted, [2, 3]);
        assert_eq!(b.entry_destination(2), Some(1));
        assert!(!b.entry_pending_unit(3));
        for _ in 0..160 {
            b.tick();
        }
        assert_eq!((b.units[1].hp, b.credits()), (default_hp(KIND_TANK), 94));
        let end = b.units[2];
        assert_eq!(end.hp, guest.hp);
        assert_ne!((end.x, end.y), (guest.x, guest.y));
        assert!(!b.cell_on_shelter(0, end.x, end.y));
    }
}

#[test]
fn the_bunker_needs_the_current_owner_even_with_shared_command() {
    let mut b = tank_bunker_fixture();
    b.set_campaign(true);
    b.configure_mission_houses(Some(10), [(10, 20), (20, 10)]);
    b.set_mission_controlled_houses([20]);
    b.transfer_owner(1, SIDE_ALLY, Some((20, SIDE_ALLY)));
    assert!(b.player_controls(2));
    assert!(b.facility_entrants(&[2], 1).is_none());
    assert!(!b.enter(&[2], 1, BuildingUse::TankBunker));
    b.transfer_owner(1, SIDE_ENEMY, Some((30, SIDE_ENEMY)));
    b.assign_side(2, SIDE_PLAYER);
    assert!(b.configure_special(
        3,
        Special {
            capacity: 1,
            ..Default::default()
        }
    ));
    assert!(b.control_fire(2, 1));
    assert_eq!(b.facility_entrants(&[2], 1), Some(vec![2]));
    assert!(b.enter(&[2], 1, BuildingUse::TankBunker));
    for _ in 0..100 {
        b.tick();
    }
    assert_eq!(b.bunker_host(2), Some(1));
    assert!(b.is_controlled(2));
}

#[test]
fn a_second_house_can_send_its_own_or_a_controlled_soldier_to_the_reactor() {
    for controlled in [false, true] {
        let mut b = Battle::new(
            9,
            6,
            vec![
                u(1, SIDE_PLAYER, KIND_BASE, 3, 2),
                u(2, SIDE_ALLY, KIND_INFANTRY, 7, 2),
                u(3, SIDE_ALLY, KIND_INFANTRY, 8, 1),
                u(4, SIDE_ENEMY, KIND_BASE, 0, 5),
            ],
            open(9, 6),
        );
        b.set_campaign(true);
        b.configure_mission_houses(Some(10), [(10, 20), (20, 10)]);
        b.assign_mission_house(2, 20);
        b.assign_mission_house(3, 20);
        b.set_ingress_ticks(14, 14);
        assert!(b.configure(2, unarmed(KIND_INFANTRY)));
        assert!(b.configure_locomotor(2, crate::battle::LocomotorKind::Foot));
        assert!(b.configure_motion(2, 100));
        b.seed_infantry_spots(&[(2, 0)]);
        assert!(b.reserve_structure(1, 2, 2));
        assert!(b.configure_quarters(
            1,
            Quarters {
                infantry_absorb: true,
                ..Default::default()
            }
        ));
        assert!(b.configure_lift(1, 1, 1, 1));
        if controlled {
            b.transfer_owner(1, SIDE_ENEMY, Some((30, SIDE_ENEMY)));
            assert!(b.configure_special(
                3,
                Special {
                    capacity: 1,
                    ..Default::default()
                }
            ));
            assert!(b.control_fire(2, 1));
        }
        assert_eq!(b.mission_house(2), Some(20));
        assert!(b.facility_entrants(&[2], 1).is_none());
        b.set_mission_controlled_houses([20]);
        for (a, b_house) in [(10, 20), (20, 10)] {
            b.set_house_alliance(a, b_house, false);
            assert!(!b.can_enter(&[2], 1, BuildingUse::BioReactor));
            b.set_house_alliance(a, b_house, true);
        }
        assert_eq!(b.facility_entrants(&[2], 1), Some(vec![2]));
        assert!(b.enter(&[2], 1, BuildingUse::BioReactor));
        b.set_mission_controlled_houses([]);
        b.tick();
        assert!(!b.entry_pending_unit(2));
        assert_eq!(b.is_controlled(2), controlled);
        b.set_mission_controlled_houses([20]);
        assert!(b.enter(&[2], 1, BuildingUse::BioReactor));
        for _ in 0..180 {
            b.tick();
            if b.is_carried(2) {
                break;
            }
        }
        assert_eq!(b.cargo_count(1), 1);
        assert!(!b.is_controlled(2));
        assert!(b.exit_building(1));
        b.tick();
        assert_eq!(b.mission_house(2), Some(if controlled { 30 } else { 20 }));
    }
}
