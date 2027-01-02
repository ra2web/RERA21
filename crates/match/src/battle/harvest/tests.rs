use super::*;
use crate::battle::foundation::Foundation;
use crate::rules::Sections;
use rera21_sim::battle::{KIND_BASE, KIND_TANK, SIDE_ENEMY, SIDE_PLAYER, Unit};
use std::collections::BTreeMap;

fn meta_entry(id: u32, type_id: &str) -> (u32, UnitMeta) {
    (
        id,
        UnitMeta {
            type_id: Some(type_id.to_string()),
            max_hp: None,
            sight: None,
        },
    )
}

fn insert_meta(map: &mut HashMap<u32, UnitMeta>, id: u32, type_id: &str) {
    let (k, v) = meta_entry(id, type_id);
    map.insert(k, v);
}

fn test_rules() -> Rules {
    let mut sections: Sections = BTreeMap::new();
    sections.insert(
        "VehicleTypes".into(),
        vec![("0".into(), "HARV".into()), ("1".into(), "CMIN".into())],
    );
    sections.insert(
        "BuildingTypes".into(),
        vec![("0".into(), "GAREFN".into()), ("1".into(), "NAREFN".into())],
    );
    sections.insert(
        "HARV".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Harvester".into(), "yes".into()),
            ("Speed".into(), "4".into()),
        ],
    );
    sections.insert(
        "CMIN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("ResourceGatherer".into(), "yes".into()),
        ],
    );
    sections.insert(
        "GAREFN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Refinery".into(), "yes".into()),
        ],
    );
    sections.insert(
        "NAREFN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Refinery".into(), "yes".into()),
        ],
    );
    Rules::new(&sections)
}

/// Profiled miners: HARV storage 2 (no chrono), CMIN storage 3 + teleporter.
fn profile_rules(max_recall: &str) -> Rules {
    let mut sections: Sections = BTreeMap::new();
    sections.insert(
        "VehicleTypes".into(),
        vec![("0".into(), "HARV".into()), ("1".into(), "CMIN".into())],
    );
    sections.insert(
        "BuildingTypes".into(),
        vec![("0".into(), "GAREFN".into()), ("1".into(), "NAREFN".into())],
    );
    sections.insert(
        "General".into(),
        vec![("ChronoHarvTooFarDistance".into(), max_recall.into())],
    );
    sections.insert("Riparius".into(), vec![("Value".into(), "25".into())]);
    sections.insert("Cruentus".into(), vec![("Value".into(), "50".into())]);
    sections.insert(
        "HARV".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Harvester".into(), "yes".into()),
            ("Storage".into(), "2".into()),
            ("Speed".into(), "4".into()),
        ],
    );
    sections.insert(
        "CMIN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Harvester".into(), "yes".into()),
            ("Storage".into(), "3".into()),
            ("Teleporter".into(), "yes".into()),
        ],
    );
    sections.insert(
        "GAREFN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Refinery".into(), "yes".into()),
        ],
    );
    sections.insert(
        "NAREFN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Refinery".into(), "yes".into()),
        ],
    );
    Rules::new(&sections)
}

fn open_battle(units: Vec<Unit>) -> Battle {
    let w = 12;
    let h = 12;
    let blocked = vec![false; (w * h) as usize];
    let mut battle = Battle::new(w, h, units, blocked);
    battle.set_economy(1000);
    battle
}

#[test]
fn economic_roles_refresh_across_morph_worker_capture_buildup_and_birth() {
    use rera21_sim::battle::KIND_INFANTRY;
    let sections: Sections = serde_json::from_value(serde_json::json!({
        "InfantryTypes": [["0", "DIG"], ["1", "CREW"]],
        "VehicleTypes": [["0", "FERRY"]],
        "BuildingTypes": [["0", "COMPLEX"], ["1", "PLANT"]],
        "DIG": [["Strength", "100"], ["ResourceGatherer", "yes"]],
        "CREW": [["Strength", "100"]],
        "FERRY": [["Strength", "300"], ["Refinery", "yes"]],
        "COMPLEX": [["Strength", "500"], ["Refinery", "yes"], ["OrePurifier", "yes"],
                    ["Harvester", "yes"], ["Enslaves", "CREW"], ["SlavesNumber", "1"]],
        "PLANT": [["Strength", "500"], ["Refinery", "yes"], ["OrePurifier", "yes"]]
    }))
    .unwrap();
    let rules = Rules::new(&sections);
    let unit = |id, side, kind, x| Unit {
        id,
        side,
        kind,
        x,
        y: 4,
        hp: 100,
    };
    let mut b = open_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1),
        unit(2, SIDE_ENEMY, KIND_TANK, 8),
        unit(3, SIDE_PLAYER, KIND_BASE, 4),
    ]);
    let mut meta = HashMap::from([
        meta_entry(1, "CREW"),
        meta_entry(2, "FERRY"),
        meta_entry(3, "COMPLEX"),
    ]);
    let mut h = Harvest::default();
    h.prepare(&mut b, &rules, &meta);
    assert!(h.slaves.is_master(3));
    assert!(h.miners.is_empty(), "a crew master must not also auto-mine");
    assert_eq!(h.docks.settle_purifiers(&rules, SIDE_PLAYER, 1, 100), 125);
    assert_eq!(
        h.docks.find_pad(&rules, &meta, (1, 4), SIDE_ENEMY, 1, None),
        Some((8, 4))
    );
    assert_eq!(
        h.docks
            .find_pad(&rules, &meta, (1, 4), SIDE_PLAYER, 1, None),
        Some((4, 4))
    );

    insert_meta(&mut meta, 1, "dig");
    insert_meta(&mut meta, 3, "PLANT");
    assert!(b.begin_buildup(3, 3));
    h.prepare(&mut b, &rules, &meta);
    assert!(!h.slaves.is_master(3));
    assert_eq!(h.miners[&1].side, SIDE_PLAYER);
    assert_eq!(h.docks.settle_purifiers(&rules, SIDE_PLAYER, 1, 100), 100);
    assert_eq!(
        h.docks
            .find_pad(&rules, &meta, (1, 4), SIDE_PLAYER, 1, None),
        None
    );

    assert!(b.power_capture(1, SIDE_ENEMY));
    assert!(b.reinforce(unit(4, SIDE_PLAYER, KIND_INFANTRY, 10)));
    insert_meta(&mut meta, 4, "DIG");
    h.prepare(&mut b, &rules, &meta);
    assert_eq!(h.miners[&1].side, SIDE_ENEMY);
    assert_eq!(h.miners[&4].side, SIDE_PLAYER);
    assert_eq!(h.miners.len(), 2);
}

#[test]
fn new_ignores_non_positive_and_merges_cells() {
    let h = Harvest::new(&[[1, 2, 3], [1, 2, 4], [5, 5, 0], [6, 6, -1]]);
    assert_eq!(h.field.ore.get(&(1, 2)).copied(), Some(7));
    assert!(!h.field.ore.contains_key(&(5, 5)));
    assert!(h.depleted().is_empty());
}

#[test]
fn depleted_reports_sorted_cells_after_gather() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 3,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 1,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    let mut harvest = Harvest::new(&[[3, 3, 2], [8, 8, 5]]);

    // Stand on ore: two gather ticks drain the cell.
    harvest.tick(&mut b, &rules, &meta);
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.depleted(), vec![[3, 3]]);
    assert!(!harvest.field.ore.contains_key(&(3, 3)));
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(2));
}

#[test]
fn resumed_search_dispatches_on_the_due_drive_visit() {
    let rules = profile_rules("12");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    for after_unload in [false, true] {
        let mut b = open_battle(vec![Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_TANK,
        }]);
        b.set_campaign(true);
        let mut harvest = Harvest::new(&[]);
        harvest.set_map_ore(&[[9, 0, 9, 25]]);
        harvest.bind_player_miners(&mut b, &rules, &meta, &[]);
        if after_unload {
            harvest.miners.get_mut(&1).unwrap().clock = WorkClock::Restart(2);
        } else {
            harvest.interrupt(&[1], b.tick_count());
        }
        harvest.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
        assert!(b.order_idle(1));
        b.tick();
        harvest.tick(&mut b, &rules, &meta);
        assert!(b.order_idle(1));

        harvest.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
        assert_eq!(harvest.miners[&1].target_ore, Some((9, 0)));
        assert_eq!(harvest.miners[&1].last_move_tick, Some(2));
        assert!(!b.order_idle(1));
        b.tick();
        assert_eq!((b.units()[0].x, b.units()[0].y), (1, 0));
        harvest.tick(&mut b, &rules, &meta);
        assert_eq!(harvest.miners[&1].phase, Phase::MovingToOre);
        assert_eq!(harvest.miners[&1].last_move_tick, Some(2));
        assert!(harvest.miners[&1].is_empty());
        assert!(harvest.field.dirty.is_empty());
    }
}

#[test]
fn cutter_exhaustion_starts_the_next_drive_without_a_second_pickup() {
    let rules = map_ore_rules("8");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    let mut b = open_battle(vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 4,
        y: 4,
        hp: 100,
        kind: KIND_TANK,
    }]);
    b.set_campaign(true);
    let mut h = Harvest::new(&[]);
    h.set_map_ore(&[[4, 4, 1, 20], [7, 4, 3, 20]]);
    h.bind_player_miners(&mut b, &rules, &meta, &[]);
    h.tick(&mut b, &rules, &meta);
    for tick in 1..=38 {
        h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
        if tick == 38 {
            assert_eq!(h.miners[&1].target_ore, Some((7, 4)));
            assert_eq!(h.miners[&1].last_move_tick, Some(tick));
            assert!(!b.order_idle(1));
        }
        b.tick();
        h.tick(&mut b, &rules, &meta);
        assert_eq!(h.miners[&1].loads, u32::from(tick >= 19));
    }
    assert!(h.field.depleted.contains(&(4, 4)));
    assert_eq!(h.field.ore[&(7, 4)], 4);
}

#[test]
fn player_order_on_the_restart_tick_keeps_control() {
    let rules = profile_rules("12");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    let mut b = open_battle(vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 0,
        y: 0,
        hp: 100,
        kind: KIND_TANK,
    }]);
    b.set_campaign(true);
    let mut harvest = Harvest::new(&[]);
    harvest.set_map_ore(&[[9, 0, 9, 25]]);
    harvest.bind_player_miners(&mut b, &rules, &meta, &[]);
    harvest.interrupt(&[1], b.tick_count());
    b.tick();
    b.move_to(&[1], 0, 9);
    harvest.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
    assert!(harvest.miners[&1].target_ore.is_none());
    b.tick();
    assert_eq!((b.units()[0].x, b.units()[0].y), (0, 1));
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.miners[&1].phase, Phase::Interrupted);
}

#[test]
fn manual_route_stays_in_control_until_arrival_then_resumes_at_new_field() {
    let rules = profile_rules("12");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    let mut b = open_battle(vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 0,
        y: 0,
        hp: 100,
        kind: KIND_TANK,
    }]);
    b.set_campaign(true);
    let mut harvest = Harvest::new(&[]);
    harvest.set_map_ore(&[[0, 0, 9, 25], [10, 0, 9, 25]]);
    for _ in 0..19 {
        harvest.tick(&mut b, &rules, &meta);
        assert_eq!(harvest.miners[&1].cargo, 0, "cut still in progress");
        assert!(harvest.field.dirty.is_empty());
        b.tick();
    }
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.miners[&1].cargo, 25);
    b.move_to(&[1], 9, 0);
    harvest.interrupt(&[1], b.tick_count());
    // No synthetic timer may retract a live route.
    for _ in 0..200 {
        if !b.worker_order_active(1) {
            break;
        }
        harvest.tick(&mut b, &rules, &meta);
        assert_eq!(harvest.miners[&1].phase, Phase::Interrupted);
        assert_eq!(harvest.miners[&1].cargo, 25);
        b.tick();
    }
    assert_eq!(b.units()[0].x, 9);
    for _ in 0..80 {
        harvest.tick(&mut b, &rules, &meta);
        if harvest.miners[&1].cargo > 25 {
            break;
        }
        b.tick();
    }
    assert_eq!(harvest.field.stock((0, 0)), 9);
    assert_eq!(harvest.field.stock((10, 0)), 9);
}

#[test]
fn unload_near_refinery_grants_without_spawning_credits_from_nothing() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    // GAREFN is 4x3 at anchor (2,2) → footprint [2..5]x[2..4], dock (5,3).
    // Park adjacent to the footprint edge (not map 0,0, not sitting idle on ore).
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 6,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    let before = b.credits();
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(6, 3, 0, SIDE_PLAYER, None);
        m.cargo = 7;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((2, 2));
        m
    });

    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(b.credits(), before + 7);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(0));
    assert!(harvest.miners.get(&1).unwrap().is_empty());
}

#[test]
fn no_refinery_keeps_cargo_and_does_not_grant() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");

    let units = vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 3,
        y: 3,
        hp: 100,
        kind: KIND_TANK,
    }];
    let mut b = open_battle(units);
    let before = b.credits();
    let mut harvest = Harvest::new(&[[3, 3, 1]]);
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(1));
    assert_eq!(b.credits(), before);
}

#[test]
fn dead_harvester_is_reaped() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");

    let units = vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 0,
        y: 0,
        hp: 100,
        kind: KIND_TANK,
    }];
    let mut b = open_battle(units);
    let mut harvest = Harvest::new(&[[2, 2, 5]]);
    harvest.tick(&mut b, &rules, &meta);
    assert!(harvest.miners.contains_key(&1));

    // Simulate death with a fresh battle that only holds a zero-hp hull.
    let dead = vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 0,
        y: 0,
        hp: 0,
        kind: KIND_TANK,
    }];
    let mut b = Battle::new(4, 4, dead, vec![false; 16]);
    b.set_economy(0);
    harvest.tick(&mut b, &rules, &meta);
    assert!(!harvest.miners.contains_key(&1));
}

#[test]
fn named_cmin_counts_as_harvester_without_flag_conflict() {
    assert!(named_harvester("cmin"));
    assert!(named_refinery("narefn"));
    let rules = test_rules();
    assert!(is_harvester("CMIN", &rules));
    assert!(is_refinery("NAREFN", &rules));
}

#[test]
fn automatic_search_compares_entire_deposits_within_the_first_standable_ring() {
    let mut field = OreField::default();
    for d in [1, 2, 5] {
        field.set_map_ore(&[[6 - d, 6, 1, 50], [6 + d, 6, 11, 25], [6, 0, 11, 1000]]);
        let best = (6 + d, 6);
        assert_eq!(field.scan((6, 6), 9, None, |_, _| true), Some(best));
        assert_eq!(field.scan((6, 6), d as u16, None, |_, _| true), None);
        assert_eq!(
            field.scan((6, 6), 6, Some(best), |_, _| true),
            Some((6 - d, 6))
        );
        assert_eq!(field.scan((6, 6), 9, None, |_, y| y == 0), Some((6, 0)));
    }
    field.set_map_ore(&[[6, 6, 0, 1], [5, 6, 1, 25]]);
    assert_eq!(field.scan((6, 6), 0, None, |_, _| false), Some((6, 6)));
    assert_eq!(field.scan((6, 6), 1, Some((6, 6)), |_, _| true), None);
}

#[test]
fn equal_value_ring_uses_first_edge_visit_including_corners() {
    for r in 1..=5 {
        let mut order = Vec::new();
        for offset in -r..=r {
            for pos in [(offset, -r), (offset, r), (-r, offset), (r, offset)] {
                if !order.contains(&pos) {
                    order.push(pos);
                }
            }
        }
        let mut field = OreField::default();
        for &pos in &order {
            field.ore.insert(pos, 3);
        }
        for pos in order {
            assert_eq!(field.scan((0, 0), 6, None, |_, _| true), Some(pos));
            field.ore.remove(&pos);
        }
    }
}

#[test]
fn placed_ai_miner_guards_until_its_own_house_can_receive_ore() {
    let mut rules = map_ore_rules("8");
    rules.general.mineral.long_scan = 6;
    let meta = HashMap::from([meta_entry(1, "HARV"), meta_entry(2, "NAREFN")]);
    for (pad_owner, harvest) in [(17, true), (18, false)] {
        let mut b = open_battle(vec![
            Unit {
                id: 1,
                side: SIDE_ENEMY,
                x: 1,
                y: 2,
                hp: 100,
                kind: KIND_TANK,
            },
            Unit {
                id: 2,
                side: SIDE_ENEMY,
                x: 8,
                y: 7,
                hp: 500,
                kind: KIND_BASE,
            },
        ]);
        b.set_campaign(true);
        b.configure_mission_houses(Some(0), []);
        b.assign_mission_house(1, 17);
        b.assign_mission_house(2, pad_owner);
        b.scenario_ground_guard(1, 26);
        let mut h = Harvest::default();
        h.set_map_ore(&[[5, 2, 1, 25]]);
        h.bind_player_miners(&mut b, &rules, &meta, &[1]);
        assert_eq!(h.miners[&1].phase, Phase::Stationed);
        h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
        b.tick();
        h.visit_missions(&mut b, &rules, &meta);
        h.tick(&mut b, &rules, &meta);
        assert_eq!(h.miners[&1].target_ore, None);
        let expected = if harvest {
            rera21_sim::battle::RecruitMission::Harvest
        } else {
            rera21_sim::battle::RecruitMission::Guard
        };
        assert!(b.inventory_mission(1) == Some(expected));
        assert_eq!(
            h.miners[&1].clock,
            if harvest {
                WorkClock::Restart(2)
            } else {
                WorkClock::PlacedGuard
            }
        );
        h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
        assert_eq!(h.miners[&1].target_ore, harvest.then_some((5, 2)));
    }
}

