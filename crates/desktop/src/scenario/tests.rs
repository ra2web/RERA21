use super::*;
use rera21_assets::map::MapTile;

#[test]
fn skirmish_switches_replace_overlays_without_duplicate_settings() {
    let mut sections = Sections::new();
    let id = "multiplayerdialogsettings";
    sections.insert(
        id.into(),
        vec![
            ("sUpeRWeapons".into(), "yes".into()),
            ("SuperWeapons".into(), "no".into()),
            ("CRATES".into(), "yes".into()),
            ("Money".into(), "5000".into()),
        ],
    );
    let mut setup = Setup::default();
    for on in [false, true] {
        setup.flags[2] = !on;
        setup.flags[3] = on;
        apply_skirmish_switches(&mut sections, &setup);
        assert_eq!(sections.len(), 1);
        let rows = &sections[id];
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].1, "5000");
        for (key, yes) in [("Crates", !on), ("SuperWeapons", on)] {
            assert_eq!(
                rows.iter().find(|(k, _)| k == key).unwrap().1,
                if yes { "yes" } else { "no" }
            );
        }
    }
}

fn empty_map() -> Map {
    Map {
        width: 8,
        height: 8,
        theater: "TEMPERATE".into(),
        local: [0, 0, 8, 8],
        tiles: Vec::new(),
        waypoints: BTreeMap::new(),
        overlays: Vec::new(),
    }
}

#[test]
fn grid_size_covers_tiles_and_waypoints() {
    let mut map = empty_map();
    map.tiles.push(MapTile {
        rx: 3,
        ry: 5,
        dx: 0,
        dy: 0,
        index: 0,
        sub: 0,
        z: 0,
    });
    map.waypoints.insert(0, (7, 1));
    assert_eq!(grid_size(&map, &[]), (8, 6));
    assert_eq!(grid_size(&map, &[(9, 10)]), (10, 11));
}

#[test]
fn collect_ground_levels_row_major_tile_z_skips_oob() {
    let mut map = empty_map();
    // In-bounds heights at (0,0) and (1,2); projection pixels must not become z.
    map.tiles.push(MapTile {
        rx: 0,
        ry: 0,
        dx: 99,
        dy: 88,
        index: 0,
        sub: 0,
        z: 2,
    });
    map.tiles.push(MapTile {
        rx: 1,
        ry: 2,
        dx: 77,
        dy: 66,
        index: 0,
        sub: 0,
        z: 4,
    });
    // Out of bounds for an 8×8 grid.
    map.tiles.push(MapTile {
        rx: 8,
        ry: 0,
        dx: 0,
        dy: 0,
        index: 0,
        sub: 0,
        z: 9,
    });
    map.tiles.push(MapTile {
        rx: -1,
        ry: 1,
        dx: 0,
        dy: 0,
        index: 0,
        sub: 0,
        z: 7,
    });
    map.tiles.push(MapTile {
        rx: 0,
        ry: 8,
        dx: 0,
        dy: 0,
        index: 0,
        sub: 0,
        z: 5,
    });

    let levels = collect_ground_levels(&map, 8, 8);
    assert_eq!(levels.len(), 64);
    assert_eq!(levels[0], 2);
    assert_eq!(levels[2 * 8 + 1], 4);
    assert_eq!(levels.iter().filter(|&&z| z != 0).count(), 2);
    assert!(!levels.contains(&99));
    assert!(!levels.contains(&88));
    assert!(!levels.contains(&9));
    assert!(!levels.contains(&7));
    assert!(!levels.contains(&5));
}

#[test]
fn collect_ground_levels_bridge_keeps_single_taller_layer() {
    let mut map = empty_map();
    // Same cell, two packs: only one layer is retained (taller z).
    map.tiles.push(MapTile {
        rx: 3,
        ry: 4,
        dx: 0,
        dy: 0,
        index: 0,
        sub: 0,
        z: 1,
    });
    map.tiles.push(MapTile {
        rx: 3,
        ry: 4,
        dx: 0,
        dy: 0,
        index: 0,
        sub: 0,
        z: 3,
    });
    map.tiles.push(MapTile {
        rx: 3,
        ry: 4,
        dx: 0,
        dy: 0,
        index: 0,
        sub: 0,
        z: 2,
    });
    let levels = collect_ground_levels(&map, 8, 8);
    assert_eq!(levels.len(), 64);
    assert_eq!(levels[4 * 8 + 3], 3);
}

#[test]
fn collect_ground_levels_empty_or_nonpositive_grid() {
    let map = empty_map();
    assert!(collect_ground_levels(&map, 4, 3).iter().all(|&z| z == 0));
    assert_eq!(collect_ground_levels(&map, 4, 3).len(), 12);
    assert!(collect_ground_levels(&map, 0, 5).is_empty());
    assert!(collect_ground_levels(&map, 5, 0).is_empty());
    assert!(collect_ground_levels(&map, -1, 2).is_empty());
}

#[test]
fn encode_bits_sets_first_and_last_cells() {
    let (bits, any) = encode_bits(4, 2, |x, y| (x == 0 && y == 0) || (x == 3 && y == 1));
    assert!(any);
    let raw = base64::engine::general_purpose::STANDARD
        .decode(&bits)
        .expect("base64");
    assert_eq!(raw.len(), 1);
    assert_eq!(raw[0] & 1, 1);
    assert_eq!(raw[0] & (1 << 7), 1 << 7);
}

#[test]
fn ore_overlay_ids_and_prices() {
    // Four distinct prices so band membership is asserted via the production path.
    let mut rules = Sections::new();
    for (section, price) in [
        ("Riparius", 11),
        ("Cruentus", 22),
        ("Vinifera", 33),
        ("Aboreus", 44),
    ] {
        rules.insert(section.into(), vec![("Value".into(), price.to_string())]);
    }
    let bands = resolve_ore_unit_prices(Some(&rules));
    assert_eq!(bands[27], Some(22));
    assert_eq!(bands[38], Some(22));
    assert_eq!(bands[39], None);
    assert_eq!(bands[102], Some(11));
    assert_eq!(bands[121], Some(11));
    assert_eq!(bands[122], None);
    assert_eq!(bands[126], None);
    assert_eq!(bands[127], Some(33));
    assert_eq!(bands[128], Some(33));
    assert_eq!(bands[146], Some(33));
    assert_eq!(bands[147], Some(44));
    assert_eq!(bands[166], Some(44));
    assert_eq!(bands[167], None);
    assert_eq!(bands[150], Some(44));
    assert_eq!(bands[10], None);
    assert_eq!(bands[101], None);
    assert_eq!(bands[26], None);
    assert_eq!(parse_ore_gem_value("25", 1), 25);
    assert_eq!(parse_ore_gem_value("0", 25), 25);
    assert_eq!(parse_ore_gem_value("abc", 25), 25);
    assert_eq!(parse_ore_gem_value("65536", 25), 65_536);
    assert_eq!(parse_ore_gem_value("2147483648", 25), 25);
    let prices = resolve_ore_unit_prices(None);
    assert_eq!(prices[102], Some(ORE_STAGE_CREDITS));
    assert_eq!(prices[27], Some(GEM_STAGE_CREDITS));
    assert_eq!(prices[147], Some(ORE_STAGE_CREDITS));
    assert_eq!(prices[127], Some(ORE_STAGE_CREDITS));
    assert_eq!(prices[128], Some(ORE_STAGE_CREDITS));
    assert_eq!(prices[30], Some(GEM_STAGE_CREDITS));
}

#[test]
fn mineral_group_follows_the_ordered_rule_list_and_image() {
    let mut rules = Sections::new();
    rules.insert("Tiberiums".into(), vec![("0".into(), "Rich".into())]);
    rules.insert(
        "Rich".into(),
        vec![("Image".into(), "3".into()), ("Value".into(), "67".into())],
    );
    rules.insert("Vinifera".into(), vec![("Value".into(), "20".into())]);
    let prices = resolve_ore_unit_prices(Some(&rules));
    assert_eq!(prices[102], None);
    assert_eq!(prices[127], Some(67));
    assert_eq!(prices[146], Some(67));
}

#[test]
fn collect_ore_keeps_raw_data_and_unit_price() {
    let mut map = empty_map();
    map.overlays.push(Overlay {
        rx: 1,
        ry: 2,
        id: 30, // Cruentus
        data: 3,
    });
    map.overlays.push(Overlay {
        rx: 2,
        ry: 2,
        id: 110, // Riparius
        data: 1,
    });
    let mut rules = Sections::new();
    rules.insert("Riparius".into(), vec![("Value".into(), "10".into())]);
    rules.insert("Cruentus".into(), vec![("Value".into(), "20".into())]);
    let (ore, gems, _) = collect_ore_list(&map, 8, 8, &resolve_ore_unit_prices(Some(&rules)));
    assert_eq!(gems, vec![[1, 2]]);
    assert_eq!(ore, vec![[1, 2, 3, 20], [2, 2, 1, 10]]);
}

