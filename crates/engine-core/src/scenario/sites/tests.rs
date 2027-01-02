use super::*;

fn rules_with(entries: &[(&str, &[(&str, &str)])]) -> Sections {
    let mut s = Sections::new();
    let mut buildings = Vec::new();
    for (i, (name, fields)) in entries.iter().enumerate() {
        buildings.push((i.to_string(), (*name).to_string()));
        let mapped: Vec<(String, String)> = fields
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        s.insert((*name).to_string(), mapped);
    }
    s.insert("BuildingTypes".into(), buildings);
    s
}

#[test]
fn caoild_foundation_follows_merged_rules() {
    // Official pad is 2×2 once rules/art merge writes Foundation=2x2.
    let official = rules_with(&[("CAOILD", &[("Foundation", "2x2"), ("Capturable", "yes")])]);
    assert_eq!(site_foundation(&official, "CAOILD"), (2, 2));
    assert_eq!(site_foundation(&official, "caoild"), (2, 2));

    // Map / mod overlay may widen the pad (verified 3×2 path).
    let overlay = rules_with(&[("CAOILD", &[("Foundation", "3x2"), ("Capturable", "yes")])]);
    assert_eq!(site_foundation(&overlay, "CAOILD"), (3, 2));
}

#[test]
fn merged_foundation_used_for_ordinary_sites() {
    let rules = rules_with(&[(
        "CABHUT",
        &[
            ("Foundation", "2x2"),
            ("CanBeOccupied", "yes"),
            ("MaxNumberOccupants", "5"),
        ],
    )]);
    assert_eq!(site_foundation(&rules, "CABHUT"), (2, 2));
}

#[test]
fn only_the_visibility_flag_hides_a_post() {
    let galite = rules_with(&[("GALITE", &[("Image", "GALITE"), ("Capturable", "yes")])]);
    assert!(!super::super::invisible_structure(Some(&galite), "GALITE"));

    let lamp = rules_with(&[(
        "MAPLIT",
        &[
            ("Image", "GALITE"),
            ("InvisibleInGame", "yes"),
            ("Capturable", "yes"),
        ],
    )]);
    assert!(super::super::invisible_structure(Some(&lamp), "MAPLIT"));

    let hut = rules_with(&[(
        "CABHUT",
        &[
            ("Image", "CABHUT"),
            ("CanBeOccupied", "yes"),
            ("MaxNumberOccupants", "2"),
        ],
    )]);
    assert!(!super::super::invisible_structure(Some(&hut), "CABHUT"));
}

#[test]
fn building_admission_is_independent_of_owner_immunity_and_selection() {
    let rules = rules_with(&[
        (
            "SILO",
            &[
                ("Strength", "400"),
                ("TechLevel", "-1"),
                ("Selectable", "no"),
            ],
        ),
        (
            "PIPE",
            &[
                ("Strength", "10"),
                ("Insignificant", "yes"),
                ("Selectable", "no"),
            ],
        ),
        (
            "LIGHT",
            &[
                ("Strength", "10"),
                ("Nominal", "yes"),
                ("InvisibleInGame", "yes"),
            ],
        ),
        (
            "WALL",
            &[("Strength", "10"), ("Nominal", "yes"), ("Wall", "yes")],
        ),
        (
            "STONE",
            &[("Strength", "10"), ("Nominal", "yes"), ("Immune", "yes")],
        ),
        (
            "TOWER",
            &[
                ("Strength", "400"),
                ("TechLevel", "1"),
                ("Capturable", "no"),
                ("Primary", "Gun"),
            ],
        ),
        ("RUIN", &[("Strength", "0")]),
    ]);
    for name in ["silo", "PIPE", "STONE", "TOWER"] {
        assert_eq!(classify_site(&rules, name), Some(SiteClass::Building));
    }
    for name in ["LIGHT", "WALL", "RUIN"] {
        assert_eq!(classify_site(&rules, name), None);
    }
}

#[test]
fn classify_shelter_vs_capturable_and_rejects_plain_house() {
    let shelter = rules_with(&[(
        "CABIN",
        &[
            ("CanBeOccupied", "yes"),
            ("MaxNumberOccupants", "5"),
            ("Capturable", "yes"),
        ],
    )]);
    // Shelter capacity wins — never dual-class.
    assert_eq!(classify_site(&shelter, "CABIN"), Some(SiteClass::Shelter));

    let site = rules_with(&[("CAOUTP", &[("Capturable", "yes"), ("Foundation", "1x1")])]);
    assert_eq!(classify_site(&site, "CAOUTP"), Some(SiteClass::Capturable));

    let hut = rules_with(&[(
        "REPAIRPOST",
        &[("BridgeRepairHut", "yes"), ("Immune", "yes")],
    )]);
    assert_eq!(
        classify_site(&hut, "REPAIRPOST"),
        Some(SiteClass::BridgeHut)
    );

    let plain = rules_with(&[("CAHUT", &[("Foundation", "1x1")])]);
    assert_eq!(classify_site(&plain, "CAHUT"), None);

    let bad_cap = rules_with(&[(
        "BAD",
        &[("CanBeOccupied", "yes"), ("MaxNumberOccupants", "0")],
    )]);
    assert_eq!(classify_site(&bad_cap, "BAD"), None);

    let over = rules_with(&[(
        "OVER",
        &[("CanBeOccupied", "yes"), ("MaxNumberOccupants", "33")],
    )]);
    assert_eq!(classify_site(&over, "OVER"), Some(SiteClass::Shelter));
}