#[test]
fn placed_harvest_waits_for_a_compatible_dock_of_the_same_house() {
    let rules = map_ore_rules("8");
    let meta = HashMap::from([meta_entry(1, "HARV"), meta_entry(2, "NAREFN")]);
    for (owner, transfer) in [(17, false), (18, false), (18, true)] {
        let mut b = open_battle(vec![
            Unit {
                id: 1,
                side: SIDE_ENEMY,
                x: 1,
                y: 2,
                hp: 100,
                kind: KIND_TANK,
            },
            Unit {
                id: 2,
                side: SIDE_ENEMY,
                x: 8,
                y: 7,
                hp: 500,
                kind: KIND_BASE,
            },
        ]);
        b.set_campaign(true);
        b.configure_mission_houses(Some(0), []);
        b.assign_mission_house(1, 17);
        b.assign_mission_house(2, owner);
        let mut h = Harvest::default();
        h.set_map_ore(&[[3, 2, 1, 25]]);
        h.bind_player_miners(&mut b, &rules, &meta, &[]);
        h.start_harvesting(&mut b, &rules, &meta, &[1]);
        h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
        assert_eq!(h.miners[&1].target_ore, (owner == 17).then_some((3, 2)));
        if transfer {
            let _ = b.scenario_transfer(&[1, 2], SIDE_PLAYER);
            b.assign_mission_house(1, 0);
            b.assign_mission_house(2, 0);
            h.reconcile_sides(&b);
            assert_eq!(h.miners[&1].side, SIDE_PLAYER);
            for _ in 0..3 {
                h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
                b.tick();
                h.visit_missions(&mut b, &rules, &meta);
                h.tick(&mut b, &rules, &meta);
                assert_eq!(h.miners[&1].phase, Phase::Stationed);
                assert_eq!(h.miners[&1].target_ore, None);
            }
            h.gather_at(&mut b, &[1], 3, 2, 3);
            assert_eq!(h.miners[&1].target_ore, Some((3, 2)));
        } else if owner != 17 {
            b.assign_mission_house(2, 17);
            h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
            b.tick();
            h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
            assert_eq!(h.miners[&1].target_ore, Some((3, 2)));
        }
    }
}

#[test]
fn placed_harvest_dispatches_before_drive_but_never_replaces_a_player_target() {
    let mut rules = map_ore_rules("8");
    rules.general.mineral.long_scan = 6;
    let meta = HashMap::from([meta_entry(1, "HARV")]);
    for (distance, manual, expected) in [
        (5, false, Some((6, 2))),
        (6, false, None),
        (5, true, Some((9, 3))),
    ] {
        let mut b = open_battle(vec![Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 1,
            y: 2,
            hp: 100,
            kind: KIND_TANK,
        }]);
        b.set_campaign(true);
        let mut h = Harvest::default();
        h.set_map_ore(&[[1 + distance, 2, 1, 25], [9, 3, 1, 50]]);
        h.bind_player_miners(&mut b, &rules, &meta, &[]);
        h.start_harvesting(&mut b, &rules, &meta, &[1]);
        if manual {
            h.gather_at(&mut b, &[1], 9, 3, 0);
        }
        h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
        assert_eq!(h.miners[&1].target_ore, expected);
        if !manual {
            assert_eq!(b.order_idle(1), expected.is_none());
        }
    }
}

#[test]
fn redirected_cutter_rescans_near_the_contested_patch_after_settling() {
    let mut rules = map_ore_rules("8");
    rules.general.mineral.short_scan = 2;
    let meta = HashMap::from([meta_entry(1, "HARV")]);
    for (depleted, cancel) in [(false, false), (true, false), (true, true)] {
        let mut b = open_battle(vec![Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 6,
            y: 4,
            hp: 100,
            kind: KIND_TANK,
        }]);
        b.set_campaign(true);
        let mut h = Harvest::default();
        h.set_map_ore(&[[1, 4, 11, 25], [7, 4, 1, 50], [5, 5, 1, 25]]);
        h.bind_player_miners(&mut b, &rules, &meta, &[]);
        let m = h.miners.get_mut(&1).unwrap();
        m.phase = Phase::Harvesting;
        m.clock = WorkClock::Cutting(17);
        m.last_ore = Some((1, 4));
        m.add_portion(ResourceKind::Ore, 25);
        // The second vehicle takes the cell after admission.
        h.gather_at(&mut b, &[1], 7, 4, 0);
        let other = Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 7,
            y: 4,
            hp: 100,
            kind: KIND_TANK,
        };
        assert!(b.reinforce_exact(other, rera21_sim::battle::MOBILITY_LAND));
        assert_eq!(h.miners[&1].clock, WorkClock::Cutting(17));
        assert_eq!(h.miners[&1].last_ore, None);
        if depleted {
            h.field.ore.remove(&(7, 4));
            h.field.map_prices.remove(&(7, 4));
        }
        h.tick(&mut b, &rules, &meta);
        assert_eq!(h.miners[&1].phase, Phase::RescanOre);
        assert!(h.order_target(1).is_none());
        if cancel {
            h.stop(&mut b, &[1], rules.general.guard_ground_ticks);
        }
        h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
        assert_eq!(h.miners[&1].target_ore, (!cancel).then_some((5, 5)));
        assert_eq!(h.miners[&1].cargo, 25);
        assert!(h.presentation(1, 1).unwrap().gathering.is_none());
    }
}

#[test]
fn partial_load_returns_on_the_next_visit_when_only_distant_stock_remains() {
    let rules = map_ore_rules("8");
    let meta = HashMap::from([meta_entry(1, "HARV"), meta_entry(2, "GAREFN")]);
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 3,
            y: 6,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 1,
            hp: 100,
            kind: KIND_BASE,
        },
    ]);
    b.set_campaign(true);
    let mut h = Harvest::default();
    h.set_map_ore(&[[3, 6, 1, 50], [9, 6, 11, 25]]);
    h.bind_player_miners(&mut b, &rules, &meta, &[]);
    for _ in 1..=39 {
        h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
        b.tick();
        h.visit_missions(&mut b, &rules, &meta);
        h.tick(&mut b, &rules, &meta);
    }
    assert_eq!(h.miners[&1].clock, WorkClock::LeavingPatch(40));
    assert_eq!(h.miners[&1].loads, 1);
    assert_eq!(h.miners[&1].target_ore, None);
    b.tick();
    h.visit_missions(&mut b, &rules, &meta);
    assert!(matches!(h.miners[&1].clock, WorkClock::Returning(due) if due > 40));
    h.tick(&mut b, &rules, &meta);
    assert!(h.miners[&1].prefer_return);
    assert_eq!(h.miners[&1].target_ore, None);
}

#[test]
fn pick_ore_is_deterministic_for_equal_distance() {
    let mut b = open_battle(vec![]);
    let h = Harvest::new(&[[5, 0, 1], [0, 5, 1], [3, 4, 1]]);
    let step = MinerStep {
        id: 1,
        tick: 0,
        pos: (0, 0),
        side: SIDE_PLAYER,
        sight: None,
    };
    // From origin, (3,4) and (5,0)/(0,5) — chebyshev 4 vs 5; prefer (3,4).
    assert_eq!(h.pick_ore(&mut b, step, 6, None), Some((3, 4)));
    // At offset zero the lower edge precedes the right edge.
    let h2 = Harvest::new(&[[5, 0, 1], [0, 5, 1]]);
    assert_eq!(h2.pick_ore(&mut b, step, 6, None), Some((0, 5)));
}

/// Release repro: miner at (27,3) must not lock onto ore under GAREFN pad
/// (26,0)–(29,2); adjacent (28,3) is standable. Both sides share the filter.
/// Gathering requires standing on the cell (no remote drain) and conserves stock.
#[test]
fn ore_pick_skips_refinery_footprint_and_conserves_stock() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 10, "HARV");
    insert_meta(&mut meta, 11, "NAREFN");

    // GAREFN 4×3 at (26,0) covers [26..29]×[0..2]; (28,2) is under the pad.
    let w = 40i32;
    let h = 8i32;
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 27,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 26,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 10,
            side: SIDE_ENEMY,
            x: 31,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 11,
            side: SIDE_ENEMY,
            x: 20,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let blocked = vec![false; (w * h) as usize];
    let mut b = Battle::new(w, h, units, blocked);
    b.set_economy(1000);
    b.set_campaign(true);
    assert!(
        b.reserve_structure(2, 4, 3),
        "GAREFN footprint must reserve (26,0)-(29,2)"
    );
    assert!(
        !b.can_place(28, 2, 1, 1),
        "precondition: (28,2) blocked by refinery"
    );
    assert!(
        b.can_place(28, 3, 1, 1),
        "precondition: (28,3) free for a 1×1 miner"
    );

    // Without can_place, equal chebyshev would prefer (28,2) over (28,3).
    assert_eq!(
        chebyshev(27, 3, 28, 2),
        chebyshev(27, 3, 28, 3),
        "equal distance is the trap that previously locked onto the pad"
    );

    let mut harvest = Harvest::new(&[[28, 2, 50], [28, 3, 40]]);
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(
        harvest.miners.get(&1).and_then(|m| m.target_ore),
        Some((28, 3)),
        "player must pick standable (28,3), not pad ore (28,2)"
    );

    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(
        harvest.miners.get(&10).and_then(|m| m.target_ore),
        Some((28, 3)),
        "enemy must use the same standable ore filter"
    );

    // Conservation + no remote mining: stand on free ore, drain only that cell.
    let gather_units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 28,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 26,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b_gather = Battle::new(w, h, gather_units, vec![false; (w * h) as usize]);
    b_gather.set_economy(1000);
    b_gather.set_campaign(true);
    assert!(b_gather.reserve_structure(2, 4, 3));
    let mut gather_harvest = Harvest::new(&[[28, 2, 50], [28, 3, 40]]);
    let stock_before: i32 = gather_harvest.field.ore.values().copied().sum();
    gather_harvest.tick(&mut b_gather, &rules, &meta);
    assert_eq!(
        gather_harvest.miners.get(&1).map(|m| m.phase),
        Some(Phase::Harvesting)
    );
    assert_eq!(gather_harvest.miners.get(&1).map(|m| m.cargo), Some(1));
    assert_eq!(gather_harvest.field.ore.get(&(28, 3)).copied(), Some(39));
    assert_eq!(
        gather_harvest.field.ore.get(&(28, 2)).copied(),
        Some(50),
        "must not drain pad ore without standing on it"
    );
    let cargo = i32::try_from(gather_harvest.miners[&1].cargo).unwrap();
    let stock_after: i32 = gather_harvest.field.ore.values().copied().sum();
    assert_eq!(stock_after + cargo, stock_before);
}

#[test]
fn only_a_returning_truck_approaches_a_stocked_patch_under_a_vehicle() {
    use rera21_sim::map::terrain::{Grid, LandKind};
    let worker = Unit {
        id: 1,
        side: SIDE_PLAYER,
        kind: KIND_TANK,
        x: 2,
        y: 4,
        hp: 100,
    };
    let rules = profile_rules("50");
    let step = MinerStep {
        id: 1,
        pos: (2, 4),
        side: SIDE_PLAYER,
        tick: 1,
        sight: None,
    };
    for (kind, side, river, can_return) in [
        (KIND_TANK, SIDE_PLAYER, false, true),
        (KIND_TANK, SIDE_ENEMY, false, true),
        (KIND_TANK, SIDE_ENEMY, true, false),
        (KIND_BASE, SIDE_PLAYER, false, false),
    ] {
        let blocker = Unit {
            id: 2,
            x: 8,
            kind,
            side,
            ..worker
        };
        let mut b = open_battle(vec![worker, blocker]);
        let mut grid = Grid::default();
        grid.resize(12, 12);
        if river {
            for row in grid.cells_mut().as_chunks_mut::<12>().0 {
                row[5].land = LandKind::Water;
            }
        }
        assert!(b.bind_terrain(grid));
        let mut h = Harvest::new(&[[8, 4, 100]]);
        h.miners.insert(
            1,
            Miner::new(2, 4, 0, SIDE_PLAYER, rules.miner_profile("CMIN")),
        );
        assert_eq!(h.claim_ore(&mut b, step, 10), None);
        h.miners.get_mut(&1).unwrap().last_ore = Some((8, 4));
        assert_eq!(
            h.select_patch(&mut b, step, 10),
            can_return.then_some((8, 4))
        );
        if can_return {
            assert!(!h.drive_to_ore(&mut b, &rules, step));
            assert_eq!(h.miners[&1].target_ore, Some((8, 4)));
            assert!(h.miners[&1].is_empty());
            assert_eq!(h.field.stock((8, 4)), 100);
            h.field.ore.remove(&(8, 4));
            assert_eq!(h.claim_ore(&mut b, step, 10), None);
        }
    }
}

#[test]
fn stuck_ore_target_is_skipped_for_alternative() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    let w = 40i32;
    let h = 8i32;
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 27,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 26,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let blocked = vec![false; (w * h) as usize];
    let mut b = Battle::new(w, h, units, blocked);
    b.set_economy(1000);
    b.set_campaign(true);
    assert!(b.reserve_structure(2, 4, 3));

    let mut harvest = Harvest::new(&[[28, 2, 20], [28, 3, 20], [30, 3, 20]]);
    // Seed a miner already chasing the unreachable pad cell past STUCK_TICKS.
    harvest.miners.insert(1, {
        let mut m = Miner::new(27, 3, 0, SIDE_PLAYER, None);
        m.phase = Phase::MovingToOre;
        m.target_ore = Some((28, 2));
        m.last_progress_tick = 0;
        m
    });
    // Advance battle clock without moving the unit so stuck fires.
    for _ in 0..STUCK_TICKS {
        b.tick();
    }
    harvest.tick(&mut b, &rules, &meta);
    let target = harvest.miners.get(&1).and_then(|m| m.target_ore);
    assert_ne!(target, Some((28, 2)), "stuck pad target must be dropped");
    assert_eq!(
        harvest.miners.get(&1).and_then(|m| m.skip_ore),
        Some((28, 2)),
        "failed cell is remembered for a temporary skip"
    );
    assert!(
        target == Some((28, 3)) || target == Some((30, 3)),
        "must retarget a standable alternative, got {target:?}"
    );
}

#[test]
fn both_sides_gather_share_stock_and_depleted() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 10, "HARV");
    insert_meta(&mut meta, 11, "NAREFN");

    // Separate patches so each side drains its own cell into the shared map.
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 10,
            side: SIDE_ENEMY,
            x: 8,
            y: 8,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 11,
            side: SIDE_ENEMY,
            x: 10,
            y: 8,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    let credits_before = b.credits();
    let mut harvest = Harvest::new(&[[2, 2, 2], [8, 8, 3]]);

    let mut enemy_income = harvest.tick(&mut b, &rules, &meta)[usize::from(SIDE_ENEMY)];
    assert_eq!(enemy_income, 0);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(1));
    assert_eq!(harvest.miners.get(&10).map(|m| m.cargo), Some(1));
    assert_eq!(harvest.field.ore.get(&(2, 2)).copied(), Some(1));
    assert_eq!(harvest.field.ore.get(&(8, 8)).copied(), Some(2));

    for _ in 0..2 {
        enemy_income += harvest.tick(&mut b, &rules, &meta)[usize::from(SIDE_ENEMY)];
    }

    assert_eq!(harvest.depleted(), vec![[2, 2], [8, 8]]);
    assert!(!harvest.field.ore.contains_key(&(2, 2)));
    assert!(!harvest.field.ore.contains_key(&(8, 8)));

    // Miner near a same-side real refinery may auto-unload; conserve totals
    // on each side's own channel (player ledger or returned income).
    let player_cargo = harvest.miners.get(&1).map(|m| m.cargo).unwrap_or(0);
    let player_gain = b.credits().saturating_sub(credits_before);
    assert_eq!(
        player_cargo.saturating_add(player_gain),
        2,
        "player cargo + ledger gain must equal the 2-ore patch"
    );
    let enemy_cargo = harvest.miners.get(&10).map(|m| m.cargo).unwrap_or(0);
    assert_eq!(
        enemy_income + enemy_cargo,
        3,
        "enemy income + cargo must equal the 3-ore patch"
    );
}