#[test]
fn collect_ore_includes_data_zero_skips_oob_dedups_and_orders() {
    let mut map = empty_map();
    // data=0 must remain (raw frame, not data+1 stock).
    map.overlays.push(Overlay {
        rx: 3,
        ry: 1,
        id: 102,
        data: 0,
    });
    // Out of bounds for 8×8.
    map.overlays.push(Overlay {
        rx: 8,
        ry: 0,
        id: 110,
        data: 5,
    });
    map.overlays.push(Overlay {
        rx: -1,
        ry: 1,
        id: 110,
        data: 5,
    });
    // Same cell: first overlay wins (Riparius price 10, data 2).
    map.overlays.push(Overlay {
        rx: 4,
        ry: 1,
        id: 110,
        data: 2,
    });
    map.overlays.push(Overlay {
        rx: 4,
        ry: 1,
        id: 30,
        data: 9,
    });
    // Later y sorts after; same y orders by x.
    map.overlays.push(Overlay {
        rx: 1,
        ry: 2,
        id: 128, // Vinifera
        data: 4,
    });
    map.overlays.push(Overlay {
        rx: 0,
        ry: 2,
        id: 150, // Aboreus
        data: 6,
    });
    let mut rules = Sections::new();
    rules.insert("Riparius".into(), vec![("Value".into(), "10".into())]);
    rules.insert("Cruentus".into(), vec![("Value".into(), "20".into())]);
    // Explicit Vinifera/Aboreus Values must win over the Riparius fallback.
    rules.insert("Vinifera".into(), vec![("Value".into(), "7".into())]);
    rules.insert("Aboreus".into(), vec![("Value".into(), "11".into())]);
    let (ore, gems, _) = collect_ore_list(&map, 8, 8, &resolve_ore_unit_prices(Some(&rules)));
    assert!(
        gems.is_empty(),
        "a duplicate overlay cannot change the mineral"
    );
    assert_eq!(
        ore,
        vec![[3, 1, 0, 10], [4, 1, 2, 10], [0, 2, 6, 11], [1, 2, 4, 7],]
    );
}

#[test]
fn collect_ore_vinifera_aboreus_fallback_to_riparius_price() {
    let mut map = empty_map();
    map.overlays.push(Overlay {
        rx: 1,
        ry: 1,
        id: 130,
        data: 2,
    });
    map.overlays.push(Overlay {
        rx: 2,
        ry: 1,
        id: 160,
        data: 3,
    });
    let mut rules = Sections::new();
    rules.insert("Riparius".into(), vec![("Value".into(), "15".into())]);
    // No Vinifera/Aboreus Value → temporary ordinary-ore price.
    let (ore, gems, _) = collect_ore_list(&map, 8, 8, &resolve_ore_unit_prices(Some(&rules)));
    assert!(gems.is_empty());
    assert_eq!(ore, vec![[1, 1, 2, 15], [2, 1, 3, 15]]);
}

#[test]
fn map_system_sections_rebind_identifiers_but_keep_numeric_defaults() {
    let base = ini_to_sections(&Ini::parse(
        b"[ParticleSystems]\n0=Vent\n[Vent]\nHoldsWhat=Puff\nBehavesLike=Smoke\nSpawnFrames=10\n",
    ).unwrap());
    let map = ini_to_sections(&Ini::parse(b"[vent]\nParticleCap=7\n").unwrap());
    let rules = apply_map_rules_overlay(base, &map);
    assert_eq!(
        section_field(Some(&rules), "Vent", "SpawnFrames"),
        Some("10")
    );
    assert_eq!(
        section_field(Some(&rules), "Vent", "ParticleCap"),
        Some("7")
    );
    assert_eq!(section_field(Some(&rules), "Vent", "BehavesLike"), None);
    assert_eq!(section_field(Some(&rules), "Vent", "HoldsWhat"), None);
}

#[test]
fn map_warhead_reload_resets_only_omitted_armor_multipliers() {
    let base = ini_to_sections(
        &Ini::parse(
            b"[Warheads]\n0=Beam\n1=Blast\n2=Field\n\
              [Beam]\nVerses=0%,1%\nMindControl=yes\n\
              [Blast]\nVerses=10%\n[Field]\nVerses=15%\n[Other]\nVerses=20%\n",
        )
        .unwrap(),
    );
    let map = ini_to_sections(
        &Ini::parse(b"[beam]\nBright=yes\n[Field]\nverses=50%\n[Other]\nBright=yes\n").unwrap(),
    );
    let rules = apply_map_rules_overlay(base, &map);
    let field = |id, key| section_field(Some(&rules), id, key);
    assert_eq!(
        field("Beam", "Verses"),
        Some("100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%")
    );
    assert_eq!(field("Beam", "MindControl"), Some("yes"));
    assert_eq!(field("Beam", "Bright"), Some("yes"));
    assert_eq!(field("Blast", "Verses"), Some("10%"));
    assert_eq!(field("Field", "Verses"), Some("50%"));
    assert_eq!(field("Other", "Verses"), Some("20%"));
}

#[test]
fn blank_animation_overrides_preserve_the_loaded_values() {
    let mut entries = vec![
        ("DamageFireTypes".into(), "A,B".into()),
        ("Other".into(), "C".into()),
        ("OreTwinkle".into(), "SPARK".into()),
        ("OreTwinkleChance".into(), "30".into()),
    ];
    merge_section_entries(
        &mut entries,
        &[
            ("damagefiretypes".into(), " ".into()),
            ("oretwinkle".into(), " ".into()),
            ("oretwinklechance".into(), "".into()),
            ("Other".into(), "".into()),
        ],
    );
    assert_eq!(entries[0].1, "A,B");
    assert_eq!(entries[2].1, "SPARK");
    assert_eq!(entries[3].1, "30");
    assert!(entries[1].1.is_empty());
    merge_section_entries(&mut entries, &[("DamageFireTypes".into(), "D".into())]);
    assert_eq!(entries[0].1, "D");
}

#[test]
fn production_requires_a_declared_tech_level_after_map_overrides() {
    let mut base = Sections::new();
    base.insert(
        "BuildingTypes".into(),
        vec![
            ("0".into(), "Gate".into()),
            ("1".into(), "Tower".into()),
            ("2".into(), "Unlisted".into()),
        ],
    );
    base.insert("GATE".into(), vec![("Strength".into(), "100".into())]);
    base.insert("Tower".into(), vec![("techlevel".into(), "0".into())]);
    let mut overlay = Sections::new();
    let plain = apply_map_rules_overlay(base.clone(), &overlay);
    assert_eq!(plain["GATE"][1], ("TechLevel".into(), "-1".into()));
    assert_eq!(plain["Unlisted"][0], ("TechLevel".into(), "-1".into()));
    assert_eq!(plain["Tower"], base["Tower"]);
    overlay.insert("Gate".into(), vec![("TechLevel".into(), "3".into())]);
    let merged = apply_map_rules_overlay(base, &overlay);
    assert_eq!(merged["GATE"][1], ("TechLevel".into(), "3".into()));
}

#[test]
fn map_can_select_a_color_without_replacing_the_profile_ramp() {
    let mut base = Sections::new();
    base.insert(
        "Colors".into(),
        vec![("Green".into(), "104,241,195".into())],
    );
    base.insert("House".into(), vec![("Color".into(), "Gold".into())]);
    let mut map = Sections::new();
    map.insert("COLORS".into(), vec![("Green".into(), "0,0,0".into())]);
    map.insert("House".into(), vec![("Color".into(), "Green".into())]);
    let out = apply_map_rules_overlay(base, &map);
    assert_eq!(out["Colors"][0].1, "104,241,195");
    assert_eq!(out["House"][0].1, "Green");
}

#[test]
fn engineer_capture_does_not_override_the_maps_airport_sight() {
    let mut base = Sections::new();
    base.insert("BuildingTypes".into(), vec![("0".into(), "AIRPORT".into())]);
    base.insert(
        "AIRPORT".into(),
        vec![
            ("NeedsEngineer".into(), "yes".into()),
            ("Strength".into(), "800".into()),
            ("Sight".into(), "6".into()),
        ],
    );
    let baseline = rera21_match::rules::Rules::new(&base);
    assert_eq!(baseline.get("AIRPORT").unwrap().sight, 6);
    for sight in [0u16, 2, 13] {
        let mut map = Sections::new();
        map.insert("airport".into(), vec![("sight".into(), sight.to_string())]);
        let merged = apply_map_rules_overlay(base.clone(), &map);
        let rules = rera21_match::rules::Rules::new(&merged);
        let airport = rules.get("AIRPORT").unwrap();
        assert!(airport.needs_engineer);
        assert_eq!(airport.sight, sight);
    }
}

#[test]
fn selection_order_uses_the_current_slot_but_preceding_weapon_pass() {
    let sections = |b: &[u8]| ini_to_sections(&Ini::parse(b).unwrap());
    let base = sections(
        b"[Tank]\nPrimary=Gun\n[Scout]\nPrimary=Gun\n[Drone]\nPrimary=Gun\n\
            [Engineer]\nPrimary=Repair\n[Plane]\nPrimary=Repair\n[Transport]\nTurretCount=2\n\
            WeaponCount=2\nWeapon1=Gun\n[Gun]\nDamage=10\n[Repair]\nDamage=-8\n",
    );
    assert!(selection_front_types(&base, &Sections::new()).is_empty());
    let map = sections(
        b"[tank]\nSight=10\n[Gun]\nDamage=0\n[Drone]\nClearAllWeapons=yes\n\
            [Engineer]\nSight=5\n[Plane]\nPrimary=Gun\n[Transport]\nSight=6\n\
            [NewTank]\nPrimary=NewGun\n[NewGun]\nDamage=40\n",
    );
    assert_eq!(
        selection_front_types(&base, &map),
        ["PLANE", "TANK", "TRANSPORT"]
    );
}

#[test]
fn map_rules_overlay_merges_existing_and_new_types() {
    let mut base = Sections::new();
    base.insert("BuildingTypes".into(), vec![("0".into(), "GACNST".into())]);
    base.insert("GACNST".into(), vec![("Strength".into(), "1000".into())]);
    let mut map = Sections::new();
    map.insert(
        "BuildingTypes".into(),
        vec![("0".into(), "GACNST".into()), ("1".into(), "NAWEAP".into())],
    );
    map.insert("GACNST".into(), vec![("Strength".into(), "2000".into())]);
    map.insert("NAWEAP".into(), vec![("Foundation".into(), "5x3".into())]);
    // Unlisted bulky section must stay out.
    map.insert("ScriptTypes".into(), vec![("0".into(), "ignored".into())]);

    let out = apply_map_rules_overlay(base, &map);
    assert_eq!(
        out.get("GACNST")
            .and_then(|e| e.first())
            .map(|p| p.1.as_str()),
        Some("2000")
    );
    let list = out.get("BuildingTypes").expect("list");
    assert!(list.iter().any(|(_, v)| v == "NAWEAP"));
    assert!(out.contains_key("NAWEAP"));
    assert!(!out.contains_key("ScriptTypes"));
}

