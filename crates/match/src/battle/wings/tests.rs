use super::*;
use crate::rules::Sections;

#[test]
fn mixed_firing_phases_charge_only_actual_launches_without_reordering_events() {
    use rera21_sim::battle::{Shot, ShotContact};
    let shot = |from| Shot {
        from,
        to: 1,
        x: 0,
        y: 0,
        tx: 1,
        ty: 1,
        tick: 0,
        flight: 1,
        style: 2,
        anim: [0; 16],
        effect: Default::default(),
        beam: None,
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
    };
    let mut impact = shot(3);
    impact.effect.contact = ShotContact::Water;
    let mixed = [shot(7), shot(3), shot(9), impact, shot(3)];
    let mut ids = Vec::new();
    index_discharges(&mut ids, &mixed);
    assert_eq!(shots_from_count(&mixed, &ids, 3), 2);
    assert_eq!(shots_from_count(&mixed, &ids, 7), 1);
    assert_eq!(shots_from_count(&mixed, &ids, 8), 0);
    let ordered = [shot(3), impact, shot(7)];
    index_discharges(&mut ids, &ordered);
    assert!(ids.is_empty());
    assert_eq!(shots_from_count(&ordered, &ids, 3), 1);
}

impl Wings {
    fn push_test_launch(&mut self, launch: AirLaunch) {
        self.test_launches.push(launch);
    }
}

fn sections(entries: &[(&str, &[(&str, &str)])]) -> Sections {
    let mut map = Sections::new();
    for (name, pairs) in entries {
        map.insert(
            (*name).to_string(),
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        );
    }
    map
}

fn battle_host_target() -> (Battle, HashMap<u32, UnitMeta>, u32) {
    let battle = Battle::new(
        12,
        12,
        vec![
            Unit {
                id: 1,
                side: 0,
                x: 2,
                y: 2,
                hp: 400,
                kind: 1,
            },
            Unit {
                id: 2,
                side: 1,
                x: 10,
                y: 10,
                hp: 200,
                kind: 1,
            },
        ],
        vec![false; 144],
    );
    let mut meta = HashMap::new();
    meta.insert(
        1,
        UnitMeta {
            type_id: Some("CARRIER".into()),
            max_hp: Some(400),
            sight: Some(8),
        },
    );
    meta.insert(
        2,
        UnitMeta {
            type_id: Some("TARGET".into()),
            max_hp: Some(200),
            sight: Some(5),
        },
    );
    (battle, meta, 3)
}

fn seed_carrier(wings: &mut Wings, host: u32, target: u32, count: u16, ammo: u16) {
    let wing = WingRules {
        strike: None,
        alternate: false,
        slots: 1,
        aircraft: "ORCA".into(),
        count,
        ammo,
        reload: 5,
        regen: 7,
    };
    wings
        .carriers
        .insert(host, Carrier::from_wing(&wing, target).unwrap());
}

#[test]
fn order_on_the_service_boundary_is_accepted_after_that_visit() {
    assert_eq!(first_launch_visit(5 * HANGAR_VISIT), 6 * HANGAR_VISIT + 1);
    assert_eq!(
        first_launch_visit(5 * HANGAR_VISIT + 1),
        7 * HANGAR_VISIT + 1
    );
    assert_eq!(
        first_launch_visit(5 * HANGAR_VISIT + 2),
        7 * HANGAR_VISIT + 1
    );
}

#[test]
fn launched_leader_waits_for_independently_serviced_berths() {
    let mut wings = Wings::default();
    seed_carrier(&mut wings, 1, 2, 3, 1);
    let c = wings.carriers.get_mut(&1).unwrap();
    let now = hangar_visit(3 * HANGAR_VISIT);
    c.hangar.clear();
    assert_eq!(c.following_launch(now), None);
    c.servicing.push_back(now + 2 * LAUNCH_SPACING);
    assert_eq!(
        c.following_launch(now),
        Some(now + 2 * LAUNCH_SPACING + HANGAR_VISIT)
    );
    c.hangar.push_back(1);
    assert_eq!(c.following_launch(now), Some(now + LAUNCH_SPACING));
    c.hangar.clear();
    c.servicing[0] = now + 1;
    assert_eq!(c.following_launch(now), Some(now + LAUNCH_SPACING));
}

#[test]
fn berth_indicators_count_reloading_craft_and_wait_for_regeneration() {
    let wing = WingRules {
        strike: None,
        alternate: false,
        slots: 1,
        aircraft: "JET".into(),
        count: 3,
        ammo: 1,
        reload: 6,
        regen: 2,
    };
    let mut wings = Wings::default();
    assert_eq!(wings.docked(1, &wing), (3, 3));
    let mut host = Carrier::from_wing(&wing, 2).unwrap();
    host.hangar.pop_front();
    host.hangar[0] = 0;
    host.regen_left.push(2);
    wings.carriers.insert(1, host);
    assert_eq!(wings.docked(1, &wing), (2, 3));
    wings.decay_cooldowns();
    assert_eq!(wings.docked(1, &wing), (2, 3));
    wings.decay_cooldowns();
    assert_eq!(wings.docked(1, &wing), (3, 3));
}

#[test]
fn alternate_hull_tracks_last_departure_recovery_and_regeneration() {
    let mut wings = Wings::default();
    assert!(!wings.empty_hull(1));
    seed_carrier(&mut wings, 1, 2, 2, 1);
    let carrier = wings.carriers.get_mut(&1).unwrap();
    carrier.alternate = true;
    carrier.hangar.pop_front();
    assert!(!wings.empty_hull(1));
    wings.carriers.get_mut(&1).unwrap().hangar.pop_front();
    assert!(wings.empty_hull(1));
    wings.carriers.get_mut(&1).unwrap().hangar.push_back(0);
    assert!(
        !wings.empty_hull(1),
        "an unarmed craft still occupies its berth"
    );
    let carrier = wings.carriers.get_mut(&1).unwrap();
    carrier.hangar.clear();
    carrier.regen_left.push(2);
    wings.decay_cooldowns();
    assert!(wings.empty_hull(1));
    wings.decay_cooldowns();
    assert!(!wings.empty_hull(1));
    let carrier = wings.carriers.get_mut(&1).unwrap();
    carrier.alternate = false;
    carrier.hangar.clear();
    assert!(!wings.empty_hull(1));
}

