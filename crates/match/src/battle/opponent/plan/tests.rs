use super::*;
use crate::rules::Sections;

fn sections() -> Sections {
    let mut sections = Sections::new();
    let mut section = |name: &str, entries: &[(&str, &str)]| {
        sections.insert(
            name.to_string(),
            entries
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        );
    };
    section(
        "General",
        &[
            ("HarvesterUnit", "Miner"),
            ("AIExtraRefineries", "2,1,0"),
            ("AlliedBaseDefenseCounts", "3,1,0"),
        ],
    );
    section(
        "AI",
        &[
            ("BuildConst", "Yard"),
            ("BuildPower", "OtherGen,Gen"),
            ("BuildRefinery", "OtherMill,Mill"),
            ("BuildBarracks", "School"),
            ("BuildWeapons", "Plant"),
            ("BuildRadar", "Scanner"),
            ("AlliedBaseDefenses", "Gun"),
            ("AIForcePredictionFudge", "5,25,80"),
            ("PowerSurplus", "50"),
        ],
    );
    section("VehicleTypes", &[("1", "Miner")]);
    section("Miner", &[("Harvester", "yes"), ("Cost", "1600")]);
    section(
        "BuildingTypes",
        &[
            ("0", "Yard"),
            ("1", "OtherGen"),
            ("2", "Gen"),
            ("3", "School"),
            ("4", "Plant"),
            ("5", "Mill"),
            ("6", "OtherMill"),
            ("7", "Dock"),
            ("8", "Scanner"),
            ("9", "Gun"),
            ("10", "Special"),
            ("11", "Cycle"),
            ("12", "Blocked"),
            ("13", "Hidden"),
        ],
    );
    section(
        "Yard",
        &[
            ("Factory", "BuildingType"),
            ("TechLevel", "-1"),
            ("ConstructionYard", "yes"),
            ("AIBuildThis", "yes"),
        ],
    );
    section(
        "Gen",
        &[
            ("Power", "200"),
            ("AIBasePlanningSide", "0"),
            ("Prerequisite", "Yard"),
        ],
    );
    section("OtherGen", &[("Power", "500"), ("AIBasePlanningSide", "1")]);
    section(
        "School",
        &[
            ("AIBuildThis", "yes"),
            ("Factory", "InfantryType"),
            ("Power", "-20"),
            ("Prerequisite", "POWER"),
        ],
    );
    section(
        "Plant",
        &[
            ("AIBuildThis", "yes"),
            ("Factory", "UnitType"),
            ("Prerequisite", "BARRACKS,PROC"),
        ],
    );
    section(
        "Mill",
        &[
            ("AIBuildThis", "yes"),
            ("AIBasePlanningSide", "0"),
            ("Prerequisite", "POWER"),
        ],
    );
    section(
        "OtherMill",
        &[
            ("AIBuildThis", "yes"),
            ("AIBasePlanningSide", "1"),
            ("Prerequisite", "POWER"),
        ],
    );
    section(
        "Dock",
        &[
            ("AIBuildThis", "yes"),
            ("Factory", "UnitType"),
            ("WaterBound", "yes"),
            ("Adjacent", "8"),
            ("Prerequisite", "PROC"),
        ],
    );
    section(
        "Scanner",
        &[("AIBuildThis", "yes"), ("Prerequisite", "PROC")],
    );
    section(
        "Gun",
        &[
            ("IsBaseDefense", "yes"),
            ("AntiInfantryValue", "25"),
            ("AntiArmorValue", "10"),
            ("Primary", "GunShot"),
            ("Prerequisite", "BARRACKS"),
        ],
    );
    section(
        "GunShot",
        &[("Damage", "40"), ("Range", "4"), ("ROF", "20")],
    );
    section(
        "Special",
        &[
            ("AIBuildThis", "yes"),
            ("Prerequisite", "RADAR"),
            ("RequiredHouses", "French"),
        ],
    );
    section(
        "Cycle",
        &[("AIBuildThis", "yes"), ("Prerequisite", "Blocked")],
    );
    section(
        "Blocked",
        &[("AIBuildThis", "yes"), ("Prerequisite", "Cycle")],
    );
    section("Hidden", &[("AIBuildThis", "no")]);
    for (_, name) in sections["BuildingTypes"].clone() {
        sections.get_mut(&name).unwrap().extend([
            ("Cost".into(), "100".into()),
            ("Strength".into(), "1000".into()),
            ("Foundation".into(), "2x2".into()),
        ]);
        if name != "Yard" {
            sections
                .get_mut(&name)
                .unwrap()
                .push(("TechLevel".into(), "1".into()));
        }
    }
    sections
}