#[test]
fn building_lists_register_referenced_types_before_foundations_and_prerequisites() {
    let sections = |b: &[u8]| ini_to_sections(&Ini::parse(b).unwrap());
    let base = sections(
        b"[BuildingTypes]\n0=YARD\n[AI]\nBuildPower=Plant,missing\nBuildTech=LAB\n\
          [Plant]\nTechLevel=1\nPower=150\nImage=PLANTART\nOwner=A\n\
          [LAB]\nTechLevel=7\nOwner=A\n[Unused]\nTechLevel=2\nOwner=A\n",
    );
    let map = sections(
        b"[ai]\nbuildpower=Next,PLANT\nBuildTech=\n[plant]\nPower=175\n\
          [NEXT]\nTechLevel=2\nOwner=B\n[BuildingTypes]\n6=SITE\n",
    );
    let merged = apply_map_rules_overlay(base, &map);
    let ids: Vec<_> = merged["BuildingTypes"]
        .iter()
        .map(|(_, id)| id.as_str())
        .collect();
    assert_eq!(ids, ["YARD", "SITE", "Plant", "LAB", "Next"]);
    assert_eq!(section_field(Some(&merged), "AI", "BuildTech"), Some("LAB"));
    let art = sections(b"[PLANTART]\nFoundation=3x2\n");
    let rules = Rules::new(&merge_art_foundations(merged, &art, |_, _| None));
    let plant = rules.get("PLANT").unwrap();
    assert_eq!(
        (plant.kind, plant.power, plant.foundation),
        (KIND_BASE, 175, Some((3, 2)))
    );
    assert_eq!(rules.get("NEXT").unwrap().tech_level, 2);
    assert!(rules.get("Unused").is_none());
}

#[test]
fn gate_references_bind_building_rules_and_art_without_promoting_other_overlays() {
    let sections = |b: &[u8]| ini_to_sections(&Ini::parse(b).unwrap());
    let base = sections(
        b"[BuildingTypes]\n7=YARD\n[OverlayTypes]\n1=ROCK\n206=BORDER\n\
          [General]\nGDIGateOne=BORDER\nGDIGateTwo=MISSING\n\
          [AI]\nEWGates=MISSING,BORDER\n\
          [ROCK]\nStrength=50\n[BORDER]\nStrength=100\nArmor=wood\n\
          Insignificant=yes\nGate=yes\nImage=ARCH\n",
    );
    let art = sections(b"[ARCH]\nFoundation=3x1\n");
    let merged = apply_map_rules_overlay(base.clone(), &Sections::new());
    assert_eq!(merged["OverlayTypes"], base["OverlayTypes"]);
    assert_eq!(merged["BuildingTypes"][1], ("8".into(), "BORDER".into()));
    assert_eq!(merged["BuildingTypes"].len(), 2);
    let loaded = merge_art_foundations(merged, &art, |_, _| None);
    let rules = Rules::new(&loaded);
    let gate = rules.get("border").unwrap();
    assert_eq!(
        (gate.kind, gate.strength, gate.tech_level),
        (KIND_BASE, 100, -1)
    );
    assert_eq!(gate.armor, "wood");
    assert_eq!(gate.foundation, Some((3, 1)));
    assert!(gate.insignificant);
    assert!(rules.get("ROCK").is_none());
    assert!(rules.get("MISSING").is_none());
}

#[test]
fn gate_references_keep_prior_types_and_explicit_slots_across_map_overrides() {
    let sections = |b: &[u8]| ini_to_sections(&Ini::parse(b).unwrap());
    let base = sections(
        b"[buildingtypes]\n2=OLD\n[General]\nNodGateTwo=D\nGDIGateOne=C\n\
          GDIGateTwo=OLD\nNodGateOne=none\n[AI]\nEWGates=B,a\nNSGates=A, <none>,old\n\
          [A]\nStrength=10\n[B]\nStrength=20\n[C]\nStrength=30\n[D]\nStrength=40\n",
    );
    let map = sections(
        b"[BuildingTypes]\n11=SITE\n[general]\nGDIGateOne=NONE\nGDIGateTwo= \n\
          NodGateOne=F\n[ai]\nNSGates=E, e, NONE\nEWGates=\n\
          [a]\nStrength=111\n[e]\nStrength=222\n[F]\nStrength=333\nTechLevel=4\n",
    );
    let merged = apply_map_rules_overlay(base, &map);
    let list: Vec<_> = merged["buildingtypes"]
        .iter()
        .map(|(key, id)| (key.as_str(), id.as_str()))
        .collect();
    assert_eq!(
        list,
        [
            ("2", "OLD"),
            ("11", "SITE"),
            ("12", "A"),
            ("13", "B"),
            ("14", "C"),
            ("15", "D"),
            ("16", "E"),
            ("17", "F"),
        ]
    );
    assert_eq!(
        section_field(Some(&merged), "General", "GDIGateOne"),
        Some("NONE")
    );
    assert_eq!(
        section_field(Some(&merged), "General", "GDIGateTwo"),
        Some("OLD")
    );
    assert_eq!(section_field(Some(&merged), "AI", "EWGates"), Some("B,a"));
    let rules = Rules::new(&merged);
    assert_eq!(rules.get("A").unwrap().strength, 111);
    assert_eq!(rules.get("E").unwrap().strength, 222);
    assert_eq!(rules.get("F").unwrap().tech_level, 4);
}