fn hangar_ammos(carrier: &Carrier) -> Vec<u16> {
    carrier.hangar.iter().copied().collect()
}

fn air_push(carrier: &mut Carrier, slot: Airborne) -> bool {
    carrier.air.push(slot);
    true
}

fn spawn_bound_flyer(
    battle: &mut Battle,
    meta: &mut HashMap<u32, UnitMeta>,
    id: u32,
    host: u32,
    target: u32,
    x: i32,
    y: i32,
) {
    let craft = Unit {
        id,
        side: 0,
        x,
        y,
        hp: 100,
        kind: 1,
    };
    assert!(battle.reinforce_as(craft, MOBILITY_FLY));
    assert!(battle.sortie_attack(id, host, target));
    meta.insert(
        id,
        UnitMeta {
            type_id: Some("ORCA".into()),
            max_hp: Some(100),
            sight: Some(5),
        },
    );
}

#[test]
fn active_and_recalled_flights_adopt_the_latest_order_on_the_same_visit() {
    use rera21_sim::battle::{FixedWingProfile, OrderTarget, TARGETS_GROUND, UnitSpec};

    // Cover the normal weapon request, the in-flight redirect during
    // host reload, and a new dispatch while the old flight is returning.
    for (stop, dispatch, before_service) in [
        (false, true, None),
        (false, false, None),
        (true, true, None),
        (false, false, Some(3)),
        (false, false, Some(2)),
        (false, false, Some(1)),
    ] {
        let (mut battle, mut meta, mut next) = battle_host_target();
        let gun = UnitSpec {
            max_hp: 400,
            targets: TARGETS_GROUND,
            range_256: 16 * 256,
            damage: 1,
            rof: 150,
            speed: 0,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        };
        assert!(battle.configure(1, gun));
        assert!(battle.configure_wing(1, 1));
        let other = Unit {
            id: 3,
            x: 9,
            ..battle.units()[1]
        };
        assert!(battle.reinforce(other));
        for id in 1..=3 {
            assert!(battle.configure_guard(id, 0, true));
        }
        battle.attack(&[1], 2);
        battle.accept_wing_mission(1, 2);
        spawn_bound_flyer(&mut battle, &mut meta, 9, 1, 2, 8, 8);
        assert!(battle.configure(9, UnitSpec { speed: 12, ..gun }));
        assert!(battle.configure_craft(9, 1, 1, true));
        assert!(battle.start_deck_flight(
            9,
            FixedWingProfile {
                landing: Default::default(),
                attitude: Default::default(),
                speed: 12,
                turn_step32: 135,
                flight_level: 1500,
                initial_ammo: 0,
                ammo: 0,
                reload_ticks: 0,
                attack_rate_ticks: 14,
                slowdown_distance: 500,
            }
        ));
        assert!(battle.sortie_attack(9, 1, 2));
        let mut wings = Wings::default();
        seed_carrier(&mut wings, 1, 2, 1, 1);
        let c = wings.carriers.get_mut(&1).unwrap();
        c.flight_level = 1500;
        c.assigned = true;
        c.hangar.clear();
        c.air.push(Airborne {
            craft: 9,
            ammo: 1,
            return_to: None,
            returning: false,
            last_refresh: 0,
            staging: false,
            on_deck: false,
            pass_left: 2,
            pass_size: 5,
        });
        for _ in 0..3 {
            battle.tick();
            wings.tick(&mut battle, None, &mut meta, &mut next);
        }
        if stop {
            battle.stop(&[1]);
            wings.tick(&mut battle, None, &mut meta, &mut next);
            let recall = hangar_visit(battle.tick_count() + 1);
            while battle.tick_count() < recall {
                assert!(!wings.carriers[&1].air[0].returning);
                battle.tick();
                wings.tick(&mut battle, None, &mut meta, &mut next);
            }
            assert!(wings.carriers[&1].air[0].returning);
        }
        if let Some(lead) = before_service {
            let boundary = hangar_visit(battle.tick_count() + 1);
            while battle.tick_count() + lead < boundary {
                battle.tick();
                wings.tick(&mut battle, None, &mut meta, &mut next);
            }
            battle.attack(&[1], 3);
            // The host admits the order on its visit, then the weapon
            // offers it to the hangar. A coincident service went first.
            let expected = if lead > 2 {
                boundary
            } else {
                boundary + HANGAR_VISIT
            };
            while battle.tick_count() < expected {
                assert_eq!(
                    battle.player_order_target(9),
                    Some(OrderTarget::Attack { target: 2 })
                );
                assert!(!wings.carriers[&1].air[0].returning);
                battle.tick();
                wings.tick(&mut battle, None, &mut meta, &mut next);
            }
            assert_eq!(
                battle.player_order_target(9),
                Some(OrderTarget::Attack { target: 3 })
            );
            assert_eq!(wings.carriers[&1].air[0].last_refresh, expected);
            continue;
        }
        battle.attack(&[1], 3);
        if dispatch {
            wings.push_test_launch(AirLaunch { host: 1, target: 3 });
        }
        wings.tick(&mut battle, None, &mut meta, &mut next);
        let visit = hangar_visit(battle.tick_count() + 1);
        while battle.tick_count() < visit {
            assert_ne!(
                battle.player_order_target(9),
                Some(OrderTarget::Attack { target: 3 })
            );
            battle.tick();
            wings.tick(&mut battle, None, &mut meta, &mut next);
        }
        let slot = wings.carriers[&1].air[0];
        assert_eq!(
            battle.player_order_target(9),
            Some(OrderTarget::Attack { target: 3 })
        );
        assert_eq!((slot.craft, slot.pass_left, slot.ammo), (9, 2, 1));
        assert!(!slot.returning);
        assert_eq!(slot.last_refresh, visit);
        assert!(wings.launched.is_empty() && wings.deck.is_empty());
    }
}