fn house(rules: &Rules, level: u8) -> (Opponent, Battle, HashMap<u32, UnitMeta>) {
    let mut b = Battle::new(
        32,
        32,
        vec![
            Unit {
                id: 1,
                side: 0,
                x: 27,
                y: 27,
                hp: 1000,
                kind: KIND_BUILDING,
            },
            Unit {
                id: 2,
                side: 1,
                x: 2,
                y: 2,
                hp: 1000,
                kind: KIND_BUILDING,
            },
        ],
        vec![false; 1024],
    );
    assert!(b.reserve_structure(2, 2, 2));
    let mut meta = HashMap::new();
    meta.insert(
        2,
        UnitMeta {
            type_id: Some("Yard".into()),
            max_hp: Some(1000),
            sight: None,
        },
    );
    let mut ai = Opponent::for_side(100000, 1, level);
    ai.set_country("British");
    ai.bind_rules(rules);
    ai.refresh(&b, rules, &meta);
    (ai, b, meta)
}

fn names(ai: &Opponent, b: &mut Battle, rules: &Rules) -> Vec<String> {
    ai.generate_plan(b, rules, rules.ai_plan.as_ref().unwrap())
        .iter()
        .map(|slot| {
            slot.and_then(|i| rules.get_by_index(i))
                .map_or_else(String::new, |t| t.id.clone())
        })
        .collect()
}

#[test]
fn house_uses_authored_order_and_dependencies_instead_of_the_first_owner_match() {
    let rules = Rules::new(&sections());
    let (mut ai, mut b, _) = house(&rules, 1);
    assert_eq!(ai.refinery(&rules).unwrap().id, "Mill");
    assert_eq!(
        names(&ai, &mut b, &rules),
        ["Yard", "Gen", "School", "Mill", "Plant", "Dock", "Scanner"]
    );
    ai.set_country("French");
    assert_eq!(names(&ai, &mut b, &rules).last().unwrap(), "Special");
}

#[test]
fn slots_and_random_stream_repeat_by_difficulty() {
    let rules = Rules::new(&sections());
    for (level, extra, defenses) in [(1, 0, 0), (2, 1, 1), (3, 2, 3)] {
        let run = || {
            let (ai, mut b, _) = house(&rules, level);
            (names(&ai, &mut b, &rules), b.next_ai_choice(0..=1000))
        };
        let sample = run();
        assert_eq!(sample, run());
        let order = sample.0;
        assert_eq!(&order[..4], ["Yard", "Gen", "School", "Mill"]);
        assert_eq!(order.iter().filter(|s| *s == "Mill").count(), extra + 1);
        assert_eq!(order.iter().filter(|s| s.is_empty()).count(), defenses);
    }
}

#[test]
fn explicit_empty_is_not_a_request_for_default_providers() {
    let mut table = sections();
    table
        .get_mut("AI")
        .unwrap()
        .push(("BuildPower".into(), String::new()));
    let rules = Rules::new(&table);
    let (ai, mut b, _) = house(&rules, 3);
    assert_eq!(
        names(&ai, &mut b, &rules)
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>(),
        ["Yard"]
    );
    let mut table = sections();
    table
        .get_mut("General")
        .unwrap()
        .push(("PrerequisitePower".into(), String::new()));
    let rules = Rules::new(&table);
    let (mut ai, _, _) = house(&rules, 1);
    ai.build_plan.note(rules.get("Gen").unwrap().index);
    assert!(!ai.prerequisites_met(&rules, rules.get("School").unwrap()));
}

#[test]
fn defenses_use_authored_weights_even_for_unarmed_buildings() {
    let mut config = sections();
    config
        .get_mut("Gun")
        .unwrap()
        .retain(|(key, _)| key != "Primary");
    let rules = Rules::new(&config);
    let plan = rules.ai_plan.as_ref().unwrap();
    assert_eq!(plan.prediction_fudge, [5, 25, 80]);
    assert_eq!(plan.defense(rules.get("Gun").unwrap().index), [0, 10, 25]);
    assert_eq!(plan.defense(rules.get("Yard").unwrap().index), [0; 3]);
    let (mut ai, mut b, meta) = house(&rules, 2);
    ai.build_plan.note(rules.get("School").unwrap().index);
    let choice = ai
        .select_defense(&mut b, &rules, &meta, &StrategyShare::default())
        .unwrap();
    assert_eq!(choice.index, rules.get("Gun").unwrap().index);
    assert_eq!(choice.category, 2);
}