#[test]
fn enemy_unload_returns_income_without_player_grant() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 10, "HARV");
    insert_meta(&mut meta, 11, "NAREFN");

    // Keep a living player so skirmish does not auto-end; enemy docks at NAREFN.
    // NAREFN 4x3 at (2,8) → footprint [2..5]x[8..10]; park at (6,9).
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 10,
            side: SIDE_ENEMY,
            x: 6,
            y: 9,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 11,
            side: SIDE_ENEMY,
            x: 2,
            y: 8,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    let before = b.credits();
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(10, {
        let mut m = Miner::new(6, 9, 0, SIDE_ENEMY, None);
        m.cargo = 9;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((2, 8));
        m
    });

    let income = harvest.tick(&mut b, &rules, &meta)[usize::from(SIDE_ENEMY)];
    assert_eq!(income, 9);
    assert_eq!(b.credits(), before, "enemy unload must not grant player");
    assert_eq!(harvest.miners.get(&10).map(|m| m.cargo), Some(0));
}

#[test]
fn each_side_docks_own_refinery_not_foreign() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 10, "HARV");
    insert_meta(&mut meta, 11, "NAREFN");

    // Player refinery near enemy miner; enemy must still target NAREFN.
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 4,
            y: 8,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 10,
            side: SIDE_ENEMY,
            x: 6,
            y: 9,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 11,
            side: SIDE_ENEMY,
            x: 2,
            y: 8,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(10, {
        let mut m = Miner::new(6, 9, 0, SIDE_ENEMY, None);
        m.cargo = 4;
        m.phase = Phase::Idle;
        m
    });

    let income = harvest.tick(&mut b, &rules, &meta)[usize::from(SIDE_ENEMY)];
    assert_eq!(income, 4, "enemy must unload at own-side NAREFN");
    assert_eq!(
        harvest.miners.get(&10).and_then(|m| m.target_ref),
        None,
        "cargo cleared after own-side unload"
    );
    assert_eq!(b.credits(), 1000);
}

#[test]
fn shared_cell_depletes_once_across_sides() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 10, "HARV");
    insert_meta(&mut meta, 11, "NAREFN");

    // Both stand on the same stocked cell; sequential ticks share one reserve.
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 4,
            y: 4,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 10,
            side: SIDE_ENEMY,
            x: 4,
            y: 4,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 11,
            side: SIDE_ENEMY,
            x: 8,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    let mut harvest = Harvest::new(&[[4, 4, 3]]);

    harvest.tick(&mut b, &rules, &meta); // each side takes 1 → 1 left
    harvest.tick(&mut b, &rules, &meta); // the player moves first and takes the last

    assert_eq!(harvest.depleted(), vec![[4, 4]]);
    assert!(!harvest.field.ore.contains_key(&(4, 4)));
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(2));
    assert_eq!(harvest.miners.get(&10).map(|m| m.cargo), Some(1));

    // Further enemy gather on empty cell must not invent stock.
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.miners.get(&10).map(|m| m.cargo), Some(1));
    assert_eq!(harvest.depleted(), vec![[4, 4]]);
}

#[test]
fn with_gems_only_records_stocked_cells() {
    let h = Harvest::new(&[[1, 1, 10], [2, 2, 0], [3, 3, 5]]).with_gems(&[
        [1, 1],
        [2, 2],
        [9, 9],
        [3, 3],
    ]);
    assert!(h.field.gems.contains(&(1, 1)));
    assert!(h.field.gems.contains(&(3, 3)));
    assert!(!h.field.gems.contains(&(2, 2)));
    assert!(!h.field.gems.contains(&(9, 9)));
}

#[test]
fn profiled_sparse_mixed_ore_uses_prices_and_cross_cell() {
    let rules = profile_rules("50");
    assert_eq!(rules.ore_value, 25);
    assert_eq!(rules.gem_value, 50);
    assert_eq!(
        rules.miner_profile("HARV"),
        Some(MinerProfile {
            storage: 2,
            teleporter: false,
            max_recall: 50,
        })
    );

    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    // Sparse mix: gem cell 40 credits, ore cell 30; storage 2 → leave after two loads.
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 4,
            y: 4,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let mut harvest = Harvest::new(&[[4, 4, 40], [7, 7, 30]]).with_gems(&[[4, 4]]);

    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(40));
    assert_eq!(harvest.miners.get(&1).map(|m| m.loads), Some(1));
    assert_eq!(harvest.depleted(), vec![[4, 4]]);
    // Not full after gem pad drains: chase the remaining ore cell, not dock yet.
    assert_eq!(
        harvest.miners.get(&1).and_then(|m| m.target_ore),
        Some((7, 7))
    );
    assert_eq!(
        harvest.miners.get(&1).map(|m| m.phase),
        Some(Phase::MovingToOre)
    );

    // Rebuild standing on the ore cell; clear gather cooldown for the second portion.
    let mut b2 = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 7,
            y: 7,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ]);
    b2.set_campaign(true);
    if let Some(miner) = harvest.miners.get_mut(&1) {
        miner.last_x = 7;
        miner.last_y = 7;
        miner.last_gather_tick = None;
        miner.phase = Phase::Harvesting;
        miner.target_ore = Some((7, 7));
    }
    harvest.tick(&mut b2, &rules, &meta);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(65));
    assert_eq!(harvest.miners.get(&1).map(|m| m.loads), Some(2));
    assert!(harvest.miners.get(&1).unwrap().is_full());
    assert_eq!(harvest.field.ore.get(&(7, 7)).copied(), Some(5));
}

#[test]
fn profiled_gather_respects_cooldown_and_unload_resets() {
    let rules = profile_rules("50");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    // Ore/miner far from GAREFN at (0,0) (4×3 pad + near=1) so full load
    // can be asserted before the same-tick dock/unload path runs.
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 8,
            y: 8,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let mut harvest = Harvest::new(&[[8, 8, 100]]);

    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.miners.get(&1).map(|m| m.loads), Some(1));
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(25));
    let stock_after = harvest.field.ore.get(&(8, 8)).copied();

    // Same tick / short gap: no second portion.
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.miners.get(&1).map(|m| m.loads), Some(1));
    assert_eq!(harvest.field.ore.get(&(8, 8)).copied(), stock_after);

    for _ in 0..(MOVE_PERIOD.saturating_sub(1)) {
        b.tick();
        harvest.tick(&mut b, &rules, &meta);
        assert_eq!(
            harvest.miners.get(&1).map(|m| m.loads),
            Some(1),
            "must wait full MOVE_PERIOD"
        );
    }
    b.tick();
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.miners.get(&1).map(|m| m.loads), Some(2));
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(50));
    assert!(harvest.miners.get(&1).unwrap().is_full());

    // Fresh dock-adjacent battle: unload resets loads + gather cooldown.
    let mut b2 = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 4,
            y: 1,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ]);
    b2.set_campaign(true);
    let before = b2.credits();
    if let Some(miner) = harvest.miners.get_mut(&1) {
        miner.last_x = 4;
        miner.last_y = 1;
        miner.phase = Phase::MovingToRefinery;
        miner.target_ref = Some((0, 0));
        miner.last_gather_tick = Some(99);
    }
    harvest.tick(&mut b2, &rules, &meta);
    assert_eq!(b2.credits(), before + 50);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(0));
    assert_eq!(harvest.miners.get(&1).map(|m| m.loads), Some(0));
    assert_eq!(
        harvest.miners.get(&1).and_then(|m| m.last_gather_tick),
        None
    );
}

#[test]
fn profiled_keeps_cargo_when_refinery_lost() {
    let rules = profile_rules("50");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");

    let units = vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 5,
        y: 5,
        hp: 100,
        kind: KIND_TANK,
    }];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let before = b.credits();
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(
            5,
            5,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 2,
                teleporter: false,
                max_recall: 50,
            }),
        );
        m.cargo = 75;
        m.loads = 2;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((0, 0));
        m
    });

    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(b.credits(), before, "no warehouse → no grant");
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(75));
    assert_eq!(harvest.miners.get(&1).map(|m| m.loads), Some(2));
}

#[test]
fn chrono_recall_distance_bounds_and_occupied_land() {
    let rules = profile_rules("5");
    assert_eq!(rules.miner_profile("CMIN").map(|p| p.max_recall), Some(5));
    assert!(rules.miner_profile("CMIN").unwrap().teleporter);

    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "CMIN");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 3, "HARV");

    // GAREFN 4×3 at (2,2) → dock (5,3), land (6,3).
    let occupied = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 8,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 6,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
    ];
    let mut b = open_battle(occupied);
    b.set_campaign(true);
    b.set_worker(1, true);
    assert!(b.reserve_structure(2, 4, 3));

    let dock = docking_tile(Foundation {
        x: 2,
        y: 2,
        w: 4,
        h: 3,
    });
    assert_eq!(dock, (5, 3));
    assert!(b.refinery_in_range(1, 2, 5));
    assert!(!b.refinery_in_range(1, 2, 4));

    // Occupied landing cell → recall fails; miner stays put this frame.
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(
            8,
            3,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 3,
                teleporter: true,
                max_recall: 5,
            }),
        );
        m.cargo = 25;
        m.loads = 1;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((2, 2));
        m
    });
    harvest.tick(&mut b, &rules, &meta);
    let pos = b.units().iter().find(|u| u.id == 1).map(|u| (u.x, u.y));
    assert_eq!(pos, Some((8, 3)), "occupied land keeps normal drive path");

    // Free landing: rebuild without the blocker at (6,3).
    let mut b2 = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 8,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
    ]);
    b2.set_campaign(true);
    b2.set_worker(1, true);
    assert!(b2.reserve_structure(2, 4, 3));
    harvest.tick(&mut b2, &rules, &meta);
    let pos = b2.units().iter().find(|u| u.id == 1).map(|u| (u.x, u.y));
    assert_eq!(
        pos,
        Some((6, 3)),
        "recall lands right-outer of docking tile"
    );
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(25));

    // Next frame re-checks adjacency and unloads (no settle mid-travel).
    let before = b2.credits();
    harvest.tick(&mut b2, &rules, &meta);
    assert_eq!(b2.credits(), before + 25);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(0));
    assert_eq!(harvest.miners.get(&1).map(|m| m.loads), Some(0));
}

#[test]
fn chrono_recall_rejects_too_far_and_too_near_and_disabled() {
    let rules_far = profile_rules("3");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "CMIN");
    insert_meta(&mut meta, 2, "GAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 10,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    b.set_worker(1, true);
    assert!(b.reserve_structure(2, 4, 3));

    let dock = docking_tile(Foundation {
        x: 2,
        y: 2,
        w: 4,
        h: 3,
    });
    assert!(chebyshev(10, 3, dock.0, dock.1) > 3);

    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(
            10,
            3,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 3,
                teleporter: true,
                max_recall: 3,
            }),
        );
        m.cargo = 10;
        m.loads = 1;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((2, 2));
        m
    });
    harvest.tick(&mut b, &rules_far, &meta);
    assert_eq!(
        b.units().iter().find(|u| u.id == 1).map(|u| (u.x, u.y)),
        Some((10, 3)),
        "over max_recall must not teleport"
    );

    // Dist == 1: already near dock edge → unload path, never chrono.
    let mut b_near = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 6,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
    ]);
    b_near.set_campaign(true);
    assert!(b_near.reserve_structure(2, 4, 3));
    harvest.miners.insert(1, {
        let mut m = Miner::new(
            6,
            3,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 3,
                teleporter: true,
                max_recall: 50,
            }),
        );
        m.cargo = 10;
        m.loads = 1;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((2, 2));
        m
    });
    let before = b_near.credits();
    harvest.tick(&mut b_near, &rules_far, &meta);
    assert_eq!(
        b_near.credits(),
        before + 10,
        "adjacent unloads without recall"
    );
    assert_eq!(
        b_near
            .units()
            .iter()
            .find(|u| u.id == 1)
            .map(|u| (u.x, u.y)),
        Some((6, 3))
    );

    // max_recall = 0 disables chrono even when teleporter is on.
    let rules_off = profile_rules("0");
    assert_eq!(
        rules_off.miner_profile("CMIN").map(|p| p.max_recall),
        Some(0)
    );
    let mut b_off = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 9,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
    ]);
    b_off.set_campaign(true);
    b_off.set_worker(1, true);
    assert!(b_off.reserve_structure(2, 4, 3));
    harvest.miners.insert(1, {
        let mut m = Miner::new(
            9,
            3,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 3,
                teleporter: true,
                max_recall: 0,
            }),
        );
        m.cargo = 5;
        m.loads = 1;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((2, 2));
        m
    });
    harvest.tick(&mut b_off, &rules_off, &meta);
    assert_eq!(
        b_off.units().iter().find(|u| u.id == 1).map(|u| (u.x, u.y)),
        Some((9, 3)),
        "ChronoHarvTooFarDistance=0 disables recall"
    );
}

#[test]
fn no_profile_still_gathers_one_unit_per_tick() {
    let rules = test_rules();
    assert!(rules.miner_profile("HARV").is_none());
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 3,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    let mut harvest = Harvest::new(&[[3, 3, 3]]);
    harvest.tick(&mut b, &rules, &meta);
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(2));
    assert_eq!(harvest.miners.get(&1).map(|m| m.loads), Some(0));
    assert_eq!(harvest.miners.get(&1).and_then(|m| m.profile), None);
}

/// Side 1 and side 4 each unload once into their own income slots (not side-1 only).
#[test]
fn computer_miners_unload_into_their_own_side_income() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 10, "HARV");
    insert_meta(&mut meta, 11, "NAREFN");
    insert_meta(&mut meta, 20, "HARV");
    insert_meta(&mut meta, 21, "NAREFN");

    // Side-1 NAREFN at (2,8); side-4 NAREFN at (2,2). Park each miner at the dock edge.
    const SIDE_CPU_B: u8 = 4;
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 10,
            side: SIDE_ENEMY,
            x: 6,
            y: 9,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 11,
            side: SIDE_ENEMY,
            x: 2,
            y: 8,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 20,
            side: SIDE_CPU_B,
            x: 6,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 21,
            side: SIDE_CPU_B,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0), (SIDE_CPU_B, 0),]));
    let credits_before = b.credits();
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(10, {
        let mut m = Miner::new(6, 9, 0, SIDE_ENEMY, None);
        m.cargo = 5;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((2, 8));
        m
    });
    harvest.miners.insert(20, {
        let mut m = Miner::new(6, 3, 0, SIDE_CPU_B, None);
        m.cargo = 8;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((2, 2));
        m
    });

    let income = harvest.tick(&mut b, &rules, &meta);
    assert_eq!(income[usize::from(SIDE_ENEMY)], 5);
    assert_eq!(income[usize::from(SIDE_CPU_B)], 8);
    assert_eq!(income[usize::from(SIDE_PLAYER)], 0);
    assert_eq!(
        b.credits(),
        credits_before,
        "computer unload must not grant"
    );
    assert_eq!(harvest.miners.get(&10).map(|m| m.cargo), Some(0));
    assert_eq!(harvest.miners.get(&20).map(|m| m.cargo), Some(0));
}

/// Each computer docks only its own-side refinery; foreign pads are ignored.
#[test]
fn computer_miners_return_to_own_side_refinery() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 10, "HARV");
    insert_meta(&mut meta, 11, "NAREFN");
    insert_meta(&mut meta, 20, "HARV");
    insert_meta(&mut meta, 21, "NAREFN");

    const SIDE_CPU_B: u8 = 4;
    // Closer foreign pads must not steal unload: side-1 near side-4 pad, and vice versa.
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 5,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 10,
            side: SIDE_ENEMY,
            x: 6,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 11,
            side: SIDE_ENEMY,
            x: 2,
            y: 8,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 20,
            side: SIDE_CPU_B,
            x: 6,
            y: 9,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 21,
            side: SIDE_CPU_B,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0), (SIDE_CPU_B, 0),]));
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(10, {
        let mut m = Miner::new(6, 3, 0, SIDE_ENEMY, None);
        m.cargo = 4;
        m.phase = Phase::Idle;
        m
    });
    harvest.miners.insert(20, {
        let mut m = Miner::new(6, 9, 0, SIDE_CPU_B, None);
        m.cargo = 6;
        m.phase = Phase::Idle;
        m
    });

    // Far from own pad: idle+cargo should lock onto own-side refinery, not the nearer foreign one.
    let income = harvest.tick(&mut b, &rules, &meta);
    assert_eq!(
        harvest.miners.get(&10).and_then(|m| m.target_ref),
        Some((2, 8)),
        "side-1 must target own NAREFN, not nearer side-4 pad"
    );
    assert_eq!(
        harvest.miners.get(&20).and_then(|m| m.target_ref),
        Some((2, 2)),
        "side-4 must target own NAREFN, not nearer side-1 pad"
    );
    assert_eq!(income[usize::from(SIDE_ENEMY)], 0);
    assert_eq!(income[usize::from(SIDE_CPU_B)], 0);
    assert_eq!(harvest.miners.get(&10).map(|m| m.cargo), Some(4));
    assert_eq!(harvest.miners.get(&20).map(|m| m.cargo), Some(6));
}