#[test]
fn only_an_untouched_pass_is_ready_immediately_after_recovery() {
    let (mut battle, mut meta, mut next) = battle_host_target();
    battle.set_campaign(true);
    spawn_bound_flyer(&mut battle, &mut meta, 9, 1, 2, 8, 8);
    assert!(battle.configure_craft(9, 1, 1, true));
    let mut wings = Wings::default();
    seed_carrier(&mut wings, 1, 2, 1, 1);
    let c = wings.carriers.get_mut(&1).unwrap();
    c.flight_level = 1500;
    c.reload = 150;
    c.hangar.clear();
    let mut flight = Airborne {
        craft: 9,
        ammo: 1,
        return_to: None,
        returning: true,
        last_refresh: 0,
        staging: false,
        on_deck: false,
        pass_left: 5,
        pass_size: 5,
    };
    flight.abandon_pass(&mut battle);
    assert_eq!(battle.craft_ammo(9), Some(1));
    c.recover(flight, 51);
    assert!(c.servicing.is_empty());
    assert_eq!(c.hangar.pop_front(), Some(1));
    flight.pass_left = 1;
    c.air.push(flight);
    battle.scenario_destroy(&[2]);
    wings.tick(&mut battle, None, &mut meta, &mut next);
    let c = wings.carriers.get_mut(&1).unwrap();
    let interrupted = c.air.pop().unwrap();
    assert_eq!(battle.craft_ammo(9), Some(0));
    assert_eq!((interrupted.ammo, interrupted.pass_left), (0, 5));
    // Stop before the target dies preserves the unfinished pass in
    // flight, but the berth must replenish it just the same.
    c.recover(flight, 241);
    assert!(c.hangar.is_empty());
    assert_eq!(c.servicing.front(), Some(&391));
    assert_eq!(c.following_launch(241), Some(401));
}

#[test]
fn dock_near_home_clears_meta_and_starts_reload() {
    let (mut battle, mut meta, _) = battle_host_target();
    let mut next_id = 10;
    spawn_bound_flyer(&mut battle, &mut meta, 9, 1, 2, 2, 3);

    let mut wings = Wings::default();
    seed_carrier(&mut wings, 1, 2, 1, 2);
    {
        let carrier = wings.carriers.get_mut(&1).unwrap();
        carrier.hangar.clear();
        assert!(air_push(
            carrier,
            Airborne {
                craft: 9,
                ammo: 0,
                return_to: None,
                returning: true,
                last_refresh: 0,
                staging: false,
                on_deck: false,
                pass_left: 1,
                pass_size: 1,
            },
        ));
    }

    wings.tick(&mut battle, None, &mut meta, &mut next_id);

    assert!(
        battle.sortie_home(9).is_none(),
        "docked craft must leave sortie state"
    );
    assert_eq!(wings.deck, [DeckEvent::Recovery(1)]);
    assert!(!meta.contains_key(&9), "dock must clear unit meta");
    assert_eq!(hangar_ammos(wings.carriers.get(&1).unwrap()), vec![0]);
    assert_eq!(wings.carriers.get(&1).unwrap().air.len(), 0);
}

#[test]
fn reload_elapses_to_ready_with_full_ammo() {
    let (mut battle, mut meta, mut next_id) = battle_host_target();
    let mut wings = Wings::default();
    seed_carrier(&mut wings, 1, 2, 1, 3);
    // One round short of full — shared countdown elapses to a full-ammo Ready.
    let carrier = wings.carriers.get_mut(&1).unwrap();
    carrier.hangar[0] = 2;
    carrier.next_reload = Some(1);

    wings.tick(&mut battle, None, &mut meta, &mut next_id);
    assert_eq!(hangar_ammos(wings.carriers.get(&1).unwrap()), vec![3]);
}

#[test]
fn shared_reload_steps_ammo_zero_to_full_capacity_three() {
    let (mut battle, mut meta, mut next_id) = battle_host_target();
    let mut wings = Wings::default();
    seed_carrier(&mut wings, 1, 2, 1, 3);
    let carrier = wings.carriers.get_mut(&1).unwrap();
    carrier.reload = 2;
    carrier.hangar[0] = 0;
    carrier.next_reload = None;

    let mut seen = Vec::new();
    for _ in 0..8 {
        wings.tick(&mut battle, None, &mut meta, &mut next_id);
        let ammo = wings.carriers.get(&1).unwrap().hangar[0];
        if seen.last().copied() != Some(ammo) {
            seen.push(ammo);
        }
    }
    assert_eq!(
        seen,
        vec![0, 1, 2, 3],
        "shared rate must +1 per cycle, not one-shot fill"
    );
    assert_eq!(
        wings.carriers.get(&1).unwrap().next_reload,
        Some(2),
        "countdown keeps running while hangar occupied"
    );
}

#[test]
fn staggered_return_shares_one_countdown_each_cycle() {
    let (mut battle, mut meta, mut next_id) = battle_host_target();
    battle.set_campaign(true);
    let mut wings = Wings::default();
    seed_carrier(&mut wings, 1, 2, 2, 3);
    // Real same-side flyer with 1 remaining ammo; docks via recycle, not hand-filled Ready.
    spawn_bound_flyer(&mut battle, &mut meta, 9, 1, 2, 2, 3);
    {
        let carrier = wings.carriers.get_mut(&1).unwrap();
        carrier.reload = 3;
        carrier.hangar[0] = 0;
        carrier.hangar.truncate(1);
        carrier.air.clear();
        assert!(air_push(
            carrier,
            Airborne {
                craft: 9,
                ammo: 1,
                return_to: None,
                returning: false,
                last_refresh: 0,
                staging: false,
                on_deck: false,
                pass_left: 1,
                pass_size: 1,
            },
        ));
        carrier.next_reload = Some(1);
    }

    // First elapse: only pad 0 is docked → +1 for pad 0 only; craft still outbound.
    wings.tick(&mut battle, None, &mut meta, &mut next_id);
    assert_eq!(hangar_ammos(&wings.carriers[&1]), vec![1]);
    assert_eq!(wings.carriers[&1].air.len(), 1);
    assert!(!wings.carriers[&1].air[0].returning);
    assert_eq!(wings.carriers[&1].next_reload, Some(3));

    // Next tick: become returning (target lost), then real near-home dock mid-cycle.
    battle.scenario_destroy(&[2]);
    wings.tick(&mut battle, None, &mut meta, &mut next_id);
    assert_eq!(
        hangar_ammos(&wings.carriers[&1]),
        vec![1, 1],
        "dock appends remaining ammo at hangar rear"
    );
    assert_eq!(wings.carriers[&1].air.len(), 0);
    assert_eq!(wings.carriers[&1].next_reload, Some(2));

    wings.tick(&mut battle, None, &mut meta, &mut next_id);
    assert_eq!(wings.carriers[&1].next_reload, Some(1));
    wings.tick(&mut battle, None, &mut meta, &mut next_id);

    assert_eq!(
        hangar_ammos(&wings.carriers[&1]),
        vec![2, 2],
        "one shared pulse adds one round to each non-full pad"
    );
    let _ = next_id;
}

