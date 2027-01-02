use super::*;

fn ini(text: &str) -> Ini {
    Ini::parse(text.as_bytes()).expect("ini")
}

fn land_surface(cells: &HashMap<(i32, i32), u8>) -> impl FnMut(i32, i32) -> u8 + '_ {
    move |x, y| cells.get(&(x, y)).copied().unwrap_or(SURFACE_VOID)
}

fn base_req(rules: Sections) -> StartRequest {
    StartRequest {
        width: 16,
        height: 16,
        rules: Some(rules),
        difficulty: "normal".into(),
        ..Default::default()
    }
}

fn tiny_rules() -> Sections {
    let mut s = Sections::new();
    s.insert("InfantryTypes".into(), vec![("0".into(), "E1".into())]);
    s.insert(
        "VehicleTypes".into(),
        vec![("0".into(), "MTNK".into()), ("1".into(), "HOVER".into())],
    );
    s.insert("AircraftTypes".into(), vec![("0".into(), "ORCA".into())]);
    s.insert(
        "BuildingTypes".into(),
        vec![("0".into(), "GACNST".into()), ("1".into(), "GAPOWR".into())],
    );
    s.insert("E1".into(), vec![("Strength".into(), "100".into())]);
    s.insert("MTNK".into(), vec![("Strength".into(), "240".into())]);
    s.insert(
        "HOVER".into(),
        vec![
            ("Strength".into(), "240".into()),
            ("SpeedType".into(), "Hover".into()),
        ],
    );
    s.insert(
        "ORCA".into(),
        vec![
            ("Strength".into(), "240".into()),
            ("MovementZone".into(), "Fly".into()),
        ],
    );
    s.insert(
        "GACNST".into(),
        vec![
            ("Strength".into(), "800".into()),
            ("Foundation".into(), "4x4".into()),
        ],
    );
    s.insert(
        "GAPOWR".into(),
        vec![
            ("Strength".into(), "800".into()),
            ("Foundation".into(), "2x2".into()),
        ],
    );
    s
}

#[test]
fn filter_drops_pack_preview_digest_keeps_triggers() {
    let mut sections = Sections::new();
    sections.insert("Basic".into(), vec![("Player".into(), "Greece".into())]);
    sections.insert("IsoMapPack5".into(), vec![("0".into(), "xx".into())]);
    sections.insert("Preview".into(), vec![("Size".into(), "1,1".into())]);
    sections.insert("Digest".into(), vec![("0".into(), "aa".into())]);
    sections.insert("Triggers".into(), vec![("0".into(), "t".into())]);
    sections.insert("SomePackData".into(), vec![("0".into(), "z".into())]);
    let filtered = filter_scenario_sections(sections);
    assert!(filtered.contains_key("Basic"));
    assert!(filtered.contains_key("Triggers"));
    assert!(!filtered.contains_key("IsoMapPack5"));
    assert!(!filtered.contains_key("Preview"));
    assert!(!filtered.contains_key("Digest"));
    assert!(!filtered.contains_key("SomePackData"));
}

#[test]
fn legacy_campaign_ids_keep_trigger_tags_and_team_references_distinct() {
    use rera21_match::mission::Mission;

    // Legacy multibyte IDs must survive INI decoding, scenario conversion,
    // and the mission reader's Unicode trimming of comma-separated fields.
    let map = Ini::parse(
        b"[Basic]\nPlayer=Blue\n[Houses]\n0=Blue\n[Waypoints]\n0=1001\n\
[TaskForces]\n0=force\x81\x85\n1=force\x81\xa0\n\
[force\x81\x85]\n0=1,E1\n[force\x81\xa0]\n0=1,DOG\n\
[TeamTypes]\n0=team\x81\x85\n1=team\x81\xa0\n\
[team\x81\x85]\nHouse=Blue\nTaskForce=force\x81\x85\nWaypoint=A\n\
[team\x81\xa0]\nHouse=Blue\nTaskForce=force\x81\xa0\nWaypoint=A\n\
[Triggers]\ntrig\x81\x85=Blue,<none>,First,0,1,1,1,0\ntrig\x81\xa0=Blue,<none>,Second,0,1,1,1,0\n\
[Tags]\ntag\x81\x85=2,n,trig\x81\x85\ntag\x81\xa0=0,n,trig\x81\xa0\n\
[Events]\ntrig\x81\x85=1,13,0,1\ntrig\x81\xa0=1,13,0,1\n\
[Actions]\ntrig\x81\x85=1,7,0,team\x81\x85,0,0,0,0,A\ntrig\x81\xa0=1,7,0,team\x81\xa0,0,0,0,0,A\n",
    )
    .unwrap();
    let mut mission = Mission::new(&filter_scenario_sections(ini_to_sections(&map)));
    assert!(mission.advance(14).is_empty());
    let arrivals = mission.advance(15);
    assert_eq!(
        arrivals
            .iter()
            .map(|row| row.type_id.as_str())
            .collect::<Vec<_>>(),
        ["E1", "DOG"]
    );
    let repeated = mission.advance(30);
    assert_eq!(repeated.len(), 1);
    assert_eq!(repeated[0].type_id, "E1");
}