/// Side transfer keeps cargo, clears dock/ore, and unloads only once under the new owner.
#[test]
fn side_transfer_keeps_cargo_clears_dock_unloads_once() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 10, "HARV");
    insert_meta(&mut meta, 11, "NAREFN");

    let mut units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 10,
            side: SIDE_ENEMY,
            x: 6,
            y: 9,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 11,
            side: SIDE_ENEMY,
            x: 2,
            y: 8,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let credits_before = 1000u32;
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(10, {
        let mut m = Miner::new(6, 9, 0, SIDE_ENEMY, None);
        m.cargo = 7;
        m.loads = 0;
        m.phase = Phase::Unloading;
        m.target_ref = Some((2, 8));
        m.target_ore = Some((5, 5));
        m
    });

    // Capture → player: leave Unloading without dumping; cargo kept; old dock dropped.
    units.iter_mut().find(|u| u.id == 10).unwrap().side = SIDE_PLAYER;
    let mut b = open_battle(units.clone());
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.miners.get(&10).map(|m| m.side), Some(SIDE_PLAYER));
    assert_eq!(harvest.miners.get(&10).map(|m| m.cargo), Some(7));
    assert_ne!(
        harvest.miners.get(&10).and_then(|m| m.target_ref),
        Some((2, 8)),
        "previous owner's dock must not survive transfer"
    );
    assert_eq!(harvest.miners.get(&10).and_then(|m| m.target_ore), None);
    assert_eq!(
        b.credits(),
        credits_before,
        "must not unload into void mid-transfer"
    );

    // Release back to computer while still adjacent to the enemy pad: one unload only.
    units.iter_mut().find(|u| u.id == 10).unwrap().side = SIDE_ENEMY;
    let mut b = open_battle(units);
    if let Some(miner) = harvest.miners.get_mut(&10) {
        miner.phase = Phase::MovingToRefinery;
        miner.target_ref = Some((2, 8));
    }
    let income = harvest.tick(&mut b, &rules, &meta);
    assert_eq!(income[usize::from(SIDE_ENEMY)], 7);
    assert_eq!(harvest.miners.get(&10).map(|m| m.cargo), Some(0));
    assert_eq!(b.credits(), credits_before);

    // Second pass must not invent another unload.
    let income2 = harvest.tick(&mut b, &rules, &meta);
    assert_eq!(income2[usize::from(SIDE_ENEMY)], 0);
    assert_eq!(harvest.miners.get(&10).map(|m| m.cargo), Some(0));
}

/// One pass advances every computer miner once (shared ore, stable ids).
#[test]
fn one_pass_advances_each_computer_miner_once() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 10, "HARV");
    insert_meta(&mut meta, 11, "NAREFN");
    insert_meta(&mut meta, 20, "HARV");
    insert_meta(&mut meta, 21, "NAREFN");

    const SIDE_CPU_B: u8 = 4;
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 10,
            side: SIDE_ENEMY,
            x: 4,
            y: 4,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 11,
            side: SIDE_ENEMY,
            x: 8,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 20,
            side: SIDE_CPU_B,
            x: 6,
            y: 6,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 21,
            side: SIDE_CPU_B,
            x: 8,
            y: 8,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0), (SIDE_CPU_B, 0),]));
    let mut harvest = Harvest::new(&[[4, 4, 3], [6, 6, 3]]);
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.miners.get(&10).map(|m| m.cargo), Some(1));
    assert_eq!(harvest.miners.get(&20).map(|m| m.cargo), Some(1));
    assert_eq!(harvest.field.ore.get(&(4, 4)).copied(), Some(2));
    assert_eq!(harvest.field.ore.get(&(6, 6)).copied(), Some(2));
}

/// Binary-search reconcile: transfer keeps cargo, clears dock/ore; peer miner untouched.
#[test]
fn reconcile_sides_binary_keeps_cargo_and_clears_targets() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 10, "HARV");
    insert_meta(&mut meta, 20, "HARV");

    // Non-prefix ids; no same-side pad on the post-transfer frame so cargo
    // cannot dump to 0 via a same-tick redock after reconcile.
    let mut units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 10,
            side: SIDE_ENEMY,
            x: 4,
            y: 4,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 20,
            side: SIDE_ENEMY,
            x: 8,
            y: 8,
            hp: 100,
            kind: KIND_TANK,
        },
    ];
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(10, {
        let mut m = Miner::new(4, 4, 0, SIDE_ENEMY, None);
        m.cargo = 11;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((2, 8));
        m.target_ore = Some((5, 5));
        m.skip_ore = Some((6, 6));
        m
    });
    harvest.miners.insert(20, {
        let mut m = Miner::new(8, 8, 0, SIDE_ENEMY, None);
        m.cargo = 3;
        m.phase = Phase::Harvesting;
        m.target_ore = Some((8, 8));
        m
    });

    // Real living-unit owner flip via a new reachable frame + enabled seats.
    units.iter_mut().find(|u| u.id == 10).unwrap().side = SIDE_PLAYER;
    let mut b = open_battle(units);
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
    harvest.prepare(&mut b, &rules, &meta);
    assert_eq!(harvest.miners.get(&10).map(|m| m.side), Some(SIDE_PLAYER));
    assert_eq!(harvest.miners.get(&10).map(|m| m.cargo), Some(11));
    assert_eq!(harvest.miners.get(&10).and_then(|m| m.target_ref), None);
    assert_eq!(harvest.miners.get(&10).and_then(|m| m.target_ore), None);
    assert_eq!(harvest.miners.get(&10).and_then(|m| m.skip_ore), None);
    assert_eq!(harvest.miners.get(&10).map(|m| m.phase), Some(Phase::Idle));
    // Unchanged peer: same side, cargo and ore target kept.
    assert_eq!(harvest.miners.get(&20).map(|m| m.side), Some(SIDE_ENEMY));
    assert_eq!(harvest.miners.get(&20).map(|m| m.cargo), Some(3));
    assert_eq!(
        harvest.miners.get(&20).and_then(|m| m.target_ore),
        Some((8, 8))
    );
}

/// Binary-search reap: missing id and zero-hp hull leave the miner map.
#[test]
fn reap_dead_binary_drops_missing_and_zero_hp() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 5,
            side: SIDE_PLAYER,
            x: 2,
            y: 0,
            hp: 0,
            kind: KIND_TANK,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let mut harvest = Harvest::new(&[]);
    harvest
        .miners
        .insert(1, Miner::new(0, 0, 0, SIDE_PLAYER, None));
    harvest
        .miners
        .insert(5, Miner::new(2, 0, 0, SIDE_PLAYER, None));
    harvest
        .miners
        .insert(99, Miner::new(3, 3, 0, SIDE_PLAYER, None));

    harvest.tick(&mut b, &rules, &meta);
    assert!(harvest.miners.contains_key(&1), "living miner stays");
    assert!(!harvest.miners.contains_key(&5), "zero-hp miner reaped");
    assert!(!harvest.miners.contains_key(&99), "missing id reaped");
}

#[test]
fn harvest_search_visit_is_idempotent_and_waits_after_arrival() {
    let rules = map_ore_rules("8");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    let mut b = open_battle(vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 3,
        y: 4,
        hp: 100,
        kind: KIND_TANK,
    }]);
    b.set_campaign(true);
    let mut h = Harvest::new(&[]);
    h.set_map_ore(&[[4, 4, 3, 20]]);
    h.bind_player_miners(&mut b, &rules, &meta, &[]);
    h.gather_at(&mut b, &[1], 4, 4, 0);
    let departing = MinerStep {
        id: 1,
        tick: 1,
        side: SIDE_PLAYER,
        pos: (3, 4),
        sight: None,
    };
    assert!(
        h.miners
            .get_mut(&1)
            .unwrap()
            .visit_harvest(&mut b, &rules, departing, &h.field)
    );
    let WorkClock::Search(due) = h.miners[&1].clock else {
        panic!("missing visit")
    };
    let base = rules.general.harvest_ticks + 1;
    assert!((base..=base + 2).contains(&due));
    assert!(h.order_target(1).is_some());
    let after_visit = b.save_stamp();
    let waiting = MinerStep {
        tick: due - 1,
        pos: (4, 4),
        ..departing
    };
    assert!(
        h.miners
            .get_mut(&1)
            .unwrap()
            .visit_harvest(&mut b, &rules, waiting, &h.field)
    );
    assert!(!h.drive_to_ore(&mut b, &rules, waiting));
    assert_eq!(h.miners[&1].clock, WorkClock::Search(due));
    assert_eq!(h.miners[&1].phase, Phase::AtOre);
    assert_eq!(h.miners[&1].target_ore, Some(waiting.pos));
    assert!(h.order_target(1).is_none());
    assert!(h.presentation(1, waiting.tick).unwrap().gathering.is_none());
    let ready = MinerStep {
        tick: due,
        ..waiting
    };
    assert!(h.drive_to_ore(&mut b, &rules, ready));
    assert_eq!(h.miners[&1].clock, WorkClock::Cutting(due + cut_period(2)));
    assert_eq!(h.presentation(1, due).unwrap().gathering, Some(0));
    assert_eq!(
        b.save_stamp(),
        after_visit,
        "the second visit must not advance the mission RNG"
    );
}

#[test]
fn a_search_due_on_the_arrival_stride_still_observes_the_drive() {
    let rules = map_ore_rules("8");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    let mut b = open_battle(vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 3,
        y: 4,
        hp: 100,
        kind: KIND_TANK,
    }]);
    b.set_campaign(true);
    assert!(b.configure_motion(1, 8));
    let mut h = Harvest::new(&[]);
    h.set_map_ore(&[[4, 4, 3, 20]]);
    h.bind_player_miners(&mut b, &rules, &meta, &[]);
    b.move_to(&[1], 4, 4);
    h.gather_at(&mut b, &[1], 4, 4, 0);
    b.tick();
    assert!(b.worker_in_transit(1));
    // Put the deadline exactly on the step that reaches the cell center.
    for _ in 0..=b.stride_ticks(1) {
        h.miners.get_mut(&1).unwrap().clock = WorkClock::Search(b.tick_count() + 1);
        h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
        b.tick();
        if !b.worker_in_transit(1) {
            break;
        }
    }
    assert!(!b.worker_in_transit(1));
    h.visit_missions(&mut b, &rules, &meta);
    let step = MinerStep {
        id: 1,
        tick: b.tick_count(),
        side: SIDE_PLAYER,
        pos: (4, 4),
        sight: None,
    };
    assert!(!h.drive_to_ore(&mut b, &rules, step));
    assert!(matches!(h.miners[&1].clock,
        WorkClock::Search(due) if due >= step.tick + rules.general.harvest_ticks));
    assert_eq!(h.miners[&1].phase, Phase::AtOre);
}

#[test]
fn cutter_starts_at_two_ticks_per_stage_then_uses_the_configured_rate() {
    let mut rules = map_ore_rules("8");
    rules.general.harvester_load_rate = 3;
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    let mut b = open_battle(vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 4,
        y: 4,
        hp: 100,
        kind: KIND_TANK,
    }]);
    b.set_campaign(true);
    let mut h = Harvest::new(&[]);
    h.set_map_ore(&[[4, 4, 3, 20]]);
    for tick in 0..=47 {
        h.tick(&mut b, &rules, &meta);
        let expected = match tick {
            0..=18 => 0,
            19..=46 => 20,
            _ => 40,
        };
        assert_eq!(h.miners[&1].cargo, expected, "tick {tick}");
        b.tick();
    }
}

#[test]
fn automatic_contact_uses_the_worker_type_and_stages_before_movement() {
    for (kind, normal, chrono, stage) in [
        ("CMIN", 1, "5", false),
        ("CMIN", 30, "4", true),
        ("HARV", 4, "30", true),
        ("HARV", 5, "1", false),
    ] {
        let mut rules = profile_rules(chrono);
        rules.harvester_too_far = normal;
        let mut meta = HashMap::new();
        insert_meta(&mut meta, 1, kind);
        insert_meta(&mut meta, 2, "GAREFN");
        // Distance to the centre is sqrt(4^2 + 0.5^2) cells. The berth
        // and the vehicle differ by only four cells along the longer axis.
        let mut b = open_battle(vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 4,
                y: 7,
                hp: 100,
                kind: KIND_TANK,
            },
            Unit {
                id: 2,
                side: SIDE_PLAYER,
                x: 2,
                y: 2,
                hp: 800,
                kind: KIND_BASE,
            },
        ]);
        b.set_campaign(true);
        assert!(b.reserve_structure(2, 4, 3));
        assert!(b.set_refinery_dock(2));
        let mut h = Harvest::new(&[]);
        h.prepare(&mut b, &rules, &meta);
        let m = h.miners.get_mut(&1).unwrap();
        m.add_portion(ResourceKind::Ore, 25);
        m.clock = WorkClock::Cutting(0);
        m.finish_cut(0);
        h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
        assert_eq!(b.worker_move_active(1, false), stage);
        assert!(h.docks.holders.is_empty());
        b.tick();
        h.visit_missions(&mut b, &rules, &meta);
        let clock = h.miners[&1].clock;
        if stage {
            assert!(matches!(clock, WorkClock::SeekingBerth(due) if due > 1));
            h.interrupt_ordered(&[1], b.tick_count());
            assert_eq!(h.miners[&1].phase, Phase::Interrupted);
            assert_eq!(h.miners[&1].target_ref, None);
        } else {
            assert!(matches!(clock, WorkClock::Returning(due) if due > 1));
        }
    }
}

#[test]
fn truck_starts_enter_before_drive_and_uses_one_mission_timer() {
    let mut rules = profile_rules("1");
    rules.harvester_too_far = 5;
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 4,
            y: 7,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
    ]);
    b.set_campaign(true);
    assert!(b.reserve_structure(2, 4, 3));
    assert!(b.set_refinery_dock(2));
    let mut h = Harvest::new(&[]);
    h.prepare(&mut b, &rules, &meta);
    let m = h.miners.get_mut(&1).unwrap();
    m.add_portion(ResourceKind::Ore, 25);
    m.finish_cut(0);
    m.clock = WorkClock::Returning(2);
    h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
    assert!(!b.worker_move_active(1, false));
    b.tick();
    h.visit_missions(&mut b, &rules, &meta);
    assert!(h.docks.try_reserve((2, 2), 9));
    h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
    assert!(!b.worker_move_active(1, false));
    assert_eq!(h.miners[&1].clock, WorkClock::Returning(2));
    h.docks.release_for(9);
    h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
    assert_eq!(h.miners[&1].phase, Phase::MovingToRefinery);
    assert_eq!(h.miners[&1].clock, WorkClock::Entering(2));
    assert_eq!(h.docks.holders.get(&(2, 2)), Some(&1));
    assert!(b.worker_move_active(1, false));
    b.tick();
    h.visit_missions(&mut b, &rules, &meta);
    let clock = h.miners[&1].clock;
    assert!(matches!(clock, WorkClock::Entering(due)
        if due >= 2 + rules.general.enter_ticks && due <= 4 + rules.general.enter_ticks));
    h.visit_missions(&mut b, &rules, &meta);
    h.tick_miner(&mut b, &rules, &meta, 1, 2, None);
    assert_eq!(h.miners[&1].clock, clock);
    h.interrupt_ordered(&[1], 2);
    assert_eq!(h.miners[&1].phase, Phase::Interrupted);
    assert!(h.docks.holders.is_empty());
}

#[test]
fn automatic_recall_visits_enter_once_before_the_economy_pass() {
    let rules = profile_rules("12");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "CMIN");
    insert_meta(&mut meta, 2, "GAREFN");
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 8,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
    ]);
    b.set_campaign(true);
    assert!(b.reserve_structure(2, 4, 3));
    assert!(b.set_refinery_dock(2));
    let mut h = Harvest::new(&[]);
    h.prepare(&mut b, &rules, &meta);
    let m = h.miners.get_mut(&1).unwrap();
    m.add_portion(ResourceKind::Ore, 25);
    m.finish_cut(0);
    m.clock = WorkClock::Returning(1);
    h.visit_missions(&mut b, &rules, &meta);
    assert_eq!(h.miners[&1].clock, WorkClock::Returning(1));
    b.tick();
    assert!(h.docks.try_reserve((2, 2), 9));
    h.visit_missions(&mut b, &rules, &meta);
    assert_eq!(h.miners[&1].clock, WorkClock::Returning(1));
    h.docks.release_for(9);
    h.visit_missions(&mut b, &rules, &meta);
    let WorkClock::EnterVisit {
        started: 1,
        due,
        finishing: false,
    } = h.miners[&1].clock
    else {
        panic!("available dock must start Enter before house decisions")
    };
    assert!(h.docks.held_by_other((2, 2), 9));
    assert_eq!((b.units()[0].x, b.units()[0].y), (8, 3));
    h.tick(&mut b, &rules, &meta);
    assert_eq!((b.units()[0].x, b.units()[0].y), (5, 3));
    assert_eq!(h.miners[&1].clock, WorkClock::Entering(due));
    assert_eq!(h.miners[&1].cargo, 25);
}