#[test]
fn reverse_return_only_one_armed_queues_ammo_at_head() {
    let (mut battle, mut meta, mut next_id) = battle_host_target();
    // Launch order A then B; both near home. B returns first (armed); A later docks empty.
    spawn_bound_flyer(&mut battle, &mut meta, 9, 1, 2, 2, 3);
    spawn_bound_flyer(&mut battle, &mut meta, 10, 1, 2, 3, 2);

    let mut wings = Wings::default();
    seed_carrier(&mut wings, 1, 2, 2, 3);
    {
        let carrier = wings.carriers.get_mut(&1).unwrap();
        carrier.hangar.clear();
        // A still outbound (has ammo, target live) so it does not dock this tick.
        assert!(air_push(
            carrier,
            Airborne {
                craft: 9,
                ammo: 2,
                return_to: None,
                returning: false,
                last_refresh: 0,
                staging: false,
                on_deck: false,
                pass_left: 1,
                pass_size: 1,
            },
        ));
        assert!(air_push(
            carrier,
            Airborne {
                craft: 10,
                ammo: 1,
                return_to: None,
                returning: true,
                last_refresh: 0,
                staging: false,
                on_deck: false,
                pass_left: 1,
                pass_size: 1,
            },
        ));
    }

    wings.tick(&mut battle, None, &mut meta, &mut next_id);
    assert_eq!(hangar_ammos(&wings.carriers[&1]), vec![1]);
    assert_eq!(wings.carriers[&1].air.len(), 1);
    assert_eq!(wings.carriers[&1].air[0].craft, 9);

    // Only one craft still has ammo in the hangar; A returns empty via real recycle.
    wings.carriers.get_mut(&1).unwrap().air[0].ammo = 0;
    wings.tick(&mut battle, None, &mut meta, &mut next_id);
    assert_eq!(
        hangar_ammos(&wings.carriers[&1]),
        vec![1, 0],
        "reverse dock must queue armed pad ahead of empty (not fixed-slot restore)"
    );
    assert_eq!(wings.carriers[&1].air.len(), 0);

    // Front has ammo — sortie head is not blocked by the empty rear pad.
    let ini = sections(&[
        ("AircraftTypes", &[("0", "ORCA")]),
        (
            "ORCA",
            &[
                ("Strength", "120"),
                ("Speed", "12"),
                ("Primary", "Gun"),
                ("Spawned", "yes"),
            ],
        ),
        (
            "Gun",
            &[
                ("Damage", "20"),
                ("ROF", "20"),
                ("Range", "3"),
                ("Projectile", "Invisible"),
                ("Warhead", "SA"),
            ],
        ),
        ("Invisible", &[("AG", "yes"), ("AA", "no")]),
        ("SA", &[("Verses", "100%,100%,100%,100%,100%,100%")]),
    ]);
    let rules = Rules::new(&ini);
    let before = battle.units().len();
    wings.push_test_launch(AirLaunch { host: 1, target: 2 });
    wings.tick(&mut battle, Some(&rules), &mut meta, &mut next_id);
    assert!(
        battle.units().len() > before,
        "armed hangar head must sortie despite empty rear"
    );
    assert_eq!(
        hangar_ammos(&wings.carriers[&1]),
        vec![0],
        "empty rear remains and becomes the new head"
    );
    let _ = next_id;
}

#[test]
fn regen_distinct_and_empty_hangar_clears_reload_clock() {
    let (mut battle, mut meta, mut next_id) = battle_host_target();
    let mut wings = Wings::default();
    seed_carrier(&mut wings, 1, 2, 2, 2);
    {
        let carrier = wings.carriers.get_mut(&1).unwrap();
        carrier.reload = 4;
        carrier.regen = 3;
        carrier.hangar[0] = 1;
        carrier.hangar.truncate(1);
        carrier.regen_left.push(3);
        carrier.next_reload = Some(2);
    }

    wings.tick(&mut battle, None, &mut meta, &mut next_id);
    assert_eq!(wings.carriers[&1].next_reload, Some(1));
    assert_eq!(wings.carriers[&1].regen_left.len(), 1);
    assert_eq!(wings.carriers[&1].regen_left[0], 2);

    // Empty hangar (no Ready) must drop the shared reload clock.
    {
        let c = wings.carriers.get_mut(&1).unwrap();
        c.hangar.clear();
        c.regen_left = vec![5, 2];
    }
    wings.tick(&mut battle, None, &mut meta, &mut next_id);
    assert!(
        wings.carriers[&1].next_reload.is_none(),
        "empty hangar resets shared reload"
    );
    assert_eq!(wings.carriers[&1].regen_left[0], 4);
    assert_eq!(wings.carriers[&1].regen_left[1], 1);

    // Regen pad completes to a full hangar entry and restarts the shared countdown.
    wings.tick(&mut battle, None, &mut meta, &mut next_id);
    assert_eq!(hangar_ammos(&wings.carriers[&1]), vec![2]);
    assert_eq!(wings.carriers[&1].regen_left.len(), 1);
    assert_eq!(wings.carriers[&1].regen_left[0], 3);
    assert_eq!(
        wings.carriers[&1].next_reload,
        Some(3),
        "occupied hangar restarts countdown from reload rate"
    );
    let _ = next_id;
}

