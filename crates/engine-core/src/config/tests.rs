use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

fn temp_dir(label: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let mut dir = env::temp_dir();
    dir.push(format!("rera21-config-{}-{}-{}", label, process::id(), n));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn bundle_profile_is_a_default_and_cli_has_priority() {
    let root = temp_dir("profile");
    let parse = |flags: &[&str], profile| {
        parse_with_profile(
            args(flags),
            Some(root.clone().into_os_string()),
            profile,
            None,
        )
    };
    let classic = parse(&[], Some("ra2")).unwrap();
    assert_eq!(classic.profile, "ra2");
    assert_eq!(classic.map, default_map_for_profile("ra2"));
    assert_eq!(parse(&[], None).unwrap().profile, "yuri");
    assert_eq!(
        parse(&["--profile", "yuri"], Some("ra2")).unwrap().profile,
        "yuri"
    );
    assert_eq!(
        parse(&["--profile=ra2"], Some("invalid")).unwrap().profile,
        "ra2"
    );
    assert!(parse(&[], Some("invalid")).is_err());
}

#[test]
fn only_interactive_lobbies_inherit_valid_profile_preferences() {
    use crate::settings::{Skirmish, SkirmishMap};
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let parse = |flags: &[&str]| {
        parse_with_profile(args(flags), Some(dir.into()), Some("ra2"), Some(dir)).unwrap()
    };
    let vanilla = parse(&["--vanilla"]);
    let mut saved = Skirmish {
        map: SkirmishMap {
            name: "custom.mpr".into(),
            mode: 0,
        },
        rows: Setup::default().rows,
        credits: 14_000,
        unit_count: 3,
        flags: [true; 5],
        speed: 9,
    };
    saved.rows[0].country = 5;
    saved.rows[1].cpu = 3;
    saved.save(dir, &vanilla).unwrap();
    let cfg = parse(&[]);
    assert_eq!(cfg.setup.rows, saved.rows);
    assert_eq!((cfg.faction, cfg.speed), (1, 9));
    assert_eq!(cfg.campaign_speed, DEFAULT_CAMPAIGN_SPEED);
    let pinned = parse(&["--speed=4", "--faction=0", "--seed=77"]);
    assert_eq!((pinned.speed, pinned.setup.rows[0].country), (4, 0));
    assert_eq!(pinned.setup.seed, Some(77));
    assert_eq!(pinned.setup.rows[1].cpu, 3);
    for flag in [
        "--direct",
        "--campaign",
        "--map=MP29U2.map",
        "--frames=1",
        "--script=clicks.txt",
        "--profile=yuri",
    ] {
        let cfg = parse(&[flag]);
        assert_eq!(cfg.setup, Setup::default(), "{flag}");
        assert_eq!(cfg.speed, DEFAULT_SPEED, "{flag}");
    }
    let id = "ab".repeat(32);
    let mod_cfg = parse(&["--mod", &id]);
    assert_eq!(mod_cfg.setup, Setup::default());
    saved.rows[1].cpu = 1;
    saved.save(dir, &mod_cfg).unwrap();
    assert_eq!(parse(&["--mod", &id]).setup.rows[1].cpu, 1);
    assert_eq!(parse(&["--vanilla"]).setup.rows[1].cpu, 3);
    saved.rows[1].country = 9; // unavailable in RA2
    saved.save(dir, &vanilla).unwrap();
    assert_eq!(parse(&[]).setup, Setup::default());
    fs::write(dir.join("ra2.skirmish.json"), b"{").unwrap();
    assert_eq!(parse(&[]).setup, Setup::default());
}

#[test]
fn resource_switch_reapplies_launch_options_over_the_selected_lobby() {
    use crate::settings::{Skirmish, SkirmishMap};
    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path();
    let launch = |options: &[&str]| {
        parse_with_profile(args(options), None, Some("yuri"), Some(dir)).unwrap()
    };
    let mut pinned = launch(&["--manage-assets", "--speed=4", "--faction=2", "--seed=77"]);
    pinned.switch_lobby("yuri", None, Some(dir));
    assert_eq!((pinned.speed, pinned.faction), (4, 2));

    let mut normal = launch(&["--manage-assets"]);
    let mut saved = Skirmish {
        map: SkirmishMap {
            name: "arena.mpr".into(),
            mode: 0,
        },
        rows: Setup::default().rows,
        credits: 7000,
        unit_count: 3,
        flags: [true; 5],
        speed: 8,
    };
    saved.rows[0].country = 5;
    saved.rows[2].cpu = 3;
    saved.save(dir, &normal).unwrap();
    normal.switch_lobby("yuri", None, Some(dir));
    assert_eq!((normal.speed, normal.faction), (8, 1));
    pinned.switch_lobby("yuri", None, Some(dir));
    assert_eq!((pinned.speed, pinned.setup.rows[0].country), (4, 9));
    assert_eq!(pinned.setup.rows[2].cpu, 3);

    // A different profile has no saved seats and cannot use the expansion faction.
    normal.switch_lobby("ra2", None, Some(dir));
    pinned.switch_lobby("ra2", None, Some(dir));
    assert_eq!(
        (normal.speed, normal.setup),
        (DEFAULT_SPEED, Setup::default())
    );
    assert_eq!((pinned.speed, pinned.setup.seed), (4, Some(77)));
    assert!(!pinned.faction_pinned);
    assert_eq!(pinned.setup.rows, Setup::default().rows);
    pinned.switch_lobby("yuri", None, Some(dir));
    assert_eq!((pinned.speed, pinned.faction), (4, 2));
    assert_eq!(pinned.setup.rows[2].cpu, 3);
}

#[test]
fn offscreen_capture_must_be_bounded() {
    let root = temp_dir("offscreen");
    for flags in [&["--offscreen"][..], &["--frames=0", "--offscreen"]] {
        assert!(parse_from(args(flags), Some(root.clone().into_os_string())).is_err());
    }
    let cfg = parse_from(
        args(&["--offscreen", "--frames", "3"]),
        Some(root.into_os_string()),
    )
    .unwrap();
    assert!(cfg.offscreen);
    assert_eq!(cfg.frames, Some(3));
}

#[test]
fn present_mode_switch_parses_known_modes_and_rejects_invalid_or_offscreen() {
    let root = temp_dir("present-mode");
    let assets = root.to_str().unwrap();
    let cases = [
        ("fifo", PresentMode::Fifo),
        ("FIFO", PresentMode::Fifo),
        ("mailbox", PresentMode::Mailbox),
        ("immediate", PresentMode::Immediate),
        ("fifo_relaxed", PresentMode::FifoRelaxed),
        ("auto_vsync", PresentMode::AutoVsync),
        ("auto_no_vsync", PresentMode::AutoNoVsync),
    ];
    for (raw, expected) in cases {
        let cfg = parse_from(
            args(&["--assets", assets, "--frames", "240", "--present-mode", raw]),
            None,
        )
        .unwrap();
        assert_eq!(cfg.present_mode, expected);
        let eq_cfg = parse_from(
            args(&["--assets", assets, &format!("--present-mode={raw}")]),
            None,
        )
        .unwrap();
        assert_eq!(eq_cfg.present_mode, expected);
    }
    let default_cfg = parse_from(args(&["--assets", assets]), None).unwrap();
    assert_eq!(default_cfg.present_mode, PresentMode::Fifo);
    assert!(default_cfg.receipt.is_none());

    let with_receipt = parse_from(
        args(&[
            "--assets",
            assets,
            "--frames",
            "240",
            "--present-mode",
            "mailbox",
            "--receipt",
            "/tmp/rera21-receipt.json",
        ]),
        None,
    )
    .unwrap();
    assert_eq!(
        with_receipt.receipt.as_deref(),
        Some(Path::new("/tmp/rera21-receipt.json"))
    );

    assert!(
        parse_from(
            args(&["--assets", assets, "--present-mode", "adaptive"]),
            None
        )
        .is_err()
    );
    assert!(
        parse_from(
            args(&[
                "--assets",
                assets,
                "--offscreen",
                "--frames",
                "10",
                "--present-mode",
                "fifo"
            ]),
            None
        )
        .is_err()
    );
}

#[test]
fn defaults_with_explicit_assets() {
    let root = temp_dir("defaults");
    let cfg = parse_from(args(&["--assets", root.to_str().unwrap()]), None).unwrap();
    assert_eq!(cfg.roots, vec![root]);
    assert_eq!(cfg.profile, "yuri");
    assert_eq!(cfg.map, default_map_for_profile("yuri"));
    assert_eq!(cfg.map, "XMP29U2.map");
    assert!(!cfg.campaign);
    assert!(!cfg.direct);
    assert!(!cfg.offscreen);
    assert_eq!(cfg.faction, 0);
    assert_eq!(cfg.speed, 6);
    assert_eq!(cfg.frames, None);
    assert_eq!(cfg.snapshot, None);
    assert_eq!(cfg.script, None);
    assert_eq!(cfg.setup.seed, None);
    assert_eq!(cfg.setup.credits, 10_000);
    assert_eq!(cfg.setup.unit_count, 10);
    assert_eq!(cfg.setup.flags, [true, true, true, false, true]);
    assert_eq!(cfg.setup.rows[0].country, 0);
    assert_eq!(cfg.setup.rows[0].color, 0);
    assert_eq!(cfg.setup.rows[0].cpu, 0);
    assert_eq!(cfg.setup.rows[1].cpu, 2);
    assert_eq!(cfg.setup.rows[1].country, 10);
    for seat in &cfg.setup.rows[2..] {
        assert_eq!(seat.cpu, 0);
    }
}

#[test]
fn profile_selects_stock_or_expansion_default_map() {
    assert_eq!(default_map_for_profile("yuri"), "XMP29U2.map");
    assert_eq!(default_map_for_profile("ra2"), "MP29U2.map");
    assert_eq!(default_map_for_profile("RA2"), "MP29U2.map");
    let root = temp_dir("profile-map");
    let root_s = root.to_str().unwrap().to_string();
    let yuri = parse_from(args(&["--assets", &root_s]), None).unwrap();
    assert_eq!(yuri.map, "XMP29U2.map");
    let ra2 = parse_from(args(&["--assets", &root_s, "--profile=ra2"]), None).unwrap();
    assert_eq!(ra2.profile, "ra2");
    assert_eq!(ra2.map, "MP29U2.map");
    // Profile after other flags still picks the pack default when --map is absent.
    let late = parse_from(
        args(&["--assets", &root_s, "--direct", "--profile", "ra2"]),
        None,
    )
    .unwrap();
    assert!(late.direct);
    assert_eq!(late.map, "MP29U2.map");
}

#[test]
fn explicit_map_is_never_replaced_by_profile_default() {
    let root = temp_dir("explicit-map");
    let root_s = root.to_str().unwrap().to_string();
    let keep = parse_from(
        args(&["--assets", &root_s, "--profile=ra2", "--map", "XMP29U2.map"]),
        None,
    )
    .unwrap();
    assert_eq!(keep.profile, "ra2");
    assert_eq!(keep.map, "XMP29U2.map");
    let mission = parse_from(
        args(&[
            "--assets",
            &root_s,
            "--profile=ra2",
            "--map=all01.map",
            "--campaign",
        ]),
        None,
    )
    .unwrap();
    assert!(mission.campaign);
    assert!(!mission.faction_pinned);
    assert_eq!(mission.map, "all01.map");
    // Order: --map before --profile must still keep the explicit path.
    let ordered = parse_from(
        args(&["--assets", &root_s, "--map=custom.mpr", "--profile=yuri"]),
        None,
    )
    .unwrap();
    assert_eq!(ordered.map, "custom.mpr");
    assert_ne!(ordered.map, default_map_for_profile("yuri"));
}

#[test]
fn setup_default_matches_skirmish_seed() {
    let setup = Setup::default();
    assert_eq!(setup.credits, 10_000);
    assert_eq!(setup.unit_count, 10);
    assert_eq!(setup.flags, [true, true, true, false, true]);
    assert_eq!(
        setup.rows[0],
        Seat {
            cpu: 0,
            country: 0,
            color: 0,
            start: 0,
            team: 0,
        }
    );
    // Unsaved lobby: first computer is medium; remaining seats stay closed.
    assert_eq!(setup.rows[1].cpu, 2);
    assert_eq!(setup.rows[1].country, 10);
    assert_eq!(setup.rows[1].color, crate::seat_color::RANDOM_COLOR);
    assert_eq!(setup.rows[2], Seat::default());
    assert_eq!(setup.rows[7], Seat::default());
    for seat in &setup.rows[2..] {
        assert_eq!(seat.cpu, 0);
    }
}

#[test]
fn faction_sets_chief_country_to_america_russia_or_yuri() {
    let root = temp_dir("faction-country");
    let root_s = root.to_str().unwrap().to_string();
    let allied = parse_from(args(&["--assets", &root_s, "--faction", "0"]), None).unwrap();
    assert_eq!(allied.faction, 0);
    assert!(allied.faction_pinned);
    assert_eq!(allied.setup.rows[0].country, 0);
    let soviet = parse_from(args(&["--assets", &root_s, "--faction=1"]), None).unwrap();
    assert_eq!(soviet.faction, 1);
    assert_eq!(soviet.setup.rows[0].country, 4);
    let yuri = parse_from(args(&["--assets", &root_s, "--faction", "2"]), None).unwrap();
    assert_eq!(yuri.faction, 2);
    assert_eq!(yuri.setup.rows[0].country, 9);
    // Other seats and setup fields stay on defaults.
    assert_eq!(yuri.setup.rows[1].cpu, 2);
    assert_eq!(yuri.setup.rows[1].country, 10);
    assert_eq!(yuri.setup.credits, 10_000);
    assert_eq!(yuri.speed, 6);
}

#[test]
fn repeated_assets_and_flags() {
    let a = temp_dir("a");
    let b = temp_dir("b");
    let cfg = parse_from(
        args(&[
            "--assets",
            a.to_str().unwrap(),
            "--assets",
            b.to_str().unwrap(),
            "--profile=ra2",
            "--map",
            "SOV01T.map",
            "--campaign",
            "--direct",
            "--speed=3",
            "--faction",
            "1",
            "--frames=12",
            "--snapshot",
            "out.png",
            "--script=play.txt",
        ]),
        None,
    )
    .unwrap();
    assert_eq!(cfg.roots, vec![a, b]);
    assert_eq!(cfg.profile, "ra2");
    assert_eq!(cfg.map, "SOV01T.map");
    assert!(cfg.campaign);
    assert!(cfg.direct);
    assert_eq!(cfg.speed, 3);
    assert_eq!(cfg.faction, 1);
    assert_eq!(cfg.setup.rows[0].country, 4);
    assert_eq!(cfg.frames, Some(12));
    assert_eq!(cfg.snapshot.as_deref(), Some(Path::new("out.png")));
    assert_eq!(cfg.script.as_deref(), Some(Path::new("play.txt")));
}

#[test]
fn assets_env_split_paths_when_cli_omitted() {
    let a = temp_dir("env-a");
    let b = temp_dir("env-b");
    let joined = env::join_paths([a.as_os_str(), b.as_os_str()]).unwrap();
    let cfg = parse_from(args(&[]), Some(joined)).unwrap();
    assert_eq!(cfg.roots, vec![a, b]);
}

#[test]
fn cli_assets_override_env() {
    let cli = temp_dir("cli");
    let env_root = temp_dir("env");
    let joined = env::join_paths([env_root.as_os_str()]).unwrap();
    let cfg = parse_from(args(&["--assets", cli.to_str().unwrap()]), Some(joined)).unwrap();
    assert_eq!(cfg.roots, vec![cli]);
}

#[test]
fn rejects_illegal_values() {
    let root = temp_dir("bad");
    let root_s = root.to_str().unwrap().to_string();
    assert!(parse_from(args(&["--profile", "nope"]), None).is_err());
    assert!(parse_from(args(&["--speed", "10"]), None).is_err());
    assert!(parse_from(args(&["--faction=3"]), None).is_err());
    assert!(parse_from(args(&["--assets", "/no/such/rera21-assets"]), None).is_err());
    assert!(parse_from(args(&["--assets"]), None).is_err());
    assert!(parse_from(args(&["--frames", "-1"]), None).is_err());
    assert!(parse_from(args(&["--mystery"]), None).is_err());
    assert!(parse_from(args(&["orphan"]), None).is_err());
    assert!(parse_from(args(&["--speed", "0", "--assets", &root_s]), None).is_ok());
    assert!(parse_from(args(&["--speed", "9", "--assets", &root_s]), None).is_ok());
    assert!(parse_from(args(&["--faction", "0", "--assets", &root_s]), None).is_ok());
    // Default profile is yuri: faction 2 (Yuri) remains legal.
    assert!(parse_from(args(&["--faction", "2", "--assets", &root_s]), None).is_ok());
    // RA2 has no Yuri kit — faction 2 must fail even though the raw range is 0..2.
    let err = parse_from(
        args(&["--assets", &root_s, "--profile=ra2", "--faction", "2"]),
        None,
    )
    .unwrap_err();
    assert!(err.contains("--faction"));
    assert!(err.contains("ra2"));
    assert!(
        parse_from(
            args(&["--assets", &root_s, "--profile=ra2", "--faction", "1"]),
            None
        )
        .is_ok()
    );
}

#[test]
fn speed_nine_is_accepted_local_extreme() {
    let root = temp_dir("speed-nine");
    let root_s = root.to_str().unwrap().to_string();
    let cfg = parse_from(args(&["--assets", &root_s, "--speed=9"]), None).unwrap();
    assert_eq!(cfg.speed, 9);
    let maxed = parse_from(args(&["--assets", &root_s, "--speed", "9"]), None).unwrap();
    assert_eq!(maxed.speed, 9);
}

#[test]
fn empty_env_assets_errors() {
    let err = parse_from(args(&[]), Some(std::ffi::OsString::new())).unwrap_err();
    assert!(err.contains("RERA21_ASSETS"));
}

#[test]
fn side_for_row_maps_human_first_cpu_and_extra_seats() {
    assert_eq!(Setup::side_for_row(0), 0);
    assert_eq!(Setup::side_for_row(1), 1);
    assert_eq!(Setup::side_for_row(2), 4);
    assert_eq!(Setup::side_for_row(3), 5);
    assert_eq!(Setup::side_for_row(7), 9);
    assert_eq!(Setup::side_for_row(99), 101);
    assert_eq!(Setup::side_for_row(159), 161);
}

#[test]
fn resolved_colors_skip_closed_reserve_fixed_then_fill_random() {
    let mut setup = Setup::default();
    // Closed row 2 must stay None even with a leftover color value.
    setup.rows[2].color = 3;
    setup.rows[2].cpu = 0;

    let colors = setup.resolved_colors();
    assert_eq!(colors[0], Some(0));
    assert_eq!(colors[1], Some(1)); // random seat takes first free after fixed 0
    assert_eq!(colors[2], None);
    assert_eq!(colors[3], None);
    assert_eq!(colors[4], None);

    // Later fixed color 3 must survive an earlier random seat.
    setup.rows[0].color = 8;
    setup.rows[1].cpu = 1;
    setup.rows[1].color = 3;
    let colors = setup.resolved_colors();
    assert_eq!(colors[1], Some(3));
    assert_eq!(colors[0], Some(0));
    assert_ne!(colors[0], Some(3));

    // Conflict on a fixed color: first seat keeps it, later seat gets leftover.
    setup.rows[0].color = 2;
    setup.rows[1].color = 2;
    setup.rows[3].cpu = 2;
    setup.rows[3].color = 8;
    let colors = setup.resolved_colors();
    assert_eq!(colors[0], Some(2));
    assert_eq!(colors[1], Some(0));
    assert_eq!(colors[5], Some(1)); // row 3 → side 5
    assert_eq!(colors[4], None); // closed row 2 → side 4
}

#[test]
fn allied_to_player_requires_matching_nonzero_team() {
    let mut setup = Setup::default();
    setup.rows[0].team = 0;
    setup.rows[1].team = 1;
    assert!(setup.allied_to_player(0));
    assert!(!setup.allied_to_player(1));

    setup.rows[0].team = 2;
    setup.rows[1].team = 2;
    assert!(setup.allied_to_player(1));

    setup.rows[1].team = 3;
    assert!(!setup.allied_to_player(1));
    // Closed / unused sides are never allies.
    assert!(!setup.allied_to_player(4));
    assert!(!setup.allied_to_player(3));
}

#[test]
fn seed_flag_overrides_map_hash_for_match_seed() {
    let root = temp_dir("seed-flag");
    let root_s = root.to_str().unwrap().to_string();
    let cfg = parse_from(
        args(&["--assets", &root_s, "--map", "XMP29U2.map", "--seed", "42"]),
        None,
    )
    .unwrap();
    assert_eq!(cfg.setup.seed, Some(42));
    assert_eq!(cfg.match_seed(), 42);
    let hashed = parse_from(args(&["--assets", &root_s, "--map", "XMP29U2.map"]), None).unwrap();
    assert_eq!(hashed.setup.seed, None);
    assert_eq!(hashed.match_seed(), crc32fast::hash(b"XMP29U2.map"));
    assert_ne!(hashed.match_seed(), 42);
}

#[test]
fn recordable_skirmish_seed_arms_once_skips_seed_frames_campaign() {
    let root = temp_dir("recordable-seed");
    let root_s = root.to_str().unwrap().to_string();
    let mut interactive =
        parse_from(args(&["--assets", &root_s, "--map", "XMP29U2.map"]), None).unwrap();
    assert_eq!(interactive.setup.seed, None);
    interactive.ensure_recordable_skirmish_seed(77);
    assert_eq!(interactive.setup.seed, Some(77));
    assert_eq!(interactive.match_seed(), 77);
    // Second arm must not overwrite an already-recorded seed.
    interactive.ensure_recordable_skirmish_seed(99);
    assert_eq!(interactive.setup.seed, Some(77));

    let mut explicit = parse_from(
        args(&["--assets", &root_s, "--map", "XMP29U2.map", "--seed", "42"]),
        None,
    )
    .unwrap();
    explicit.ensure_recordable_skirmish_seed(77);
    assert_eq!(explicit.setup.seed, Some(42));
    assert_eq!(explicit.match_seed(), 42);

    let mut frames = parse_from(
        args(&["--assets", &root_s, "--map", "XMP29U2.map", "--frames", "3"]),
        None,
    )
    .unwrap();
    frames.ensure_recordable_skirmish_seed(77);
    assert_eq!(frames.setup.seed, None);
    assert_eq!(frames.match_seed(), crc32fast::hash(b"XMP29U2.map"));

    let mut campaign = parse_from(
        args(&["--assets", &root_s, "--map", "all01umd.map", "--campaign"]),
        None,
    )
    .unwrap();
    campaign.ensure_recordable_skirmish_seed(77);
    assert_eq!(campaign.setup.seed, None);
}

#[test]
fn resolve_random_countries_matches_exported_random_stream() {
    let mut setup = Setup::default();
    setup.rows[1].country = RANDOM_COUNTRY;
    let count = country_count_for_profile("yuri");
    let seed = 12345u32;
    let filled = setup.resolve_random_countries(seed, count);
    let mut rng = Random::from_seed(seed);
    let expected = rng.range_inclusive(0, u32::from(count.saturating_sub(1))) as u8;
    assert_eq!(filled[1], expected);
    assert_eq!(filled[0], 0);
}

#[test]
fn resolve_random_countries_uses_seed_keeps_fixed_and_closed() {
    let mut setup = Setup::default();
    setup.rows[0].country = 4; // fixed Soviet
    setup.rows[1].country = RANDOM_COUNTRY;
    setup.rows[1].cpu = 2;
    setup.rows[2].cpu = 1;
    setup.rows[2].country = RANDOM_COUNTRY;
    setup.rows[3].cpu = 0;
    setup.rows[3].country = RANDOM_COUNTRY; // closed — untouched
    let count = country_count_for_profile("yuri");
    assert_eq!(count, 10);
    let a = setup.resolve_random_countries(7, count);
    let b = setup.resolve_random_countries(7, count);
    assert_eq!(a, b);
    assert_eq!(a[0], 4);
    assert_ne!(a[1], RANDOM_COUNTRY);
    assert!(a[1] < count);
    assert_ne!(a[2], RANDOM_COUNTRY);
    assert!(a[2] < count);
    assert_eq!(a[3], RANDOM_COUNTRY);
    // Different seed must be able to change a random seat (not seat-row locked).
    let other = setup.resolve_random_countries(99_001, count);
    assert_eq!(other[0], 4);
    assert!(other[1] < count);
    // Seat-row stand-in would force row1 → 1; a real draw must not always do that.
    let mut saw_non_row = false;
    for seed in [1u32, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12] {
        let c = setup.resolve_random_countries(seed, count);
        if c[1] != 1 {
            saw_non_row = true;
            break;
        }
    }
    assert!(
        saw_non_row,
        "random country must not stay locked to seat row"
    );
    setup.apply_countries(&a);
    assert_eq!(setup.rows[0].country, 4);
    assert_eq!(setup.rows[1].country, a[1]);
    assert_eq!(setup.rows[3].country, RANDOM_COUNTRY);
}

#[test]
fn ra2_country_pool_excludes_yuri_index_from_random_draws() {
    let mut setup = Setup::default();
    setup.rows[1].country = RANDOM_COUNTRY;
    let count = country_count_for_profile("ra2");
    assert_eq!(count, 9);
    for seed in 0..64u32 {
        let c = setup.resolve_random_countries(seed, count);
        assert!(c[1] < 9, "ra2 random must stay in 0..8");
    }
}

#[test]
fn faction_for_country_matches_kits() {
    assert_eq!(faction_for_country(0), 0);
    assert_eq!(faction_for_country(4), 1);
    assert_eq!(faction_for_country(9), 2);
    assert_eq!(faction_for_country(RANDOM_COUNTRY), 0);
}

#[test]
fn ra2_country_pool_rejects_yuri_faction_and_maps_dropdown() {
    assert_eq!(country_count_for_profile("ra2"), 9);
    assert_eq!(country_count_for_profile("yuri"), 10);
    assert_eq!(max_faction_for_profile("ra2"), 1);
    assert_eq!(max_faction_for_profile("yuri"), 2);
    assert_eq!(country_dropdown_len("ra2"), 10);
    assert_eq!(country_dropdown_len("yuri"), 11);

    // Last dropdown row is always the shared random sentinel (not country_count).
    assert_eq!(country_from_dropdown("ra2", 9), RANDOM_COUNTRY);
    assert_eq!(country_from_dropdown("ra2", 8), 8); // Korea
    assert_eq!(country_from_dropdown("yuri", 9), 9); // Yuri
    assert_eq!(country_from_dropdown("yuri", 10), RANDOM_COUNTRY);

    assert!(seat_country_valid("ra2", 8));
    assert!(seat_country_valid("ra2", RANDOM_COUNTRY));
    assert!(!seat_country_valid("ra2", 9)); // Yuri index is out of RA2 pool
    assert!(seat_country_valid("yuri", 9));
    assert!(seat_country_valid("yuri", RANDOM_COUNTRY));

    assert_eq!(country_display_index("ra2", 8), 8);
    assert_eq!(country_display_index("ra2", RANDOM_COUNTRY), 10);
    assert_eq!(country_display_index("ra2", 9), 10); // hide invalid Yuri as ???
    assert_eq!(country_display_index("yuri", 9), 9);
    assert_eq!(country_display_index("yuri", RANDOM_COUNTRY), 10);

    let root = temp_dir("ra2-faction");
    let root_s = root.to_str().unwrap().to_string();
    // Order-independent: faction before profile still rejects Yuri on RA2.
    let err = parse_from(
        args(&["--assets", &root_s, "--faction=2", "--profile", "ra2"]),
        None,
    )
    .unwrap_err();
    assert!(err.contains("ra2"));
    let soviet = parse_from(
        args(&["--assets", &root_s, "--faction=1", "--profile=ra2"]),
        None,
    )
    .unwrap();
    assert_eq!(soviet.faction, 1);
    assert_eq!(soviet.setup.rows[0].country, 4);
    assert!(seat_country_valid("ra2", soviet.setup.rows[0].country));
}

#[test]
fn explicit_mod_launch_is_unambiguous_and_cannot_name_a_path() {
    let root = tempfile::tempdir().unwrap();
    let parse = |flags: &[&str]| {
        parse_with_profile(
            args(flags),
            Some(root.path().to_owned().into_os_string()),
            None,
            None,
        )
    };
    let digest = "AB".repeat(32);
    let selected = parse(&["--direct", "--profile", "ra2", "--mod", &digest]).unwrap();
    assert_eq!(selected.mod_id, Some(digest.to_ascii_lowercase()));
    assert!(!selected.manage_mods);
    assert!(parse(&["--vanilla"]).unwrap().mod_id.is_none());
    assert!(parse(&["--manage-mods"]).unwrap().manage_mods);
    assert!(parse(&["--direct", "--manage-mods"]).is_err());
    assert!(parse(&["--mod", "../other"]).is_err());
    assert!(parse(&["--mod", &digest, "--mod", &digest]).is_err());
    assert!(parse(&["--vanilla", "--mod", &digest]).is_err());
    assert!(parse(&["--manage-assets", "--mod", &digest]).is_err());
}

#[test]
fn direct_campaign_accepts_the_menu_difficulty_levels() {
    let root = temp_dir("campaign-level");
    let parse = |flags: &[&str]| parse_from(args(flags), Some(root.clone().into_os_string()));
    assert_eq!(
        parse(&["--campaign", "--direct"]).unwrap().difficulty,
        Difficulty::Normal
    );
    for level in [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard] {
        let cfg = parse(&["--campaign", "--direct", "--difficulty", level.key()]).unwrap();
        assert_eq!(cfg.difficulty, level);
        assert!(cfg.campaign && cfg.direct);
    }
    assert_eq!(
        parse(&["--campaign", "--difficulty=HARD"])
            .unwrap()
            .difficulty,
        Difficulty::Hard
    );
    assert!(parse(&["--campaign", "--difficulty"]).is_err());
    assert!(parse(&["--campaign", "--difficulty=random"]).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn campaign_speed_is_independent_of_skirmish_and_respects_launch_options() {
    let root = temp_dir("speed-by-mode");
    let parse =
        |flags: &[&str]| parse_from(args(flags), Some(root.clone().into_os_string())).unwrap();
    for profile in ["ra2", "yuri"] {
        let mut cfg = parse(&["--profile", profile]);
        assert_eq!(cfg.local_speed(), 6);
        cfg.set_local_speed(8);
        cfg.campaign = true;
        assert_eq!(cfg.local_speed(), 6);
        cfg.set_local_speed(2);
        cfg.campaign = false;
        assert_eq!(cfg.local_speed(), 8);
        cfg.campaign = true;
        assert_eq!(cfg.local_speed(), 2);
        let direct = parse(&["--profile", profile, "--direct", "--campaign"]);
        assert_eq!(direct.local_speed(), 6);
    }
    assert_eq!(parse(&["--speed=4", "--campaign"]).local_speed(), 4);
    assert_eq!(parse(&["--campaign", "--speed", "0"]).local_speed(), 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn generated_roster_starts_full_and_keeps_edits_when_rerolled() {
    let root = temp_dir("large-seats");
    let mut cfg = parse_from(
        args(&[
            "--direct",
            "--map=rmg-v1-160-1.rmg",
            "--assets",
            root.to_str().unwrap(),
        ]),
        None,
    )
    .unwrap();
    let setup = &mut cfg.setup;
    assert!(valid_rows(&setup.rows, "yuri", 160));
    assert_eq!(setup.rows.iter().filter(|r| r.cpu > 0).count(), 159);
    for team in 1..=20 {
        assert_eq!(setup.rows.iter().filter(|r| r.team == team).count(), 8);
    }
    setup.rows[159].color = 8;
    setup.rows[158].cpu = 0;
    setup.populate_generated(160);
    let colors = setup.resolved_colors();
    assert_eq!(colors[160], None);
    assert_eq!(colors[161], Some(8));
    assert_eq!(
        colors
            .iter()
            .flatten()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        159
    );
    assert!(!valid_rows(&setup.rows, "ra2", 8));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn ios_unknown_arg_skipper_consumes_flag_value_pairs_only() {
    let flags = args(&[
        "-NSDocumentRevisionsDebugMode",
        "YES",
        "-psn_0_123",
        "--direct",
    ]);
    let mut i = 0;
    skip_unknown_ios_arg(&flags, &mut i);
    assert_eq!(i, 1);
    i += 1;
    skip_unknown_ios_arg(&flags, &mut i);
    assert_eq!(i, 2);
}