#[test]
fn structure_rows_keep_map_file_order() {
    // Later map key sits further south-east; file order must still win over coords.
    let map = Ini::parse(
        b"[Structures]\n\
0=Neutral,CAOILD,256,9,9,0\n\
1=Special,CABIN,256,1,1,0\n\
2=Civilian,CAOUTP,256,5,5,0\n",
    )
    .expect("ini");
    let rules = Sections::new();
    let rows: Vec<_> = structure_rows(&map, &rules).collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].type_id, "CAOILD");
    assert_eq!(rows[0].rx, 9);
    assert_eq!(rows[1].type_id, "CABIN");
    assert_eq!(rows[1].rx, 1);
    assert_eq!(rows[2].type_id, "CAOUTP");
    assert_eq!(rows[2].rx, 5);
}

#[test]
fn invalid_structure_rows_and_non_neutral_skipped() {
    let map = Ini::parse(
        b"[Structures]\n\
0=Neutral,CAOILD,256,1,1,0\n\
1=Americans,GACNST,256,2,2,0\n\
2=Neutral\n\
3=Special,CABIN,128,3,3\n\
4=Civilian,CAOUTP,0,4,4,0\n",
    )
    .expect("ini");
    let rules = Sections::new();
    let rows: Vec<_> = structure_rows(&map, &rules).collect();
    // Americans skipped; short row skipped; zero-health structure stays in the map.
    assert!(rows.iter().any(|r| r.type_id == "CAOILD" && r.rx == 1));
    assert!(
        rows.iter()
            .any(|r| r.type_id == "CABIN" && r.owner == "Special")
    );
    assert!(rows.iter().any(|r| r.type_id == "CAOUTP" && r.health == 0));
    assert!(!rows.iter().any(|r| r.type_id == "GACNST"));
    assert_eq!(rows.iter().filter(|r| r.type_id.is_empty()).count(), 0);
}

#[test]
fn footprint_clear_rejects_oob_overlap_and_unplayable() {
    let mut occupied = HashSet::new();
    occupied.insert(super::super::cell_key(2, 2));
    let open = |_: i32, _: i32| true;
    assert!(footprint_clear((8, 8), (0, 0), (2, 2), &occupied, open));
    assert!(!footprint_clear((8, 8), (1, 1), (2, 2), &occupied, open)); // hits (2,2)
    assert!(!footprint_clear((8, 8), (7, 7), (2, 2), &occupied, open)); // oob
    assert!(!footprint_clear(
        (8, 8),
        (0, 0),
        (2, 2),
        &HashSet::new(),
        |x, y| { !(x == 1 && y == 1) }
    ));
}

#[test]
fn scale_hp_matches_campaign_base_rounding() {
    let scale_hp_base = |fraction: i32| {
        rera21_match::battle::default_map_hp(KIND_BASE, fraction.clamp(0, 256) as u16)
    };
    assert_eq!(scale_hp_base(256), 800);
    assert_eq!(scale_hp_base(128), 400); // half Strength
    assert_eq!(scale_hp_base(0), 0);
    assert_eq!(scale_hp_base(-1), 0);
    // 800×1/256 rounds half-up: (800+128)/256 = 3
    assert_eq!(scale_hp_base(1), 3);
    // Cap at 256 Strength; above does not increase HP.
    assert_eq!(scale_hp_base(257), 800);
    assert_eq!(scale_hp_base(255), 796); // 800*255/256
}

#[test]
fn claim_existing_uses_foundation_map_for_bases() {
    let mut occupied = HashSet::new();
    let units = vec![
        UnitDto {
            id: 1,
            side: 0,
            kind: KIND_BASE,
            x: 2,
            y: 2,
            hp: 800,
            type_id: None,
            max_hp: None,
            sight: None,
            sortie: false,
            stride: 0,
            stride_age: 0,
            air_height: 0,
            shared_control: false,
            flash_until: 0,
        },
        UnitDto {
            id: 2,
            side: 0,
            kind: 1,
            x: 5,
            y: 5,
            hp: 240,
            type_id: None,
            max_hp: None,
            sight: None,
            sortie: false,
            stride: 0,
            stride_age: 0,
            air_height: 0,
            shared_control: false,
            flash_until: 0,
        },
    ];
    let mut foundations = BTreeMap::new();
    foundations.insert("1".into(), [2, 2]);
    claim_existing_units(&mut occupied, &units, &foundations);
    assert!(occupied.contains(&super::super::cell_key(2, 2)));
    assert!(occupied.contains(&super::super::cell_key(3, 3)));
    assert!(occupied.contains(&super::super::cell_key(5, 5)));
    assert!(!occupied.contains(&super::super::cell_key(6, 5)));
}