#[test]
fn remaining_ammo_sortie_and_zero_head_blocks_queue() {
    let ini = sections(&[
        ("AircraftTypes", &[("0", "ORCA")]),
        (
            "ORCA",
            &[
                ("Strength", "120"),
                ("Speed", "12"),
                ("Primary", "Gun"),
                ("Spawned", "yes"),
            ],
        ),
        (
            "Gun",
            &[
                ("Damage", "20"),
                ("ROF", "20"),
                ("Range", "3"),
                ("Projectile", "Invisible"),
                ("Warhead", "SA"),
            ],
        ),
        ("Invisible", &[("AG", "yes"), ("AA", "no")]),
        ("SA", &[("Verses", "100%,100%,100%,100%,100%,100%")]),
    ]);
    let rules = Rules::new(&ini);
    let (mut battle, mut meta, mut next_id) = battle_host_target();
    let mut wings = Wings::default();
    seed_carrier(&mut wings, 1, 2, 2, 3);
    {
        let carrier = wings.carriers.get_mut(&1).unwrap();
        // Returned with leftover rounds — may sortie again without waiting for full.
        carrier.hangar[0] = 2;
        carrier.hangar[1] = 3;
        carrier.hangar.truncate(2);
    }
    wings.push_test_launch(AirLaunch { host: 1, target: 2 });
    wings.tick(&mut battle, Some(&rules), &mut meta, &mut next_id);
    assert_eq!(wings.carriers[&1].hangar.len(), 0);
    assert_eq!(wings.carriers[&1].air.len(), 2);
    assert_eq!(wings.carriers[&1].air[0].ammo, 2);
    assert_eq!(wings.carriers[&1].air[1].ammo, 3);

    // Zero-ammo head must not be skipped for a later loaded pad.
    let (mut battle2, mut meta2, mut next_id2) = battle_host_target();
    let mut wings2 = Wings::default();
    seed_carrier(&mut wings2, 1, 2, 2, 3);
    {
        let carrier = wings2.carriers.get_mut(&1).unwrap();
        carrier.hangar[0] = 0;
        carrier.hangar[1] = 3;
        carrier.hangar.truncate(2);
    }
    let before = battle2.units().len();
    wings2.push_test_launch(AirLaunch { host: 1, target: 2 });
    wings2.tick(&mut battle2, Some(&rules), &mut meta2, &mut next_id2);
    assert_eq!(
        battle2.units().len(),
        before,
        "zero-ammo head blocks the queue"
    );
    assert_eq!(hangar_ammos(&wings2.carriers[&1]), vec![0, 3]);
    assert_eq!(wings2.carriers[&1].air.len(), 0);
    let _ = (next_id, next_id2);
}

#[test]
fn lost_craft_starts_regen_not_idle_spawn() {
    let (mut battle, mut meta, mut next_id) = battle_host_target();
    let mut wings = Wings::default();
    seed_carrier(&mut wings, 1, 2, 1, 2);
    {
        let carrier = wings.carriers.get_mut(&1).unwrap();
        carrier.hangar.clear();
        assert!(air_push(
            carrier,
            Airborne {
                craft: 99,
                ammo: 2,
                return_to: None,
                returning: false,
                last_refresh: 0,
                staging: false,
                on_deck: false,
                pass_left: 1,
                pass_size: 1,
            },
        ));
    }
    let before = battle.units().len();
    wings.tick(&mut battle, None, &mut meta, &mut next_id);
    assert_eq!(battle.units().len(), before, "must not spawn idle pads");
    assert_eq!(wings.carriers.get(&1).unwrap().air.len(), 0);
    assert_eq!(wings.carriers.get(&1).unwrap().regen_left.len(), 1);
    assert_eq!(wings.carriers.get(&1).unwrap().regen_left[0], 7);
}

#[test]
fn host_gone_removes_carrier_and_crashes_living_craft() {
    let (mut battle, mut meta, mut next_id) = battle_host_target();
    battle.set_campaign(true);
    spawn_bound_flyer(&mut battle, &mut meta, 9, 1, 2, 5, 5);

    let mut wings = Wings::default();
    seed_carrier(&mut wings, 1, 2, 1, 2);
    {
        let carrier = wings.carriers.get_mut(&1).unwrap();
        carrier.hangar.clear();
        assert!(air_push(
            carrier,
            Airborne {
                craft: 9,
                ammo: 2,
                return_to: None,
                returning: false,
                last_refresh: 0,
                staging: false,
                on_deck: false,
                pass_left: 1,
                pass_size: 1,
            },
        ));
    }

    assert!(battle.configure_craft(9, 1, 1, true));
    assert!(battle.set_air_height(9, 15));
    battle.scenario_destroy(&[1]);
    wings.tick(&mut battle, None, &mut meta, &mut next_id);
    assert!(
        !wings.carriers.contains_key(&1),
        "dead host must drop carrier record"
    );
    assert!(!unit_alive(&battle, 9));
    assert!(!meta.contains_key(&9));
    let floor = battle.wreck_poses().next().unwrap().floor;
    for height in [15, 14, 12, 9, 5] {
        let wreck = battle.wreck_poses().next().unwrap();
        assert_eq!((wreck.id, wreck.position[2] - floor), (9, height));
        battle.tick();
        wings.tick(&mut battle, None, &mut meta, &mut next_id);
    }
    assert_eq!(battle.wreck_poses().count(), 0);
    assert!(battle.combat_visuals().iter().any(|event| event.target == 9
        && matches!(
            event.kind,
            rera21_sim::battle::CombatVisualKind::WreckImpact { .. }
        )));
}

#[test]
fn armed_aircraft_keeps_a_valid_attack_after_a_long_pause() {
    let (mut battle, mut meta, mut next_id) = battle_host_target();
    battle.set_campaign(true);
    for _ in 0..601 {
        battle.tick();
    }
    let tick = battle.tick_count();

    spawn_bound_flyer(&mut battle, &mut meta, 9, 1, 2, 8, 8);

    let mut wings = Wings::default();
    seed_carrier(&mut wings, 1, 2, 1, 2);
    {
        let carrier = wings.carriers.get_mut(&1).unwrap();
        carrier.hangar.clear();
        assert!(air_push(
            carrier,
            Airborne {
                craft: 9,
                ammo: 2,
                return_to: None,
                returning: false,
                last_refresh: tick,
                staging: false,
                on_deck: false,
                pass_left: 1,
                pass_size: 1,
            },
        ));
    }

    wings.tick(&mut battle, None, &mut meta, &mut next_id);
    assert_eq!(wings.carriers.get(&1).unwrap().air.len(), 1);
    let slot = wings.carriers.get(&1).unwrap().air[0];
    assert!(!slot.returning);
    assert_eq!(slot.ammo, 2);
    assert!(unit_alive(&battle, slot.craft));
    assert!(meta.contains_key(&slot.craft));
    // A real target loss still ends the attack immediately.
    wings.carriers.get_mut(&1).unwrap().target = 0;
    wings.tick(&mut battle, None, &mut meta, &mut next_id);
    assert!(wings.carriers[&1].air[0].returning);
}