#[test]
fn gate_references_respect_map_significance_when_checking_the_last_building() {
    let sections = |b: &[u8]| ini_to_sections(&Ini::parse(b).unwrap());
    let base = sections(
        b"[General]\nNodGateTwo=FENCE\n[InfantryTypes]\n0=SCOUT\n[SCOUT]\nStrength=50\n\
          [FENCE]\nStrength=100\nInsignificant=yes\n",
    );
    let scenario = sections(
        b"[Basic]\nPlayer=West\n[Houses]\n0=West\n1=East\n[West]\nCountry=Home\n\
          [East]\nCountry=Away\n[Tags]\nt=0,Clear,empty\n\
          [Triggers]\nempty=West,<none>,Clear,0,1,1,1,0\n[Events]\nempty=1,11,0,1\n\
          [Actions]\nempty=1,11,0,CLEAR,0,0,0,0,A\n",
    );
    for (map, cleared) in [
        (Sections::new(), true),
        (sections(b"[Fence]\nInsignificant=no\n"), false),
    ] {
        let request = serde_json::json!({
            "op": "start", "profileId": "ra2", "campaign": true,
            "width": 12, "height": 10, "blocked": [],
            "scenario": scenario, "rules": apply_map_rules_overlay(base.clone(), &map),
            "types": {"1": "SCOUT", "2": "FENCE"}, "owners": {"1": "West", "2": "East"},
            "units": [
                unit_dto(1, 0, KIND_INFANTRY, 1, 1),
                unit_dto(2, 1, KIND_BASE, 8, 6)
            ]
        });
        let mut session = BattleSession::new();
        let start = session.handle(&serde_json::to_vec(&request).unwrap());
        assert!(matches!(start, BattleResponse::State { .. }), "{start:?}");
        let BattleResponse::State {
            mission: Some(mission),
            units,
            ..
        } = session.handle(br#"{"op":"step","ticks":2}"#)
        else {
            panic!("expected campaign status");
        };
        assert!(units.iter().any(|unit| unit.id == 2 && unit.hp == 100));
        assert_eq!(mission.texts.iter().any(|text| text == "CLEAR"), cleared);
    }
}

#[test]
fn gate_references_do_not_infer_types_from_gate_flags_or_duplicate_listed_names() {
    let raw = b"[BuildingTypes]\n3=POST\n9=DUMMY\n[General]\nGDIGateOne=dummy\n\
                NodGateOne=Dummy\n[AI]\nNSGates=DUMMY\nEWGates=DUMMY\n\
                [DUMMY]\nStrength=5\n[POST]\nStrength=45\n[UNBOUND]\nGate=yes\n";
    let base = ini_to_sections(&Ini::parse(raw).unwrap());
    let merged = apply_map_rules_overlay(base.clone(), &Sections::new());
    assert_eq!(merged["BuildingTypes"], base["BuildingTypes"]);
    assert!(
        !apply_map_rules_overlay(Sections::new(), &Sections::new()).contains_key("BuildingTypes")
    );
}

#[test]
fn airport_slots_resolve_image_offsets_and_aircraft_use_the_authored_flight_rules() {
    let mut rules = Sections::new();
    rules.insert(
        "General".into(),
        vec![
            ("FlightLevel".into(), "1500".into()),
            ("ReloadRate".into(), "0.3".into()),
        ],
    );
    rules.insert("BuildingTypes".into(), vec![("0".into(), "AIRPORT".into())]);
    rules.insert("AircraftTypes".into(), vec![("0".into(), "PLANE".into())]);
    rules.insert(
        "PLANE".into(),
        vec![
            ("ROT".into(), "3".into()),
            ("Ammo".into(), "1".into()),
            ("AirportBound".into(), "yes".into()),
        ],
    );
    rules.insert(
        "AIRPORT".into(),
        vec![
            ("Image".into(), "PAD".into()),
            ("Foundation".into(), "3x2".into()),
            ("Helipad".into(), "yes".into()),
            ("NumberOfDocks".into(), "2".into()),
            ("DockingOffset1".into(), "48, 96, 2".into()),
        ],
    );
    let mut art = Sections::new();
    art.insert(
        "PAD".into(),
        vec![
            ("DockingOffset0".into(), "0,-128,0".into()),
            ("DockingOffset1".into(), "0,128,0".into()),
        ],
    );
    let sections = merge_art_foundations(rules, &art, |_, _| None);
    let rules = rera21_match::rules::Rules::new(&sections);
    let slots = &rules
        .abilities(rules.get("AIRPORT").unwrap().index)
        .unwrap()
        .docking_offsets;
    assert_eq!(slots.len(), 2);
    let first = slots[0].unwrap();
    let second = slots[1].unwrap();
    assert_eq!((first.x, first.y, first.z), (0, -128, 0));
    assert_eq!((second.x, second.y, second.z), (48, 96, 2));
    let plane = rules.get("PLANE").unwrap();
    let profile = rules.abilities(plane.index).unwrap();
    assert_eq!(rules.flight_level_of(plane), 1500);
    assert!(profile.airport_bound);
    assert_eq!(
        (profile.aircraft_turn_step32, profile.aircraft_reload_ticks),
        (135, 270)
    );
    assert_eq!((profile.initial_ammo, profile.ammo), (1, 1));
}

#[test]
fn deployment_timing_uses_only_the_effective_landing_animation() {
    let mut rules = Sections::new();
    for (id, flag) in [("PLANE", "no"), ("COPTER", "yes")] {
        rules.insert(
            id.into(),
            vec![
                ("DeployToLand".into(), flag.into()),
                ("DeployingAnim".into(), "Old".into()),
                ("DeployingAnim".into(), "Current".into()),
            ],
        );
    }
    merge_deployment_timing(&mut rules, |name| (name == "Current").then_some((11, 9)));
    let merged = Ini::from_sections(&rules);
    assert_eq!(merged.get("COPTER", "DeployFrames"), Some("11"));
    assert_eq!(merged.get("COPTER", "DeployFrameTicks"), Some("9"));
    assert_eq!(merged.get("PLANE", "DeployFrames"), None);
}

#[test]
fn infantry_deploy_timing_follows_body_sequence_and_survives_start_serialization() {
    let mut rules = Sections::new();
    rules.insert("InfantryTypes".into(), vec![("0".into(), "SENTRY".into())]);
    rules.insert(
        "SENTRY".into(),
        vec![
            ("Primary".into(), "P".into()),
            ("Secondary".into(), "S".into()),
            ("Deployer".into(), "yes".into()),
            ("DeployFire".into(), "yes".into()),
            ("Image".into(), "Uniform".into()),
        ],
    );
    for id in ["P", "S"] {
        rules.insert(
            id.into(),
            vec![
                ("Damage".into(), "15".into()),
                ("Range".into(), "5".into()),
                ("ROF".into(), "30".into()),
            ],
        );
    }
    let mut art = Sections::new();
    art.insert("UNIFORM".into(), vec![("Image".into(), "Body.shp".into())]);
    art.insert(
        "BODY".into(),
        vec![
            ("Sequence".into(), "Actions".into()),
            ("FireUp".into(), "2".into()),
        ],
    );
    art.insert(
        "ACTIONS".into(),
        vec![
            ("Die1".into(), "112,8,0".into()),
            ("Die2".into(), "120,6,0".into()),
            ("WetDie2".into(), "126,10,0".into()),
            ("Deploy".into(), "300,15,0".into()),
            ("Undeploy".into(), "276,2,2".into()),
            ("DeployedFire".into(), "315,6,6".into()),
        ],
    );
    let original = rules["SENTRY"].clone();
    let infantry_deploy_timing = merge_weapon_mounts(&mut rules, &art);
    let mut expected = original;
    expected.push(("FireUp".into(), "2".into()));
    assert_eq!(rules["SENTRY"], expected);
    let req = StartRequest {
        infantry_deploy_timing,
        rules: Some(rules),
        ..StartRequest::default()
    };
    let req: StartRequest = serde_json::from_slice(&serde_json::to_vec(&req).unwrap()).unwrap();
    assert_eq!(req.infantry_deploy_timing["SENTRY"].death, [8, 6, 8, 10]);
    let mut data = rera21_match::rules::Rules::new(req.rules.as_ref().unwrap());
    data.bind_infantry_deploy_timing(&req.infantry_deploy_timing);
    let sentry = data.get("SENTRY").unwrap();
    let timing = sentry.infantry_deploy.unwrap();
    assert_eq!(
        (timing.deploy_frames, timing.pack_frames, timing.fire_frames),
        (15, 2, 6)
    );
    assert_eq!(
        sentry
            .secondary
            .as_ref()
            .unwrap()
            .ballistics
            .infantry_discharge[0],
        2
    );
}

#[test]
fn ground_fire_resolves_the_action_before_reading_its_release_stage() {
    let mut rules = Sections::new();
    rules.insert("InfantryTypes".into(), vec![("0".into(), "GUARD".into())]);
    rules.insert(
        "GUARD".into(),
        vec![
            ("Primary".into(), "P".into()),
            ("Secondary".into(), "S".into()),
            ("EliteSecondary".into(), "E".into()),
            ("Image".into(), "BODY".into()),
        ],
    );
    for id in ["P", "S", "E"] {
        rules.insert(
            id.into(),
            vec![("Damage".into(), "20".into()), ("ROF".into(), "30".into())],
        );
    }
    let mut art = Sections::new();
    art.insert(
        "BODY".into(),
        vec![
            ("Sequence".into(), "Actions".into()),
            ("FireUp".into(), "6".into()),
            ("FireProne".into(), "3".into()),
            ("SecondaryFire".into(), "7".into()),
            ("Crawls".into(), "no".into()),
        ],
    );
    art.insert(
        "Actions".into(),
        vec![
            ("FireUp".into(), "116,10,10".into()),
            ("SecondaryFire".into(), "196,10,10".into()),
            ("SecondaryProne".into(), "276,5,5".into()),
        ],
    );
    let resolve = |mut sections: Sections, art: &Sections| {
        merge_weapon_mounts(&mut sections, art);
        let data = rera21_match::rules::Rules::new(&sections);
        let unit = data.get("GUARD").unwrap();
        assert!(!data.abilities(unit.index).unwrap().crawls);
        let elite = data
            .abilities(unit.index)
            .unwrap()
            .elite_secondary_weapon
            .as_ref()
            .unwrap();
        let primary = unit.primary.as_ref().unwrap().ballistics.infantry_discharge;
        let secondary = unit
            .secondary
            .as_ref()
            .unwrap()
            .ballistics
            .infantry_discharge;
        assert_eq!(secondary, elite.ballistics.infantry_discharge);
        (primary, secondary)
    };
    assert_eq!(resolve(rules.clone(), &art), ([6, 3], [7, 0]));
    rules
        .get_mut("GUARD")
        .unwrap()
        .push(("secondaryfire".into(), "2".into()));
    assert_eq!(resolve(rules.clone(), &art), ([6, 3], [2, 0]));
    art.get_mut("Actions").unwrap().truncate(1);
    assert_eq!(resolve(rules, &art), ([6, 3], [6, 3]));
}

#[test]
fn flight_infantry_use_body_fire_up_unless_overridden() {
    let mut rules = Sections::new();
    rules.insert("InfantryTypes".into(), vec![("0".into(), "TROOPER".into())]);
    rules.insert(
        "TROOPER".into(),
        vec![
            ("Locomotor".into(), "Jumpjet".into()),
            ("Image".into(), "Suit".into()),
        ],
    );
    let mut art = Sections::new();
    art.insert(
        "SUIT".into(),
        vec![
            ("Image".into(), "body.shp".into()),
            ("FireUp".into(), "5".into()),
        ],
    );
    art.insert(
        "BODY".into(),
        vec![
            ("Sequence".into(), "Moves".into()),
            ("FireUp".into(), "2".into()),
        ],
    );
    art.insert(
        "MOVES".into(),
        vec![
            ("FireUp".into(), "35,4,4".into()),
            ("FireFly".into(), "80,7,7".into()),
            ("Hover".into(), "160,5,5".into()),
        ],
    );
    let timing = |mut sections: Sections, art: &Sections| {
        merge_weapon_mounts(&mut sections, art);
        let rules = rera21_match::rules::Rules::new(&sections);
        let jet = rules.get("TROOPER").unwrap().jumpjet.unwrap();
        (jet.ground_fire_up, jet.fire_frames, jet.hover_frames)
    };
    assert_eq!(timing(rules.clone(), &art), (2, 7, 5));
    let mut overridden = rules.clone();
    overridden.get_mut("TROOPER").unwrap().extend([
        ("fireup".into(), "0".into()),
        ("hoverframes".into(), "9".into()),
    ]);
    assert_eq!(timing(overridden, &art), (0, 7, 9));
    let mut disabled = rules.clone();
    disabled
        .get_mut("TROOPER")
        .unwrap()
        .push(("HoverFrames".into(), "0".into()));
    assert_eq!(timing(disabled, &art), (2, 7, 0));
    art.get_mut("BODY").unwrap().pop();
    assert_eq!(timing(rules.clone(), &art), (0, 7, 5));
    art.get_mut("MOVES").unwrap().pop();
    assert_eq!(timing(rules.clone(), &art), (0, 7, 0));
    art.remove("MOVES");
    assert_eq!(timing(rules, &art), (0, 0, 0));
}

#[test]
fn wall_art_contributes_overlay_and_respects_scenario_damage_levels() {
    let mut rules = Sections::new();
    rules.insert("BuildingTypes".into(), vec![("0".into(), "FENCE".into())]);
    rules.insert(
        "FENCE".into(),
        vec![
            ("Image".into(), "FENCEART".into()),
            ("Foundation".into(), "1x1".into()),
            ("DamageLevels".into(), "2".into()),
        ],
    );
    let mut art = Sections::new();
    art.insert(
        "FENCEART".into(),
        vec![
            ("ToOverlay".into(), "WOOD".into()),
            ("DamageLevels".into(), "3".into()),
        ],
    );
    let merged = merge_art_foundations(rules, &art, |_, _| None);
    let entries = &merged["FENCE"];
    assert!(entries.iter().any(|(k, v)| k == "ToOverlay" && v == "WOOD"));
    let levels: Vec<_> = entries
        .iter()
        .filter(|(k, _)| k == "DamageLevels")
        .map(|(_, v)| v.as_str())
        .collect();
    assert_eq!(levels, ["2"]);
}

#[test]
fn numbered_weapon_sockets_reach_the_rules_for_every_slot() {
    let mut rules = Sections::new();
    rules.insert("VehicleTypes".into(), vec![("0".into(), "RIG".into())]);
    rules.insert("RIG".into(), vec![("Weapon3FLH".into(), "1,2,3".into())]);
    let mut art = Sections::new();
    art.insert(
        "RIG".into(),
        vec![
            ("Weapon3FLH".into(), "9,9,9".into()),
            ("Weapon17FLH".into(), "64,48,180".into()),
            ("EliteWeapon2FLH".into(), "8,0,5".into()),
            ("WeaponFLH".into(), "7,7,7".into()),
            ("Weapon4Speed".into(), "5".into()),
        ],
    );
    merge_weapon_mounts(&mut rules, &art);
    let value = |key: &str| {
        rules["RIG"]
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(value("Weapon3FLH"), Some("1,2,3"), "a map override wins");
    assert_eq!(value("Weapon17FLH"), Some("64,48,180"));
    assert_eq!(value("EliteWeapon2FLH"), Some("8,0,5"));
    assert!(value("WeaponFLH").is_none() && value("Weapon4Speed").is_none());
}

#[test]
fn fire_ports_keep_indices_and_delay_from_the_resolved_building_image() {
    let mut rules = Sections::new();
    rules.insert("BuildingTypes".into(), vec![("0".into(), "POST".into())]);
    rules.insert(
        "POST".into(),
        vec![
            ("Image".into(), "SHELTER".into()),
            ("Foundation".into(), "1x1".into()),
            ("CanBeOccupied".into(), "yes".into()),
            ("MaxNumberOccupants".into(), "3".into()),
            ("MuzzleFlash0".into(), "7,4".into()),
        ],
    );
    let mut art = Sections::new();
    art.insert(
        "SHELTER".into(),
        vec![
            ("MuzzleFlash0".into(), "1,1".into()),
            ("MuzzleFlash2".into(), "-8, 20".into()),
            ("IsAnimDelayedFire".into(), "yes".into()),
            ("DelayedFireDelay".into(), "17".into()),
        ],
    );
    let merged = merge_art_foundations(rules, &art, |_, _| None);
    let rules = rera21_match::rules::Rules::new(&merged);
    let post = rules.get("POST").unwrap();
    assert_eq!(post.quarters.delayed_fire, 17);
    let profile = rules.abilities(post.index).unwrap();
    assert_eq!(
        &*profile.passenger_ports,
        &[[7, 4, 0], [0, 0, 0], [-8, 20, 0]]
    );
}

#[test]
fn prism_art_fire_delay_honors_image_and_scenario_overrides() {
    let mut rules = Sections::new();
    rules.insert("General".into(), vec![("PrismType".into(), "TOWER".into())]);
    rules.insert("BuildingTypes".into(), vec![("0".into(), "TOWER".into())]);
    rules.insert(
        "TOWER".into(),
        vec![
            ("Image".into(), "LENS".into()),
            ("Foundation".into(), "1x1".into()),
        ],
    );
    let mut art = Sections::new();
    art.insert(
        "LENS".into(),
        vec![
            ("IsAnimDelayedFire".into(), "yes".into()),
            ("DelayedFireDelay".into(), "28".into()),
        ],
    );
    let delay = |rules| {
        let sections = merge_art_foundations(rules, &art, |_, _| None);
        rera21_match::rules::Rules::new(&sections)
            .general
            .prism
            .fire_up
    };
    assert_eq!(delay(rules.clone()), 28);
    rules
        .get_mut("TOWER")
        .unwrap()
        .push(("DelayedFireDelay".into(), "7".into()));
    assert_eq!(delay(rules), 7);
}

#[test]
fn construction_uses_the_resolved_image_even_with_a_map_foundation() {
    let mut rules = Sections::new();
    rules.insert("BuildingTypes".into(), vec![("0".into(), "SITE".into())]);
    rules.insert(
        "SITE".into(),
        vec![
            ("Foundation".into(), "2x3".into()),
            ("Gate".into(), "yes".into()),
            ("Image".into(), "FACADE".into()),
        ],
    );
    let mut art = Sections::new();
    art.insert("FACADE".into(), vec![("Buildup".into(), "GATEUP".into())]);
    let unresolved = merge_art_foundations(rules.clone(), &art, |_, _| None);
    assert_eq!(
        section_field(Some(&unresolved), "SITE", "BuildupFrames"),
        None
    );
    let bound = merge_art_foundations(rules, &art, |id, gate| {
        assert!(id.eq_ignore_ascii_case("FACADE"));
        assert!(gate);
        Some(14)
    });
    assert_eq!(
        section_field(Some(&bound), "SITE", "BuildupFrames"),
        Some("14")
    );
    assert_eq!(
        section_field(Some(&bound), "SITE", "Foundation"),
        Some("2x3")
    );
    assert_eq!(section_field(Some(&bound), "SITE", "Height"), Some("2"));
}

#[test]
fn art_foundation_fills_missing_building_foundation() {
    let mut rules = Sections::new();
    rules.insert("BuildingTypes".into(), vec![("0".into(), "GACNST".into())]);
    rules.insert("GACNST".into(), vec![("Image".into(), "GACNST".into())]);
    let mut art = Sections::new();
    art.insert("GACNST".into(), vec![("Foundation".into(), "4x4".into())]);
    let out = merge_art_foundations(rules, &art, |_, _| None);
    assert!(valid_foundation_from_entries(
        out.get("GACNST").map(Vec::as_slice).unwrap_or(&[])
    ));
}

#[test]
fn deploy_pad_size_follows_the_building() {
    assert_eq!(deploy_pad_size("GAWEAP"), (5, 3));
    assert_eq!(deploy_pad_size("GACNST"), (4, 4));
}

#[test]
fn unknown_factions_open_as_the_first_one() {
    assert_eq!(
        [0, 1, 2, 9].map(faction_mcv),
        ["AMCV", "SMCV", "PCV", "AMCV"]
    );
}

#[test]
fn starting_credits_follow_setup_only_outside_campaign() {
    assert_eq!(resolve_starting_credits(false, 10_000), Some(10_000));
    assert_eq!(resolve_starting_credits(false, 5_000), Some(5_000));
    assert_eq!(resolve_starting_credits(false, 0), Some(0));
    assert_eq!(resolve_starting_credits(false, 100_000), Some(100_000));
    assert_eq!(resolve_starting_credits(true, 10_000), None);
    assert_eq!(resolve_starting_credits(true, 50_000), None);
    // Default StartRequest leaves credits unset until resolve runs.
    let mut req = StartRequest::default();
    assert!(req.starting_credits.is_none());
    req.starting_credits = resolve_starting_credits(false, 15_000);
    assert_eq!(req.starting_credits, Some(15_000));
    req.starting_credits = resolve_starting_credits(true, 15_000);
    assert!(req.starting_credits.is_none());
}

#[test]
fn short_game_follows_flag0_only_outside_campaign() {
    let on = [true, false, false, false, false];
    let off = [false, true, true, true, true];
    assert!(resolve_short_game(false, on));
    assert!(!resolve_short_game(false, off));
    assert!(!resolve_short_game(true, on));
    assert!(!resolve_short_game(true, [true; 5]));
    // Shared load path: resolve_short_game(cfg.campaign, cfg.setup.flags).
    let mut req = StartRequest::default();
    assert!(!req.short_game);
    req.short_game = resolve_short_game(false, on);
    assert!(req.short_game);
    req.short_game = resolve_short_game(false, off);
    assert!(!req.short_game);
    req.short_game = resolve_short_game(true, on);
    assert!(!req.short_game);
}

#[test]
fn mission_house_resolves_country_and_profile_before_start() {
    let rules = ini_to_sections(&Ini::parse(b"[Red]\nSide=Nod\n[Blue]\nSide=GDI\n").unwrap());
    let map = Ini::parse(b"[Basic]\nPlayer=Home\n[Home]\nCountry=Red\n").unwrap();
    assert_eq!(campaign_faction(&map, &rules, "ra2"), Some(1));
    let direct = Ini::parse(b"[Basic]\nPlayer=Blue\n").unwrap();
    assert_eq!(campaign_faction(&direct, &rules, "yuri"), Some(0));
    let custom = Ini::parse(b"[Basic]\nPlayer=Red\n[RED]\nSide=thirdside\n").unwrap();
    assert_eq!(campaign_faction(&custom, &rules, "yuri"), Some(2));
    assert_eq!(campaign_faction(&custom, &rules, "ra2"), None);
    assert_eq!(campaign_faction(&Ini::default(), &rules, "yuri"), None);
}

#[test]
fn country_maps_to_faction_and_player_setup() {
    assert_eq!(faction_for_country(0), 0);
    assert_eq!(faction_for_country(3), 0);
    assert_eq!(faction_for_country(8), 0);
    assert_eq!(faction_for_country(4), 1);
    assert_eq!(faction_for_country(7), 1);
    assert_eq!(faction_for_country(9), 2);
    assert_eq!(concrete_country(9), 9);
    assert_eq!(concrete_country(RANDOM_COUNTRY), 0);
    let mut setup = Setup::default();
    setup.rows[0].country = 4;
    assert_eq!(player_faction_from_setup(&setup), 1);
    setup.rows[0].country = 9;
    assert_eq!(player_faction_from_setup(&setup), 2);
    setup.rows[0].country = RANDOM_COUNTRY;
    assert_eq!(player_faction_from_setup(&setup), 0);
}

#[test]
fn resolved_skirmish_setup_fills_random_from_match_seed() {
    let mut cfg = Config {
        manage_mods: false,
        mod_id: None,
        roots: vec![],
        profile: "yuri".into(),
        map: "seeded.map".into(),
        campaign: false,
        difficulty: Default::default(),
        mission_globals: 0,
        faction_pinned: false,
        campaign_speed: crate::config::DEFAULT_CAMPAIGN_SPEED,
        faction: 0,
        speed: 6,
        direct: false,
        offscreen: false,
        frames: None,
        snapshot: None,
        script: None,
        setup: Setup::default(),
    };
    cfg.setup.seed = Some(12345);
    cfg.setup.rows[0].country = 0;
    cfg.setup.rows[1].country = RANDOM_COUNTRY;
    cfg.setup.rows[1].cpu = 2;
    let a = resolved_skirmish_setup(&cfg);
    let b = resolved_skirmish_setup(&cfg);
    assert_eq!(a.rows[1].country, b.rows[1].country);
    assert_ne!(a.rows[1].country, RANDOM_COUNTRY);
    assert!(a.rows[1].country < 10);
    assert_eq!(a.rows[0].country, 0);
    let mut req = StartRequest::default();
    bind_skirmish_seats(&mut req, &a).unwrap();
    assert_eq!(req.player_country.as_deref(), Some("Americans"));
    assert_eq!(
        req.skirmish_countries[1].1,
        crate::menu::loading::COUNTRY_KEYS[a.rows[1].country as usize]
    );
}

#[test]
fn opening_escort_dto_carries_full_baseline_hp_before_match_scaling() {
    let mut units = Vec::new();
    let mut types = BTreeMap::new();
    let mut next = 1;
    for (kind, type_id) in [(KIND_TANK, "MTNK"), (KIND_INFANTRY, "E1")] {
        let escort = opening::PlacedEscort {
            unit: opening::EscortUnit {
                type_id: type_id.into(),
                kind,
            },
            x: 2,
            y: 3,
        };
        register_escort(&mut units, &mut types, &mut next, 0, &escort);
    }
    assert_eq!(units[0].hp, 240);
    assert_eq!(units[1].hp, 100);
    assert_eq!(types["1"], "MTNK");
    assert_eq!(types["2"], "E1");
}

#[test]
fn opening_budget_replaces_fixed_three_tank_seven_infantry() {
    // Desktop escorts come from match opening cost × UnitCount, not a fixed mix.
    let mut sections = Sections::new();
    sections.insert(
        "Countries".into(),
        vec![
            ("0".into(), "Americans".into()),
            ("1".into(), "Russians".into()),
        ],
    );
    sections.insert(
        "Americans".into(),
        vec![
            ("Multiplay".into(), "yes".into()),
            ("Side".into(), "GDI".into()),
        ],
    );
    sections.insert(
        "Russians".into(),
        vec![
            ("Multiplay".into(), "yes".into()),
            ("Side".into(), "Nod".into()),
        ],
    );
    sections.insert(
        "InfantryTypes".into(),
        vec![("0".into(), "E1".into()), ("1".into(), "E2".into())],
    );
    sections.insert(
        "VehicleTypes".into(),
        vec![
            ("0".into(), "MTNK".into()),
            ("1".into(), "HTNK".into()),
            ("2".into(), "AMCV".into()),
        ],
    );
    sections.insert(
        "General".into(),
        vec![("BaseUnit".into(), "AMCV,SMCV,PCV".into())],
    );
    for (id, cost, owner) in [
        ("E1", "200", "Americans"),
        ("E2", "200", "Russians"),
        ("MTNK", "700", "Americans"),
        ("HTNK", "900", "Russians"),
        ("AMCV", "3000", "Americans"),
    ] {
        sections.insert(
            id.into(),
            vec![
                ("Cost".into(), cost.into()),
                ("TechLevel".into(), "1".into()),
                ("Owner".into(), owner.into()),
                ("Strength".into(), "100".into()),
            ],
        );
    }
    let mut setup = Setup {
        unit_count: 10,
        ..Setup::default()
    };
    setup.rows[0].country = 0;
    setup.rows[0].start = 1;
    setup.rows[1].cpu = 2;
    setup.rows[1].country = 4;
    setup.rows[1].team = 2;
    setup.rows[1].start = 2;
    let active = vec![(0, setup.rows[0]), (1, setup.rows[1])];
    let origins = [(10, 10), (30, 30)];
    let mut occupied = HashSet::new();
    occupied.insert(cell_key(10, 10));
    occupied.insert(cell_key(30, 30));
    let rules = Rules::new(&sections);
    let mut plan = opening::plan_opening(&rules, &setup, "yuri", "map", &active).unwrap();
    let placed = opening::place_escorts(&mut plan, &rules, &active, &origins, 80, 11, |x, y| {
        occupied.insert(cell_key(x, y))
    })
    .expect("budget escorts");
    assert!(plan.stock_economy);
    assert!(setup.unit_count > 0);
    for seat in &placed {
        let tanks = seat.iter().filter(|p| p.unit.kind == KIND_TANK).count();
        let infantry = seat.iter().filter(|p| p.unit.kind == KIND_INFANTRY).count();
        assert!(
            !(tanks == 3 && infantry == 7),
            "fixed 3/7 mix must not return from opening budget"
        );
        assert!(seat.iter().all(|p| p.unit.type_id != "AMCV"));
    }
    // UnitCount 0 → MCV only (no escorts).
    setup.unit_count = 0;
    let mut occupied0 = HashSet::new();
    occupied0.insert(cell_key(10, 10));
    occupied0.insert(cell_key(30, 30));
    let rules = Rules::new(&sections);
    let mut plan =
        opening::plan_opening(&rules, &setup, "yuri", "map", &active).expect("zero escorts");
    let placed0 = opening::place_escorts(&mut plan, &rules, &active, &origins, 80, 11, |x, y| {
        occupied0.insert(cell_key(x, y))
    })
    .expect("zero escorts");
    assert!(placed0.iter().all(|s| s.is_empty()));
}

#[test]
fn active_seats_require_cpu_and_keep_every_enabled_row() {
    let mut setup = Setup::default();
    for seat in &mut setup.rows {
        seat.cpu = 0;
    }
    assert!(
        active_skirmish_seats(&setup)
            .unwrap_err()
            .contains("at least one computer")
    );

    setup.rows[1].cpu = 1;
    setup.rows[3].cpu = 2;
    setup.rows[3].country = 9;
    setup.rows[3].start = 4;
    setup.rows[3].team = 2;
    let seats = active_skirmish_seats(&setup).expect("cpus");
    assert_eq!(seats.len(), 3);
    assert_eq!(seats[0].0, 0);
    assert_eq!(seats[1].0, 1);
    assert_eq!(seats[2].0, 3);
    assert_eq!(seats[2].1.country, 9);
    assert_eq!(seats[2].1.team, 2);
}

#[test]
fn empty_seat_skips_side_one_and_maps_extra_cpu_to_side_four() {
    let mut setup = Setup::default();
    setup.rows[0].country = 1;
    setup.rows[1].cpu = 0; // close first computer row
    setup.rows[2].cpu = 1;
    setup.rows[2].country = 4;
    setup.rows[2].team = 0;
    let seats = active_skirmish_seats(&setup).expect("skip empty");
    assert_eq!(seats.len(), 2);
    assert_eq!(seats[0].0, 0);
    assert_eq!(seats[1].0, 2);
    assert_eq!(Setup::side_for_row(seats[0].0), 0);
    assert_eq!(Setup::side_for_row(seats[1].0), 4);

    let mut req = StartRequest::default();
    bind_skirmish_seats(&mut req, &setup).expect("seats");
    assert_eq!(
        req.skirmish_countries,
        [(0, String::from("French")), (4, String::from("Russians"))]
    );
    let list = req.skirmish_seats;
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].side, 0);
    assert_eq!(list[0].cpu, 0);
    assert_eq!(list[1].side, 4);
    assert_eq!(list[1].cpu, 1);
    assert_eq!(list[1].team, 0);
}