#[test]
fn neutral_house_names_are_case_insensitive() {
    assert!(is_neutral_house("Neutral"));
    assert!(is_neutral_house("SPECIAL"));
    assert!(is_neutral_house(" civilian "));
    assert!(!is_neutral_house("Americans"));
    assert!(!is_neutral_house(""));
}

#[test]
fn building_types_gate_and_half_health_parse() {
    let rules = rules_with(&[("CAOILD", &[("Capturable", "yes"), ("Foundation", "3x2")])]);
    let set = building_type_set(&rules);
    assert!(set.contains("caoild"));
    assert!(!set.contains("missing"));
    // Mod / map Foundation=3x2 must stick (no hardcoded 2×2).
    assert_eq!(site_foundation(&rules, "CAOILD"), (3, 2));
    assert_eq!(parse_health("128"), 128);
    assert_eq!(parse_health("999"), 256);
    assert_eq!(parse_health("0"), 0);
    assert_eq!(parse_health(""), 256);
    assert_eq!(parse_health("nope"), 256);
    assert_eq!(facing_byte(256), 0);
    assert_eq!(facing_byte(-1), 255);
}

#[test]
fn overlap_second_candidate_fails_after_claim() {
    let mut occupied = HashSet::new();
    let open = |_: i32, _: i32| true;
    assert!(footprint_clear((16, 16), (4, 4), (2, 2), &occupied, open));
    claim_footprint(&mut occupied, 4, 4, 2, 2);
    // Same anchor and shifted overlap both reject.
    assert!(!footprint_clear((16, 16), (4, 4), (2, 2), &occupied, open));
    assert!(!footprint_clear((16, 16), (5, 5), (2, 2), &occupied, open));
    // Disjoint pad still clear.
    assert!(footprint_clear((16, 16), (8, 8), (2, 2), &occupied, open));
}

/// Map size / local used with [`crate::terrain::test_terrain_with_map`].
/// Cells in the 30..38 block lie inside play_b for this local.
const HARNESS_W: i32 = 50;
const HARNESS_H: i32 = 50;
const HARNESS_LOCAL: [i32; 4] = [2, 4, 40, 40];
/// Clear land terrain code (surface → land).
const TERRAIN_CLEAR: u8 = 13;
/// Rock terrain code (surface → blocked).
const TERRAIN_ROCK: u8 = 7;

/// Real parcels + surface + by_cell; never builds Terrain private rect fields here.
fn harness_land() -> Terrain {
    harness_land_with(&[])
}

/// Like [`harness_land`], with optional `(rx, ry, terrain)` overrides / extras.
fn harness_land_with(extra: &[(i32, i32, u8)]) -> Terrain {
    let mut cells: Vec<(i32, i32, u8, u8)> = Vec::new();
    for rx in 30..38 {
        for ry in 30..38 {
            cells.push((rx, ry, 0, TERRAIN_CLEAR));
        }
    }
    for &(rx, ry, terrain) in extra {
        cells.retain(|(x, y, _, _)| !(*x == rx && *y == ry));
        cells.push((rx, ry, 0, terrain));
    }
    let land = crate::terrain::test_terrain_with_map(HARNESS_W, HARNESS_H, HARNESS_LOCAL, cells);
    for rx in 30..38 {
        for ry in 30..38 {
            if extra
                .iter()
                .any(|&(x, y, t)| x == rx && y == ry && t != TERRAIN_CLEAR)
            {
                continue;
            }
            assert!(
                land.in_playable(rx, ry),
                "harness cell ({rx},{ry}) must be in play_b"
            );
            assert_eq!(
                land.surface(rx, ry),
                crate::terrain::SURFACE_LAND,
                "harness cell ({rx},{ry}) must be land"
            );
        }
    }
    land
}

fn site_rules() -> Sections {
    rules_with(&[
        (
            "CABHUT",
            &[
                ("Foundation", "1x1"),
                ("Repairable", "true"),
                ("BridgeRepairHut", "yes"),
                ("Immune", "yes"),
            ],
        ),
        ("CAOILD", &[("Foundation", "1x1"), ("Capturable", "yes")]),
        ("CAOUTP", &[("Foundation", "1x1"), ("Capturable", "yes")]),
    ])
}

fn empty_out<'a>(
    occupied: &'a mut HashSet<u64>,
    units: &'a mut Vec<UnitDto>,
    types: &'a mut BTreeMap<String, String>,
    foundations: &'a mut BTreeMap<String, [i32; 2]>,
    facings: &'a mut HashMap<u32, u8>,
    owners: &'a mut BTreeMap<String, String>,
    object_tags: &'a mut BTreeMap<String, String>,
) -> SiteOut<'a> {
    SiteOut {
        occupied,
        units,
        types,
        foundations,
        facings,
        sites: None,
        hidden: None,
        markers: None,
        placements: None,
        owners: Some(owners),
        object_tags: Some(object_tags),
    }
}