#[test]
fn construction_counts_duplicates_and_keeps_moving_on_an_inland_map() {
    let rules = Rules::new(&sections());
    let (mut ai, mut b, mut meta) = house(&rules, 2);
    let share = StrategyShare::default();
    let mut next_id = 3;
    let mut placed = Vec::new();
    while ai.plan_building(&mut b, &rules, &meta, &share) {
        let job = ai.job.as_mut().unwrap();
        placed.push(job.type_id.clone());
        job.ready = true;
        ai.try_place(&mut LiveBattle::new(
            &mut b,
            &rules,
            &mut meta,
            &mut next_id,
        ));
        assert!(ai.job.is_none());
        assert!(placed.len() <= 8, "{placed:?}");
    }
    assert_eq!(&placed[..3], ["Gen", "School", "Mill"]);
    assert_eq!(placed.iter().filter(|s| *s == "Mill").count(), 2);
    assert!(placed.iter().any(|s| s == "Scanner"));
    assert!(placed.iter().any(|s| s == "Gun"));
    // The house orders one shipyard, finds no water and never tries again.
    assert_eq!(placed.iter().filter(|s| *s == "Dock").count(), 1);
    assert!(cell_of(&b, &meta, "Dock").is_none());
    assert!(ai.inland);
}

#[test]
fn reserve_margin_is_checked_before_ordering_a_consumer() {
    let rules = Rules::new(&sections());
    let (mut ai, mut b, meta) = house(&rules, 1);
    ai.build_plan.note(rules.get("Gen").unwrap().index);
    ai.power_out = 69;
    assert!(ai.plan_building(&mut b, &rules, &meta, &StrategyShare::default()));
    assert_eq!(ai.job.take().unwrap().type_id, "Gen");
    ai.power_out = 70;
    assert!(ai.plan_building(&mut b, &rules, &meta, &StrategyShare::default()));
    assert_eq!(ai.job.take().unwrap().type_id, "School");
}