#[test]
fn explicit_recall_observes_the_end_of_an_existing_stride_before_entering() {
    let rules = profile_rules("12");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "CMIN");
    insert_meta(&mut meta, 2, "GAREFN");
    for moving in [false, true] {
        let mut b = open_battle(vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 8,
                y: 3,
                hp: 100,
                kind: KIND_TANK,
            },
            Unit {
                id: 2,
                side: SIDE_PLAYER,
                x: 2,
                y: 2,
                hp: 800,
                kind: KIND_BASE,
            },
        ]);
        b.set_campaign(true);
        let mut spec = crate::battle::techno_to_spec(rules.get("CMIN").unwrap());
        spec.speed = 7;
        assert!(b.configure(1, spec));
        assert!(b.configure_motion(1, 65));
        assert!(b.configure_locomotor(1, rera21_sim::battle::LocomotorKind::Drive));
        assert!(b.configure_drive_accel(1, false, 30));
        assert!(b.reserve_structure(2, 4, 3));
        assert!(b.set_refinery_dock(2));
        let mut h = Harvest::new(&[]);
        h.bind_player_miners(&mut b, &rules, &meta, &[]);
        if moving {
            b.move_to(&[1], 9, 3);
            b.tick();
            assert!(b.worker_in_transit(1));
        }
        let issued = b.tick_count();
        h.dock_at(&mut b, &rules, &meta, &[(1, 2)], issued);
        for _ in 0..=b.stride_ticks(1) {
            if !b.worker_in_transit(1) {
                break;
            }
            b.tick();
            h.visit_missions(&mut b, &rules, &meta);
            assert!(matches!(h.miners[&1].clock,
                WorkClock::EnterVisit { started, due, finishing: true }
                if started == b.tick_count() && due > started));
            h.tick(&mut b, &rules, &meta);
            assert_eq!((b.units()[0].x, b.units()[0].y), (9, 3));
            assert_eq!(h.miners[&1].phase, Phase::MovingToRefinery);
        }
        assert!(!b.worker_in_transit(1));
        b.tick();
        h.tick(&mut b, &rules, &meta);
        assert_eq!((b.units()[0].x, b.units()[0].y), (5, 3));
        assert!(matches!(h.miners[&1].clock, WorkClock::Entering(_)));
    }
}

#[test]
fn empty_return_visits_precede_settlement_and_can_be_cancelled() {
    let mut rules = profile_rules("12");
    rules.general.enter_ticks = 4;
    rules.general.unload_ticks = 7;
    rules.general.harvester_dump_ticks = 3;
    rules.general.harvest_ticks = 11;
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "CMIN");
    insert_meta(&mut meta, 2, "GAREFN");
    for cancel in [false, true] {
        let mut b = open_battle(vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 8,
                y: 3,
                hp: 100,
                kind: KIND_TANK,
            },
            Unit {
                id: 2,
                side: SIDE_PLAYER,
                x: 2,
                y: 2,
                hp: 800,
                kind: KIND_BASE,
            },
        ]);
        b.set_campaign(true);
        assert!(b.configure_body_turn(1, 225));
        assert!(b.seed_body_yaw(1, 64));
        assert!(b.reserve_structure(2, 4, 3));
        assert!(b.set_refinery_dock(2));
        let mut h = Harvest::new(&[]);
        h.bind_player_miners(&mut b, &rules, &meta, &[]);
        h.dock_at(&mut b, &rules, &meta, &[(1, 2)], 0);
        let credits = b.credits();
        let advance = |h: &mut Harvest, b: &mut Battle| {
            b.tick();
            h.visit_missions(b, &rules, &meta);
            let clock = h.miners[&1].clock;
            h.tick(b, &rules, &meta);
            assert_eq!(b.credits(), credits);
            clock
        };
        let WorkClock::EnterVisit {
            due,
            finishing: false,
            ..
        } = advance(&mut h, &mut b)
        else {
            panic!("recall must open Enter")
        };
        assert_eq!(h.miners[&1].clock, WorkClock::Entering(due));
        for _ in 2..due {
            assert_eq!(advance(&mut h, &mut b), WorkClock::Entering(due));
        }
        assert!(matches!(advance(&mut h, &mut b),
            WorkClock::EnterVisit { started, .. } if started == due));
        assert_eq!(h.miners[&1].clock, WorkClock::StartUnload(due + 1));
        if cancel {
            h.interrupt(&[1], b.tick_count());
            assert_eq!(advance(&mut h, &mut b), WorkClock::Ready);
            assert_eq!(h.miners[&1].phase, Phase::Interrupted);
            assert!(h.docks.forced_pad(1).is_none());
            continue;
        }
        let WorkClock::Dumping(end) = advance(&mut h, &mut b) else {
            panic!("Unload begins one turn after Enter")
        };
        assert!((7..=9).contains(&(end - b.tick_count())));
        while b.tick_count() < end {
            assert_eq!(advance(&mut h, &mut b), WorkClock::Dumping(end));
        }
        assert_eq!(h.miners[&1].phase, Phase::Unloading);
        b.tick();
        h.visit_missions(&mut b, &rules, &meta);
        let WorkClock::Restart(next) = h.miners[&1].clock else {
            panic!("empty stage must schedule Harvest")
        };
        assert!((11..=13).contains(&(next - b.tick_count())));
        assert!(h.docks.forced_pad(1).is_some());
        h.tick(&mut b, &rules, &meta);
        assert!(h.docks.forced_pad(1).is_none());
        assert_eq!(h.miners[&1].phase, Phase::Idle);
        assert_eq!(h.miners[&1].clock, WorkClock::Restart(next));
    }
}

#[test]
fn recalled_worker_turns_on_enter_and_waits_for_the_next_alignment_check() {
    let mut rules = profile_rules("12");
    rules.general.enter_ticks = 15;
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "CMIN");
    insert_meta(&mut meta, 2, "GAREFN");
    for (heading, aligned) in [(32, false), (64, true)] {
        let mut b = open_battle(vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 8,
                y: 3,
                hp: 100,
                kind: KIND_TANK,
            },
            Unit {
                id: 2,
                side: SIDE_PLAYER,
                x: 2,
                y: 2,
                hp: 800,
                kind: KIND_BASE,
            },
        ]);
        b.set_campaign(true);
        b.set_worker(1, true);
        assert!(b.configure_body_turn(1, 225));
        assert!(b.seed_body_yaw(1, heading));
        let initial = b.body_yaw32(1);
        assert!(b.reserve_structure(2, 4, 3));
        assert!(b.set_refinery_dock(2));
        let mut h = Harvest::new(&[]);
        let mut m = Miner::new(8, 3, 0, SIDE_PLAYER, rules.miner_profile("CMIN"));
        m.add_portion(ResourceKind::Gem, 50);
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((2, 2));
        h.miners.insert(1, m);
        h.tick(&mut b, &rules, &meta);
        let WorkClock::Entering(first) = h.miners[&1].clock else {
            panic!("recall must schedule Enter");
        };
        for _ in 1..first {
            b.tick();
            h.tick(&mut b, &rules, &meta);
            assert_eq!(b.body_yaw32(1), initial);
            assert!(b.body_turn_idle(1));
            assert_eq!(h.miners[&1].phase, Phase::Docking);
        }
        b.tick();
        h.tick(&mut b, &rules, &meta);
        if !aligned {
            let WorkClock::Entering(next) = h.miners[&1].clock else {
                panic!("turn must keep the berth reserved");
            };
            assert!(next > first);
            assert!(!b.body_turn_idle(1));
            for _ in first..next {
                assert_eq!(h.miners[&1].phase, Phase::Docking);
                b.tick();
                h.tick(&mut b, &rules, &meta);
            }
        }
        assert_eq!(h.miners[&1].phase, Phase::Unloading);
    }
}

#[test]
fn exhausted_field_does_not_park_an_empty_truck_on_a_busy_berth() {
    let rules = profile_rules("12");
    let meta = HashMap::from([
        meta_entry(1, "CMIN"),
        meta_entry(2, "GAREFN"),
        meta_entry(3, "CMIN"),
    ]);
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 8,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 8,
            y: 6,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 4,
            side: SIDE_ENEMY,
            x: 11,
            y: 11,
            hp: 800,
            kind: KIND_BASE,
        },
    ]);
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
    assert!(b.reserve_structure(2, 4, 3));
    assert!(b.set_refinery_access(2, true));
    let mut h = Harvest::default();
    let before = b.credits();
    for (id, y) in [(1, 3), (3, 6)] {
        let mut m = Miner::new(8, y, 0, SIDE_PLAYER, rules.miner_profile("CMIN"));
        m.add_portion(ResourceKind::Gem, 50);
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((2, 2));
        h.miners.insert(id, m);
    }
    for _ in 0..600 {
        h.tick(&mut b, &rules, &meta);
        b.tick();
    }
    assert_eq!(b.credits(), before + 100);
    assert!(h.miners[&1].is_empty() && h.miners[&3].is_empty());
    assert!(h.docks.holders.is_empty());
    // The last truck also leaves after an unsuccessful Harvest visit.
    let last = b.units().iter().find(|u| u.id == 3).unwrap();
    assert_ne!(
        (last.x, last.y),
        docking_tile(Foundation {
            x: 2,
            y: 2,
            w: 4,
            h: 3
        })
    );
}

#[test]
fn berth_settles_on_the_dump_stage_and_releases_after_the_empty_stage() {
    let mut rules = profile_rules("12");
    rules.general.harvester_dump_ticks = 22;
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "CMIN");
    insert_meta(&mut meta, 2, "GAREFN");
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 8,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
    ]);
    b.set_campaign(true);
    assert!(b.reserve_structure(2, 4, 3));
    assert!(b.set_refinery_dock(2));
    let before = b.credits();
    let mut h = Harvest::new(&[]);
    let mut m = Miner::new(8, 3, 0, SIDE_PLAYER, rules.miner_profile("CMIN"));
    m.add_portion(ResourceKind::Gem, 50);
    m.phase = Phase::MovingToRefinery;
    m.target_ref = Some((2, 2));
    h.miners.insert(1, m);
    let mut start = None;
    let mut paid = None;
    let mut released = None;
    for tick in 0..300 {
        h.tick(&mut b, &rules, &meta);
        if h.miners[&1].phase == Phase::Unloading {
            start.get_or_insert(tick);
        } else if start.is_some() {
            released = Some(tick);
            break;
        }
        if b.credits() > before {
            paid.get_or_insert(tick);
            assert_eq!(b.credits(), before + 50);
        }
        b.tick();
    }
    assert_eq!(paid.unwrap() - start.unwrap(), 24);
    assert_eq!(released.unwrap() - paid.unwrap(), 23);
    assert!(matches!(h.miners[&1].clock, WorkClock::Restart(_)));
}

#[test]
fn map_ore_data3_frames_and_cargo_sixty() {
    let rules = map_ore_rules("4");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 5,
            y: 5,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let mut harvest = Harvest::new(&[]);
    harvest.set_map_ore(&[[5, 5, 3, 20]]);
    assert_eq!(harvest.field.ore.get(&(5, 5)).copied(), Some(4));
    assert_eq!(harvest.field.map_prices.get(&(5, 5)).copied(), Some(20));

    let mut frames = Vec::new();
    let mut gather_at = Vec::new();
    let mut guard = 0u32;
    while frames.len() < 4 && guard < 200 {
        guard += 1;
        let before = frames.len();
        harvest.tick(&mut b, &rules, &meta);
        harvest.drain_ore_updates(|x, y, frame| {
            assert_eq!((x, y), (5, 5));
            frames.push(frame);
        });
        if frames.len() > before {
            gather_at.push(b.tick_count());
            // Same battle tick must not take a second shovel.
            let cargo_after = harvest.miners.get(&1).map(|m| m.cargo);
            harvest.tick(&mut b, &rules, &meta);
            assert_eq!(
                harvest.miners.get(&1).map(|m| m.cargo),
                cargo_after,
                "same tick must not gather twice"
            );
            let mut extra = 0;
            harvest.drain_ore_updates(|_, _, _| extra += 1);
            assert_eq!(extra, 0, "same tick must not emit a second frame");
        }
        b.tick();
    }

    assert_eq!(frames, vec![Some(2), Some(1), Some(0), None]);
    assert_eq!(gather_at, [19, 38, 57, 76]);
    for w in gather_at.windows(2) {
        assert_eq!(
            w[1].saturating_sub(w[0]),
            cut_period(2),
            "gather ticks {gather_at:?}"
        );
    }
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(60));
    assert_eq!(harvest.miners.get(&1).map(|m| m.loads), Some(3));
    assert!(!harvest.field.ore.contains_key(&(5, 5)));
    assert!(!harvest.field.map_prices.contains_key(&(5, 5)));
}

/// data=0: single clear action, no load / no credit.
#[test]
fn map_ore_initial_zero_clears_without_load() {
    let rules = map_ore_rules("4");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 4,
            y: 4,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let mut harvest = Harvest::new(&[]);
    harvest.set_map_ore(&[[4, 4, 0, 20]]);
    assert_eq!(harvest.field.ore.get(&(4, 4)).copied(), Some(1));

    for _ in 0..19 {
        harvest.tick(&mut b, &rules, &meta);
        assert_eq!(harvest.miners[&1].cargo, 0, "cut still in progress");
        assert!(harvest.field.dirty.is_empty());
        b.tick();
    }
    harvest.tick(&mut b, &rules, &meta);
    let mut updates = Vec::new();
    harvest.drain_ore_updates(|x, y, frame| updates.push((x, y, frame)));
    assert_eq!(updates, vec![(4, 4, None)]);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(0));
    assert_eq!(harvest.miners.get(&1).map(|m| m.loads), Some(0));
    assert!(!harvest.field.ore.contains_key(&(4, 4)));
}

/// Non-profiled path also skips cargo on the final clear.
#[test]
fn map_ore_non_profiled_clear_adds_no_cargo() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 3,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    let mut harvest = Harvest::new(&[]);
    harvest.set_map_ore(&[[3, 3, 0, 15]]);

    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(0));
    let mut cleared = false;
    harvest.drain_ore_updates(|_, _, frame| {
        assert!(frame.is_none());
        cleared = true;
    });
    assert!(cleared);
}

/// Dirty queue preserves gather order across cells; drain empties it.
#[test]
fn map_ore_drain_preserves_order_then_clears() {
    let rules = map_ore_rules("8");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let mut harvest = Harvest::new(&[]);
    harvest.set_map_ore(&[[2, 2, 1, 10], [6, 6, 1, 10]]);

    for _ in 0..19 {
        harvest.tick(&mut b, &rules, &meta);
        assert_eq!(harvest.miners[&1].cargo, 0, "cut still in progress");
        assert!(harvest.field.dirty.is_empty());
        b.tick();
    }
    harvest.tick(&mut b, &rules, &meta);
    let mut first = Vec::new();
    harvest.drain_ore_updates(|x, y, frame| first.push((x, y, frame)));
    assert_eq!(first, vec![(2, 2, Some(0))]);
    let first_tick = b.tick_count();

    // A new complete cutting cycle clears the exhausted overlay.
    let mut second = Vec::new();
    let mut guard = 0u32;
    while second.is_empty() && guard < 64 {
        guard += 1;
        b.tick();
        harvest.tick(&mut b, &rules, &meta);
        harvest.drain_ore_updates(|x, y, frame| second.push((x, y, frame)));
    }
    assert_eq!(second, vec![(2, 2, None)]);
    assert_eq!(b.tick_count().saturating_sub(first_tick), cut_period(2));

    // Empty drain after publish.
    let mut third = 0;
    harvest.drain_ore_updates(|_, _, _| third += 1);
    assert_eq!(third, 0);
}

/// Player and computer share one map-ore layer.
#[test]
fn map_ore_shared_between_player_and_enemy() {
    let rules = map_ore_rules("4");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 10, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 12, "NAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 5,
            y: 5,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 10,
            side: SIDE_ENEMY,
            x: 5,
            y: 5,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 12,
            side: SIDE_ENEMY,
            x: 10,
            y: 10,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let mut harvest = Harvest::new(&[]);
    harvest.set_map_ore(&[[5, 5, 3, 20]]);

    for _ in 0..19 {
        harvest.tick(&mut b, &rules, &meta);
        assert_eq!(harvest.miners[&10].cargo, 0);
        assert_eq!(harvest.miners[&1].cargo, 0, "cut still in progress");
        assert!(harvest.field.dirty.is_empty());
        b.tick();
    }
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.field.ore.get(&(5, 5)).copied(), Some(2));
    assert_eq!(harvest.miners.get(&10).map(|m| m.cargo), Some(20));
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(20));
}