#[test]
fn campaign_placements_merge_admitted_sites_by_source_row_once() {
    let map = Ini::parse(
        br#"
[Basic]
Player=Local
[Infantry]
7=Local,SCOUT,256,31,32,1,Guard,192,None,0,-1,0,1,0
[Structures]
31=Other,HQ,256,37,30,8,None,1,0,1,0,0,None,None,None,0,0
0=Neutral,UNKNOWN,256,32,33,4
91=Special,CIV,256,34,34,64,None,1,0,1,0,0,None,None,None,0,0
45=Neutral,DEPOT,256,30,30,6
12=Local,HQ,256,30,30,128,None,1,0,1,0,0,None,None,None,0,0
5=Neutral,DEPOT,128,36,35,-1
6=Neutral,DEPOT,256,36,35,27
"#,
    )
    .unwrap();
    let mut rules = rules_with(&[
        ("HQ", &[("Foundation", "1x1")]),
        (
            "CIV",
            &[
                ("Foundation", "1x1"),
                ("CanBeOccupied", "yes"),
                ("MaxNumberOccupants", "4"),
            ],
        ),
        ("DEPOT", &[("Foundation", "1x1"), ("Capturable", "yes")]),
    ]);
    rules.insert("InfantryTypes".into(), vec![("0".into(), "SCOUT".into())]);
    let mut req = rera21_match::battle::StartRequest {
        width: HARNESS_W,
        height: HARNESS_H,
        rules: Some(rules),
        ..Default::default()
    };
    let mut land = harness_land();
    let (mut facings, mut order) = crate::campaign::populate(&mut req, &map, &land).unwrap();
    // Each known row creates one object. A second visit cannot replace
    // the first accepted site's facing and health or repeat a draw.
    for _ in 0..2 {
        adopt_campaign_sites(&mut req, &mut land, &map, &mut facings, &mut order);
    }
    order.finish(&mut req);
    assert_eq!(req.units.len(), 5);
    assert_eq!(
        req.placement_order,
        [(2, 192), (3, 8), (4, 64), (1, 128), (5, 255)]
    );
    // A blocked site and a duplicate anchor still initialized. The unknown
    // building never did. The complete order begins with the scout.
    assert_eq!(req.unplaced_reports, [3, 6]);
    assert_eq!(facings.get(&4), Some(&64));
    assert_eq!(facings.get(&5), Some(&255));
    assert_eq!(req.map_health.get(&5), Some(&128));
    assert_eq!(req.owners["4"], "Special");
    assert_eq!(req.owners["5"], "Neutral");
}

#[test]
fn map_visibility_overrides_apply_before_ownership_and_collision() {
    let map = Ini::parse(
        br#"
[Basic]
Player=Local
[Local]
Allies=Ally
[Tags]
Probe=0,Scout,Entered
[Marker]
invisibleingame=Yes
[Lamp]
InvisibleInGame=no
[Units]
0=Local,TANK,256,31,33,0,Guard,None,0,-1,0,1,0
[Structures]
9=Local,Marker,256,31,33,0,None,1,0,1,0,0,None,None,None,0,0
6=Ally,Marker,256,32,33,0,None,1,0,1,0,0,None,None,None,0,0
3=Map House,Marker,256,33,33,0,Probe,1,0,1,0,0,None,None,None,0,0
0=Neutral,Marker,256,34,33,0,None,1,0,1,0,0,None,None,None,0,0
8=Neutral,Lamp,256,35,33,0,None,1,0,1,0,0,None,None,None,0,0
7=Map House,Lamp,256,36,33,0,None,1,0,1,0,0,None,None,None,0,0
2=Local,Depot,256,37,33,0,None,1,0,1,0,0,None,None,None,0,0
"#,
    )
    .unwrap();
    let mut rules = rules_with(&[
        (
            "Marker",
            &[
                ("Strength", "100"),
                ("Image", "GALITE"),
                ("Capturable", "yes"),
            ],
        ),
        (
            "Lamp",
            &[
                ("Strength", "100"),
                ("Image", "GALITE"),
                ("InvisibleInGame", "yes"),
            ],
        ),
        ("Depot", &[("Strength", "100")]),
    ]);
    rules.insert("VehicleTypes".into(), vec![("0".into(), "TANK".into())]);
    let mut req = rera21_match::battle::StartRequest {
        width: HARNESS_W,
        height: HARNESS_H,
        rules: Some(super::super::apply_map_rules_overlay(
            rules,
            &super::super::ini_to_sections(&map),
        )),
        ..Default::default()
    };
    let mut land = harness_land();
    let (mut facings, mut order) = crate::campaign::populate(&mut req, &map, &land).unwrap();
    adopt_campaign_sites(&mut req, &mut land, &map, &mut facings, &mut order);
    order.finish(&mut req);

    // All four markers are between the single tank and the first live site.
    assert_eq!(
        req.hidden_sites
            .iter()
            .map(|s| (s.visit, s.source_row))
            .collect::<Vec<_>>(),
        [(1, 0), (1, 1), (1, 2), (1, 3)]
    );
    // The tank keeps its authored cell, even on a marker of its own house.
    assert_eq!(req.units.len(), 4);
    let at = |x| {
        let u = req.units.iter().find(|u| u.x == x && u.y == 33).unwrap();
        (req.types[&u.id.to_string()].as_str(), u.side)
    };
    assert_eq!(at(31), ("TANK", 0));
    assert_eq!(at(35), ("Lamp", SIDE_NEUTRAL));
    assert_eq!(at(36), ("Lamp", 1));
    assert_eq!(at(37), ("Depot", 0));
    assert_eq!(req.hidden_cells, [[31, 33], [32, 33], [33, 33], [34, 33]]);
    assert_eq!(req.unplaced_reports, [1, 2, 3, 4]);
    assert_eq!(req.map_markers.len(), 1);
    let marker = &req.map_markers[0];
    assert_eq!(marker.origin, [33, 33]);
    assert_eq!(marker.owner, "Map House");
    assert_eq!(marker.tag, "Probe");
    assert!(req.object_tags.is_empty());
    for x in 31..=34 {
        assert_eq!(land.site_size(x, 33), None);
    }
    assert_eq!(land.site_size(35, 33), Some((1, 1)));
}