#[test]
fn map_defaults_when_no_type_strength_is_available() {
    use rera21_match::battle::default_map_hp as scale_hp;
    assert_eq!(scale_hp(KIND_INFANTRY, 256), 100);
    assert_eq!(scale_hp(KIND_TANK, 256), 240);
    assert_eq!(scale_hp(KIND_BASE, 256), 800);
    assert_eq!(scale_hp(KIND_INFANTRY, 128), 50);
    assert_eq!(scale_hp(KIND_BASE, 0), 0);
}

#[test]
fn recruitment_fields_follow_accepted_objects_across_section_reordering() {
    let map = ini(r#"
[Basic]
Player=Greece
[Greece]
Country=Americans
[Infantry]
3=Greece,E1,0,1,2,1,Guard,0,None,0,4,0,0,0
7=Greece,E1,256,3,2,1,Guard,0,None,0,6,0,0,1
8=Greece,E1,256,4,2,1,Guard,0,None
[Units]
1=Greece,MTNK,256,6,2,0,Guard,None,0,7,0,-1,1,0
[Aircraft]
5=Greece,ORCA,256,8,2,0,Guard,None,0,8,0,0
"#);
    let cells = (0..16).map(|x| ((x, 2), SURFACE_LAND)).collect();
    let mut req = base_req(tiny_rules());
    populate_core(&mut req, &map, 16, 16, land_surface(&cells)).unwrap();
    let policy = |x| {
        let id = req.units.iter().find(|u| u.x == x).unwrap().id;
        req.map_recruitment.iter().find(|r| r.0 == id).map(|r| r.1)
    };
    assert_eq!(
        policy(3),
        Some(Recruitment {
            group: 6,
            scripted: false,
            automatic: true
        })
    );
    assert_eq!(policy(4), None);
    assert_eq!(
        policy(6),
        Some(Recruitment {
            group: 7,
            scripted: true,
            automatic: false
        })
    );
    assert_eq!(
        policy(8),
        Some(Recruitment {
            group: 8,
            scripted: false,
            automatic: false
        })
    );
}

#[test]
fn guard_includes_neutral_and_allied_missions_but_hunt_excludes_passive_houses() {
    let map = ini(r#"
[Basic]
Player=Greece
[Greece]
Country=Americans
Allies=France
[Infantry]
0=Greece,E1,256,3,2,1,gUaRd,64,None
1=France,E1,256,4,2,4,Hunt,0,None
2=Neutral,E1,256,5,2,5,Hunt,0,None
3=Neutral,E1,256,9,2,1,Guard,0,None
4=France,E1,256,10,2,1,Guard,0,None
[Units]
0=Greece,MTNK,256,6,2,0,Hunt,None,0,-1,0,-1,1,0
1=Russians,MTNK,256,8,2,0,Sleep,None,0,-1,0,-1,1,0
2=Greece,CMIN,256,11,2,0,HaRvEsT,None,0,-1,0,-1,1,0
"#);
    let cells = (0..16).map(|x| ((x, 2), SURFACE_LAND)).collect();
    let mut req = base_req(tiny_rules());
    populate_core(&mut req, &map, 16, 16, land_surface(&cells)).unwrap();
    let id = |x| req.units.iter().find(|u| u.x == x).unwrap().id;
    assert_eq!(req.guarding, vec![id(3), id(10), id(9)]);
    assert_eq!(
        req.infantry_spots,
        vec![(id(3), 1), (id(4), 4), (id(10), 1), (id(9), 1)]
    );
    assert_eq!(req.hunting, vec![id(6)]);
    assert_eq!(req.harvesting, vec![id(11)]);
    assert_eq!(req.sleeping, vec![id(8)]);
}

#[test]
fn scenario_keeps_the_authored_factory_door_occupied_in_either_house_order() {
    for owner in ["Greece", "Russians"] {
        let map = ini(&format!(
            "[Basic]\nPlayer=Greece\n[Structures]\n\
                0={owner},WORKS,256,4,4,0,None,0,0,0,0,0,0,0,0,0,0\n\
                [Units]\n0=Greece,MTNK,256,8,5,192,Guard,None,0,-1,0,-1,1,0\n"
        ));
        let mut rules = tiny_rules();
        rules
            .get_mut("BuildingTypes")
            .unwrap()
            .push(("2".into(), "WORKS".into()));
        rules.insert(
            "WORKS".into(),
            vec![
                ("Strength".into(), "800".into()),
                ("Foundation".into(), "5x3".into()),
                ("Factory".into(), "UnitType".into()),
                ("WeaponsFactory".into(), "yes".into()),
                ("Bib".into(), "yes".into()),
            ],
        );
        let mut req = base_req(rules);
        populate_core(&mut req, &map, 16, 16, |_, _| SURFACE_LAND).unwrap();
        let factory = req.units.iter().find(|u| u.kind == KIND_BASE).unwrap();
        let tank = req.units.iter().find(|u| u.kind == KIND_TANK).unwrap();
        assert_eq!((factory.x, factory.y), (4, 4));
        assert_eq!((tank.x, tank.y), (8, 5));
    }
}

#[test]
fn refinery_bib_keeps_authored_traffic_but_not_overlaps_on_the_solid_foundation() {
    for (owner, mission, bib, refinery, x, shared) in [
        ("Greece", "Guard", "yes", "yes", 7, true),
        ("Greece", "Harvest", "yes", "yes", 7, true),
        ("Russians", "Guard", "yes", "yes", 7, true),
        ("Greece", "Guard", "no", "yes", 7, false),
        ("Greece", "Guard", "yes", "no", 7, false),
        ("Greece", "Guard", "yes", "yes", 6, false),
    ] {
        let map = ini(&format!(
            "[Basic]\nPlayer=Greece\n[Structures]\n\
                0={owner},MILL,256,4,4,0,None,0,0,0,0,0,0,0,0,0,0\n\
                [Units]\n0=Greece,MTNK,256,{x},5,64,{mission},None,0,-1,0,-1,1,0\n"
        ));
        let mut rules = tiny_rules();
        rules
            .get_mut("BuildingTypes")
            .unwrap()
            .push(("2".into(), "MILL".into()));
        rules.insert(
            "MILL".into(),
            vec![
                ("Foundation".into(), "4x3".into()),
                ("Refinery".into(), refinery.into()),
                ("Bib".into(), bib.into()),
            ],
        );
        let mut req = base_req(rules);
        populate_core(&mut req, &map, 16, 16, |_, _| SURFACE_LAND).unwrap();
        let mill = req.units.iter().find(|u| u.kind == KIND_BASE).unwrap();
        let vehicle = req.units.iter().find(|u| u.kind == KIND_TANK).unwrap();
        assert_eq!((mill.x, mill.y), (4, 4));
        assert_eq!((vehicle.x, vehicle.y) == (x, 5), shared);
        assert_eq!(req.harvesting.contains(&vehicle.id), mission == "Harvest");
    }
}

#[test]
fn populate_sides_owners_tags_sleep_and_foundations() {
    let map = ini(r#"
[Basic]
Player=Greece
[Greece]
Country=Americans
Allies=France
[Tags]
Alpha=1,Name
[Infantry]
0=Greece,E1,256,2,2,0,Sleep,64,Alpha
1=France,E1,256,3,2,0,Guard,0,None
2=Russians,E1,256,4,2,0,Harmless,0,None
[Structures]
0=Greece,GACNST,256,6,6,0,None,0,0,0,0,0,0,0,0,0,0
1=Russians,GAPOWR,256,10,10,0,None,0,0,0,0,0,0,0,0,0,0
"#);
    let mut cells = HashMap::new();
    for y in 0..16 {
        for x in 0..16 {
            cells.insert((x, y), SURFACE_LAND);
        }
    }
    let mut req = base_req(tiny_rules());
    populate_core(&mut req, &map, 16, 16, land_surface(&cells)).unwrap();

    assert!(req.campaign);
    assert_eq!(req.units.len(), 5);
    let scenario = req.scenario.as_ref().unwrap();
    assert!(scenario.contains_key("Basic"));
    assert!(scenario.contains_key("Tags"));
    assert!(
        !scenario
            .keys()
            .any(|k| k.to_ascii_lowercase().contains("pack"))
    );

    let player_base = req
        .units
        .iter()
        .find(|u| u.side == SIDE_PLAYER && u.kind == KIND_BASE)
        .unwrap();
    assert_eq!(
        req.types
            .get(&player_base.id.to_string())
            .map(String::as_str),
        Some("GACNST")
    );
    assert_eq!(
        req.foundations.get(&player_base.id.to_string()).copied(),
        Some([4, 4])
    );
    assert_eq!(
        req.owners
            .get(&player_base.id.to_string())
            .map(String::as_str),
        Some("Greece")
    );

    let enemy_base = req
        .units
        .iter()
        .find(|u| u.side == SIDE_ENEMY && u.kind == KIND_BASE)
        .unwrap();
    assert_eq!(
        req.foundations.get(&enemy_base.id.to_string()).copied(),
        Some([2, 2])
    );

    let player_inf = req
        .units
        .iter()
        .find(|u| u.side == SIDE_PLAYER && u.kind == KIND_INFANTRY)
        .unwrap();
    assert_eq!(
        req.object_tags
            .get(&player_inf.id.to_string())
            .map(String::as_str),
        Some("Alpha")
    );
    assert!(req.sleeping.contains(&player_inf.id));

    let ally = req.units.iter().find(|u| u.side == SIDE_ALLY).unwrap();
    assert_eq!(
        req.owners.get(&ally.id.to_string()).map(String::as_str),
        Some("France")
    );

    let enemy_inf = req
        .units
        .iter()
        .find(|u| u.side == SIDE_ENEMY && u.kind == KIND_INFANTRY)
        .unwrap();
    assert!(req.sleeping.contains(&enemy_inf.id));
}

#[test]
fn skirmish_imports_neutral_mobiles_without_claiming_a_seat_or_loading_scripts() {
    let map = ini(r#"
[Basic]
Player=Greece
[Tags]
A=0,tag,trigger
[Infantry]
0=Neutral,E1,256,4,2,4,Guard,64,A
1=Neutral,E1,256,4,2,2,Guard,192,None
[Units]
0=Neutral,MTNK,128,3,2,128,Sleep,A,100,-1,0,-1,1,1
1=Special,MTNK,256,3,2,64,Guard,None,0,-1,1,-1,1,1
2=Greece,MTNK,256,5,2,0,Guard,None,0,-1,0,-1,1,1
3=Neutral,E1,256,6,2,0,Guard,None,0,-1,0,-1,1,1
4=Neutral,MTNK,256,7,2,0,Guard,None,0,-1,0,-1,1,1
5=Neutral,MTNK,256,8,2,0,Guard,None,0,-1,0,-1,1,1
[Aircraft]
0=Civilian,ORCA,256,3,2,32,Sleep,None
"#);
    let mut req = base_req(tiny_rules());
    let mut occupied = HashSet::from([(7, 2)]);
    let (facings, order) = populate_layers(
        &mut req,
        &map,
        8,
        8,
        |_, _| SURFACE_LAND,
        &HashMap::from([((3, 2), true)]),
        Placement::Skirmish(&mut occupied),
    )
    .unwrap();
    order.finish(&mut req);
    assert!(!req.campaign && req.scenario.is_none() && req.object_tags.is_empty());
    assert!(req.units.iter().all(|u| u.side == SIDE_NEUTRAL));
    assert_eq!(req.units.len(), 5);
    assert_eq!(occupied, HashSet::from([(7, 2), (3, 2), (4, 2)]));
    let placed = |owner: &str, raw: u8| {
        req.units
            .iter()
            .find(|u| req.owners[&u.id.to_string()] == owner && facings[&u.id] == raw)
            .unwrap()
            .id
    };
    let lower = placed("Neutral", 128);
    let upper = placed("Special", 64);
    let air = placed("Civilian", 32);
    let right = placed("Neutral", 64);
    let left = placed("Neutral", 192);
    assert_eq!(req.map_health[&lower], 128);
    assert_eq!(req.map_veterancy, [(lower, 100)]);
    assert_eq!(req.sleeping, [lower, air]);
    assert_eq!(req.bridge_units, [upper]);
    assert_eq!(req.infantry_spots, [(right, 4), (left, 2)]);
    assert_eq!(
        req.placement_order,
        [
            (lower, 128),
            (upper, 64),
            (air, 32),
            (right, 64),
            (left, 192)
        ]
    );
}

#[test]
fn authored_water_positions_and_upper_lane_are_independent_of_load_order() {
    let lower = "Greece,MTNK,256,2,2,0,Guard,None,0,-1,0,0";
    let upper = "Greece,MTNK,256,2,2,0,Guard,None,0,-1,1,0";
    let cells = HashMap::from([
        ((2, 2), SURFACE_WATER),
        ((3, 2), SURFACE_WATER),
        ((4, 2), SURFACE_LAND),
    ]);
    for (a, b, deck_id) in [(lower, upper, 2), (upper, lower, 1)] {
        let map = ini(&format!(
            "[Basic]\nPlayer=Greece\n[Units]\n0={a}\n1={b}\n\
                 2=Greece,MTNK,256,3,2,0,Guard,None,0,-1,0,0\n"
        ));
        let mut req = base_req(tiny_rules());
        populate_layers(
            &mut req,
            &map,
            8,
            8,
            land_surface(&cells),
            &HashMap::from([((2, 2), true)]),
            Placement::Campaign,
        )
        .unwrap();
        let cells: Vec<_> = req.units.iter().map(|u| (u.x, u.y)).collect();
        assert_eq!(cells, [(2, 2), (2, 2), (3, 2)]);
        assert_eq!(req.bridge_units, [deck_id]);
    }
}

#[test]
fn water_and_fly_respect_surface_and_air_layer() {
    let map = ini(r#"
[Basic]
Player=Greece
[Greece]
Allies=
[Units]
0=Greece,HOVER,256,1,1,0,Guard,None,0,-1,0,0
1=Greece,MTNK,256,2,1,0,Guard,None,0,-1,0,0
[Aircraft]
0=Greece,ORCA,256,2,1,0,Guard,None
"#);
    let mut cells = HashMap::new();
    cells.insert((1, 1), SURFACE_WATER);
    cells.insert((2, 1), SURFACE_LAND);
    cells.insert((3, 1), SURFACE_LAND);
    let mut req = base_req(tiny_rules());
    populate_core(&mut req, &map, 8, 8, land_surface(&cells)).unwrap();

    let hover = req
        .units
        .iter()
        .find(|u| req.types.get(&u.id.to_string()).map(String::as_str) == Some("HOVER"))
        .unwrap();
    assert_eq!((hover.x, hover.y), (1, 1));

    let tank = req
        .units
        .iter()
        .find(|u| req.types.get(&u.id.to_string()).map(String::as_str) == Some("MTNK"))
        .unwrap();
    let orca = req
        .units
        .iter()
        .find(|u| req.types.get(&u.id.to_string()).map(String::as_str) == Some("ORCA"))
        .unwrap();
    // Air layer may share the land cell with the tank.
    assert_eq!((tank.x, tank.y), (2, 1));
    assert_eq!((orca.x, orca.y), (2, 1));
}

#[test]
fn only_registered_buildings_claim_foundations_and_keep_source_rows() {
    let map = ini(r#"
[Basic]
Player=Greece
[Structures]
20=Greece,UNLISTED,256,2,2,0,None,1,0,1,0,0,None,None,None,0,1
11=Russians,MTNK,256,7,7,0,None,1,0,1,0,0,None,None,None,0,1
4=Greece,gapowr,256,2,2,0,None,1,0,1,0,0,None,None,None,1,1
"#);
    let mut rules = tiny_rules();
    rules.insert("UNLISTED".into(), vec![("Foundation".into(), "4x4".into())]);
    let mut req = base_req(rules);
    populate_core(&mut req, &map, 12, 12, |_, _| SURFACE_LAND).unwrap();
    assert_eq!(req.units.len(), 1);
    let plant = &req.units[0];
    assert_eq!((plant.x, plant.y), (2, 2));
    assert!(req.types[&plant.id.to_string()].eq_ignore_ascii_case("GAPOWR"));
    assert!(req.map_repair_disabled.is_empty());
}

#[test]
fn structures_without_a_building_table_keep_permissive_placement() {
    let map = ini(r#"
[Basic]
Player=Greece
[Structures]
0=Greece,GAPOWR,256,2,2,0,None,1,0,1,0,0,None,None,None,0,1
"#);
    let mut rules = tiny_rules();
    rules.remove("BuildingTypes");
    let mut req = base_req(rules);
    populate_core(&mut req, &map, 12, 12, |_, _| SURFACE_LAND).unwrap();
    assert_eq!(req.units.len(), 1);
    assert_eq!(req.map_repair_disabled, [req.units[0].id]);
}

#[test]
fn multi_cell_foundation_blocks_overlap() {
    let map = ini(r#"
[Basic]
Player=Greece
[Greece]
Allies=
[Structures]
0=Greece,GACNST,256,2,2,0,None,0,0,0,0,0,0,0,0,0,0
1=Greece,GAPOWR,256,3,3,0,None,0,0,0,0,0,0,0,0,0,0
"#);
    let mut cells = HashMap::new();
    for y in 0..12 {
        for x in 0..12 {
            cells.insert((x, y), SURFACE_LAND);
        }
    }
    let mut req = base_req(tiny_rules());
    populate_core(&mut req, &map, 12, 12, land_surface(&cells)).unwrap();
    assert_eq!(req.units.len(), 2);
    let a = &req.units[0];
    let b = &req.units[1];
    // Second building must not sit inside the 4x4 yard.
    let aw = req.foundations[&a.id.to_string()][0];
    let ah = req.foundations[&a.id.to_string()][1];
    let overlaps = b.x < a.x + aw && b.x + 2 > a.x && b.y < a.y + ah && b.y + 2 > a.y;
    assert!(!overlaps, "power plant overlapped construction yard");
}

#[test]
fn missing_player_is_error() {
    let map = ini("[Basic]\nName=x\n");
    let mut req = base_req(tiny_rules());
    let err = populate_core(&mut req, &map, 4, 4, land_surface(&HashMap::new())).unwrap_err();
    assert!(err.contains("Basic.Player"));
}

#[test]
fn three_authored_spots_share_one_ground_cell_without_displacing_a_vehicle() {
    let map = ini("[Basic]\nPlayer=Greece\n[Greece]\nAllies=\n[Infantry]\n\
            0=Greece,E1,256,3,3,4,Guard,0,None\n\
            1=Greece,E1,256,3,3,3,Guard,0,None\n\
            2=Greece,E1,256,3,3,2,Guard,0,None\n\
            [Units]\n0=Greece,MTNK,256,4,3,32,Guard,None,0,-1,0,0\n");
    let mut req = base_req(tiny_rules());
    populate_core(&mut req, &map, 12, 12, |_, _| SURFACE_LAND).unwrap();
    assert_eq!(req.units.iter().filter(|u| (u.x, u.y) == (3, 3)).count(), 3);
    assert!(
        req.units
            .iter()
            .any(|u| u.kind == KIND_TANK && (u.x, u.y) == (4, 3))
    );
}

#[test]
fn authored_spots_share_high_and_low_bridge_cells() {
    let map = ini("[Basic]\nPlayer=Greece\n[Greece]\nAllies=\n[Infantry]\n\
            0=Greece,E1,256,2,2,4,Guard,0,None,0,-1,1\n\
            1=Greece,E1,256,2,2,2,Guard,0,None,0,-1,1\n\
            2=Greece,E1,256,2,2,0,Guard,0,None,0,-1,1\n\
            3=Greece,E1,256,3,2,3,Guard,0,None\n\
            4=Greece,E1,256,3,2,1,Guard,0,None\n\
            5=Greece,E1,256,3,2,4,Guard,0,None\n");
    let mut req = base_req(tiny_rules());
    populate_layers(
        &mut req,
        &map,
        8,
        8,
        |_, _| SURFACE_LAND,
        &HashMap::from([((2, 2), true), ((3, 2), false)]),
        Placement::Campaign,
    )
    .unwrap();

    assert_eq!(req.units.iter().filter(|u| (u.x, u.y) == (2, 2)).count(), 3);
    assert_eq!(req.units.iter().filter(|u| (u.x, u.y) == (3, 2)).count(), 3);
    assert_eq!(req.units.len(), 6);
    assert_eq!(
        req.infantry_spots,
        [(1, 4), (2, 2), (3, 0), (4, 3), (5, 1), (6, 4)]
    );
    assert_eq!(req.bridge_units, [1, 2, 3, 4, 5, 6]);
}

#[test]
fn bridge_vehicle_keeps_exclusive_deck_cell_from_spot_infantry() {
    let map = ini("[Basic]\nPlayer=Greece\n[Greece]\nAllies=\n[Infantry]\n\
            0=Greece,E1,256,2,2,4,Guard,0,None,0,-1,1\n\
            1=Greece,E1,256,3,2,2,Guard,0,None\n\
            [Units]\n\
            0=Greece,MTNK,256,2,2,0,Guard,None,0,-1,1,0\n\
            1=Greece,MTNK,256,3,2,0,Guard,None,0,-1,0,0\n\
            2=Greece,MTNK,256,2,2,0,Guard,None,0,-1,0,0\n");
    let mut req = base_req(tiny_rules());
    populate_layers(
        &mut req,
        &map,
        8,
        8,
        |_, _| SURFACE_LAND,
        &HashMap::from([((2, 2), true), ((3, 2), false)]),
        Placement::Campaign,
    )
    .unwrap();

    let tanks: Vec<_> = req
        .units
        .iter()
        .filter(|u| u.kind == KIND_TANK)
        .map(|u| (u.x, u.y, req.bridge_units.contains(&u.id)))
        .collect();
    assert!(tanks.contains(&(2, 2, true)), "high-deck vehicle stays");
    assert!(
        tanks.contains(&(2, 2, false)),
        "ground under high deck stays"
    );
    assert!(tanks.contains(&(3, 2, true)), "low-bridge vehicle stays");
    assert_eq!(
        req.units.iter().filter(|u| u.kind == KIND_INFANTRY).count(),
        0
    );
}

#[test]
fn placed_infantry_and_vehicle_facings_keyed_by_final_id() {
    let map = ini(r#"
[Basic]
Player=Greece
[Greece]
Allies=
[Infantry]
0=Greece,E1,256,2,2,0,Guard,64,None,100,-1,0,1,0
1=Greece,E1,256,3,2,0,Guard,200,None
[Units]
0=Greece,MTNK,256,4,2,32,Guard,None,200,-1,0,0
[Structures]
0=Greece,GAPOWR,256,6,6,90,None,0,0,0,0,0,0,0,0,0,0
"#);
    let mut cells = HashMap::new();
    for y in 0..12 {
        for x in 0..12 {
            cells.insert((x, y), SURFACE_LAND);
        }
    }
    let mut req = base_req(tiny_rules());
    let facings = populate_core(&mut req, &map, 12, 12, land_surface(&cells)).unwrap();

    let e1_a = req
        .units
        .iter()
        .find(|u| {
            u.kind == KIND_INFANTRY
                && req.types.get(&u.id.to_string()).map(String::as_str) == Some("E1")
                && u.x == 2
        })
        .unwrap();
    let e1_b = req
        .units
        .iter()
        .find(|u| {
            u.kind == KIND_INFANTRY
                && req.types.get(&u.id.to_string()).map(String::as_str) == Some("E1")
                && u.x == 3
        })
        .unwrap();
    let tank = req
        .units
        .iter()
        .find(|u| req.types.get(&u.id.to_string()).map(String::as_str) == Some("MTNK"))
        .unwrap();
    let base = req.units.iter().find(|u| u.kind == KIND_BASE).unwrap();

    assert_eq!(facings.get(&e1_a.id).copied(), Some(64));
    assert_eq!(facings.get(&e1_b.id).copied(), Some(200));
    assert_eq!(facings.get(&tank.id).copied(), Some(32));
    // Buildings are placed but never enter the facing map.
    assert!(!facings.contains_key(&base.id));
    assert_eq!(facings.len(), 3);
    assert!(req.map_veterancy.contains(&(e1_a.id, 100)));
    assert!(req.map_veterancy.contains(&(tank.id, 200)));
    assert!(req.map_veterancy.contains(&(e1_b.id, 0)));
    assert_eq!(req.map_veterancy.len(), 3);
}

#[test]
fn invalid_rows_do_not_shift_facing_ids() {
    let map = ini(r#"
[Basic]
Player=Greece
[Greece]
Allies=
[Infantry]
0=Greece,E1,256,1,1,0,Guard,40,None
1=Greece,E1,0,2,1,0,Guard,99,None
2=,E1,256,3,1,0,Guard,77,None
3=Greece,E1,256,4,1,0,Guard,120,None
[Units]
0=Greece,MTNK,256,5,1,55,Guard,None,0,-1,0,0
"#);
    let mut cells = HashMap::new();
    for y in 0..8 {
        for x in 0..8 {
            cells.insert((x, y), SURFACE_LAND);
        }
    }
    let mut req = base_req(tiny_rules());
    let facings = populate_core(&mut req, &map, 8, 8, land_surface(&cells)).unwrap();

    // Zero health is valid for a mobile object. The empty owner is skipped.
    assert_eq!(req.units.len(), 4);
    let injured = req.units.iter().find(|u| u.x == 2).unwrap();
    assert_eq!(injured.hp, 1);
    assert_eq!(req.map_health.get(&injured.id), Some(&0));
    assert_eq!(facings.get(&injured.id), Some(&99));
    let first = req
        .units
        .iter()
        .find(|u| u.kind == KIND_INFANTRY && u.x == 1)
        .unwrap();
    let second = req
        .units
        .iter()
        .find(|u| u.kind == KIND_INFANTRY && u.x == 4)
        .unwrap();
    let tank = req
        .units
        .iter()
        .find(|u| req.types.get(&u.id.to_string()).map(String::as_str) == Some("MTNK"))
        .unwrap();
    assert_eq!(facings.get(&first.id).copied(), Some(40));
    assert_eq!(facings.get(&second.id).copied(), Some(120));
    assert_eq!(facings.get(&tank.id).copied(), Some(55));
    assert_eq!(facings.len(), 4);
    assert!(!facings.values().any(|&f| f == 77));
}

#[test]
fn facing_mod_256_preserves_raw_map_byte() {
    assert_eq!(facing_byte(0), 0);
    assert_eq!(facing_byte(255), 255);
    assert_eq!(facing_byte(256), 0);
    assert_eq!(facing_byte(257), 1);
    assert_eq!(facing_byte(-1), 255);
}

#[test]
fn repair_permission_follows_structure_rows_through_skips_and_sorting() {
    let map = ini(r#"
[Basic]
Player=Greece
[Structures]
42=Russians,GAPOWR,128,7,2,0,None,1,0,1,0,0,None,None,None,0,1
3=invalid
17=Greece,GACNST,256,1,1,0,None,1,0,1,0,0,None,None,None,1,0
65=Russians,GAPOWR,128,7,7,0,None,1,0,1,0,0,None,None,None,1,0
"#);
    let mut req = base_req(tiny_rules());
    populate_core(&mut req, &map, 12, 12, |_, _| SURFACE_LAND).unwrap();
    assert_eq!(req.units.len(), 3);
    let disabled = req.units.iter().find(|u| (u.x, u.y) == (7, 2)).unwrap();
    assert_eq!(req.map_repair_disabled, [disabled.id]);
}

#[test]
fn maritime_parked_hover_uses_its_authored_rock_edge_but_not_a_void_or_taken_cell() {
    let map = ini(
        "[Basic]\nPlayer=Greece\n[Greece]\nAllies=\n[Units]\n0=Greece,HOVER,256,1,1,0,Guard,None,0,-1,0,0\n1=Greece,HOVER,256,1,1,0,Guard,None,0,-1,0,0\n2=Greece,HOVER,256,4,4,0,Guard,None,0,-1,0,0\n",
    );
    let cells = HashMap::from([
        ((1, 1), SURFACE_BLOCKED),
        ((2, 1), SURFACE_WATER),
        ((4, 3), SURFACE_LAND),
    ]);
    let mut rules = tiny_rules();
    rules
        .get_mut("HOVER")
        .unwrap()
        .push(("Locomotor".into(), "Hover".into()));
    let mut req = base_req(rules);
    populate_core(&mut req, &map, 8, 8, land_surface(&cells)).unwrap();
    assert_eq!(
        req.units.iter().map(|u| (u.x, u.y)).collect::<Vec<_>>(),
        [(1, 1), (2, 1), (4, 3)]
    );
}