#[test]
fn same_team_only_setup_is_rejected_with_clear_message() {
    let mut setup = Setup::default();
    setup.rows[0].team = 1;
    setup.rows[1].cpu = 2;
    setup.rows[1].team = 1;
    let err = active_skirmish_seats(&setup).unwrap_err();
    assert!(err.contains("hostile opponent"), "{err}");
    assert!(err.contains("team"), "{err}");

    // Ally computers plus one independent enemy remain legal.
    setup.rows[2].cpu = 1;
    setup.rows[2].team = 0;
    let seats = active_skirmish_seats(&setup).expect("has enemy");
    assert_eq!(seats.len(), 3);
    let mut req = StartRequest::default();
    bind_skirmish_seats(&mut req, &setup).expect("list");
    let list = req.skirmish_seats;
    assert_eq!(list[0].team, 1);
    assert_eq!(list[1].side, 1);
    assert_eq!(list[1].team, 1);
    assert_eq!(list[2].side, 4);
    assert_eq!(list[2].team, 0);
    assert!(setup.allied_to_player(1));
    assert!(!setup.allied_to_player(4));
}

#[test]
fn skirmish_seat_list_distinguishes_cpu_and_preserves_raw_sides() {
    let mut setup = Setup::default();
    setup.rows[1].cpu = 3;
    setup.rows[1].team = 0;
    setup.rows[4].cpu = 1;
    setup.rows[4].team = 2;
    let mut req = StartRequest::default();
    bind_skirmish_seats(&mut req, &setup).expect("multi");
    let list = req.skirmish_seats;
    assert_eq!(list.len(), 3);
    assert_eq!(list[0].side, 0);
    assert_eq!(list[0].team, 0);
    assert_eq!(list[0].cpu, 0);
    assert_eq!(list[1].side, 1);
    assert_eq!(list[1].team, 0);
    assert_eq!(list[1].cpu, 3);
    assert_eq!(list[2].side, 6); // row 4 → side 6
    assert_eq!(list[2].team, 2);
    assert_eq!(list[2].cpu, 1);
}

