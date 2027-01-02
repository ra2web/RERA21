use super::*;
use crate::battle::{LocomotorKind, SIDE_ENEMY, SIDE_PLAYER, UnitSpec};
use alloc::{vec, vec::Vec};

fn depot(starts: &[(i32, i32)]) -> Battle {
    let mut units = vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        kind: KIND_BASE,
        hp: 1200,
        x: 5,
        y: 6,
    }];
    for &(x, y) in starts {
        units.push(Unit {
            id: units.len() as u32 + 1,
            side: SIDE_PLAYER,
            kind: KIND_TANK,
            hp: 283,
            x,
            y,
        });
    }
    units.push(Unit {
        id: 99,
        side: SIDE_ENEMY,
        kind: KIND_BASE,
        hp: 1200,
        x: 15,
        y: 15,
    });
    let mut b = Battle::new(16, 16, units, vec![false; 16 * 16]);
    b.set_economy(100);
    assert!(b.reserve_structure(1, 3, 3));
    b.abilities.rows[0].dock.bind(true, false, 14, 8, 150, true);
    b.configure_driveway(1, Some(1), None, 71);
    for i in 1..=starts.len() {
        let id = b.units[i].id;
        assert!(b.configure(
            id,
            UnitSpec {
                max_hp: 300,
                speed: 7,
                targets: 0,
                damage: 0,
                range_256: 0,
                rof: 1,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        assert!(b.configure_motion(id, 65));
        assert!(b.configure_locomotor(id, LocomotorKind::Drive));
        assert!(b.configure_drive_accel(id, false, 30));
        assert!(b.configure_body_turn(id, 5 * 45));
        assert!(b.seed_body_yaw(id, 192));
        b.abilities.rows[i].veteran.cost = 700;
    }
    b
}

fn wait_for_health(b: &mut Battle, hp: i32) {
    for _ in 0..300 {
        b.tick();
        if b.units[1].hp == hp {
            return;
        }
    }
    panic!("did not reach {hp} HP");
}

#[test]
fn service_dispatches_on_the_next_drive_visit_and_preserves_the_approach_heading() {
    // Input distance affects the credit left by the last track sample.
    // A pivot spends the ordinary hull turn time and clears that credit.
    for (start, heading, first_motion, crossing) in [
        ((6, 3), 5760, 1, 5),
        ((6, 2), 5760, 1, 4),
        ((10, 7), 2880, 13, 17),
        ((6, 12), 0, 26, 30),
    ] {
        let mut b = depot(&[start]);
        assert!(b.enter(&[2], 1, BuildingUse::Service));
        wait_for_health(&mut b, 291);
        let first = b.tick_count();
        assert_eq!(b.credits(), 98);
        assert!(matches!(
            b.facility_cues(),
            [FacilityCue::Serviced {
                finished: false,
                ..
            }]
        ));
        wait_for_health(&mut b, 299);
        assert_eq!((b.tick_count() - first, b.credits()), (85, 96));
        wait_for_health(&mut b, 300);
        assert_eq!((b.tick_count() - first, b.credits()), (100, 94));
        assert_eq!(b.body_yaw32(2), Some(heading));
        assert_eq!(b.service_arm(1), Some((false, 0)));
        assert_eq!(b.agents[1].order, Order::Idle);
        assert!(matches!(
            b.facility_cues(),
            [FacilityCue::Serviced { finished: true, .. }]
        ));
        for step in 1..=crossing {
            b.tick();
            assert_eq!(b.entry_destination(2), None);
            assert_eq!(b.agents[1].order, Order::Move { x: 5, y: 9 });
            let y = b.surface_position(2).unwrap().0[1] - 7 * 256;
            assert_eq!(y > 0, step >= first_motion, "{start:?} at step {step}");
            assert_eq!(y >= 128, step == crossing, "{start:?} at step {step}");
            assert!(b.facility_cues().is_empty());
            assert_eq!((b.units[1].hp, b.credits()), (300, 94));
        }
    }
}

#[test]
fn service_queue_releases_one_vehicle_per_repair_and_uses_free_exits() {
    let mut b = depot(&[(6, 3), (8, 6), (8, 8)]);
    assert!(b.enter(&[2, 3, 4], 1, BuildingUse::Service));
    let mut releases = Vec::new();
    let mut announcements = Vec::new();
    for _ in 0..750 {
        b.tick();
        for cue in b.facility_cues() {
            if let FacilityCue::Serviced { finished, .. } = cue {
                announcements.push(*finished);
            }
        }
        for pulse in b.ability_pulses() {
            if let AbilityPulse::RepairFinished { unit, pad: 1 } = pulse {
                releases.push(*unit);
            }
        }
        b.clear_ability_pulses();
    }
    assert_eq!(releases, [2, 3, 4]);
    assert_eq!(b.entries.service_departures, 0);
    assert_eq!(announcements, [false, true, false, true, false, true]);
    assert_eq!(b.credits(), 82);
    for ui in 1..=3 {
        let u = b.units[ui];
        assert_eq!((u.hp, u.x, u.y), (300, 4 + ui as i32, 9));
        assert_eq!(b.entry_destination(u.id), None);
    }
}

#[test]
fn service_queue_uses_the_approach_and_yields_to_the_outgoing_vehicle() {
    // The same three vehicles approach from the east. The command
    // frame changes the waiting square, and with it the incoming turn.
    for (frame, waiting, headings, crossings) in [
        (28, (4, 7), [2880, 5760, 5760], [17, 5, 14]),
        (29, (8, 7), [2880, 2880, 2880], [17, 17, 27]),
        (85, (6, 9), [2880, 1440, 0], [17, 32, 27]),
    ] {
        let mut b = depot(&[(10, 6), (11, 6), (12, 6)]);
        b.set_drive_stop_radius(576);
        for _ in 0..frame {
            b.tick();
        }
        assert!(b.enter(&[2, 3, 4], 1, BuildingUse::Service));
        let (x, y) = waiting;
        for agent in &b.agents[2..=3] {
            assert_eq!(agent.order, Order::Move { x, y });
        }
        for (n, (heading, cross)) in headings.into_iter().zip(crossings).enumerate() {
            let ui = n + 1;
            let id = b.units[ui].id;
            for _ in 0..300 {
                b.tick();
                if b.units[ui].hp == 300 {
                    break;
                }
            }
            let u = b.units[ui];
            assert_eq!(u.hp, 300);
            assert_eq!(
                b.body_yaw32(id),
                Some(heading),
                "frame {frame}, vehicle {id}"
            );
            // Compare the physical centre. The drive reserves its
            // destination cell several ticks before entering it.
            for step in 1..=cross {
                b.tick();
                if step == 1 {
                    assert_eq!(
                        b.agents[ui].order,
                        Order::Move {
                            x: 5 + n as i32,
                            y: 9
                        }
                    );
                }
                let pos = b.surface_position(id).unwrap().0;
                if heading == 5760 && cross == 5 && step == 1 {
                    assert_eq!(pos[1] - u.y * 256, 40);
                }
                let cell = (
                    (pos[0] + 128).div_euclid(256),
                    (pos[1] + 128).div_euclid(256),
                );
                assert_eq!(
                    cell != (u.x, u.y),
                    step == cross,
                    "frame {frame}, vehicle {id}, step {step}"
                );
            }
        }
    }
}

#[test]
fn service_sealed_exit_waits_without_rebilling_or_repeating_cues() {
    let mut b = depot(&[(6, 3)]);
    assert!(b.enter(&[2], 1, BuildingUse::Service));
    wait_for_health(&mut b, 299);
    for (dx, dy) in exit_ring(3, 3) {
        let c = b.cell_index(5 + dx, 6 + dy).unwrap();
        b.blocked[c] = true;
    }
    wait_for_health(&mut b, 300);
    for _ in 0..40 {
        b.tick();
        assert!(b.facility_cues().is_empty());
        assert_eq!(b.entry_destination(2), Some(1));
        assert_eq!(b.agents[1].order, Order::Idle);
        assert_eq!(b.credits(), 94);
    }
    let c = b.cell_index(6, 9).unwrap();
    b.blocked[c] = false;
    b.tick();
    assert_eq!(b.entry_destination(2), None);
    assert_eq!(b.agents[1].order, Order::Move { x: 6, y: 9 });
    assert_eq!(b.credits(), 94);
    assert!(b.facility_cues().is_empty());
}

#[test]
fn service_unpaid_last_step_keeps_the_vehicle_until_payment() {
    let mut b = depot(&[(6, 3)]);
    b.set_economy(4);
    assert!(b.enter(&[2], 1, BuildingUse::Service));
    wait_for_health(&mut b, 299);
    for _ in 0..20 {
        b.tick();
        assert_eq!((b.credits(), b.units[1].hp), (0, 299));
        assert_eq!(b.entry_destination(2), Some(1));
        assert!(b.facility_cues().is_empty());
    }
    b.grant(2);
    wait_for_health(&mut b, 300);
    assert_eq!(b.credits(), 0);
    assert!(matches!(
        b.facility_cues(),
        [
            FacilityCue::Serviced {
                finished: false,
                ..
            },
            FacilityCue::Serviced { finished: true, .. },
        ]
    ));
    b.tick();
    assert_eq!(b.entry_destination(2), None);
}

#[test]
fn service_player_redirect_after_the_last_payment_supersedes_departure() {
    let mut b = depot(&[(6, 3)]);
    assert!(b.enter(&[2], 1, BuildingUse::Service));
    wait_for_health(&mut b, 300);
    assert_eq!(b.entries.service_departures, 1);
    b.move_to(&[2], 12, 7);
    assert_eq!(b.entries.service_departures, 0);
    b.tick();
    assert_eq!(b.entry_destination(2), None);
    assert_eq!(b.agents[1].order, Order::Move { x: 12, y: 7 });
}

#[test]
fn service_sync_tracks_the_visit_and_exit_without_changing_the_save_stamp() {
    let mut b = depot(&[(6, 3)]);
    assert!(b.enter(&[2], 1, BuildingUse::Service));
    wait_for_health(&mut b, 300);
    let saved = b.save_stamp();
    let ready = b.sync_stamp();
    let exit = b.entries.pending[0].next_service;
    for visit in [
        Some(Visit::Depart(Some((6, 9)))),
        Some(Visit::Depart(None)),
        Some(Visit::RepairAt {
            site: (6, 7),
            due: b.tick_count(),
        }),
        None,
    ] {
        b.entries.pending[0].next_service = visit;
        assert_ne!(b.sync_stamp(), ready);
        assert_eq!(b.save_stamp(), saved);
    }
    b.entries.pending[0].next_service = exit;
    assert_eq!(b.sync_stamp(), ready);
}