/// Gathering map ore must not grant ledger credits early.
#[test]
fn map_ore_gather_does_not_grant_early() {
    let rules = map_ore_rules("4");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 8,
            y: 8,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let before = b.credits();
    let mut harvest = Harvest::new(&[]);
    harvest.set_map_ore(&[[8, 8, 2, 25]]);

    for _ in 0..19 {
        harvest.tick(&mut b, &rules, &meta);
        assert_eq!(harvest.miners[&1].cargo, 0, "cut still in progress");
        assert!(harvest.field.dirty.is_empty());
        b.tick();
    }
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(b.credits(), before);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(25));
    let first_tick = b.tick_count();

    // Same tick: no second load / no ledger grant.
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(b.credits(), before);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(25));

    for _ in 0..(cut_period(2).saturating_sub(1)) {
        b.tick();
        harvest.tick(&mut b, &rules, &meta);
        assert_eq!(
            harvest.miners.get(&1).map(|m| m.cargo),
            Some(25),
            "must wait full map gather gap"
        );
        assert_eq!(b.credits(), before);
    }
    b.tick();
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(b.tick_count().saturating_sub(first_tick), cut_period(2));
    assert_eq!(b.credits(), before);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(50));
}

/// Under-construction (buildup) pads are not ready docks until buildup ends.
#[test]
fn buildup_refinery_not_ready_until_complete() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 5,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    assert!(b.begin_buildup(2, 40));
    assert!(b.buildup(2).is_some());

    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(5, 3, 0, SIDE_PLAYER, None);
        m.cargo = 9;
        m.phase = Phase::Idle;
        m
    });

    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(
        harvest.miners.get(&1).and_then(|m| m.target_ref),
        None,
        "buildup pad must not be selected"
    );
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(9));
    assert_eq!(b.credits(), 1000);

    // Clear buildup → Ready; drop scan throttle so idle re-finds immediately.
    assert!(b.begin_buildup(2, 0));
    assert!(b.buildup(2).is_none());
    if let Some(miner) = harvest.miners.get_mut(&1) {
        miner.last_scan_tick = None;
    }
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(
        harvest.miners.get(&1).and_then(|m| m.target_ref),
        Some((0, 0)),
        "ready pad must become selectable"
    );
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(9));
}

/// Half-full capture with ore nearby: deliver to new owner's dock, not resume gather.
#[test]
fn half_load_owner_change_prefers_return_over_nearby_ore() {
    let rules = profile_rules("50");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 10, "HARV");
    insert_meta(&mut meta, 11, "NAREFN");

    let mut units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 8,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 10,
            side: SIDE_ENEMY,
            x: 6,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 11,
            side: SIDE_ENEMY,
            x: 8,
            y: 8,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut harvest = Harvest::new(&[[6, 3, 40], [7, 3, 40]]);
    let profile = rules.miner_profile("HARV");
    harvest.miners.insert(10, {
        let mut m = Miner::new(6, 3, 0, SIDE_ENEMY, profile);
        m.cargo = 25;
        m.loads = 1;
        m.phase = Phase::Harvesting;
        m.target_ore = Some((6, 3));
        m.target_ref = Some((8, 8));
        m
    });

    // Capture → player: clear old dock/ore; half load must return, not chase ore.
    units.iter_mut().find(|u| u.id == 10).unwrap().side = SIDE_PLAYER;
    let mut b = open_battle(units);
    b.set_campaign(true);
    let before = b.credits();
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.miners.get(&10).map(|m| m.side), Some(SIDE_PLAYER));
    assert_eq!(harvest.miners.get(&10).map(|m| m.cargo), Some(25));
    assert_eq!(harvest.miners.get(&10).map(|m| m.loads), Some(1));
    assert!(
        harvest.miners.get(&10).map(|m| m.prefer_return) == Some(true),
        "captured cargo must prefer return"
    );
    assert_eq!(
        harvest.miners.get(&10).and_then(|m| m.target_ore),
        None,
        "must not keep / re-lock ore while delivering captured cargo"
    );
    assert_ne!(
        harvest.miners.get(&10).and_then(|m| m.target_ref),
        Some((8, 8)),
        "old owner's pad must be cleared"
    );
    assert_eq!(
        harvest.miners.get(&10).and_then(|m| m.target_ref),
        Some((0, 0)),
        "must lock new owner's ready GAREFN"
    );
    assert_eq!(
        harvest.miners.get(&10).map(|m| m.phase),
        Some(Phase::MovingToRefinery)
    );
    assert_eq!(b.credits(), before, "must not credit anyone mid-transfer");
}

/// Destroyed primary pad is replaced by another same-owner ready refinery.
#[test]
fn multi_refinery_replaces_destroyed_target() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 3, "GAREFN");

    let mut units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 5,
            y: 1,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 0,
            y: 6,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(5, 1, 0, SIDE_PLAYER, None);
        m.cargo = 6;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((0, 0));
        m
    });

    // Primary destroyed: continue-lock must drop it and bind the survivor.
    units.iter_mut().find(|u| u.id == 2).unwrap().hp = 0;
    let mut b = open_battle(units);
    b.set_campaign(true);
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(
        harvest.miners.get(&1).and_then(|m| m.target_ref),
        Some((0, 6)),
        "must replace destroyed pad with the other ready same-owner refinery"
    );
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(6));
    assert_eq!(b.credits(), 1000);
}

/// Destroyed dock during unload: no credit, cargo kept, no second invented dump.
#[test]
fn destroyed_dock_during_unload_does_not_credit_twice() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    let mut units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 5,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(5, 3, 0, SIDE_PLAYER, None);
        m.cargo = 12;
        m.phase = Phase::Unloading;
        m.target_ref = Some((0, 0));
        m
    });

    units.iter_mut().find(|u| u.id == 2).unwrap().hp = 0;
    let mut b = open_battle(units);
    b.set_campaign(true);
    let before = b.credits();
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(b.credits(), before, "destroyed pad must not settle");
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(12));
    assert!(
        harvest.miners.get(&1).map(|m| m.prefer_return) == Some(true),
        "cargo still needs delivery"
    );

    // Second pass still invents no credits without a ready dock.
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(b.credits(), before);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(12));
}

/// JSON amount ore still ignores drain; set_map_ore does not publish.
#[test]
fn json_ore_and_set_map_ore_do_not_emit_until_gather() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 3,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 1,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    let mut harvest = Harvest::new(&[[3, 3, 5]]);
    let mut n = 0;
    harvest.drain_ore_updates(|_, _, _| n += 1);
    assert_eq!(n, 0);

    harvest.set_map_ore(&[[7, 7, 2, 9]]);
    harvest.drain_ore_updates(|_, _, _| n += 1);
    assert_eq!(n, 0);
    // Legacy cell kept; map cell bound separately.
    assert_eq!(harvest.field.ore.get(&(3, 3)).copied(), Some(5));
    assert_eq!(harvest.field.ore.get(&(7, 7)).copied(), Some(3));
    assert!(!harvest.field.map_prices.contains_key(&(3, 3)));

    // Standing on the JSON cell: gather must not publish map-ore dirty events.
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(harvest.field.ore.get(&(3, 3)).copied(), Some(4));
    harvest.drain_ore_updates(|_, _, _| n += 1);
    assert_eq!(n, 0, "unbound JSON ore must not emit draw updates");
}

fn map_ore_rules(storage: &str) -> Rules {
    let mut sections: Sections = BTreeMap::new();
    sections.insert(
        "VehicleTypes".into(),
        vec![("0".into(), "HARV".into()), ("1".into(), "CMIN".into())],
    );
    sections.insert(
        "BuildingTypes".into(),
        vec![("0".into(), "GAREFN".into()), ("1".into(), "NAREFN".into())],
    );
    sections.insert(
        "General".into(),
        vec![("ChronoHarvTooFarDistance".into(), "50".into())],
    );
    sections.insert("Riparius".into(), vec![("Value".into(), "25".into())]);
    sections.insert("Cruentus".into(), vec![("Value".into(), "50".into())]);
    sections.insert(
        "HARV".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Harvester".into(), "yes".into()),
            ("Storage".into(), storage.into()),
            ("Speed".into(), "4".into()),
        ],
    );
    sections.insert(
        "CMIN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Harvester".into(), "yes".into()),
            ("Storage".into(), "3".into()),
            ("Teleporter".into(), "yes".into()),
        ],
    );
    sections.insert(
        "GAREFN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Refinery".into(), "yes".into()),
        ],
    );
    sections.insert(
        "NAREFN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Refinery".into(), "yes".into()),
        ],
    );
    Rules::new(&sections)
}

/// Custom miner Dock= with mixed-case far pad only; near GAREFN is not allowed.
fn dock_filter_rules(dock: &str) -> Rules {
    let mut sections: Sections = BTreeMap::new();
    sections.insert(
        "VehicleTypes".into(),
        vec![("0".into(), "CUSTMIN".into()), ("1".into(), "HARV".into())],
    );
    sections.insert(
        "BuildingTypes".into(),
        vec![
            ("0".into(), "CUSTREF".into()),
            ("1".into(), "GAREFN".into()),
            ("2".into(), "NAREFN".into()),
        ],
    );
    sections.insert("Riparius".into(), vec![("Value".into(), "25".into())]);
    sections.insert(
        "CUSTMIN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Harvester".into(), "yes".into()),
            ("Storage".into(), "2".into()),
            ("Speed".into(), "4".into()),
            ("Dock".into(), dock.into()),
        ],
    );
    sections.insert(
        "HARV".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Harvester".into(), "yes".into()),
            ("Storage".into(), "2".into()),
            ("Speed".into(), "4".into()),
        ],
    );
    sections.insert(
        "CUSTREF".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Refinery".into(), "yes".into()),
            ("Foundation".into(), "4x3".into()),
        ],
    );
    sections.insert(
        "GAREFN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Refinery".into(), "yes".into()),
        ],
    );
    sections.insert(
        "NAREFN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Refinery".into(), "yes".into()),
        ],
    );
    Rules::new(&sections)
}

#[test]
fn dock_allow_rejects_near_wrong_type_keeps_far_allowed() {
    // Dock=NaReFn (mixed case): near GAREFN rejected, far NAREFN selected.
    let rules = dock_filter_rules("NaReFn");
    let narefn = rules.get("NAREFN").unwrap().index;
    assert_eq!(rules.dock_allow_list("CUSTMIN"), Some(&[narefn][..]));

    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "CUSTMIN");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 3, "NAREFN");

    // Near GAREFN at (2,2); far NAREFN at (2,8). Miner at dock edge of near pad.
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 6,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 2,
            y: 8,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let mut harvest = Harvest::new(&[]);
    harvest.prepare(&mut b, &rules, &meta);
    let chosen = harvest
        .docks
        .find_pad(&rules, &meta, (6, 3), SIDE_PLAYER, 1, None);
    assert_eq!(chosen, Some((2, 8)), "must skip nearer disallowed pad");
    assert!(
        !refinery_still_valid(&b, &rules, &meta, 2, 2, SIDE_PLAYER, 1),
        "near GAREFN must fail Dock filter"
    );
    assert!(refinery_still_valid(
        &b,
        &rules,
        &meta,
        2,
        8,
        SIDE_PLAYER,
        1
    ));
}

#[test]
fn dock_allow_unknown_list_keeps_cargo_no_income() {
    let rules = dock_filter_rules("NOPE,ALSOMISSING");
    assert_eq!(rules.dock_allow_list("CUSTMIN"), Some(&[][..]));

    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "CUSTMIN");
    insert_meta(&mut meta, 2, "GAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 6,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let before = b.credits();
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(
            6,
            3,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 2,
                teleporter: false,
                max_recall: 50,
            }),
        );
        m.cargo = 40;
        m.loads = 2;
        m.phase = Phase::Unloading;
        m.target_ref = Some((2, 2));
        m
    });

    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(b.credits(), before, "all-unknown Dock must not credit");
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(40));
    assert!(
        harvest
            .docks
            .find_pad(&rules, &meta, (6, 3), SIDE_PLAYER, 1, None)
            .is_none(),
        "no allowed pad → keep cargo and wait"
    );
}

#[test]
fn dock_allow_reselects_when_cached_pad_fails_filter() {
    let rules = dock_filter_rules("CUSTREF");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "CUSTMIN");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 3, "CUSTREF");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 6,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 2,
            y: 8,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(
            6,
            3,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 2,
                teleporter: false,
                max_recall: 50,
            }),
        );
        m.cargo = 25;
        m.loads = 1;
        m.phase = Phase::MovingToRefinery;
        // Cached disallowed pad must be dropped and CUSTREF reselected.
        m.target_ref = Some((2, 2));
        m
    });

    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(
        harvest.miners.get(&1).and_then(|m| m.target_ref),
        Some((2, 8)),
        "must reselect allowed CUSTREF after cached GAREFN fails Dock"
    );
}

#[test]
fn dock_allow_replaced_pad_cannot_bypass_on_settle() {
    // Miner allows only CUSTREF; settle under a GAREFN at the cached coords must not credit.
    let rules = dock_filter_rules("CUSTREF");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "CUSTMIN");
    // Pad at (2,2) is GAREFN — replaced/wrong type vs Dock allow-list.
    insert_meta(&mut meta, 2, "GAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 6,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let before = b.credits();
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(
            6,
            3,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 2,
                teleporter: false,
                max_recall: 50,
            }),
        );
        m.cargo = 50;
        m.loads = 2;
        m.phase = Phase::Unloading;
        m.target_ref = Some((2, 2));
        m
    });

    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(
        b.credits(),
        before,
        "replaced disallowed pad must not settle"
    );
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(50));
}

#[test]
fn dock_allow_tick_income_only_on_allowed_pad() {
    let rules = dock_filter_rules("garefn");
    assert!(rules.dock_allow_list("CUSTMIN").is_some());

    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "CUSTMIN");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 3, "NAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 6,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 2,
            y: 8,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let before = b.credits();
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(
            6,
            3,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 2,
                teleporter: false,
                max_recall: 50,
            }),
        );
        m.cargo = 75;
        m.loads = 2;
        m.phase = Phase::Unloading;
        m.target_ref = Some((2, 2));
        m
    });

    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(
        b.credits(),
        before + 75,
        "allowed GAREFN must grant real tick income"
    );
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(0));

    // Same cargo under disallowed NAREFN at its edge must not grant.
    let units2 = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 6,
            y: 9,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 2,
            y: 8,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b2 = open_battle(units2);
    b2.set_campaign(true);
    let before2 = b2.credits();
    let mut harvest2 = Harvest::new(&[]);
    harvest2.miners.insert(1, {
        let mut m = Miner::new(
            6,
            9,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 2,
                teleporter: false,
                max_recall: 50,
            }),
        );
        m.cargo = 40;
        m.loads = 2;
        m.phase = Phase::Unloading;
        m.target_ref = Some((2, 8));
        m
    });
    harvest2.tick(&mut b2, &rules, &meta);
    assert_eq!(b2.credits(), before2, "disallowed NAREFN must not grant");
    assert_eq!(harvest2.miners.get(&1).map(|m| m.cargo), Some(40));
}

/// Closed loop: gather → return → unload → resume same last_ore cell (player path).
#[test]
fn full_cycle_gather_return_unload_continues_last_ore() {
    let rules = profile_rules("50");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    // Storage 2, ore cell with plenty; stand on ore then dock edge after full.
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 8,
            y: 8,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let mut harvest = Harvest::new(&[[8, 8, 200]]);

    // Two profiled loads → full.
    harvest.tick(&mut b, &rules, &meta);
    for _ in 0..MOVE_PERIOD {
        b.tick();
        harvest.tick(&mut b, &rules, &meta);
    }
    assert!(harvest.miners.get(&1).unwrap().is_full());
    assert_eq!(
        harvest.miners.get(&1).and_then(|m| m.last_ore),
        Some((8, 8))
    );

    // Park at dock edge and unload.
    let mut b2 = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 4,
            y: 1,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ]);
    b2.set_campaign(true);
    let before = b2.credits();
    if let Some(miner) = harvest.miners.get_mut(&1) {
        miner.last_x = 4;
        miner.last_y = 1;
        miner.phase = Phase::MovingToRefinery;
        miner.target_ref = Some((0, 0));
    }
    harvest.tick(&mut b2, &rules, &meta);
    assert_eq!(b2.credits(), before + 50);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(0));
    assert_eq!(harvest.miners.get(&1).map(|m| m.phase), Some(Phase::Idle));

    // Next decide: prefer last_ore (8,8) over any nearer empty invent.
    harvest.tick(&mut b2, &rules, &meta);
    assert_eq!(
        harvest.miners.get(&1).and_then(|m| m.target_ore),
        Some((8, 8)),
        "after unload must continue at last harvested ore cell"
    );
    assert_eq!(
        harvest.miners.get(&1).map(|m| m.phase),
        Some(Phase::MovingToOre)
    );
}

