use super::*;
use crate::canvas::{as_pixels, as_pixels_mut};

fn empty_catalog() -> Catalog {
    Catalog {
        ui: Default::default(),
        captions: HashMap::new(),
        campaign: false,
        opened: false,
        mode: 0,
        modes: map_modes(
            &Library::empty(crate::library::ProfileId::Yuri),
            &HashMap::new(),
        ),
        list: MapList::new(&Library::empty(crate::library::ProfileId::Yuri)),
        random: None,
        random_draft: None,
        budget: generated::Budget::read(&Library::empty(ProfileId::Yuri), "yuri"),
        manager: manager::Manager::new(ProfileId::Yuri),
        selected: 0,
        skirmish: Vec::new(),
        dialogs: MapDialogs::new(),
        campaigns: Vec::new(),
        incomplete_campaign: false,
        filtered: Vec::new(),
        candidate_name: "maps/alpha.map".into(),
        candidate_label: "阿尔法".into(),
        candidate_players: 2,
        candidate_preview: None,
        committed_name: "maps/beta.map".into(),
        committed_label: "贝塔".into(),
        committed_players: 4,
        committed_preview: None,
        committed_mode: 0,
    }
}

fn px_at(pixels: &[u8], w: usize, x: i32, y: i32) -> [u8; 4] {
    let i = (y as usize * w + x as usize) * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

fn count_color(pixels: &[u8], want: [u8; 4]) -> usize {
    as_pixels(pixels)
        .iter()
        .filter(|c| *c == want.as_slice())
        .count()
}

fn test_cfg() -> Config {
    Config {
        lobby_launch: Default::default(),
        manage_mods: false,
        mod_id: None,
        roots: Vec::new(),
        profile: "yuri".into(),
        map: String::new(),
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
        present_mode: Default::default(),
        receipt: None,
        snapshot: None,
        script: None,
        setup: Default::default(),
    }
}

#[test]
fn catalog_skips_invalid_indices_stems_and_coop_only_modes() {
    let pkt = Ini::parse(
        b"[MultiMaps]\n1= A \n7=B\nkey=C\n8=map.yrm\n9=../B\n[A]\nGameMode=coop,standard\n[B]\nGameMode=cooperative\n",
    ).unwrap();
    assert_eq!(
        catalog_entries(&pkt).collect::<Vec<_>>(),
        [(1, "A"), (7, "B")]
    );
    assert!(skirmish_modes(&pkt, "A", "A.yrm").is_some());
    assert!(skirmish_modes(&pkt, "B", "B.yrm").is_none());
}

#[test]
fn loose_titles_are_literals_and_catalog_descriptions_are_localized() {
    let csf = HashMap::from([("name:snow".to_owned(), "雪山".to_owned())]);
    for title in [
        "Wide Open Spaces",
        "Tributaries",
        "Name:Snow",
        "$Name:Snow",
        "New Map",
    ] {
        assert_eq!(loose_title("test.yrm", Some(title), &csf), title);
    }
    for name in [None, Some(""), Some("x\ny"), Some("�")] {
        assert_eq!(loose_title("test.mpr", name, &csf), "No Name");
    }
    assert_eq!(loose_title("snow.yrm", None, &csf), "雪山");
    let pkt = Ini::parse(
        b"[A]\nDescription=$Name:Snow\nDescriptionText=Literal\n[B]\nDescription=Name:Snow\n",
    )
    .unwrap();
    assert_eq!(catalog_title(&pkt, "A", "A.map", &csf), "Literal");
    assert_eq!(catalog_title(&pkt, "B", "B.map", &csf), "雪山");
}

#[test]
fn catalog_uses_localized_description_for_an_unreadable_literal() {
    let csf = HashMap::from([("name:snow".to_owned(), "雪山".to_owned())]);
    let pkt =
        Ini::parse(b"[B]\nDescription=Name:Snow\nDescriptionText=\xd6\xd0\xce\xc4\n").unwrap();
    assert_eq!(catalog_title(&pkt, "B", "B.map", &csf), "雪山");
}

#[test]
fn catalog_does_not_use_opaque_description_bytes_as_a_title() {
    let pkt = Ini::parse(b"[B]\nDescription=\xd6\xd0\xce\xc4\n").unwrap();
    assert_eq!(catalog_title(&pkt, "B", "B.map", &HashMap::new()), "B.map");
    assert_eq!(
        campaign_label("A雪山.map", "ra2", &HashMap::new()),
        "A雪山.map"
    );
}

#[test]
fn catalog_preserves_utf8_titles_despite_non_utf8_comments() {
    let csf = HashMap::from([("name:snow".to_owned(), "Snow".to_owned())]);
    let pkt = Ini::parse(
        b";\xff\n[B]\nDescription=Name:Snow\nDescriptionText=\xe9\x9b\xaa\xe5\xb1\xb1 ;\xff\n",
    )
    .unwrap();
    assert_eq!(catalog_title(&pkt, "B", "B.map", &csf), "雪山");
}

#[test]
fn display_label_follows_browsing_flag_while_name_keeps_path() {
    let cat = empty_catalog();
    assert_eq!(cat.name(true), "maps/alpha.map");
    assert_eq!(cat.display_label(true), "阿尔法");
    assert_eq!(cat.name(false), "maps/beta.map");
    assert_eq!(cat.display_label(false), "贝塔");
}

#[test]
fn profile_default_map_matches_cli_and_is_preferred_basename() {
    assert_eq!(default_map_for_profile("yuri"), "XMP29U2.map");
    assert_eq!(default_map_for_profile("ra2"), "MP29U2.map");
    assert_eq!(basename_key(default_map_for_profile("yuri")), "xmp29u2.map");
    assert_eq!(basename_key(default_map_for_profile("ra2")), "mp29u2.map");
    // Catalog reorder uses the same key the CLI / direct start would pick.
    let mut order: Vec<String> = vec![
        "maps/other.map".into(),
        "maps/MP29U2.map".into(),
        "maps/XMP29U2.map".into(),
    ];
    promote_default_map(&mut order, "ra2");
    assert_eq!(basename_key(&order[0]), "mp29u2.map");
    assert_eq!(order[1], "maps/other.map");
    promote_default_map(&mut order, "yuri");
    assert_eq!(basename_key(&order[0]), "xmp29u2.map");
    assert_eq!(order[1], "maps/MP29U2.map");
    promote_default_map(&mut order[1..], "yuri");
    assert_eq!(order[1], "maps/MP29U2.map");
}

#[test]
fn apply_name_keeps_explicit_path_instead_of_silent_catalog_swap() {
    let mut cat = empty_catalog();
    cat.skirmish = vec![
        Entry {
            name: "maps/first.map".into(),
            label: "第一".into(),
            modes: Vec::new(),
            players: 2,
            preview: None,
        },
        Entry {
            name: "maps/second.map".into(),
            label: "第二".into(),
            modes: Vec::new(),
            players: 4,
            preview: None,
        },
    ];
    cat.rebuild_filter();
    // Unmatched explicit / mission / already-selected path must stay put.
    assert!(!cat.apply_name("maps/custom.mpr", true));
    assert_eq!(cat.committed_name, "maps/custom.mpr");
    assert_eq!(cat.candidate_name, "maps/custom.mpr");
    assert_ne!(cat.committed_name, "maps/first.map");
    assert!(!cat.apply_name("campaign/first.map", false));
    assert_eq!(cat.candidate_name, "campaign/first.map");
    // Empty name may fall back to the first filtered row.
    assert!(cat.apply_name("", true));
    assert_eq!(cat.committed_name, "maps/first.map");
    // Already-selected path that is in the list still wins over defaults.
    assert!(cat.apply_name("maps/second.map", true));
    assert_eq!(cat.committed_name, "maps/second.map");
    assert_eq!(cat.committed_players, 4);
}

#[test]
fn fit_preview_upscales_small_and_caps_at_146x112() {
    let (w, h) = fit_preview_size(73, 56);
    assert_eq!((w, h), (146, 112));
    let (w2, h2) = fit_preview_size(292, 224);
    assert!(w2 <= 146 && h2 <= 112);
    assert!(w2 == 146 || h2 == 112);
    let (w3, h3) = fit_preview_size(146, 50);
    assert_eq!(w3, 146);
    assert!(h3 <= 112);
    assert!(h3 >= 50);
}

#[test]
fn waypoint_projection_uses_local_size() {
    // Non-native preview: origin = LocalSize xy, projection = LocalSize wh.
    let (px, py) = waypoint_to_preview_xy(30, 25, 100, 80, 50, 40, [2, 1, 40, 30]).unwrap();
    // px: (30-25+50-4)*100/80 = 63; py: (30+25-50-2)*80/60 = 4
    assert_eq!((px, py), (63, 4));
    // Outside projection → rejected.
    assert!(waypoint_to_preview_xy(0, 0, 100, 80, 50, 40, [2, 1, 40, 30]).is_none());
}

#[test]
fn list_rejects_the_partial_row_and_only_reserves_a_visible_bar() {
    let layout = empty_catalog().list.layout;
    let (x, y, w, h) = layout.maps;
    assert_eq!(layout.row(layout.maps, false, (x + w - 6, y + 4)), Some(0));
    assert_eq!(layout.row(layout.maps, true, (x + w - 6, y + 4)), None);
    assert_eq!(layout.row(layout.maps, true, (x + 3, y + h - 3)), None);
    assert_eq!(
        layout.row(layout.maps, true, (x + 3, y + 2 + 17 * ROW_H)),
        Some(17)
    );
}

#[test]
fn campaign_side_number_accepts_allied_and_soviet() {
    assert_eq!(campaign_side_number("all01"), Some((0, 1)));
    assert_eq!(campaign_side_number("sov12md"), Some((1, 12)));
    assert_eq!(campaign_side_number("xmp01"), None);
}

#[test]
fn selected_mode_label_defaults_to_combat_and_tracks_commit() {
    let mut cat = empty_catalog();
    assert_eq!(cat.modes[0].label, "作戰");
    assert_eq!(cat.modes[1].label, "自由交戰");
    assert_eq!(cat.modes[2].label, "小隊聯盟");
    assert_eq!(cat.selected_mode_label(), cat.modes[0].label);
    cat.mode = 1;
    // Browsing change alone must not rewrite the applied label (cancel path).
    assert_eq!(cat.selected_mode_label(), cat.modes[0].label);
    let mut cfg = test_cfg();
    // commit needs a non-empty candidate (empty_catalog already has one).
    assert!(cat.commit(&mut cfg));
    assert_eq!(cat.selected_mode_label(), cat.modes[1].label);
    assert_eq!(cfg.map, "maps/alpha.map");
    assert!(!cfg.campaign);
    cat.mode = 2;
    cat.open(&cfg, false);
    // Re-open restores committed mode; cancel would keep 自由交戰.
    assert_eq!(cat.mode, 1);
    assert_eq!(cat.selected_mode_label(), cat.modes[1].label);
}

#[test]
fn mode_filter_uses_matching_tag_for_each_label() {
    let mut cat = empty_catalog();
    cat.skirmish = vec![
        Entry {
            name: "a.map".into(),
            label: "A".into(),
            modes: vec!["standard".into()],
            players: 2,
            preview: None,
        },
        Entry {
            name: "b.map".into(),
            label: "B".into(),
            modes: vec!["meatgrind".into()],
            players: 2,
            preview: None,
        },
        Entry {
            name: "c.map".into(),
            label: "C".into(),
            modes: vec!["teamgame".into()],
            players: 2,
            preview: None,
        },
    ];
    for (mode, expect_name) in [(0usize, "a.map"), (1, "a.map"), (2, "c.map")] {
        cat.mode = mode;
        cat.rebuild_filter();
        assert_eq!(
            cat.filtered.len(),
            1,
            "mode {} ({})",
            mode,
            cat.modes[mode].label
        );
        let entry = cat.entry_at(0).expect("filtered entry");
        assert_eq!(entry.name, expect_name);
        assert!(mode_matches(&entry.modes, &cat.modes[mode].filter));
    }
}

#[test]
fn campaign_commit_does_not_overwrite_skirmish_committed() {
    let mut cat = empty_catalog();
    let skirmish_name = cat.committed_name.clone();
    let skirmish_label = cat.committed_label.clone();
    let skirmish_players = cat.committed_players;
    cat.campaigns.push(Entry {
        name: "campaign/all01umd.map".into(),
        label: "盟军任务1".into(),
        modes: Vec::new(),
        players: 1,
        preview: None,
    });
    cat.campaign = true;
    cat.rebuild_filter();
    assert!(cat.apply_name("campaign/all01umd.map", false));
    let mut cfg = test_cfg();
    cfg.setup.rows[2].cpu = 2;
    cfg.setup.rows[0].start = 7;
    assert!(cat.commit(&mut cfg));
    assert_eq!(cfg.map, "campaign/all01umd.map");
    assert!(cfg.campaign);
    // Skirmish committed slots and setup must stay untouched.
    assert_eq!(cat.committed_name, skirmish_name);
    assert_eq!(cat.committed_label, skirmish_label);
    assert_eq!(cat.committed_players, skirmish_players);
    assert_eq!(cat.selected_mode_label(), cat.modes[0].label);
    assert_eq!(cfg.setup.rows[2].cpu, 2);
    assert_eq!(cfg.setup.rows[0].start, 7);
    cat.leave_campaign_browse();
    assert!(!cat.campaign);
    assert_eq!(cat.name(false), skirmish_name);
}

#[test]
fn confirm_map_normalizes_setup_cancel_does_not() {
    let mut cat = empty_catalog();
    cat.skirmish.push(Entry {
        name: "maps/alpha.map".into(),
        label: "阿尔法".into(),
        modes: Vec::new(),
        players: 2,
        preview: None,
    });
    cat.candidate_players = 2;
    let mut cfg = test_cfg();
    // Simulate a prior 4-player layout with illegal starts for a 2p map.
    cfg.setup.rows[1].cpu = 1;
    cfg.setup.rows[2].cpu = 2;
    cfg.setup.rows[3].cpu = 3;
    cfg.setup.rows[0].start = 5; // out of range for 2p
    cfg.setup.rows[1].start = 5; // duplicate / also OOB
    cfg.setup.rows[0].color = 7; // fixed colors are independent of start slots
    cfg.setup.rows[0].team = 4; // invalid team when only 2 seats
    cfg.setup.rows[1].color = 5;
    cfg.setup.rows[1].team = 1; // still valid
    let before = cfg.setup.clone();

    // Cancel path: browsing / leave must not rewrite setup.
    cat.mode = 1;
    cat.open(&cfg, false);
    assert_eq!(cfg.setup, before);
    cat.leave_campaign_browse();
    assert_eq!(cfg.setup, before);

    // Confirm with a 2-player candidate.
    cat.campaign = false;
    cat.candidate_name = "maps/alpha.map".into();
    cat.candidate_label = "阿尔法".into();
    cat.candidate_players = 2;
    assert!(cat.commit(&mut cfg));
    assert_eq!(cfg.setup.rows[2].cpu, 0);
    assert_eq!(cfg.setup.rows[3].cpu, 0);
    assert_eq!(cfg.setup.rows[0].start, 0);
    assert_eq!(cfg.setup.rows[1].start, 0);
    assert_eq!(cfg.setup.rows[0].color, 7);
    assert_eq!(cfg.setup.rows[0].team, 0);
    assert_eq!(cfg.setup.rows[1].color, 5);
    let resolved = cfg.setup.resolved_colors();
    assert_eq!(&resolved[..2], &[Some(7), Some(5)]);
    assert_eq!(cfg.setup.rows[1].team, 1);
    // Human + first AI stay enabled.
    assert_eq!(cfg.setup.rows[0].cpu, 0);
    assert_eq!(cfg.setup.rows[1].cpu, 1);
}

#[test]
fn shrinking_large_setup_keeps_hidden_classic_slots_restorable() {
    use rera21_profiles::seats::{CLASSIC_MAX_SEATS, SOLO_MAX_SEATS};
    for profile in ["ra2", "yuri"] {
        let mut cfg = test_cfg();
        cfg.profile = profile.into();
        normalize_setup(&mut cfg, SOLO_MAX_SEATS);
        for (row, seat) in cfg.setup.rows.iter_mut().enumerate() {
            seat.cpu = if row == 0 { 0 } else { 2 };
            seat.start = (SOLO_MAX_SEATS - row) as u8;
            seat.team = (row % 20 + 1) as u8;
            seat.color = (SOLO_MAX_SEATS - row - 1) as u8;
        }
        assert!(crate::config::valid_rows(
            &cfg.setup.rows,
            profile,
            SOLO_MAX_SEATS
        ));
        normalize_setup(&mut cfg, 2);
        assert_eq!(cfg.setup.rows.len(), CLASSIC_MAX_SEATS);
        assert!(crate::config::valid_rows(&cfg.setup.rows, profile, 2));
        assert_eq!(cfg.setup.rows[1].cpu, 2);
        assert_eq!(cfg.setup.rows[1].team, 2);
        for seat in &cfg.setup.rows[2..] {
            assert_eq!((seat.cpu, seat.start, seat.team), (0, 0, 0));
            assert_eq!(seat.color, crate::seat_color::RANDOM_COLOR);
        }
    }
}

#[test]
fn normalize_setup_keeps_first_unique_start_resets_duplicate() {
    let mut cfg = test_cfg();
    cfg.setup.rows[1].cpu = 1;
    cfg.setup.rows[0].start = 1;
    cfg.setup.rows[1].start = 1;
    normalize_setup(&mut cfg, 4);
    assert_eq!(cfg.setup.rows[0].start, 1);
    assert_eq!(cfg.setup.rows[1].start, 0);
    cfg.setup.rows[1].start = 2;
    normalize_setup(&mut cfg, 4);
    assert_eq!(cfg.setup.rows[0].start, 1);
    assert_eq!(cfg.setup.rows[1].start, 2);
}

#[test]
fn spawn_digits_keep_effective_gold_pixels_after_outline() {
    // Digits 1 and 2 were nearly invisible when outline overwrote fill mid-pass.
    for digit in [1u8, 2u8] {
        let w = 32usize;
        let h = 32usize;
        let mut pixels = vec![0u8; w * h * 4];
        // Red badge-like backdrop.
        for p in as_pixels_mut(&mut pixels) {
            p.copy_from_slice(&MARKER_FILL);
        }
        let cx = 16i32;
        let cy = 16i32;
        draw_digit(&mut pixels, w, h, cx, cy, digit, MARKER_GOLD);
        let expect_gold = digit_body_pixel_count(digit);
        let gold = count_color(&pixels, MARKER_GOLD);
        let ink = count_color(&pixels, DIGIT_INK);
        assert_eq!(
            gold, expect_gold,
            "digit {digit}: gold body must survive outline pass"
        );
        assert!(
            ink >= 12,
            "digit {digit}: black outline must remain around the body (got {ink})"
        );
        // Sample center body pixel of the 6×10 glyph (must be solid gold, not ink).
        assert_eq!(px_at(&pixels, w, cx, cy), MARKER_GOLD);
    }
    // Digit 1 is sparse; still needs a clear gold footprint on red.
    assert!(digit_body_pixel_count(1) >= 24);
    assert!(digit_body_pixel_count(2) >= 36);
}

#[test]
fn generated_picker_keeps_capacity_on_reroll_and_restores_the_same_map() {
    for profile in [
        crate::library::ProfileId::Ra2,
        crate::library::ProfileId::Yuri,
    ] {
        let lib = Library::empty(profile);
        let mut cfg = test_cfg();
        cfg.profile = profile.name().to_string();
        let mut cat = Catalog::new(&lib, &cfg);
        cat.open(&cfg, false);
        let original = cat.name(false).to_owned();
        cat.random_action(|| 13);
        assert_eq!(cat.players(true), SOLO_MAX_SEATS);
        assert_eq!(cat.name(false), original);
        assert_eq!(
            count_color(&cat.preview(true).unwrap().pixels, MARKER_GOLD),
            SOLO_MAX_SEATS
        );
        let (x, y, _, _) = cat.random.as_ref().unwrap().seed_rect();
        cat.press((x + 8, y - 94), 0);
        assert_eq!(cat.players(true), SOLO_MAX_SEATS - 1);
        cat.press((x + 139, y - 57), 1);
        let n = rera21_profiles::seats::ONLINE_INITIAL_SEATS;
        assert_eq!(cat.players(true), n);
        cat.random_action(|| 21);
        assert_eq!(cat.name(true), RandomMap::new(n, 21).name());
        assert_eq!(cat.name(false), original);
        assert!(cat.commit(&mut cfg));
        assert_eq!(cfg.map, RandomMap::new(n, 21).name());
        assert_eq!(cfg.setup.rows.len(), n);
        cfg.setup.skirmish_map = Some(cat.skirmish_map());
        let mut restored = Catalog::new(&lib, &cfg);
        assert_eq!(restored.players(false), n);
        let image = cat.preview(false).unwrap();
        let saved = load_preview(&lib, &cfg.map, None);
        assert_eq!(saved.seats, n);
        assert_eq!(saved.image.unwrap().pixels, image.pixels);
        assert_eq!(restored.preview(false).unwrap().pixels, image.pixels);
        assert_eq!(
            restored.display_label(false),
            battlefield_label(&lib, &cfg, &HashMap::new(), None)
        );
        restored.open(&cfg, false);
        assert!(!restored.is_random());
        assert!(restored.name(true).is_empty());
        restored.random_action(|| panic!("opening an existing recipe must preserve its seed"));
        assert_eq!(restored.name(true), cfg.map);
        restored.random_action(|| 22);
        assert_eq!(restored.name(true), RandomMap::new(n, 22).name());
        restored.press((x + 198, y + 14), 2);
        assert!(restored.random.is_none());
        assert_eq!(restored.name(false), cfg.map);
        restored.random_action(|| panic!("switching views keeps the draft"));
        assert_eq!(restored.name(true), RandomMap::new(n, 22).name());
        restored.open(&cfg, true);
        let campaign_pick = restored.name(true).to_owned();
        restored.random_action(|| panic!("campaign maps cannot be randomized"));
        assert_eq!(restored.name(true), campaign_pick);
        assert!(restored.random.is_none());
    }
}

#[test]
fn authored_map_scripting_waypoints_are_not_extra_seats() {
    let mut starts = (0..50)
        .map(|id| (id, (id as i32, 5)))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(consecutive_starts(&starts), CLASSIC_MAX_SEATS);
    starts.remove(&3);
    assert_eq!(consecutive_starts(&starts), 3);
}

#[test]
fn random_options_edit_seed_reroll_and_cancel_without_rewriting_a_legacy_pick() {
    for profile in [ProfileId::Ra2, ProfileId::Yuri] {
        let lib = Library::empty(profile);
        let mut cfg = test_cfg();
        cfg.profile = profile.name().into();
        let mut cat = Catalog::new(&lib, &cfg);
        let classic = generated::name(8, 9);
        assert!(cat.apply_name(&classic, true));
        cat.open(&cfg, false);
        assert!(!cat.is_random());
        cat.random_action(|| panic!("a legacy map keeps its original recipe"));
        assert_eq!(cat.name(true), classic);
        cat.random_action(|| 77);
        let (x, y, w, _) = cat.random.as_ref().unwrap().seed_rect();
        cat.press((x + 3, y + 4), 1);
        cat.input_text("4294967296");
        assert!(cat.field_key("Enter"));
        assert!(cat.field_area().is_some());
        assert!(cat.field_key("Ctrl+KeyA"));
        cat.input_text("71");
        assert!(cat.field_key("Enter"));
        assert_eq!(cat.name(true), RandomMap::new(8, 71).name());
        assert!(cat.field_area().is_none());
        cat.press((x + w - 1, y + 10), 2);
        cat.input_text("5");
        assert!(cat.field_key("Escape"));
        assert_eq!(cat.name(true), RandomMap::new(8, 71).name());
        let mut map = RandomMap::new(8, 71);
        map.snow = true;
        map.woods = 2;
        map.ore = 0;
        map.water = 2;
        assert!(cat.apply_name(&map.name(), false));
        cat.random_action(|| 8);
        map.seed = 8;
        assert_eq!(cat.name(true), map.name());
        cat.open(&cfg, false);
        assert!(!cat.is_random());
        cat.random_action(|| panic!("reopening discards uncommitted edits"));
        assert_eq!(cat.name(true), classic);
    }
}

#[test]
fn ui_language_overrides_controls_but_preserves_resource_text() {
    let mut maps = empty_catalog();
    maps.captions.insert("gui:back", "返回".into());
    for (locale, expected) in [
        (None, "返回"),
        (Some("other"), "返回"),
        (Some("en"), "Back"),
        (Some("zh"), "上一頁"),
    ] {
        maps.ui = locale.into();
        assert_eq!(maps.control("gui:back", "上一頁", "Back"), expected);
        assert_eq!(maps.caption("gui:back", ""), "返回");
        assert_eq!(maps.committed_label, "贝塔");
    }
}