#[test]
fn distant_live_returner_never_becomes_an_unearned_replacement() {
    let (mut battle, mut meta, _) = battle_host_target();
    battle.set_campaign(true);
    for _ in 0..2000 {
        battle.tick();
    }
    let tick = battle.tick_count();
    let mut next_id = 10;
    spawn_bound_flyer(&mut battle, &mut meta, 9, 1, 2, 8, 8);

    let mut wings = Wings::default();
    seed_carrier(&mut wings, 1, 2, 1, 2);
    {
        let carrier = wings.carriers.get_mut(&1).unwrap();
        carrier.hangar.clear();
        assert!(air_push(
            carrier,
            Airborne {
                craft: 9,
                ammo: 2,
                return_to: None,
                returning: true,
                last_refresh: tick,
                staging: false,
                on_deck: false,
                pass_left: 1,
                pass_size: 1,
            },
        ));
    }

    wings.tick(&mut battle, None, &mut meta, &mut next_id);
    let carrier = &wings.carriers[&1];
    assert!(carrier.regen_left.is_empty());
    assert!(carrier.hangar.is_empty());
    assert_eq!(carrier.air.len(), 1);
    assert_eq!(carrier.air[0].return_to, unit_pos(&battle, 1));
    assert!(meta.contains_key(&9));
    assert_eq!(battle.sortie_home(9), Some(1));
    assert!(unit_alive(&battle, 9));
}

fn strike_rules(trainable: &str, team: &str) -> Rules {
    Rules::new(&strike_sections(trainable, team))
}

fn strike_sections(trainable: &str, team: &str) -> Sections {
    sections(&[
        ("General", &[("VeteranRatio", "3"), ("FlightLevel", "600")]),
        ("VehicleTypes", &[("0", "CARRIER"), ("1", "TARGET")]),
        ("AircraftTypes", &[("0", "Fighter")]),
        (
            "CARRIER",
            &[
                ("Strength", "400"),
                ("Cost", "100"),
                ("Primary", "Spot"),
                ("AirstrikeTeam", team),
                ("AirstrikeTeamType", "Fighter"),
                ("AirstrikeRechargeTime", "30"),
            ],
        ),
        ("TARGET", &[("Cost", "300"), ("Strength", "200")]),
        (
            "Spot",
            &[
                ("Damage", "1"),
                ("Range", "16"),
                ("ROF", "4"),
                ("Warhead", "Marker"),
            ],
        ),
        ("Marker", &[("Airstrike", "yes")]),
        (
            "Fighter",
            &[
                ("Spawned", "yes"),
                ("Ammo", "1"),
                ("Trainable", trainable),
                ("Cost", "100"),
                ("Strength", "120"),
                ("Speed", "16"),
                ("Primary", "Missile"),
            ],
        ),
        (
            "Missile",
            &[
                ("Damage", "300"),
                ("Range", "4"),
                ("Projectile", "Invisible"),
            ],
        ),
        ("Invisible", &[("AG", "yes")]),
    ])
}

#[test]
fn airstrike_stop_after_release_preserves_the_entire_salvo_in_flight() {
    use crate::battle::support::Support;
    use rera21_sim::battle::AirliftStage;

    let mut ini = strike_sections("no", "1");
    ini.get_mut("Missile").unwrap().extend([
        ("Burst".into(), "2".into()),
        ("ROF".into(), "10".into()),
        ("Speed".into(), "70".into()),
    ]);
    ini.get_mut("Invisible")
        .unwrap()
        .extend([("Arm".into(), "2".into()), ("ROT".into(), "100".into())]);
    let rules = Rules::new(&ini);
    let (mut battle, mut meta, mut next) = battle_host_target();
    for (id, name) in [(1, "CARRIER"), (2, "TARGET")] {
        assert!(configure_techno(&mut battle, id, rules.get(name).unwrap()));
        assert!(battle.configure_guard(id, 0, true));
    }
    let support = Support::default();
    let mut wings = Wings::default();
    let plane = next;
    battle.attack(&[1], 2);
    let mut fired = false;
    for _ in 0..180 {
        battle.tick_with_environment(|world| wings.refresh_formations(world));
        wings.strike_tick(&mut battle, Some(&rules), &support, &mut meta, &mut next);
        let rounds = battle.shots().iter().filter(|s| s.from == plane).count();
        if rounds > 0 {
            assert!(!fired);
            assert_eq!(rounds, 2);
            assert_eq!(battle.aircraft_ammo(plane), Some((0, 1)));
            // Releasing the last round still leaves the aircraft in its attack arc.
            assert_eq!(battle.airlift_stage(plane), Some(AirliftStage::Inbound));
            assert!(unit_alive(&battle, 2));
            battle.stop(&[1]);
            fired = true;
        } else if fired {
            assert_eq!(wings.designated_targets().next(), None);
            if !unit_alive(&battle, 2) {
                break;
            }
        }
    }
    assert!(fired);
    assert!(!unit_alive(&battle, 2));
    assert_eq!(next, plane + 1);
}