/// Two full miners, one pad: first holds dock; second queues (no double unload).
#[test]
fn multi_miner_congestion_second_queues_until_dock_free() {
    let mut raw: Sections = BTreeMap::new();
    raw.insert("VehicleTypes".into(), vec![("0".into(), "HARV".into())]);
    raw.insert("BuildingTypes".into(), vec![("0".into(), "GAREFN".into())]);
    raw.insert(
        "General".into(),
        vec![
            ("ChronoHarvTooFarDistance".into(), "50".into()),
            ("HarvesterTooFarDistance".into(), "20".into()),
        ],
    );
    raw.insert("Riparius".into(), vec![("Value".into(), "25".into())]);
    raw.insert(
        "HARV".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Harvester".into(), "yes".into()),
            ("Storage".into(), "2".into()),
            ("Speed".into(), "4".into()),
        ],
    );
    raw.insert(
        "GAREFN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Refinery".into(), "yes".into()),
        ],
    );
    let rules = Rules::new(&raw);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "HARV");
    insert_meta(&mut meta, 3, "GAREFN");

    // pad GAREFN 4×3@(0,0) → dock (3,1), land (4,1).
    // Miner 1 on land (4,1) is inside REFINERY_NEAR=1 so one tick can unload;
    // miner 2@(9,3) stays outside the band (still approaching / may queue).
    // Same-pass dual-near congestion is covered by near_pair_*.
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 4,
            y: 1,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 9,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let before = b.credits();
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(
            4,
            1,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 2,
                teleporter: false,
                max_recall: 50,
            }),
        );
        m.cargo = 50;
        m.loads = 2;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((0, 0));
        m
    });
    harvest.miners.insert(2, {
        let mut m = Miner::new(
            9,
            3,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 2,
                teleporter: false,
                max_recall: 50,
            }),
        );
        m.cargo = 50;
        m.loads = 2;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((0, 0));
        m
    });

    // First tick: miner 1 near → unload; miner 2 still approaching / may queue.
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(b.credits(), before + 50, "first miner unloads once");
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(0));
    // Miner 2 must not have dumped in the same settle while 1 held the pad mid-tick;
    // after 1 releases, 2 may still be MovingToRefinery (not yet near).
    assert_eq!(harvest.miners.get(&2).map(|m| m.cargo), Some(50));
    assert!(
        matches!(
            harvest.miners.get(&2).map(|m| m.phase),
            Some(Phase::MovingToRefinery) | Some(Phase::Idle)
        ),
        "second miner waits or re-aims; does not invent a second pad"
    );
    assert!(
        harvest.docks.holders.len() <= 1,
        "at most one holder on the shared pad"
    );
}

/// Same-pass congestion when both miners sit inside REFINERY_NEAR=1.
/// Land (4,1) and footprint-adjacent (4,0) on 4×3@(0,0); first unloads,
/// deferred holder release keeps second from dumping in the same settle.
#[test]
fn near_pair_second_keeps_cargo_until_holder_flushes() {
    let mut raw: Sections = BTreeMap::new();
    raw.insert("VehicleTypes".into(), vec![("0".into(), "HARV".into())]);
    raw.insert("BuildingTypes".into(), vec![("0".into(), "GAREFN".into())]);
    raw.insert(
        "General".into(),
        vec![
            ("ChronoHarvTooFarDistance".into(), "50".into()),
            ("HarvesterTooFarDistance".into(), "20".into()),
        ],
    );
    raw.insert("Riparius".into(), vec![("Value".into(), "25".into())]);
    raw.insert(
        "HARV".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Harvester".into(), "yes".into()),
            ("Storage".into(), "2".into()),
            ("Speed".into(), "4".into()),
        ],
    );
    raw.insert(
        "GAREFN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Refinery".into(), "yes".into()),
        ],
    );
    let rules = Rules::new(&raw);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "HARV");
    insert_meta(&mut meta, 3, "GAREFN");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 4,
            y: 1,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 4,
            y: 0,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let before = b.credits();
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(
            4,
            1,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 2,
                teleporter: false,
                max_recall: 50,
            }),
        );
        m.cargo = 50;
        m.loads = 2;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((0, 0));
        m
    });
    harvest.miners.insert(2, {
        let mut m = Miner::new(
            4,
            0,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 2,
                teleporter: false,
                max_recall: 50,
            }),
        );
        m.cargo = 50;
        m.loads = 2;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((0, 0));
        m
    });
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(b.credits(), before + 50, "first near miner unloads once");
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(0));
    assert_eq!(
        harvest.miners.get(&2).map(|m| m.cargo),
        Some(50),
        "peer kept off the pad while holder deferred through the pass"
    );
}

/// Ore cell drained / unstandable while MovingToOre → drop and rescan (both sides).
#[test]
fn ore_invalidated_while_moving_drops_target_player_and_computer() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    insert_meta(&mut meta, 10, "HARV");
    insert_meta(&mut meta, 11, "NAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 1,
            y: 1,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 6,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 10,
            side: SIDE_ENEMY,
            x: 8,
            y: 1,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 11,
            side: SIDE_ENEMY,
            x: 6,
            y: 6,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let mut harvest = Harvest::new(&[[4, 1, 5], [5, 1, 5]]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(1, 1, 0, SIDE_PLAYER, None);
        m.phase = Phase::MovingToOre;
        m.target_ore = Some((4, 1));
        m
    });
    harvest.miners.insert(10, {
        let mut m = Miner::new(8, 1, 0, SIDE_ENEMY, None);
        m.phase = Phase::MovingToOre;
        m.target_ore = Some((5, 1));
        m
    });

    // Drain both targeted cells before arrival.
    harvest.field.ore.remove(&(4, 1));
    harvest.field.ore.remove(&(5, 1));
    harvest.field.depleted.insert((4, 1));
    harvest.field.depleted.insert((5, 1));

    harvest.tick(&mut b, &rules, &meta);
    harvest.tick(&mut b, &rules, &meta);
    assert_ne!(
        harvest.miners.get(&1).and_then(|m| m.target_ore),
        Some((4, 1)),
        "player must drop depleted ore target"
    );
    assert_ne!(
        harvest.miners.get(&10).and_then(|m| m.target_ore),
        Some((5, 1)),
        "computer must drop depleted ore target on the same path"
    );
}

/// Far return with HarvesterTooFarDistance=0: queue instead of immediate dock reserve.
#[test]
fn too_far_queues_without_dock_reserve() {
    let mut raw: Sections = BTreeMap::new();
    raw.insert("VehicleTypes".into(), vec![("0".into(), "HARV".into())]);
    raw.insert("BuildingTypes".into(), vec![("0".into(), "GAREFN".into())]);
    raw.insert(
        "General".into(),
        vec![
            ("ChronoHarvTooFarDistance".into(), "50".into()),
            ("HarvesterTooFarDistance".into(), "0".into()),
        ],
    );
    raw.insert("Riparius".into(), vec![("Value".into(), "25".into())]);
    raw.insert(
        "HARV".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Harvester".into(), "yes".into()),
            ("Storage".into(), "2".into()),
            ("Speed".into(), "4".into()),
        ],
    );
    raw.insert(
        "GAREFN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Refinery".into(), "yes".into()),
        ],
    );
    let rules = Rules::new(&raw);
    assert_eq!(rules.harvester_too_far, 0);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 10,
            y: 10,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(
            10,
            10,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 2,
                teleporter: false,
                max_recall: 50,
            }),
        );
        m.cargo = 40;
        m.loads = 2;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((0, 0));
        m
    });

    harvest.tick(&mut b, &rules, &meta);
    assert!(
        harvest.docks.holders.is_empty(),
        "too-far return must not reserve the pad"
    );
    assert_eq!(
        harvest.miners.get(&1).map(|m| m.phase),
        Some(Phase::MovingToRefinery)
    );
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(40));
}

/// Interrupt releases dock hold so a peer can claim the pad.
#[test]
fn interrupt_releases_dock_for_peer() {
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "HARV");
    insert_meta(&mut meta, 3, "GAREFN");

    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 6,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 7,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_campaign(true);
    let mut harvest = Harvest::new(&[]);
    harvest.docks.holders.insert((0, 0), 1);
    harvest.miners.insert(1, {
        let mut m = Miner::new(
            6,
            3,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 2,
                teleporter: false,
                max_recall: 50,
            }),
        );
        m.cargo = 40;
        m.loads = 2;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((0, 0));
        m
    });
    harvest.miners.insert(2, {
        let mut m = Miner::new(
            7,
            3,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 2,
                teleporter: false,
                max_recall: 50,
            }),
        );
        m.cargo = 40;
        m.loads = 2;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((0, 0));
        m
    });

    harvest.interrupt(&[1], b.tick_count());
    assert!(
        !harvest.docks.holders.contains_key(&(0, 0)),
        "interrupt must free the dock slot"
    );
    assert_eq!(
        harvest.miners.get(&1).map(|m| m.phase),
        Some(Phase::Interrupted)
    );
}

#[test]
fn gather_at_pins_ore_and_clears_interrupt() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    let mut b = open_battle(vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 1,
        y: 1,
        hp: 100,
        kind: KIND_TANK,
    }]);
    let mut harvest = Harvest::new(&[[5, 5, 40]]);
    harvest.prepare(&mut b, &rules, &meta);
    harvest.interrupt(&[1], 0);
    assert_eq!(
        harvest.miners.get(&1).map(|m| m.phase),
        Some(Phase::Interrupted)
    );
    harvest.gather_at(&mut b, &[1], 5, 5, 10);
    let m = harvest.miners.get(&1).unwrap();
    assert_eq!(m.phase, Phase::MovingToOre);
    assert_eq!(m.target_ore, Some((5, 5)));
    assert!(m.explicit_gather);
}

#[test]
fn dock_at_forces_player_pad() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 6,
            y: 3,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 1000,
            kind: KIND_BASE,
        },
    ]);
    let mut harvest = Harvest::new(&[]);
    harvest.prepare(&mut b, &rules, &meta);
    if let Some(m) = harvest.miners.get_mut(&1) {
        m.cargo = 25;
        m.loads = 1;
        m.ore_loads = 1;
    }
    harvest.dock_at(&mut b, &rules, &meta, &[(1, 2)], 5);
    assert_eq!(harvest.docks.forced_pad(1), Some((0, 0)));
    assert_eq!(
        harvest.miners.get(&1).map(|m| m.phase),
        Some(Phase::MovingToRefinery)
    );
    assert_eq!(
        harvest.miners.get(&1).and_then(|m| m.target_ref),
        Some((0, 0))
    );
}

#[test]
fn ore_growth_stacks_neighbor_on_interval() {
    let mut b = open_battle(vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 0,
        y: 0,
        hp: 1,
        kind: KIND_TANK,
    }]);
    let mut harvest = Harvest::new(&[[2, 2, 5]]);
    harvest.set_growth_flags(true, false);
    assert!(b.can_place(3, 2, 1, 1));
    harvest.field.tick_growth(&mut b, 300, 300);
    let grew = harvest.field.ore.contains_key(&(3, 2))
        || harvest.field.ore.contains_key(&(2, 3))
        || harvest.field.ore.contains_key(&(1, 2))
        || harvest.field.ore.contains_key(&(2, 1))
        || harvest.field.ore.get(&(2, 2)).copied().unwrap_or(0) > 5;
    assert!(grew, "growth pulse must stack or sprout a neighbor");
}

#[test]
fn slave_master_type_requires_enslaves() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    let unit = |id, kind, x| Unit {
        id,
        side: SIDE_PLAYER,
        x,
        y: 1,
        hp: 100,
        kind,
    };
    let mut b = open_battle(vec![unit(1, KIND_TANK, 8), unit(2, KIND_BASE, 1)]);
    let mut harvest = Harvest::new(&[]);
    harvest.prepare(&mut b, &rules, &meta);
    assert!(!harvest.slaves.is_master(1));
    assert!(!harvest.slaves.is_master(2));
}

/// Incremental refresh must not wipe unrelated map-ore cells (main-loop contract).
#[test]
fn refresh_map_ore_keeps_neighbor_cells() {
    let mut harvest = Harvest::new(&[]);
    harvest.set_map_ore(&[[1, 1, 2, 10], [3, 3, 4, 20]]);
    assert_eq!(harvest.field.stock((1, 1)), 3);
    assert_eq!(harvest.field.stock((3, 3)), 5);
    harvest.refresh_map_ore(&mut open_battle(Vec::new()), &[[1, 1, 0, 10]]);
    assert_eq!(harvest.field.stock((1, 1)), 1, "updated cell");
    assert_eq!(
        harvest.field.stock((3, 3)),
        5,
        "neighbor must survive single-cell refresh"
    );
    assert_eq!(harvest.field.map_prices.get(&(3, 3)).copied(), Some(20));
    let mut dirty = Vec::new();
    harvest.drain_ore_updates(|x, y, frame| dirty.push((x, y, frame)));
    assert!(
        dirty.iter().any(|&(x, y, _)| x == 1 && y == 1),
        "refresh emits dirty for the touched cell"
    );
    assert!(
        !dirty.iter().any(|&(x, y, _)| x == 3 && y == 3),
        "neighbor must not be dirtied"
    );
}

/// Near pad enters Docking then Unloading in one economy pass when facing is free.
#[test]
fn near_pad_docks_then_unloads_same_tick_without_body_turn() {
    let rules = test_rules();
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HARV");
    insert_meta(&mut meta, 2, "GAREFN");
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 3,
            y: 1,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ]);
    let before = b.credits();
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(3, 1, 0, SIDE_PLAYER, None);
        m.cargo = 40;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((0, 0));
        m
    });
    let _ = harvest.docks.try_reserve((0, 0), 1);
    harvest.tick(&mut b, &rules, &meta);
    assert_eq!(b.credits(), before + 40);
    assert_eq!(harvest.miners.get(&1).map(|m| m.cargo), Some(0));
    assert_eq!(harvest.miners.get(&1).map(|m| m.phase), Some(Phase::Idle));
}

/// Forced DockOrder skips ChronoHarvTooFarDistance so recall may still fire.
#[test]
fn chrono_forced_pad_bypasses_max_recall_ceiling() {
    let rules = profile_rules("3");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "CMIN");
    insert_meta(&mut meta, 2, "GAREFN");
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 10,
            y: 1,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
    ]);
    b.set_campaign(true);
    b.set_worker(1, true);
    let mut harvest = Harvest::new(&[]);
    harvest.miners.insert(1, {
        let mut m = Miner::new(
            10,
            1,
            0,
            SIDE_PLAYER,
            Some(MinerProfile {
                storage: 3,
                teleporter: true,
                max_recall: 3,
            }),
        );
        m.cargo = 30;
        m.loads = 1;
        m.ore_loads = 1;
        m.phase = Phase::MovingToRefinery;
        m.target_ref = Some((0, 0));
        m
    });
    assert!(
        harvest
            .docks
            .force_pad(&b, &rules, &meta, 1, SIDE_PLAYER, (0, 0))
    );
    let _ = harvest.docks.try_reserve((0, 0), 1);
    // Docking tile for 4×3 at (0,0) is (3,1); dist from (10,1) = 7 > max_recall 3.
    let (dock_x, dock_y) = super::docking_tile(Foundation {
        x: 0,
        y: 0,
        w: 4,
        h: 3,
    });
    let dist = super::chebyshev(10, 1, dock_x, dock_y);
    assert!(dist > 3, "precondition dist={dist}");
    harvest.tick(&mut b, &rules, &meta);
    let u = b.units().iter().find(|u| u.id == 1).unwrap();
    assert_ne!(
        (u.x, u.y),
        (10, 1),
        "forced chrono must recall past max_recall"
    );
}