#[test]
fn a_hidden_post_has_no_entity_but_keeps_its_ground() {
    let map = Ini::parse(
        b"[Basic]\nPlayer=Local\n[Infantry]\n0=Local,SCOUT,256,36,36,1,Guard,0,None,0,-1,0,1,0\n\
[Structures]\n0=Neutral,POST,256,31,33,0,None\n1=Neutral,DEPOT,256,34,33,0,None\n",
    )
    .unwrap();
    let mut rules = rules_with(&[
        ("POST", &[("Foundation", "1x2"), ("InvisibleInGame", "yes")]),
        ("DEPOT", &[("Foundation", "1x1"), ("Capturable", "yes")]),
    ]);
    rules.insert("InfantryTypes".into(), vec![("0".into(), "SCOUT".into())]);
    let mut req = rera21_match::battle::StartRequest {
        width: HARNESS_W,
        height: HARNESS_H,
        rules: Some(rules),
        ..Default::default()
    };
    let mut land = harness_land();
    let (mut facings, mut order) = crate::campaign::populate(&mut req, &map, &land).unwrap();
    for _ in 0..2 {
        adopt_campaign_sites(&mut req, &mut land, &map, &mut facings, &mut order);
    }
    assert_eq!(req.units.len(), 2);
    assert_eq!(req.types["2"], "DEPOT");
    order.finish(&mut req);
    assert_eq!(req.hidden_cells, [[31, 33], [31, 34]]);
    assert_eq!(req.unplaced_reports, [1]);
    assert_eq!(req.placement_order, [(1, 0), (2, 0)]);
}

#[test]
fn map_to_start_valid_tag_and_shelter_owner() {
    let map = Ini::parse(
        b"[Tags]\nAlpha=0,Name\n\
[Structures]\n0=Neutral,CABHUT,256,30,30,0,Alpha\n",
    )
    .expect("ini");
    let rules = site_rules();
    let mut land = harness_land();
    let mut occupied = HashSet::new();
    let mut units = Vec::new();
    let mut types = BTreeMap::new();
    let mut foundations = BTreeMap::new();
    let mut facings = HashMap::new();
    let mut owners = BTreeMap::new();
    let mut object_tags = BTreeMap::new();
    adopt_neutral_sites(
        &mut land,
        &map,
        Some(&rules),
        HARNESS_W,
        HARNESS_H,
        &mut empty_out(
            &mut occupied,
            &mut units,
            &mut types,
            &mut foundations,
            &mut facings,
            &mut owners,
            &mut object_tags,
        ),
    );
    assert_eq!(units.len(), 1);
    let id = units[0].id.to_string();
    assert_eq!(object_tags.get(&id).map(String::as_str), Some("Alpha"));
    assert_eq!(owners.get(&id).map(String::as_str), Some("Neutral"));
    assert_eq!(units[0].side, SIDE_NEUTRAL);
    assert_eq!(land.site_size(30, 30), Some((1, 1)));
}

#[test]
fn map_to_start_unknown_none_empty_tags_dropped() {
    let map = Ini::parse(
        b"[Tags]\nKeep=0,Name\n\
[Structures]\n\
0=Neutral,CAOILD,256,30,30,0,UnknownTag\n\
1=Special,CAOILD,256,32,32,0,None\n\
2=Civilian,CAOILD,256,34,34,0,\n\
3=Neutral,CAOILD,256,36,36,0,Keep\n",
    )
    .expect("ini");
    let rules = site_rules();
    let mut land = harness_land();
    let mut occupied = HashSet::new();
    let mut units = Vec::new();
    let mut types = BTreeMap::new();
    let mut foundations = BTreeMap::new();
    let mut facings = HashMap::new();
    let mut owners = BTreeMap::new();
    let mut object_tags = BTreeMap::new();
    adopt_neutral_sites(
        &mut land,
        &map,
        Some(&rules),
        HARNESS_W,
        HARNESS_H,
        &mut empty_out(
            &mut occupied,
            &mut units,
            &mut types,
            &mut foundations,
            &mut facings,
            &mut owners,
            &mut object_tags,
        ),
    );
    assert_eq!(units.len(), 4);
    let tagged: Vec<_> = units
        .iter()
        .filter(|u| object_tags.contains_key(&u.id.to_string()))
        .collect();
    assert_eq!(tagged.len(), 1);
    assert_eq!(
        object_tags
            .get(&tagged[0].id.to_string())
            .map(String::as_str),
        Some("Keep")
    );
    // Unknown / None / empty must not invent tag entries.
    assert!(
        !object_tags
            .values()
            .any(|t| { t.eq_ignore_ascii_case("UnknownTag") || t.eq_ignore_ascii_case("None") })
    );
}