#[test]
fn airstrike_kill_counts_for_the_house_and_only_trains_the_firing_plane() {
    use crate::battle::{abilities::SessionAbilities, support::Support};
    use rera21_sim::battle::{CampaignEvent, VeteranLevel};

    for (trainable, rank) in [("no", VeteranLevel::None), ("yes", VeteranLevel::Veteran)] {
        // Either unit could earn a whole rank from this kill. The sortie
        // link schedules departure but does not redirect the reward.
        let rules = strike_rules(trainable, "1");
        let (mut battle, mut meta, mut next) = battle_host_target();
        battle.set_campaign(true);
        for (id, name) in [(1, "CARRIER"), (2, "TARGET")] {
            assert!(configure_techno(&mut battle, id, rules.get(name).unwrap()));
        }
        let mut abilities = SessionAbilities::new(Some(&rules), &mut battle, &meta);
        let mut wings = Wings::default();
        let support = Support::default();
        let plane = next;
        battle.attack(&[1], 2);
        for _ in 0..160 {
            battle.tick();
            if !unit_alive(&battle, 2) {
                break;
            }
            wings.strike_tick(&mut battle, Some(&rules), &support, &mut meta, &mut next);
            for id in wings.launched.drain(..) {
                assert!(abilities.bind_unit(&mut battle, &meta, Some(&rules), id, 0));
            }
        }
        assert_eq!(battle.sortie_home(plane), Some(1));
        assert!(
            battle
                .campaign_events()
                .contains(&CampaignEvent::Destroyed {
                    id: 2,
                    attacker: plane,
                })
        );
        assert_eq!(battle.mission_kills(), 1);
        assert_eq!(battle.veteran_level(1), Some(VeteranLevel::None));
        assert_eq!(battle.veteran_level(plane), Some(rank));
    }
}

#[test]
fn airstrike_recall_and_redesignation_reuse_the_armed_plane() {
    use crate::battle::support::Support;
    use rera21_sim::battle::{AirliftStage, OrderTarget};

    let rules = strike_rules("no", "1");
    let support = Support::default();
    // No follow-up, assignment to another target, and a new flare after Stop.
    for (stop, redirect) in [
        (true, None),
        (false, Some(3)),
        (true, Some(2)),
        (true, Some(3)),
    ] {
        let (mut battle, mut meta, mut next) = battle_host_target();
        let other = Unit {
            id: next,
            x: 7,
            ..battle.units()[1]
        };
        assert!(battle.reinforce(other));
        next += 1;
        for (id, name) in [(1, "CARRIER"), (2, "TARGET"), (3, "TARGET")] {
            assert!(configure_techno(&mut battle, id, rules.get(name).unwrap()));
            assert!(battle.configure_guard(id, 0, true));
        }
        let plane = next;
        let mut wings = Wings::default();
        let mut step = |battle: &mut Battle, wings: &mut Wings| {
            battle.tick_with_environment(|world| wings.refresh_formations(world));
            wings.strike_tick(battle, Some(&rules), &support, &mut meta, &mut next);
        };
        battle.attack(&[1], 2);
        for _ in 0..22 {
            step(&mut battle, &mut wings);
        }
        assert_eq!(wings.designated_targets().next(), Some((1, 2)));
        assert_eq!(battle.aircraft_ammo(plane), Some((1, 1)));
        if stop {
            battle.stop(&[1]);
            step(&mut battle, &mut wings);
            assert_eq!(wings.designated_targets().next(), None);
            assert_eq!(battle.airlift_stage(plane), Some(AirliftStage::Departing));
        }
        if let Some(target) = redirect {
            battle.attack(&[1], target);
            for _ in 0..12 {
                step(&mut battle, &mut wings);
                if wings.designated_targets().next() == Some((1, target)) {
                    break;
                }
            }
            assert_eq!(wings.designated_targets().next(), Some((1, target)));
            assert_eq!(battle.airlift_stage(plane), Some(AirliftStage::Inbound));
            assert_eq!(
                battle.player_order_target(plane),
                Some(OrderTarget::Attack { target })
            );
        }
        for _ in 0..200 {
            step(&mut battle, &mut wings);
            if !unit_alive(&battle, plane) {
                break;
            }
        }
        assert!(!unit_alive(&battle, plane));
        assert_eq!(next, plane + 1);
        assert_eq!(unit_alive(&battle, 2), redirect != Some(2));
        assert_eq!(unit_alive(&battle, 3), redirect != Some(3));
    }
}

fn airborne_pair(rules: &Rules) -> (Battle, Wings, HashMap<u32, UnitMeta>, u32) {
    let support = crate::battle::support::Support::default();
    let (mut battle, mut meta, mut next) = battle_host_target();
    battle.set_campaign(true);
    for (id, name) in [(1, "CARRIER"), (2, "TARGET")] {
        assert!(configure_techno(&mut battle, id, rules.get(name).unwrap()));
        assert!(battle.configure_guard(id, 0, true));
    }
    let mut wings = Wings::default();
    battle.attack(&[1], 2);
    for _ in 0..10 {
        battle.tick_with_environment(|world| wings.refresh_formations(world));
        wings.strike_tick(&mut battle, Some(rules), &support, &mut meta, &mut next);
    }
    assert_eq!(wings.strikes[&1].planes, [3, 4]);
    // Formation members share an entry but fly their own attack runs.
    assert_ne!(
        (unit_pos(&battle, 3), battle.aircraft_offset_256(3)),
        (unit_pos(&battle, 4), battle.aircraft_offset_256(4))
    );
    (battle, wings, meta, next)
}

#[test]
fn airstrike_rejected_or_uneven_team_retires_without_a_stale_marker() {
    use rera21_sim::battle::AirliftStage;
    let rules = strike_rules("no", "2");
    for uneven in [false, true] {
        let (mut battle, mut wings, _, _) = airborne_pair(&rules);
        let call = wings.strikes.get_mut(&1).unwrap();
        if uneven {
            // One formation member has already discharged its load.
            battle.recall_airstrike(4, call.edge, true);
        } else {
            // The second plane can no longer take orders from this house.
            assert_eq!(battle.scenario_transfer(&[4], 1), [4]);
        }
        call.retask(&mut battle, 1, 2);
        assert_eq!(wings.designated_targets().next(), None);
        for id in [3, 4] {
            assert_eq!(battle.airlift_stage(id), Some(AirliftStage::Departing));
            assert_eq!(battle.aircraft_ammo(id), Some((u16::from(!uneven), 1)));
        }
    }
}