/// FreeSlaves on master loss: crew leave the yard (control released).
#[test]
fn slave_yard_frees_crew_when_master_dies() {
    let mut sections: Sections = BTreeMap::new();
    sections.insert("BuildingTypes".into(), vec![("0".into(), "YAREFN".into())]);
    sections.insert("InfantryTypes".into(), vec![("0".into(), "SLAVE".into())]);
    sections.insert(
        "YAREFN".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("Refinery".into(), "yes".into()),
            ("Enslaves".into(), "SLAVE".into()),
            ("SlavesNumber".into(), "1".into()),
            ("SlaveRegenRate".into(), "100".into()),
        ],
    );
    sections.insert(
        "SLAVE".into(),
        vec![
            ("Strength".into(), "50".into()),
            ("Storage".into(), "1".into()),
            ("HarvestRate".into(), "3".into()),
            ("Speed".into(), "4".into()),
        ],
    );
    let rules = Rules::new(&sections);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "YAREFN");
    let mut b = open_battle(vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 2,
        y: 2,
        hp: 800,
        kind: KIND_BASE,
    }]);
    let mut next_id = 2u32;
    let mut harvest = Harvest::new(&[[5, 5, 40]]);
    harvest.prepare(&mut b, &rules, &meta);
    assert!(harvest.slaves.is_master(1));
    b.set_campaign(true);
    // The depot opens at its first visit and sends the crew out at the next.
    for _ in 0..20 {
        b.tick();
        let mut pass = OrePass {
            field: &mut harvest.field,
            docks: &harvest.docks,
            smoke: &mut harvest.smoke,
            income: OreIncome {
                sides: &mut [0; 256],
                mission: None,
            },
            vision: None,
        };
        harvest.slaves.tick_spawn(
            &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id),
            &mut pass,
        );
    }
    let crew: Vec<Unit> = b
        .units()
        .iter()
        .filter(|u| u.id != 1 && u.hp > 0)
        .copied()
        .collect();
    assert!(!crew.is_empty(), "enslaves master must spawn crew");
    for u in &crew {
        assert!(harvest.slaves.is_slave_unit(u.id));
    }
    let mut survivors = harvest.slaves.clone();
    let mut master_only = open_battle(vec![b.units()[0]]);
    survivors.reap(&mut master_only, 1);
    assert!(survivors.is_master(1));
    for u in &crew {
        assert!(
            !survivors.is_slave_unit(u.id),
            "lost crew must leave the reverse index"
        );
    }
    let mut changed = harvest.slaves.clone();
    let mut renamed = meta.clone();
    insert_meta(&mut renamed, 1, "OTHER");
    harvest.roster.refresh(&b, &rules, &renamed);
    changed.sync(&b, &rules, &harvest.roster);
    assert!(!changed.is_master(1));
    for u in &crew {
        assert!(
            !changed.is_slave_unit(u.id),
            "morphing out of a master must detach the crew"
        );
    }
    // Master absent ⇒ reap FreeSlaves (yard still tracks the dead master).
    let mut orphan = open_battle(crew.clone());
    harvest.slaves.reap(&mut orphan, 1);
    assert!(!harvest.slaves.is_master(1));
    for u in &crew {
        assert!(
            !harvest.slaves.is_slave_unit(u.id),
            "freed slave {} must leave the yard",
            u.id
        );
    }
}

#[test]
fn campaign_miners_drive_and_settle_only_with_their_own_house() {
    use crate::mission::Mission;
    use rera21_sim::battle::SIDE_ALLY;
    for side in [SIDE_ENEMY, SIDE_ALLY] {
        let rules = profile_rules("12");
        let map = serde_json::from_value(serde_json::json!({
            "Basic": [["Player","Local"]],
            "Houses": [["0","Local"],["1","First"],["2","Second"]],
            "Local": [["Credits","40"]],
            "First": [["Credits","2"],["Country","East"]],
            "Second": [["Credits","3"],["Country","East"]]
        }))
        .unwrap();
        let mut mission = Mission::new(&map);
        let unit = |id, kind, x, y| Unit {
            id,
            side,
            kind,
            x,
            y,
            hp: 500,
        };
        let mut b = open_battle(vec![
            unit(1, KIND_TANK, 1, 1),
            unit(2, KIND_BASE, 5, 3),
            unit(3, KIND_BASE, 3, 8),
        ]);
        b.set_campaign(true);
        for (id, owner) in [(1, "Second"), (2, "First"), (3, "Second")] {
            mission.bind_battle_owner(&mut b, id, owner);
        }
        let mut meta = HashMap::from([
            meta_entry(1, "HARV"),
            meta_entry(2, "NAREFN"),
            meta_entry(3, "NAREFN"),
        ]);
        let mut h = Harvest::new(&[[6, 1, 100]]);
        let mut sides = [0; 256];
        let mut next = 4;
        let mut moved = false;
        let mut return_trip = false;
        for _ in 0..900 {
            h.dispatch_harvest_routes(&mut b, &rules, &meta, None, |_, _| false);
            b.tick();
            h.visit_missions(&mut b, &rules, &meta);
            h.tick_with_slaves(
                &mut b,
                &rules,
                &mut meta,
                &mut next,
                OreIncome {
                    sides: &mut sides,
                    mission: Some(&mut mission),
                },
                None,
            );
            moved |= b.units()[0].x > 1;
            if let Some(pad) = h.miners[&1].target_ref {
                assert_eq!(pad, (3, 8));
                return_trip = true;
            }
            if mission.plans[2].credits > 300 {
                break;
            }
        }
        assert!(moved && return_trip);
        assert_eq!(mission.plans[2].credits, 350);
        assert_eq!(mission.plans[1].credits, 200);
        assert_eq!(sides, [0; 256]);
        assert_eq!(b.credits(), 1000);
    }
}

#[test]
fn virtual_purifiers_follow_each_computer_difficulty_and_stack_with_real_ones() {
    use crate::battle::{BattleResponse, BattleSession};
    use serde_json::json;
    for profile in ["ra2", "yuri"] {
        for (counts, bonus, expected) in [
            ("4,2,0", ".25", [1000, 2000, 1500, 1000]),
            ("3,1,0", ".40", [1000, 2200, 1400, 1000]),
        ] {
            let mut session = BattleSession::new();
            let request = json!({
                "op":"start","profileId":profile,"width":24,"height":18,"blocked":[],
                "skirmishAi":true,
                "skirmishSeats":[
                    {"side":0,"team":0,"cpu":0},{"side":4,"team":0,"cpu":3},
                    {"side":7,"team":0,"cpu":2},{"side":9,"team":0,"cpu":1}
                ],
                "units":[
                    {"id":1,"side":0,"kind":2,"x":1,"y":1,"hp":800},
                    {"id":2,"side":4,"kind":2,"x":16,"y":1,"hp":800},
                    {"id":3,"side":7,"kind":2,"x":1,"y":10,"hp":800},
                    {"id":4,"side":9,"kind":2,"x":16,"y":10,"hp":800}
                ],
                "rules":{
                    "General":[["AIVirtualPurifiers",counts],["PurifierBonus",bonus]],
                    "BuildingTypes":[["0","PLANT"]],
                    "PLANT":[["Strength","800"],["OrePurifier","yes"]]
                }
            });
            assert!(matches!(
                session.handle(&serde_json::to_vec(&request).unwrap()),
                BattleResponse::State { .. }
            ));
            let rules = session.rules.as_ref().unwrap();
            let battle = session.battle.as_mut().unwrap();
            let harvest = &mut session.harvest;
            harvest.prepare(battle, rules, &session.unit_meta);
            for (side, credits) in [0, 4, 7, 9].into_iter().zip(expected) {
                assert_eq!(
                    harvest.docks.settle_purifiers(rules, side, 10, 1000),
                    credits
                );
            }
            insert_meta(&mut session.unit_meta, 3, "PLANT");
            harvest.prepare(battle, rules, &session.unit_meta);
            assert_eq!(
                harvest.docks.settle_purifiers(rules, 7, 10, 1000),
                expected[2] + u32::from(rules.general.purifier_bonus_1000)
            );
        }
    }
}
mod berth;
mod exhaustion;

mod guard_command {
    use super::{Phase, ResourceKind, WorkClock};
    use crate::battle::{BattleResponse, BattleSession, Request};
    use rera21_sim::battle::RecruitMission;
    use serde_json::json;

    fn opening(profile: &str, weapon: &str, role: &str) -> serde_json::Value {
        json!({
            "op":"start","profileId":profile,"width":24,"height":24,"blocked":[],
            "campaign":true,"guarding":[1],
            "units":[
                {"id":1,"side":0,"kind":1,"x":10,"y":10,"hp":100},
                {"id":2,"side":0,"kind":2,"x":2,"y":2,"hp":500},
                {"id":3,"side":0,"kind":1,"x":13,"y":10,"hp":100},
                {"id":4,"side":1,"kind":2,"x":18,"y":18,"hp":500}
            ],
            "types":{"1":"TRUCK","2":"MILL","3":"TANK","4":"MILL"},
            "rules":{
                "VehicleTypes":[["0","TRUCK"],["1","TANK"]],
                "BuildingTypes":[["0","MILL"]],
                "TRUCK":[[role,"yes"],["Strength","100"],["Speed","4"],["Storage","20"],
                         ["Dock","MILL"],["Primary",weapon]],
                "TANK":[["Strength","100"],["Speed","5"],["Primary","Gun"]],
                "Gun":[["Damage","10"],["Range","4"],["ROF","15"]],
                "MILL":[["Strength","500"],["Refinery","yes"]]
            }
        })
    }

    fn open(profile: &str, weapon: &str, role: &str, ore_y: i32) -> BattleSession {
        let start = opening(profile, weapon, role);
        let mut s = BattleSession::new();
        let response = s.handle(start.to_string().as_bytes());
        assert!(
            matches!(response, BattleResponse::State { .. }),
            "{response:?}"
        );
        assert!(s.set_map_ore(&[[10, ore_y, 11, 17]]));
        s
    }

    fn send(s: &mut BattleSession, order: Request) {
        let result = s.dispatch(order);
        assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
    }

    fn advance(s: &mut BattleSession, count: usize) {
        for _ in 0..count {
            send(
                s,
                Request::Step {
                    ticks: 1,
                    selected: vec![],
                },
            );
        }
    }

    #[test]
    fn lan_guard_uses_the_issuing_house_on_both_peers() {
        let command = crate::lan_order::encode(&Request::Guard { ids: vec![3, 1] }).unwrap();
        for (profile, weapon) in [("ra2", "Gun"), ("yuri", "none")] {
            let mut start = opening(profile, weapon, "Harvester");
            start["campaign"] = json!(false);
            start["online"] = json!(true);
            start["skirmishSeats"] = json!([
                {"side":0,"team":0,"cpu":0},
                {"side":1,"team":0,"cpu":0}
            ]);
            for slot in [0usize, 2] {
                start["units"][slot]["side"] = json!(1);
            }
            let [mut host, mut guest] = [0, 1].map(|local| {
                let mut s = BattleSession::new();
                let response = s.handle(start.to_string().as_bytes());
                assert!(
                    matches!(response, BattleResponse::State { .. }),
                    "{response:?}"
                );
                assert!(s.set_local_human(local));
                assert!(s.set_map_ore(&[[10, 11, 11, 17]]));
                let response = s.dispatch_human(1, crate::lan_order::decode(&command).unwrap());
                assert!(
                    matches!(response, BattleResponse::State { .. }),
                    "{response:?}"
                );
                s
            });
            for _ in 0..120 {
                advance(&mut host, 1);
                advance(&mut guest, 1);
                assert_eq!(host.sync_stamp(), guest.sync_stamp());
            }
            assert!(host.harvest.miners[&1].cargo > 0);
            assert_eq!(
                host.harvest.miners[&1].cargo,
                guest.harvest.miners[&1].cargo
            );
        }
    }

    #[test]
    fn guard_resolves_each_member_and_searches_underfoot_or_nearby() {
        for (profile, weapon) in [("ra2", "Gun"), ("yuri", "Gun"), ("yuri", "none")] {
            for (y, ids) in [(10, vec![3, 1, 1]), (11, vec![1, 3])] {
                let mut s = open(profile, weapon, "Harvester", y);
                send(&mut s, Request::Guard { ids });
                let world = s.battle.as_ref().unwrap();
                assert!(matches!(
                    world.inventory_mission(1),
                    Some(RecruitMission::Harvest)
                ));
                assert!(matches!(
                    world.inventory_mission(3),
                    Some(RecruitMission::AreaGuard)
                ));
                assert!(world.order_effects().is_empty());
                advance(&mut s, 120);
                let miner = &s.harvest.miners[&1];
                assert_eq!(miner.target_ore, Some((10, y)));
                assert!(miner.cargo > 0);
                assert!(s.harvest.field.stock((10, y)) < 12);
            }
        }
    }

    #[test]
    fn base_game_unarmed_collector_keeps_its_existing_order_in_a_mixed_group() {
        let mut s = open("ra2", "none", "Harvester", 11);
        send(
            &mut s,
            Request::Move {
                ids: vec![1],
                x: 5,
                y: 10,
            },
        );
        let destination = s.player_order_target(1);
        assert!(destination.is_some());
        for ids in [vec![1], vec![1, 3]] {
            send(&mut s, Request::Guard { ids });
            assert_eq!(s.player_order_target(1), destination);
        }
        assert!(matches!(
            s.battle.as_ref().unwrap().inventory_mission(3),
            Some(RecruitMission::AreaGuard)
        ));
    }

    #[test]
    fn stop_replaces_guard_and_repeated_guard_preserves_cut_and_full_load() {
        let mut s = open("yuri", "none", "Harvester", 10);
        let guard = || Request::Guard { ids: vec![1] };
        send(&mut s, guard());
        send(&mut s, Request::Stop { ids: vec![1] });
        advance(&mut s, 40);
        assert_eq!(s.harvest.miners[&1].phase, Phase::Stationed);
        assert_eq!(s.harvest.miners[&1].cargo, 0);
        send(&mut s, guard());
        advance(&mut s, 4);
        let clock = s.harvest.miners[&1].clock;
        assert!(matches!(clock, WorkClock::Cutting(_)));
        send(&mut s, guard());
        assert_eq!(s.harvest.miners[&1].clock, clock);
        let miner = s.harvest.miners.get_mut(&1).unwrap();
        for _ in 0..miner.profile.unwrap().storage {
            miner.add_portion(ResourceKind::Ore, 17);
        }
        assert!(miner.is_full());
        let cargo = miner.cargo;
        send(&mut s, guard());
        advance(&mut s, 1);
        assert_eq!(s.harvest.miners[&1].cargo, cargo);
        assert_eq!(s.harvest.miners[&1].target_ref, Some((2, 2)));
    }

    #[test]
    fn guard_during_a_mixed_dump_keeps_the_berth_until_every_class_is_paid() {
        for (profile, weapon) in [("ra2", "Gun"), ("yuri", "none")] {
            let mut s = open(profile, weapon, "Harvester", 11);
            let b = s.battle.as_mut().unwrap();
            assert!(b.reserve_starting_factory(2, 4, 3));
            assert!(b.set_refinery_access(2, true));
            let before = b.credits();
            let miner = s.harvest.miners.get_mut(&1).unwrap();
            miner.add_portion(ResourceKind::Gem, 50);
            for _ in 1..miner.profile.unwrap().storage {
                miner.add_portion(ResourceKind::Ore, 17);
            }
            let total = miner.cargo;
            let guard = || Request::Guard { ids: vec![1] };
            send(&mut s, guard());
            for _ in 0..500 {
                advance(&mut s, 1);
                if s.harvest.miners[&1].cargo == 50 {
                    break;
                }
            }
            assert_eq!(s.battle.as_ref().unwrap().credits(), before + total - 50);
            for remaining in [50, 0] {
                let clock = s.harvest.miners[&1].clock;
                let WorkClock::Dumping(due) = clock else {
                    panic!("expected a pending dump, got {clock:?}");
                };
                send(&mut s, guard());
                let truck = &s.harvest.miners[&1];
                assert_eq!(truck.cargo, remaining);
                assert_eq!(truck.clock, clock);
                assert_eq!(truck.phase, Phase::Unloading);
                assert_eq!(s.harvest.docks.holders.get(&(2, 2)), Some(&1));
                let ticks = due - s.battle.as_ref().unwrap().tick_count();
                advance(&mut s, ticks as usize);
            }
            assert_eq!(s.battle.as_ref().unwrap().credits(), before + total);
            advance(&mut s, 1);
            assert!(!s.harvest.docks.holders.contains_key(&(2, 2)));
            assert!(matches!(s.harvest.miners[&1].clock, WorkClock::Restart(_)));
        }
    }

    #[test]
    fn explicit_escort_and_guard_post_keep_their_destinations() {
        for request in [
            Request::Escort {
                ids: vec![1],
                target: 3,
            },
            Request::GuardArea {
                ids: vec![1],
                x: 14,
                y: 10,
            },
        ] {
            let mut s = open("yuri", "Gun", "Harvester", 10);
            send(&mut s, request);
            assert_eq!(s.harvest.miners[&1].phase, Phase::Interrupted);
            assert!(matches!(
                s.battle.as_ref().unwrap().inventory_mission(1),
                Some(RecruitMission::AreaGuard)
            ));
        }
        let mut s = open("yuri", "Gun", "ResourceGatherer", 10);
        send(&mut s, Request::Guard { ids: vec![1] });
        assert_eq!(s.harvest.miners[&1].phase, Phase::Interrupted);
    }
}