#[test]
fn map_to_start_overlap_excludes_second_pad() {
    let map = Ini::parse(
        b"[Structures]\n\
0=Neutral,CAOILD,256,34,34,0\n\
1=Neutral,CAOUTP,256,34,34,0\n",
    )
    .expect("ini");
    let rules = site_rules();
    let mut land = harness_land();
    let mut occupied = HashSet::new();
    let mut units = Vec::new();
    let mut types = BTreeMap::new();
    let mut foundations = BTreeMap::new();
    let mut facings = HashMap::new();
    let mut owners = BTreeMap::new();
    let mut object_tags = BTreeMap::new();
    adopt_neutral_sites(
        &mut land,
        &map,
        Some(&rules),
        HARNESS_W,
        HARNESS_H,
        &mut empty_out(
            &mut occupied,
            &mut units,
            &mut types,
            &mut foundations,
            &mut facings,
            &mut owners,
            &mut object_tags,
        ),
    );
    assert_eq!(units.len(), 1, "overlapping second pad must be excluded");
    assert_eq!(
        types.get(&units[0].id.to_string()).map(String::as_str),
        Some("CAOILD")
    );
    assert_eq!(land.site_size(34, 34), Some((1, 1)));
}

#[test]
fn map_to_start_preserves_other_unit_tags() {
    let map = Ini::parse(
        b"[Tags]\nSiteTag=0,Name\n\
[Structures]\n0=Neutral,CAOILD,256,31,31,0,SiteTag\n",
    )
    .expect("ini");
    let rules = site_rules();
    let mut land = harness_land();
    let mut occupied = HashSet::new();
    // kind 0 = infantry baseline (not KIND_BASE); keep existing tag untouched.
    let mut units = vec![UnitDto {
        id: 1,
        side: 0,
        kind: 0,
        x: 37,
        y: 37,
        hp: 100,
        type_id: None,
        max_hp: None,
        sight: None,
        sortie: false,
        stride: 0,
        stride_age: 0,
        air_height: 0,
        shared_control: false,
        flash_until: 0,
    }];
    let mut types = BTreeMap::new();
    types.insert("1".into(), "E1".into());
    let mut foundations = BTreeMap::new();
    let mut facings = HashMap::new();
    let mut owners = BTreeMap::new();
    let mut object_tags = BTreeMap::new();
    object_tags.insert("1".into(), "InfTag".into());
    adopt_neutral_sites(
        &mut land,
        &map,
        Some(&rules),
        HARNESS_W,
        HARNESS_H,
        &mut empty_out(
            &mut occupied,
            &mut units,
            &mut types,
            &mut foundations,
            &mut facings,
            &mut owners,
            &mut object_tags,
        ),
    );
    assert_eq!(object_tags.get("1").map(String::as_str), Some("InfTag"));
    let site = units.iter().find(|u| u.kind == KIND_BASE).unwrap();
    assert_eq!(
        object_tags.get(&site.id.to_string()).map(String::as_str),
        Some("SiteTag")
    );
}

#[test]
fn map_to_start_two_tags_and_real_neutral_owners() {
    let map = Ini::parse(
        b"[Tags]\nHutTag=0,A\nOilTag=1,B\n\
[Structures]\n\
0=Neutral,CABHUT,256,30,30,0,HutTag\n\
1=Special,CAOILD,256,36,36,0,OilTag\n",
    )
    .expect("ini");
    let rules = site_rules();
    let mut land = harness_land();
    let mut occupied = HashSet::new();
    let mut units = Vec::new();
    let mut types = BTreeMap::new();
    let mut foundations = BTreeMap::new();
    let mut facings = HashMap::new();
    let mut owners = BTreeMap::new();
    let mut object_tags = BTreeMap::new();
    adopt_neutral_sites(
        &mut land,
        &map,
        Some(&rules),
        HARNESS_W,
        HARNESS_H,
        &mut empty_out(
            &mut occupied,
            &mut units,
            &mut types,
            &mut foundations,
            &mut facings,
            &mut owners,
            &mut object_tags,
        ),
    );
    assert_eq!(units.len(), 2);
    let hut = units
        .iter()
        .find(|u| types.get(&u.id.to_string()).map(String::as_str) == Some("CABHUT"))
        .unwrap();
    let oil = units
        .iter()
        .find(|u| types.get(&u.id.to_string()).map(String::as_str) == Some("CAOILD"))
        .unwrap();
    assert_eq!(
        object_tags.get(&hut.id.to_string()).map(String::as_str),
        Some("HutTag")
    );
    assert_eq!(
        object_tags.get(&oil.id.to_string()).map(String::as_str),
        Some("OilTag")
    );
    assert_eq!(
        owners.get(&hut.id.to_string()).map(String::as_str),
        Some("Neutral")
    );
    assert_eq!(
        owners.get(&oil.id.to_string()).map(String::as_str),
        Some("Special")
    );
    assert_eq!(hut.side, SIDE_NEUTRAL);
    assert_eq!(oil.side, SIDE_NEUTRAL);
}