#[test]
fn airstrike_same_target_recharge_starts_with_the_last_loss() {
    let rules = strike_rules("no", "2");
    let support = crate::battle::support::Support::default();
    let (mut battle, mut wings, mut meta, mut next) = airborne_pair(&rules);
    let mut step = |battle: &mut Battle, wings: &mut Wings| {
        battle.tick_with_environment(|world| wings.refresh_formations(world));
        wings.strike_tick(battle, Some(&rules), &support, &mut meta, &mut next);
    };
    battle.scenario_destroy(&[3]);
    for _ in 0..10 {
        step(&mut battle, &mut wings);
    }
    assert_eq!(wings.strikes[&1].planes, [4]);
    battle.scenario_destroy(&[4]);
    step(&mut battle, &mut wings);
    let last_loss = battle.tick_count();
    assert_eq!(wings.strikes[&1].returned_at, last_loss);
    let recharge = rules.get("CARRIER").unwrap().wing.as_ref().unwrap().reload;
    while battle.tick_count() + 1 < last_loss + u32::from(recharge) {
        step(&mut battle, &mut wings);
        assert!(wings.strikes[&1].planes.is_empty());
    }
    for _ in 0..20 {
        step(&mut battle, &mut wings);
        if !wings.strikes[&1].planes.is_empty() {
            break;
        }
    }
    assert_eq!(wings.strikes[&1].planes, [5, 6]);
}

#[test]
fn launch_request_spawns_all_ready_pads_once() {
    let ini = sections(&[
        ("AircraftTypes", &[("0", "ORCA")]),
        (
            "ORCA",
            &[
                ("Strength", "120"),
                ("Speed", "12"),
                ("Primary", "Gun"),
                ("Spawned", "yes"),
            ],
        ),
        (
            "Gun",
            &[
                ("Damage", "20"),
                ("ROF", "20"),
                ("Range", "3"),
                ("Projectile", "Invisible"),
                ("Warhead", "SA"),
            ],
        ),
        ("Invisible", &[("AG", "yes"), ("AA", "no")]),
        ("SA", &[("Verses", "100%,100%,100%,100%,100%,100%")]),
    ]);
    let rules = Rules::new(&ini);
    assert!(rules.get("ORCA").is_some());

    let (mut battle, mut meta, mut next_id) = battle_host_target();
    let _ = battle.configure_wing(1, 1);
    let mut wings = Wings::default();
    seed_carrier(&mut wings, 1, 2, 21, 301);
    wings.push_test_launch(AirLaunch { host: 1, target: 2 });

    wings.tick(&mut battle, Some(&rules), &mut meta, &mut next_id);

    assert!(
        wings
            .launched
            .iter()
            .copied()
            .eq(wings.carriers[&1].air.iter().map(|s| s.craft))
    );
    assert_eq!(wings.deck.len(), wings.launched.len());
    assert!(
        wings
            .deck
            .iter()
            .all(|event| *event == DeckEvent::Launch(1))
    );
    for &craft in &wings.launched {
        assert_eq!(battle.craft_load(craft), Some((301, 301)));
    }
    assert_eq!(
        wings.carriers[&1].air.len(),
        21,
        "one launch must empty all ready pads"
    );
    assert_eq!(wings.carriers[&1].hangar.len(), 0);
    for slot in &wings.carriers[&1].air {
        let id = slot.craft;
        assert_eq!(battle.sortie_home(id), Some(1));
        assert!(meta.contains_key(&id));
        assert_eq!(battle.craft_ammo(id), Some(301));
    }
    let units_after = battle.units().len();
    wings.push_test_launch(AirLaunch { host: 1, target: 2 });
    wings.tick(&mut battle, Some(&rules), &mut meta, &mut next_id);
    assert_eq!(battle.units().len(), units_after);
}

#[test]
fn empty_aircraft_name_rejects_carrier() {
    let wing = WingRules {
        strike: None,
        alternate: false,
        slots: 1,
        aircraft: String::new(),
        count: 2,
        ammo: 2,
        reload: 10,
        regen: 10,
    };
    assert!(Carrier::from_wing(&wing, 2).is_none());
}

#[test]
fn chebyshev_dock_threshold() {
    assert_eq!(chebyshev(0, 0, 0, 0), 0);
    assert_eq!(chebyshev(2, 2, 2, 3), 1);
    assert_eq!(chebyshev(2, 2, 4, 2), 2);
}

#[test]
fn target_same_side_is_invalid() {
    let battle = Battle::new(
        4,
        4,
        vec![
            Unit {
                id: 1,
                side: 0,
                x: 0,
                y: 0,
                hp: 10,
                kind: 1,
            },
            Unit {
                id: 2,
                side: 0,
                x: 1,
                y: 1,
                hp: 10,
                kind: 1,
            },
        ],
        vec![false; 16],
    );
    assert!(!target_attackable(&battle, 1, 2));
    assert!(!target_attackable(&battle, 1, 99));
}

#[test]
fn skirmish_wing_rejects_ally_allows_side_four() {
    let mut battle = Battle::new(
        8,
        8,
        vec![
            Unit {
                id: 1,
                side: 0,
                x: 0,
                y: 0,
                hp: 100,
                kind: 1,
            },
            Unit {
                id: 2,
                side: 1,
                x: 2,
                y: 2,
                hp: 100,
                kind: 1,
            },
            Unit {
                id: 3,
                side: 4,
                x: 5,
                y: 5,
                hp: 100,
                kind: 1,
            },
        ],
        vec![false; 64],
    );
    assert!(battle.set_skirmish_teams(&[(0, 1), (1, 1), (4, 0)]));
    assert!(
        !target_attackable(&battle, 1, 2),
        "same-team seat must not stay wing-attackable"
    );
    assert!(
        target_attackable(&battle, 1, 3),
        "hostile side 4 must remain wing-attackable"
    );
    assert!(
        !target_attackable(&battle, 1, 1),
        "self target stays invalid"
    );
}

#[test]
fn campaign_wing_keeps_legacy_ally_gate() {
    let mut battle = Battle::new(
        6,
        6,
        vec![
            Unit {
                id: 1,
                side: 0,
                x: 0,
                y: 0,
                hp: 100,
                kind: 1,
            },
            Unit {
                id: 2,
                side: 2,
                x: 1,
                y: 1,
                hp: 100,
                kind: 1,
            },
            Unit {
                id: 3,
                side: 1,
                x: 4,
                y: 4,
                hp: 100,
                kind: 1,
            },
        ],
        vec![false; 36],
    );
    battle.set_campaign(true);
    assert!(!battle.skirmish_configured());
    assert!(!target_attackable(&battle, 1, 2));
    assert!(target_attackable(&battle, 1, 3));
}