#[test]
fn start_origins_honour_fixed_slots_dedup_and_random_fill() {
    let mut map = empty_map();
    for id in 0..4u32 {
        map.waypoints.insert(id, ((id as i32) * 10, 1));
    }
    let seats = [
        (
            0,
            Seat {
                start: 1,
                ..Seat::default()
            },
        ),
        (
            1,
            Seat {
                cpu: 1,
                start: 0,
                ..Seat::default()
            },
        ),
        (
            2,
            Seat {
                cpu: 1,
                start: 3,
                ..Seat::default()
            },
        ),
    ];
    let origins = assign_start_origins(&map, &seats).expect("origins");
    assert_eq!(origins[0], (0, 1)); // start 1 → wp0
    assert_eq!(origins[2], (20, 1)); // start 3 → wp2
    // Random seat takes the lowest free waypoint (wp1).
    assert_eq!(origins[1], (10, 1));

    let dup = [
        (
            0,
            Seat {
                start: 2,
                ..Seat::default()
            },
        ),
        (
            1,
            Seat {
                cpu: 1,
                start: 2,
                ..Seat::default()
            },
        ),
    ];
    let err = assign_start_origins(&map, &dup).unwrap_err();
    assert!(err.contains("already taken"), "{err}");

    let missing = [
        (
            0,
            Seat {
                start: 8,
                ..Seat::default()
            },
        ),
        (
            1,
            Seat {
                cpu: 1,
                start: 0,
                ..Seat::default()
            },
        ),
    ];
    let err = assign_start_origins(&map, &missing).unwrap_err();
    assert!(err.contains("missing waypoint"), "{err}");

    let crowded = [
        (
            0,
            Seat {
                start: 0,
                ..Seat::default()
            },
        ),
        (
            1,
            Seat {
                cpu: 1,
                start: 0,
                ..Seat::default()
            },
        ),
        (
            2,
            Seat {
                cpu: 1,
                start: 0,
                ..Seat::default()
            },
        ),
        (
            3,
            Seat {
                cpu: 1,
                start: 0,
                ..Seat::default()
            },
        ),
        (
            4,
            Seat {
                cpu: 1,
                start: 0,
                ..Seat::default()
            },
        ),
    ];
    let err = assign_start_origins(&map, &crowded).unwrap_err();
    assert!(err.contains("no free start"), "{err}");
}