#[test]
fn map_to_start_second_adopt_keeps_tag_owner_without_recreate() {
    let map = Ini::parse(
        b"[Tags]\nAgain=0,Name\n\
[Structures]\n0=Neutral,CABHUT,256,33,33,0,Again\n",
    )
    .expect("ini");
    let rules = site_rules();
    let mut land = harness_land();
    let mut occupied = HashSet::new();
    let mut units = Vec::new();
    let mut types = BTreeMap::new();
    let mut foundations = BTreeMap::new();
    let mut facings = HashMap::new();
    let mut owners = BTreeMap::new();
    let mut object_tags = BTreeMap::new();
    {
        let mut out = empty_out(
            &mut occupied,
            &mut units,
            &mut types,
            &mut foundations,
            &mut facings,
            &mut owners,
            &mut object_tags,
        );
        adopt_neutral_sites(
            &mut land,
            &map,
            Some(&rules),
            HARNESS_W,
            HARNESS_H,
            &mut out,
        );
    }
    assert_eq!(units.len(), 1);
    let first_id = units[0].id;
    assert_eq!(land.site_size(33, 33), Some((1, 1)));
    // Drop meta to simulate a second pass that previously lost tag / Shelter owner.
    owners.clear();
    object_tags.clear();
    adopt_neutral_sites(
        &mut land,
        &map,
        Some(&rules),
        HARNESS_W,
        HARNESS_H,
        &mut empty_out(
            &mut occupied,
            &mut units,
            &mut types,
            &mut foundations,
            &mut facings,
            &mut owners,
            &mut object_tags,
        ),
    );
    assert_eq!(units.len(), 1, "must not recreate the entity");
    assert_eq!(units[0].id, first_id);
    assert_eq!(units[0].side, SIDE_NEUTRAL);
    let key = first_id.to_string();
    assert_eq!(object_tags.get(&key).map(String::as_str), Some("Again"));
    assert_eq!(owners.get(&key).map(String::as_str), Some("Neutral"));
    assert_eq!(land.site_size(33, 33), Some((1, 1)));
}

#[test]
fn map_to_start_duplicate_same_anchor_keeps_first_tag_owner() {
    let map = Ini::parse(
        b"[Tags]\nFirst=0,A\nSecond=1,B\n\
[Structures]\n\
0=Neutral,CABHUT,256,30,30,0,First\n\
1=Special,CABHUT,256,30,30,0,Second\n",
    )
    .expect("ini");
    let rules = site_rules();
    let mut land = harness_land();
    let mut occupied = HashSet::new();
    let mut units = Vec::new();
    let mut types = BTreeMap::new();
    let mut foundations = BTreeMap::new();
    let mut facings = HashMap::new();
    let mut owners = BTreeMap::new();
    let mut object_tags = BTreeMap::new();
    adopt_neutral_sites(
        &mut land,
        &map,
        Some(&rules),
        HARNESS_W,
        HARNESS_H,
        &mut empty_out(
            &mut occupied,
            &mut units,
            &mut types,
            &mut foundations,
            &mut facings,
            &mut owners,
            &mut object_tags,
        ),
    );
    assert_eq!(units.len(), 1, "same anchor must not recreate");
    let key = units[0].id.to_string();
    assert_eq!(object_tags.get(&key).map(String::as_str), Some("First"));
    assert_eq!(owners.get(&key).map(String::as_str), Some("Neutral"));
    assert_ne!(object_tags.get(&key).map(String::as_str), Some("Second"));
    assert_ne!(owners.get(&key).map(String::as_str), Some("Special"));
}