#[test]
fn shipyard_is_placed_on_open_water_only_and_cannot_produce_land_units() {
    let rules = Rules::new(&sections());
    let (mut ai, mut b, mut meta) = house(&rules, 1);
    let mut water = vec![false; 1024];
    for y in 3..10 {
        for x in 8..16 {
            water[y * 32 + x] = true;
        }
    }
    b.set_surfaces(water, vec![false; 1024]);
    ai.build_plan.note(rules.get("Mill").unwrap().index);
    assert!(ai.try_start(&rules, "Dock"));
    ai.job.as_mut().unwrap().ready = true;
    let mut next_id = 3;
    ai.try_place(&mut LiveBattle::new(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    assert!(ai.job.is_none());
    let dock = b.units().iter().find(|u| u.id == 3).unwrap();
    assert_eq!(
        (dock.x, dock.y),
        (8, 3),
        "nearest water with a clear border"
    );
    assert!(!ai.capacity.vehicle);
}

#[test]
fn missing_trigger_table_in_a_planned_house_does_not_invent_a_wave() {
    let rules = Rules::new(&sections());
    let (mut ai, mut b, meta) = house(&rules, 1);
    ai.advance_triggers(&mut b, &rules, &meta);
    assert!(!ai.triggers.has_catalog());
    assert_eq!(ai.triggers.active_desired(), None);
}

#[test]
fn a_house_orders_both_team_classes_while_building_and_refunds_only_the_lost_factory() {
    let mut table = sections();
    table.insert("InfantryTypes".into(), vec![("1".into(), "Guard".into())]);
    table
        .get_mut("VehicleTypes")
        .unwrap()
        .push(("2".into(), "Scout".into()));
    for (name, req) in [("Guard", "BARRACKS"), ("Scout", "FACTORY")] {
        table.insert(
            name.into(),
            vec![
                ("Cost".into(), "250".into()),
                ("Strength".into(), "100".into()),
                ("Primary".into(), "GunShot".into()),
                ("Prerequisite".into(), req.into()),
            ],
        );
    }
    let row = format!(
        "Patrol,Pair,<all>,1,-1,<none>,{},70,1,100,1,0,1,0,<none>,1,1,1",
        "00".repeat(32)
    );
    table.insert("AITriggerTypes".into(), vec![("Patrol".into(), row)]);
    table.insert(
        "Pair".into(),
        vec![
            ("TaskForce".into(), "PairList".into()),
            ("Max".into(), "1".into()),
        ],
    );
    table.insert(
        "PairList".into(),
        vec![
            ("0".into(), "1,Scout".into()),
            ("1".into(), "1,Guard".into()),
        ],
    );
    let rules = Rules::new(&table);
    let (mut ai, mut b, mut meta) = house(&rules, 1);
    let mut next = 3;
    for id in ["Gen", "School", "Mill", "Plant"] {
        assert!(ai.try_start(&rules, id));
        ai.job.as_mut().unwrap().ready = true;
        ai.try_place(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
        assert!(ai.job.is_none());
    }
    let before = ai.credits;
    let fleet = super::super::ore_fleet(&b, &rules, &meta, ai.side);
    ai.plan_factories(&mut b, &rules, &mut meta, &StrategyShare::default(), fleet);
    assert_eq!(ai.job.as_ref().unwrap().type_id, "Dock");
    assert_eq!(ai.mobiles[0].as_ref().unwrap().type_id, "Guard");
    assert_eq!(ai.mobiles[1].as_ref().unwrap().type_id, "Scout");
    assert_eq!(ai.credits, before - 600);
    let fleet = super::super::ore_fleet(&b, &rules, &meta, ai.side);
    ai.plan_factories(&mut b, &rules, &mut meta, &StrategyShare::default(), fleet);
    assert_eq!(ai.credits, before - 600);
    ai.progress_job(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
    for job in ai.mobiles.iter().flatten() {
        assert_eq!(job.remaining, ticks_for(250) - 1);
    }
    meta.retain(|_, info| info.type_id.as_deref() != Some("Plant"));
    ai.guard_job(&b, &rules, &meta);
    assert!(ai.job.is_some() && ai.mobiles[0].is_some() && ai.mobiles[1].is_none());
    assert_eq!(ai.credits, before - 350);
    ai.refund_all_jobs();
    assert_eq!(ai.credits, before);
}

#[test]
fn a_busy_producer_is_asked_again_after_the_placement_delay() {
    let mut table = sections();
    table.insert("InfantryTypes".into(), vec![("1".into(), "Guard".into())]);
    table.insert(
        "Guard".into(),
        [
            ("Cost", "250"),
            ("Strength", "100"),
            ("Speed", "4"),
            ("Primary", "GunShot"),
            ("Prerequisite", "BARRACKS"),
        ]
        .map(|(key, value)| (key.into(), value.into()))
        .into(),
    );
    let general = table.entry("General".into()).or_default();
    general.push(("PlacementDelay".into(), ".1".into()));
    let rules = Rules::new(&table);
    let (mut ai, mut b, mut meta) = house(&rules, 1);
    let mut next = 3;
    for id in ["Gen", "School"] {
        assert!(ai.try_start(&rules, id));
        ai.job.as_mut().unwrap().ready = true;
        ai.try_place(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
        assert!(ai.job.is_none());
    }
    let order = |ai: &mut Opponent| {
        assert!(ai.try_start(&rules, "Guard"));
        ai.mobiles[0].as_mut().unwrap().ready = true;
    };
    order(&mut ai);
    ai.progress_job(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
    assert!(ai.mobiles[0].is_none());
    // The second one is ready while the first is still inside.
    let (credits, first) = (ai.credits, next);
    order(&mut ai);
    ai.progress_job(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
    for _ in 1..90 {
        assert!(ai.mobiles[0].is_some());
        b.tick();
        ai.progress_job(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
    }
    assert_eq!((next, ai.mobiles[0].is_some()), (first, true));
    b.tick();
    ai.progress_job(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
    assert_eq!((next, ai.mobiles[0].is_some()), (first + 1, false));
    assert_eq!(ai.credits, credits - 250);
}

/// Build everything the plan asks for, without waiting for production.
fn raise(
    ai: &mut Opponent,
    b: &mut Battle,
    rules: &Rules,
    meta: &mut HashMap<u32, UnitMeta>,
    next: &mut u32,
) -> bool {
    if !ai.plan_building(b, rules, meta, &StrategyShare::default()) {
        return false;
    }
    ai.job.as_mut().unwrap().ready = true;
    ai.try_place(&mut LiveBattle::new(b, rules, meta, next));
    true
}

fn cell_of(b: &Battle, meta: &HashMap<u32, UnitMeta>, name: &str) -> Option<(u32, i32, i32)> {
    b.units()
        .iter()
        .find(|u| {
            u.hp > 0
                && meta
                    .get(&u.id)
                    .is_some_and(|m| m.type_id.as_deref() == Some(name))
        })
        .map(|u| (u.id, u.x, u.y))
}

#[test]
fn a_captured_building_does_not_extend_the_base() {
    let rules = Rules::new(&sections());
    let (mut ai, mut b, mut meta) = house(&rules, 1);
    let outpost = Unit {
        id: 3,
        side: 0,
        x: 20,
        y: 20,
        hp: 1000,
        kind: KIND_BUILDING,
    };
    assert!(b.reinforce(outpost));
    assert!(b.reserve_structure(3, 2, 2));
    let info = UnitMeta {
        type_id: Some("Gen".into()),
        max_hp: Some(1000),
        sight: None,
    };
    meta.insert(3, info);
    ai.refresh(&b, &rules, &meta);
    assert!(!ai.area.touches(20, 23, 2, 2));
    b.set_campaign(true);
    assert!(b.scenario_transfer(&[3], 1).contains(&3));
    b.set_campaign(false);
    ai.refresh(&b, &rules, &meta);
    assert_eq!(ai.build_plan.count(rules.get("Gen").unwrap().index), 1);
    assert!(!ai.area.touches(20, 23, 2, 2));
    assert!(ai.area.touches(2, 5, 2, 2));
    assert_eq!(ai.area.center(), Some((2, 2)));
}

#[test]
fn a_slot_without_a_site_does_not_hold_up_the_plan() {
    let mut table = sections();
    table
        .get_mut("General")
        .unwrap()
        .retain(|(key, _)| key != "AIExtraRefineries");
    // A guard that needs more open ground than the map has anywhere.
    let gun = table.get_mut("Gun").unwrap();
    gun.retain(|(key, _)| key != "Foundation");
    gun.push(("Foundation".into(), "6x6".into()));
    let rules = Rules::new(&table);
    let (mut ai, mut b, mut meta) = house(&rules, 3);
    for i in 0..32 * 32 {
        let (x, y) = (i % 32, i / 32);
        if x % 5 == 4 && y % 5 == 4 {
            b.set_mineral_present(x, y, true);
        }
    }
    let mut next = 3;
    while raise(&mut ai, &mut b, &rules, &mut meta, &mut next) {
        assert!(ai.job.is_none());
        assert!(next < 40);
    }
    assert!(cell_of(&b, &meta, "Gun").is_none());
    assert!(cell_of(&b, &meta, "Scanner").is_some());
    assert!(
        ai.build_plan
            .slots
            .iter()
            .all(|slot| slot.need != Need::Defense)
    );
}

#[test]
fn a_guard_keeps_its_site_and_its_replacement_goes_near_the_centre() {
    let rules = Rules::new(&sections());
    let (mut ai, mut b, mut meta) = house(&rules, 3);
    let mut next = 3;
    while cell_of(&b, &meta, "Gun").is_none() {
        assert!(raise(&mut ai, &mut b, &rules, &mut meta, &mut next));
    }
    let (id, x, y) = cell_of(&b, &meta, "Gun").unwrap();
    let gun = rules.get("Gun").unwrap().index;
    let slot = ai
        .build_plan
        .slots
        .iter()
        .find(|s| s.need == Need::Building(gun))
        .unwrap();
    assert_eq!((slot.site, slot.built), (Some((x, y)), true));
    b.set_campaign(true);
    b.scenario_destroy(&[id]);
    b.set_campaign(false);
    assert!(cell_of(&b, &meta, "Gun").is_none());
    ai.refresh(&b, &rules, &meta);
    assert!(ai.plan_building(&mut b, &rules, &meta, &StrategyShare::default()));
    let job = ai.job.as_ref().unwrap();
    assert_eq!(job.type_id, "Gun");
    let slot = ai
        .build_plan
        .slots
        .iter()
        .find(|s| s.need == Need::Building(gun))
        .unwrap();
    assert_eq!((slot.site, slot.built), (None, false));
    let plan = rules.ai_plan.as_ref().unwrap();
    let expected = ai.rim_site(&b, plan, rules.get("Gun").unwrap(), Preference::Center);
    ai.job.as_mut().unwrap().ready = true;
    ai.try_place(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
    assert_eq!(cell_of(&b, &meta, "Gun").map(|(_, x, y)| (x, y)), expected);
}

fn fenced(chance: &str) -> Rules {
    let mut table = sections();
    let mut add = |name: &str, entries: &[(&str, &str)]| {
        let section: &mut Vec<_> = table.entry(name.into()).or_default();
        section.extend(entries.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    };
    add(
        "General",
        &[
            ("AIPickWallDefensePercent", chance),
            ("PlacementDelay", ".1"),
        ],
    );
    add("General", &[("MaximumBuildingPlacementFailures", "1")]);
    add("AI", &[("ConcreteWalls", "OtherFence,Fence")]);
    add("BuildingTypes", &[("14", "OtherFence"), ("15", "Fence")]);
    add("OverlayTypes", &[("0", "Fence")]);
    for (name, side) in [("OtherFence", "1"), ("Fence", "0")] {
        add(
            name,
            &[
                ("Wall", "yes"),
                ("ToOverlay", "Fence"),
                ("Strength", "300"),
                ("GuardRange", "5"),
                ("Cost", "100"),
                ("TechLevel", "1"),
                ("Foundation", "1x1"),
                ("AIBasePlanningSide", side),
                ("Prerequisite", "BARRACKS"),
            ],
        );
    }
    add("Yard", &[("ProtectWithWall", "yes")]);
    Rules::new(&table)
}

#[test]
fn a_defense_slot_can_become_a_ring_of_walls_around_a_protected_building() {
    for (chance, ringed) in [("100,100,100", true), ("0,0,0", false)] {
        let rules = fenced(chance);
        let (mut ai, mut b, mut meta) = house(&rules, 2);
        let mut grid = rera21_sim::map::terrain::Grid::default();
        grid.resize(32, 32);
        assert!(b.bind_terrain(grid));
        b.bind_wall_types(&rules.overlay_walls);
        let mut next = 3;
        let mut segments = 0;
        while raise(&mut ai, &mut b, &rules, &mut meta, &mut next) {
            assert!(ai.job.is_none());
            segments = (0..36)
                .filter(|i| b.field_wall(1 + i % 6, 1 + i / 6).is_some())
                .count();
            assert!(next < 40);
        }
        // The single defense slot of this level is spent either way.
        assert_eq!(cell_of(&b, &meta, "Gun").is_none(), ringed);
        assert_eq!(segments, if ringed { 12 } else { 0 });
        let fence = rules.get("Fence").unwrap().index;
        let slots = ai
            .build_plan
            .slots
            .iter()
            .filter(|s| s.need == Need::Building(fence));
        assert_eq!(slots.count(), if ringed { 12 } else { 0 });
        // A second look does not wall the same building in again.
        assert!(
            !ringed
                || ai
                    .plan_walls(
                        ai.build_plan.slots.len() - 1,
                        &rules,
                        rules.ai_plan.as_ref().unwrap()
                    )
                    .is_none()
        );
    }
}

#[test]
fn a_blocked_foundation_is_asked_for_again_until_the_slot_is_dropped() {
    let rules = fenced("0,0,0");
    let plan = rules.ai_plan.as_ref().unwrap();
    assert_eq!((plan.placement_delay, plan.placement_failures), (90, 1));
    let (mut ai, mut b, mut meta) = house(&rules, 1);
    let mut next = 3;
    assert!(raise(&mut ai, &mut b, &rules, &mut meta, &mut next));
    assert!(ai.plan_building(&mut b, &rules, &meta, &StrategyShare::default()));
    let t = rules.get("School").unwrap();
    let (x, y) = ai.rim_site(&b, plan, t, Preference::Center).unwrap();
    let slot = ai.build_plan.open_slot(&b, &rules, t).unwrap();
    ai.build_plan.slots[slot].site = Some((x, y));
    let guard = Unit {
        id: next,
        side: 1,
        x,
        y,
        hp: 100,
        kind: KIND_INFANTRY,
    };
    assert!(b.reinforce(guard));
    assert_eq!(
        b.units().iter().find(|u| u.id == next).map(|u| (u.x, u.y)),
        Some((x, y))
    );
    next += 1;
    ai.job.as_mut().unwrap().ready = true;
    let mut attempts = Vec::new();
    for tick in 0..200 {
        ai.progress_job(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
        let waiting = ai.job.as_ref().unwrap().retry;
        ai.try_place(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
        if waiting == 0 {
            attempts.push(tick);
        }
        if ai.job.is_none() {
            break;
        }
    }
    // The battle clock stands still here, so the guard never leaves. The slot
    // goes after the second refusal and the building ends up elsewhere.
    assert_eq!(attempts, [0, 90, 180]);
    let school = cell_of(&b, &meta, "School").unwrap();
    assert_ne!((school.1, school.2), (x, y));
    assert!(
        ai.build_plan
            .slots
            .iter()
            .all(|s| s.need != Need::Building(t.index))
    );
}

#[test]
fn a_finished_wall_segment_moves_on_when_a_unit_holds_its_cell() {
    let rules = fenced("100,100,100");
    let fence = rules.get("Fence").unwrap();
    for segments in [12, 1] {
        let (mut ai, mut b, mut meta) = house(&rules, 2);
        let mut grid = rera21_sim::map::terrain::Grid::default();
        grid.resize(32, 32);
        assert!(b.bind_terrain(grid));
        b.bind_wall_types(&rules.overlay_walls);
        let mut next = 3;
        while ai.plan_building(&mut b, &rules, &meta, &StrategyShare::default()) {
            if ai.job.as_ref().unwrap().type_id == "Fence" {
                break;
            }
            ai.job.as_mut().unwrap().ready = true;
            ai.try_place(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
        }
        let mut kept = 0;
        ai.build_plan.slots.retain(|s| {
            kept += usize::from(s.need == Need::Building(fence.index));
            s.need != Need::Building(fence.index) || kept <= segments
        });
        let ring = |ai: &Opponent| -> Vec<_> {
            let slots = ai.build_plan.slots.iter();
            slots
                .filter(|s| s.need == Need::Building(fence.index))
                .map(|s| s.site.unwrap())
                .collect()
        };
        let planned = ring(&ai);
        assert_eq!(planned.len(), segments);
        let (x, y) = planned[0];
        let guard = Unit {
            id: next,
            side: 1,
            x,
            y,
            hp: 100,
            kind: KIND_INFANTRY,
        };
        assert!(b.reinforce(guard));
        ai.job.as_mut().unwrap().ready = true;
        // Refused twice, then the segment goes to the next cell of the ring.
        // The last one has no slot left and joins the edge of the base.
        let plan = rules.ai_plan.as_ref().unwrap();
        let edge = ai.rim_site(&b, plan, fence, Preference::Center).unwrap();
        for _ in 0..=180 {
            assert!(ai.job.is_some());
            ai.progress_job(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
            ai.try_place(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
        }
        assert!(ai.job.is_none());
        assert_eq!(ring(&ai), planned[1..]);
        let built: Vec<_> = (0..1024)
            .map(|i| (i % 32, i / 32))
            .filter(|&(x, y)| b.field_wall(x, y).is_some())
            .collect();
        assert_eq!(built, [planned.get(1).copied().unwrap_or(edge)]);
    }
}

#[test]
fn a_shipyard_stays_within_reach_of_the_yard_and_ignores_a_negative_tech_level() {
    for (reach, found) in [("9", true), ("5", false)] {
        let mut table = sections();
        let general = table.get_mut("General").unwrap();
        general.push(("AINavalYardAdjacency".into(), reach.into()));
        let dock = table.get_mut("Dock").unwrap();
        dock.retain(|(key, _)| key != "TechLevel");
        dock.push(("TechLevel".into(), "-1".into()));
        let rules = Rules::new(&table);
        let (mut ai, mut b, mut meta) = house(&rules, 1);
        let water = (0..1024)
            .map(|i| i % 32 >= 10 && (1..6).contains(&(i / 32)))
            .collect();
        b.set_surfaces(water, vec![false; 1024]);
        let mut next = 3;
        while raise(&mut ai, &mut b, &rules, &mut meta, &mut next) {
            assert!(ai.job.is_none());
        }
        let dock = cell_of(&b, &meta, "Dock").map(|(_, x, _)| x);
        assert_eq!(dock, found.then_some(10), "reach {reach}");
        assert_eq!(ai.inland, !found);
    }
}

#[test]
fn legacy_defenses_follow_primary_weapon_and_reach_placement() {
    let mut config = sections();
    let ai = config.get_mut("AI").unwrap();
    ai.retain(|(key, _)| key != "AlliedBaseDefenses");
    ai.push(("MaximumBaseDefenseValue".into(), "55".into()));
    config.insert(
        "GunShot".into(),
        vec![
            ("Range".into(), "4".into()),
            ("Warhead".into(), "Round".into()),
            ("ROF".into(), "26".into()),
            ("Damage".into(), "50".into()),
        ],
    );
    config.insert(
        "Round".into(),
        vec![("Verses".into(), "100%,80%,70%,65%,25%".into())],
    );
    config.insert(
        "AirShot".into(),
        vec![
            ("Damage".into(), "40".into()),
            ("ROF".into(), "20".into()),
            ("Projectile".into(), "Rocket".into()),
            ("Warhead".into(), "Round".into()),
        ],
    );
    config.insert(
        "Rocket".into(),
        vec![("AA".into(), "yes".into()), ("AG".into(), "no".into())],
    );
    let gun = config.get_mut("Gun").unwrap();
    gun.retain(|(key, _)| !key.starts_with("Anti"));
    gun.push(("AIBasePlanningSide".into(), "0".into()));
    config.get_mut("Hidden").unwrap().extend([
        ("Primary".into(), "AirShot".into()),
        ("AIBasePlanningSide".into(), "1".into()),
        ("IsBaseDefense".into(), "yes".into()),
    ]);
    let rules = Rules::new(&config);
    let plan = rules.ai_plan.as_ref().unwrap();
    let gun = rules.get("Gun").unwrap().index;
    let other = rules.get("Hidden").unwrap().index;
    assert_eq!(plan.defenses, [vec![gun], vec![other], vec![]]);
    assert!(plan.uniform_defense);
    assert_eq!(plan.defense(gun), [0, 19, 55]);
    assert_eq!(plan.defense(other), [52, 0, 0]);
    let (mut ai, mut b, mut meta) = house(&rules, 2);
    let mut next = 3;
    let share = StrategyShare::default();
    for _ in 0..12 {
        if !ai.plan_building(&mut b, &rules, &meta, &share) {
            break;
        }
        ai.job.as_mut().unwrap().ready = true;
        ai.try_place(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
    }
    assert!(cell_of(&b, &meta, "Gun").is_some());
    assert!(cell_of(&b, &meta, "Hidden").is_none());
    config
        .get_mut("AI")
        .unwrap()
        .push(("AlliedBaseDefenses".into(), String::new()));
    let rules = Rules::new(&config);
    assert!(rules.ai_plan.as_ref().unwrap().defenses[0].is_empty());
}

#[test]
fn archipelago_keeps_the_land_queue_and_defers_only_stranded_foundations() {
    use rera21_sim::map::terrain::{Grid, LandKind};
    let mut table = sections();
    table
        .get_mut("Dock")
        .unwrap()
        .push(("Naval".into(), "yes".into()));
    let rules = Rules::new(&table);
    let need = |name| Need::Building(rules.get(name).unwrap().index);
    for split in [false, true] {
        let (mut ai, mut b, _) = house(&rules, 1);
        let mut grid = Grid::default();
        grid.resize(32, 32);
        let mut water = vec![false; 1024];
        for y in 0..32 {
            if split || y > 0 {
                for x in 13..18 {
                    water[y * 32 + x] = true;
                    grid.cells_mut()[y * 32 + x].land = LandKind::Water;
                }
            }
        }
        b.set_surfaces(water, vec![false; 1024]);
        assert!(b.bind_terrain(grid));
        ai.threat.add_anger(0, 5);
        ai.threat.rescan_indexed(&b, 1, None);
        ai.build_plan.slots = ["Yard", "Plant", "Scanner", "Dock"]
            .map(|key| Slot::new(need(key), None))
            .into();
        ai.schedule_port(&mut b, &rules);
        assert!(ai.build_plan.slots[2].need == need(if split { "Dock" } else { "Scanner" }));
        ai.build_plan.slots = ["Yard", "Gen", "Dock"]
            .map(|key| Slot::new(need(key), None))
            .into();
        for y in 0..32 {
            for x in 0..13 {
                b.set_mineral_present(x, y, true);
            }
        }
        assert!(ai.try_start(&rules, "Gen"));
        assert_eq!(
            ai.claim_site(
                &mut b,
                &rules,
                rules.ai_plan.as_ref().unwrap(),
                rules.get("Gen").unwrap()
            ),
            None
        );
        assert!(ai.job.is_none());
        assert!(ai.build_plan.slots[1].need == need(if split { "Dock" } else { "Gen" }));
        assert_eq!(ai.build_plan.slots.len(), 3);
    }
}