#[test]
#[ignore = "requires standard maps and archives in RERA21_ASSETS"]
fn mounted_skirmish_preserves_parked_vehicles_across_both_profiles() {
    let root = std::path::PathBuf::from(std::env::var_os("RERA21_ASSETS").unwrap());
    for profile in ["ra2", "yuri"] {
        let lib = Library::open(std::slice::from_ref(&root), profile).unwrap();
        let name = crate::config::default_map_for_profile(profile);
        let bytes = lib.read(name).unwrap();
        let ini = Ini::parse(&bytes).unwrap();
        let mut land = Terrain::load(&lib, profile, Map::parse(&bytes).unwrap()).unwrap();
        let (width, height) = grid_size(&land.map, &[]);
        let rules = apply_map_rules_overlay(
            load_rules_sections(&lib, profile).unwrap(),
            &ini_to_sections(&ini),
        );
        let art = load_art_sections_optional(&lib, profile).unwrap();
        let mut req = StartRequest {
            width,
            height,
            profile_id: profile.into(),
            rules: Some(merge_art_foundations(rules, &art, |_, _| None)),
            simulation_seed: 3,
            ..StartRequest::default()
        };
        let mut setup = Setup::default();
        setup.rows[1].country = 1;
        let (facings, _) =
            skirmish_units_with_sites(&mut req, &mut land, &ini, &setup, profile, name, 3).unwrap();
        bind_skirmish_seats(&mut req, &setup).unwrap();
        let rows = ini.section("Units").unwrap();
        assert!(!rows.is_empty());
        assert_eq!(req.sleeping.len(), rows.len());
        let mut session = BattleSession::new();
        let state = session.start_native(
            req,
            NativeOpening {
                playable: collect_playable_mask(&land, width, height),
                ground_levels: collect_ground_levels(&land.map, width, height),
                facings: &facings,
                terrain: collect_terrain_bytes(&land, width, height),
                ramps: land.ramps(),
                terrain_objects: vec![],
                overlays: vec![],
                smudges: vec![],
                bridges: vec![],
            },
        );
        assert!(
            matches!(state, BattleResponse::State { .. }),
            "{profile}: {state:?}"
        );
        assert!(session.advance_saved(90, &[]));
        let BattleResponse::State { units, .. } = session.saved_state() else {
            panic!()
        };
        let parked: Vec<_> = units
            .iter()
            .filter(|u| u.side == 3 && u.kind == KIND_TANK)
            .collect();
        assert_eq!(parked.len(), rows.len());
        for (_, row) in rows {
            let fields: Vec<_> = row.split(',').map(str::trim).collect();
            let (x, y) = (
                fields[3].parse::<i32>().unwrap(),
                fields[4].parse::<i32>().unwrap(),
            );
            let car = parked.iter().find(|u| (u.x, u.y) == (x, y)).expect(row);
            assert_eq!(car.type_id.as_deref(), Some(fields[1]));
            let facing = fields[5].parse::<u8>().unwrap();
            assert_eq!(facings[&car.id], facing);
            assert_eq!(
                session.body_yaw32(car.id),
                Some(u16::from(facing.wrapping_neg()) * 45)
            );
            assert!(car.hp > 0 && car.air_height == 0 && car.stride == 0);
        }
    }
}

#[test]
fn skirmish_preserves_free_radar_without_enabling_mission_actions() {
    let ini = Ini::parse(
        b"[Basic]\nFreeRadar=yes\nPlayer=FORCE\n[Lighting]\nAmbient=1\n[Actions]\nTrigger=0\n",
    )
    .unwrap();
    let meta = skirmish_metadata(&ini_to_sections(&ini)).unwrap();
    assert_eq!(meta.len(), 2);
    assert_eq!(meta["Basic"], [("FreeRadar".into(), "yes".into())]);
    assert_eq!(meta["Lighting"].len(), 1);
    let other = Ini::parse(b"[Basic]\nPlayer=FORCE\n").unwrap();
    assert!(skirmish_metadata(&ini_to_sections(&other)).is_none());
}

#[test]
fn terrain_occupation_uses_registered_types_and_theater_specific_low_bits() {
    let rules = Ini::parse(b"[TerrainTypes]\n0=OAK\n1=PINE\n2=BUSH\n[OAK]\nTemperateOccupationBits=12\nSnowOccupationBits=-2\n[BUSH]\nTemperateOccupationBits=8\nLegalTarget=yes\n").unwrap();
    let map =
        Ini::parse(b"[Terrain]\n75089=Oak\n77087=PINE\nBAD=OAK\n-2=OAK\n4009=BAD\n5009=BUSH\n")
            .unwrap();
    let rules = ini_to_sections(&rules);
    let cells = |theater| {
        terrain_occupation(&map, &rules, theater, None)
            .into_iter()
            .map(|p| (p.x, p.y, p.mask))
            .collect::<Vec<_>>()
    };
    assert_eq!(cells("URBAN"), [(89, 75, 4), (87, 77, 7), (9, 5, 0)]);
    let art = ini_to_sections(&Ini::parse(b"[PINE]\nFoundation=2x1\n").unwrap());
    let pine = terrain_occupation(&map, &rules, "URBAN", Some(&art))[1];
    assert_eq!(
        (pine.x, pine.y, pine.width, pine.height, pine.mask),
        (87, 77, 2, 1, 7)
    );
    assert_eq!((pine.armor, pine.hp, pine.immune), (6, -1, false));
    assert!(!pine.legal_target);
    assert!(terrain_occupation(&map, &rules, "snow", None)[2].legal_target);
    assert_eq!(cells("snow"), [(89, 75, 6), (87, 77, 7), (9, 5, 7)]);
}

#[test]
fn ini_to_sections_keeps_entry_order() {
    let ini = Ini::parse(b"[Alpha]\nB=2\nA=1\n[Beta]\nZ=9\n").expect("ini");
    let sections = ini_to_sections(&ini);
    assert_eq!(
        sections.get("Alpha").map(Vec::as_slice),
        Some([("B".into(), "2".into()), ("A".into(), "1".into())].as_slice())
    );
    assert!(sections.contains_key("Beta"));
}

#[test]
fn skirmish_opens_as_faction_mcv_for_player_and_extra_seats() {
    // Slider 0: escorts empty via opening budget; each seat still registers a faction MCV.
    assert_eq!(DEPLOY_ANCHOR_OFFSET, 1);

    let mut units = Vec::new();
    let mut types = BTreeMap::new();
    let mut next_id = 1u32;

    // Human (side 0, Allied) + skipped first CPU row + extra seat (side 4, Soviet).
    // Start coords are the MCV cell itself — no +1,+1 shift.
    register_skirmish_mcv(&mut units, &mut types, &mut next_id, 0, 0, (10, 20));
    register_skirmish_mcv(&mut units, &mut types, &mut next_id, 4, 1, (40, 50));
    register_skirmish_mcv(&mut units, &mut types, &mut next_id, 5, 2, (7, 9));

    assert_eq!(units.len(), 3);
    assert_eq!(units[0].side, 0);
    assert_eq!(units[0].kind, KIND_TANK);
    assert_eq!((units[0].x, units[0].y), (10, 20));
    assert_eq!(units[0].hp, HP_TANK);
    assert_eq!(types.get("1").map(String::as_str), Some("AMCV"));

    assert_eq!(units[1].side, 4);
    assert_eq!(units[1].kind, KIND_TANK);
    assert_eq!((units[1].x, units[1].y), (40, 50));
    assert_eq!(types.get("2").map(String::as_str), Some("SMCV"));

    assert_eq!(units[2].side, 5);
    assert_eq!((units[2].x, units[2].y), (7, 9));
    assert_eq!(types.get("3").map(String::as_str), Some("PCV"));

    // Never open as a pre-built construction yard.
    for tid in types.values() {
        assert!(
            matches!(tid.as_str(), "AMCV" | "SMCV" | "PCV"),
            "expected MCV type, got {tid}"
        );
        assert!(!matches!(tid.as_str(), "GACNST" | "NACNST" | "YACNST"));
    }
}