#[test]
fn map_to_start_rejects_missing_tiles_but_keeps_rock_under_an_existing_site() {
    let map_missing = Ini::parse(b"[Structures]\n0=Neutral,CAOILD,256,20,20,0\n").expect("ini");
    let map_blocked = Ini::parse(b"[Structures]\n0=Neutral,CAOILD,256,35,35,0\n").expect("ini");
    let rules = site_rules();

    let mut land_missing = harness_land();
    assert!(!land_missing.in_playable(20, 20));
    assert_eq!(land_missing.surface(20, 20), crate::terrain::SURFACE_VOID);
    let mut occupied = HashSet::new();
    let mut units = Vec::new();
    let mut types = BTreeMap::new();
    let mut foundations = BTreeMap::new();
    let mut facings = HashMap::new();
    let mut owners = BTreeMap::new();
    let mut object_tags = BTreeMap::new();
    adopt_neutral_sites(
        &mut land_missing,
        &map_missing,
        Some(&rules),
        HARNESS_W,
        HARNESS_H,
        &mut empty_out(
            &mut occupied,
            &mut units,
            &mut types,
            &mut foundations,
            &mut facings,
            &mut owners,
            &mut object_tags,
        ),
    );
    assert!(units.is_empty(), "missing cell must reject");
    assert_eq!(land_missing.site_size(20, 20), None);

    let mut land_blocked = harness_land_with(&[(35, 35, TERRAIN_ROCK)]);
    assert!(land_blocked.in_playable(35, 35), "rock still in play_b");
    assert_eq!(
        land_blocked.surface(35, 35),
        crate::terrain::SURFACE_BLOCKED
    );
    occupied.clear();
    units.clear();
    types.clear();
    foundations.clear();
    facings.clear();
    owners.clear();
    object_tags.clear();
    adopt_neutral_sites(
        &mut land_blocked,
        &map_blocked,
        Some(&rules),
        HARNESS_W,
        HARNESS_H,
        &mut empty_out(
            &mut occupied,
            &mut units,
            &mut types,
            &mut foundations,
            &mut facings,
            &mut owners,
            &mut object_tags,
        ),
    );
    assert_eq!(units.len(), 1);
    assert_eq!(land_blocked.site_size(35, 35), Some((1, 1)));
    assert!(super::super::cell_placement_blocked(&land_blocked, 35, 35));
}

#[test]
fn map_sites_can_cross_the_order_boundary_but_not_the_physical_map() {
    let land = harness_land_with(&[(1, 1, TERRAIN_CLEAR)]);
    assert!(!land.in_playable(1, 1));
    assert!(cell_open_for_site(&land, 1, 1));
    assert!(!cell_open_for_site(&land, 1, 2));
}

#[test]
fn structure_rows_capture_seventh_field_tag() {
    let map = Ini::parse(
        b"[Structures]\n0=Neutral,CAOILD,256,1,1,0,MyTag,extra\n1=Special,CABIN,128,2,2\n",
    )
    .expect("ini");
    let rules = Sections::new();
    let rows: Vec<_> = structure_rows(&map, &rules).collect();
    assert_eq!(rows[0].tag_raw, "MyTag");
    assert!(rows[1].tag_raw.is_empty());
}

#[test]
fn maritime_site_keeps_fraction_and_tag_and_leaves_zero_health_gap_free() {
    let map = Ini::parse(
        b"[Tags]\nLoss=0,Loss\n[Structures]\n0=Neutral,PIER,0,30,31,0,Loss\n\
1=Neutral,PIER,64,32,31,0,Loss\n2=Neutral,YARD,128,34,31,0,None\n",
    )
    .unwrap();
    let rules = rules_with(&[
        (
            "PIER",
            &[
                ("Foundation", "2x1"),
                ("WaterBound", "yes"),
                ("Strength", "1000"),
                ("Nominal", "yes"),
            ],
        ),
        (
            "YARD",
            &[
                ("Foundation", "2x1"),
                ("Naval", "yes"),
                ("Strength", "1500"),
                ("Capturable", "no"),
            ],
        ),
        (
            "LAND",
            &[("Naval", "yes"), ("WaterBound", "no"), ("Strength", "500")],
        ),
    ]);
    // The water restriction concerns placement, not object admission.
    assert_eq!(classify_site(&rules, "LAND"), Some(SiteClass::Building));
    let water = (30..36).map(|x| (x, 31, 9)).collect::<Vec<_>>();
    let mut land = harness_land_with(&water);
    let mut occupied = HashSet::new();
    let mut units = Vec::new();
    let mut types = BTreeMap::new();
    let mut foundations = BTreeMap::new();
    let mut facings = HashMap::new();
    let mut owners = BTreeMap::new();
    let mut tags = BTreeMap::new();
    let hp = adopt_neutral_sites(
        &mut land,
        &map,
        Some(&rules),
        HARNESS_W,
        HARNESS_H,
        &mut empty_out(
            &mut occupied,
            &mut units,
            &mut types,
            &mut foundations,
            &mut facings,
            &mut owners,
            &mut tags,
        ),
    );
    assert_eq!(units.len(), 2);
    assert_eq!((units[0].x, units[0].y, units[0].hp), (32, 31, 200));
    assert_eq!(hp[&1], 64);
    assert_eq!(hp[&2], 128);
    assert_eq!(tags["1"], "Loss");
    assert_eq!(owners["1"], "Neutral");
    assert_eq!(land.site_size(30, 31), None);
    assert_eq!(land.site_size(32, 31), Some((2, 1)));
    for x in 30..36 {
        assert_eq!(land.surface(x, 31), crate::terrain::SURFACE_WATER);
        assert_eq!(occupied.contains(&super::super::cell_key(x, 31)), x >= 32);
    }
}