#[test]
fn mcv_pad_top_left_uses_offset_and_stays_in_bounds() {
    assert_eq!(mcv_pad_top_left(10, 20), (9, 19));
    assert_eq!(mcv_pad_top_left(1, 1), (0, 0));
    assert_eq!(mcv_pad_top_left(0, 0), (0, 0));
    assert_eq!(mcv_pad_top_left(0, 5), (0, 4));
}

#[test]
fn legal_origin_allows_start_when_neighbours_blocked() {
    let origin = (5, 5);
    let blocked: HashSet<(i32, i32)> = [
        (4, 4),
        (4, 5),
        (4, 6),
        (5, 4),
        (5, 6),
        (6, 4),
        (6, 5),
        (6, 6),
    ]
    .into_iter()
    .collect();
    let is_blocked = |x: i32, y: i32| blocked.contains(&(x, y));
    assert!(skirmish_origin_legal(32, 32, origin, is_blocked));
    assert!(!skirmish_origin_legal(32, 32, (4, 4), is_blocked));
    assert!(!skirmish_origin_legal(32, 32, (-1, 0), |_, _| false));
    assert!(!skirmish_origin_legal(8, 8, (8, 0), |_, _| false));

    let mut occupied = HashSet::new();
    occupied.insert(cell_key(origin.0, origin.1));
    // Full pad around MCV−1 is blocked → escorts skip; origin itself stays legal.
    assert!(!mcv_pad_clear(
        (32, 32),
        mcv_pad_top_left(origin.0, origin.1),
        (4, 4),
        origin,
        &occupied,
        is_blocked,
    ));
    // Illegal origin must not invent a substitute cell.
    assert!(!skirmish_origin_legal(32, 32, (5, 4), is_blocked));
    assert_eq!(mcv_pad_top_left(5, 4), (4, 3)); // helper only; spawn path rejects
}

#[test]
fn escort_pad_clear_keeps_other_seat_mcv_starts_reserved() {
    let a = (10, 10);
    let b = (12, 11); // inside A's 4x4 pad at (9,9)
    let mut occupied = HashSet::new();
    occupied.insert(cell_key(a.0, a.1));
    occupied.insert(cell_key(b.0, b.1));
    let open = |_x: i32, _y: i32| false;
    assert!(
        !mcv_pad_clear(
            (64, 64),
            mcv_pad_top_left(a.0, a.1),
            (4, 4),
            a,
            &occupied,
            open
        ),
        "other seat MCV start inside pad must block reservation"
    );
    // Isolated seat with free pad still reserves.
    let c = (30, 30);
    occupied.insert(cell_key(c.0, c.1));
    assert!(mcv_pad_clear(
        (64, 64),
        mcv_pad_top_left(c.0, c.1),
        (4, 4),
        c,
        &occupied,
        open
    ));
}

#[test]
fn country_overlay_keeps_new_definitions_and_existing_indices() {
    use rera21_match::rules::CountrySide;
    let base = ini_to_sections(
        &Ini::parse(b"[Countries]\n0=Home\n1=Other\n[Home]\nSide=GDI\n[Other]\nSide=Nod\n")
            .unwrap(),
    );
    let map = ini_to_sections(&Ini::parse(
        b"[cOuntries]\n0=Guest\n1=home\n2=GUEST\n3=NoSide\n[guEST]\nSide=ThirdSide\n[HOME]\nSide=Nod\n[NoSide]\nName=Missing\n[Unlisted]\nSide=GDI\n",
    ).unwrap());
    let merged = apply_map_rules_overlay(base, &map);
    let rules = Rules::new(&merged);
    let guest = rules.country("guest").unwrap();
    assert_eq!(guest.side, CountrySide::Third);
    assert_eq!(guest.index, 2);
    assert_eq!(rules.country("Home").unwrap().index, 0);
    assert_eq!(rules.country("Home").unwrap().side, CountrySide::Nod);
    assert_eq!(rules.country("other").unwrap().index, 1);
    assert_eq!(rules.countries().count(), 3);
    assert!(rules.country("NoSide").is_none());
    assert!(find_section_key(&merged, "Unlisted").is_none());
}

#[test]
fn threat_defaults_follow_type_load_and_reload_order() {
    let base = ini_to_sections(&Ini::parse(
        b"[General]\nTargetEffectivenessCoefficientDefault=-200\nTargetDistanceCoefficientDefault=0\nEnemyHouseThreatBonus=1\n\
        [VehicleTypes]\n0=A\n1=B\n2=C\n3=D\n4=E\n\
        [A]\nStrength=50\n[B]\nTargetEffectivenessCoefficient=-55\n\
        [C]\nTargetEffectivenessCoefficient=0\n[D]\nStrength=40\n[E]\nTargetEffectivenessCoefficient=0\n",
    ).unwrap());
    let map = ini_to_sections(&Ini::parse(
        b"[general]\ntargeteffectivenesscoefficientdefault=-100\nTargetDistanceCoefficientDefault=-15\nEnemyHouseThreatBonus=2\n\
        [VehicleTypes]\n9=New\n[a]\nStrength=60\n[C]\nStrength=50\n[D]\nTargetEffectivenessCoefficient=0\n[New]\nStrength=100\n",
    ).unwrap());
    let merged = apply_map_rules_overlay(base, &map);
    let weight = |id, field| {
        section_field(Some(&merged), id, field)
            .or_else(|| section_field(Some(&merged), "General", &format!("{field}Default")))
            .unwrap()
    };
    let effect = "TargetEffectivenessCoefficient";
    assert_eq!(weight("A", effect), "-200");
    assert_eq!(weight("B", effect), "-55");
    assert_eq!(weight("C", effect), "-100");
    assert_eq!(weight("D", effect), "0");
    assert_eq!(weight("E", effect), "0");
    assert_eq!(weight("New", effect), "-100");
    assert_eq!(weight("A", "TargetDistanceCoefficient"), "-15");
    assert_eq!(weight("B", "TargetDistanceCoefficient"), "0");
    assert_eq!(
        section_field(Some(&merged), "General", "EnemyHouseThreatBonus"),
        Some("2")
    );
}

#[test]
fn vertical_rounds_follow_their_image_and_keep_scenario_overrides() {
    let mut rules = Sections::from([
        (
            "Round".into(),
            vec![
                ("Vertical".into(), "yes".into()),
                ("Image".into(), "payload".into()),
            ],
        ),
        (
            "Other".into(),
            vec![
                ("Vertical".into(), "yes".into()),
                ("Image".into(), "Payload".into()),
                ("Voxel".into(), "no".into()),
            ],
        ),
    ]);
    let art = Sections::from([("Payload".into(), vec![("Voxel".into(), "yes".into())])]);
    merge_weapon_mounts(&mut rules, &art);
    assert_eq!(section_field(Some(&rules), "Round", "Voxel"), Some("yes"));
    assert_eq!(section_field(Some(&rules), "Other", "Voxel"), Some("no"));
}

#[test]
fn firing_offsets_resolve_the_building_image_and_keep_scenario_overrides() {
    let mut rules = Sections::from([
        ("BuildingTypes".into(), vec![("0".into(), "POST".into())]),
        (
            "POST".into(),
            vec![
                ("Image".into(), "TOWER".into()),
                ("PrimaryFirePixelOffset".into(), "3,6".into()),
            ],
        ),
    ]);
    let art = Sections::from([(
        "TOWER".into(),
        vec![
            ("PrimaryFirePixelOffset".into(), "4,8".into()),
            ("PrimaryFireDualOffset".into(), "yes".into()),
            ("PrimaryFireFLH".into(), "32,0,42".into()),
        ],
    )]);
    merge_weapon_mounts(&mut rules, &art);
    assert_eq!(
        section_field(Some(&rules), "POST", "PrimaryFirePixelOffset"),
        Some("3,6")
    );
    assert_eq!(
        section_field(Some(&rules), "POST", "PrimaryFireDualOffset"),
        Some("yes")
    );
    assert_eq!(
        section_field(Some(&rules), "POST", "PrimaryFireFLH"),
        Some("32,0,42")
    );
}

#[test]
fn scenario_crushing_changes_preserve_vehicle_speed_until_explicitly_overridden() {
    let base = Sections::from([
        ("VehicleTypes".into(), vec![("0".into(), "SCOUT".into())]),
        (
            "SCOUT".into(),
            vec![
                ("Locomotor".into(), "Vehicle".into()),
                ("Crusher".into(), "no".into()),
            ],
        ),
    ]);
    let mut map = Sections::from([("scout".into(), vec![("Crusher".into(), "yes".into())])]);
    for class in ["Wheel", "Track"] {
        let merged = apply_map_rules_overlay(base.clone(), &map);
        let rules = Rules::new(&merged);
        let unit = rules.get("SCOUT").unwrap();
        assert!(rules.abilities(unit.index).unwrap().crusher);
        assert_eq!(
            section_field(Some(&merged), "SCOUT", "SpeedType"),
            Some(class)
        );
        map.get_mut("scout")
            .unwrap()
            .push(("SpeedType".into(), "Track".into()));
    }
}

#[test]
fn changing_crusher_does_not_assign_land_running_gear_to_boats_or_hovercraft() {
    for (motor, key, value) in [
        ("Ship", "Naval", "yes"),
        ("Hover", "MovementZone", "Amphibious"),
        ("Jumpjet", "MovementZone", "Fly"),
    ] {
        let base = Sections::from([
            ("VehicleTypes".into(), vec![("0".into(), "SCOUT".into())]),
            (
                "SCOUT".into(),
                vec![
                    ("Locomotor".into(), motor.into()),
                    (key.into(), value.into()),
                ],
            ),
        ]);
        let map = Sections::from([("scout".into(), vec![("Crusher".into(), "yes".into())])]);
        let merged = apply_map_rules_overlay(base, &map);
        assert_eq!(section_field(Some(&merged), "SCOUT", "SpeedType"), None);
    }
}
