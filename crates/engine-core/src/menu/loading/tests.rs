use super::*;

#[test]
fn country_assets_follow_index_and_ra2_shared_palette() {
    let (shp0, pal_y) = country_assets(0, "yuri");
    assert_eq!(shp0, "ls800ustates.shp");
    assert_eq!(pal_y, "mplsu.pal");
    let (shp9, pal9) = country_assets(9, "yuri");
    assert_eq!(shp9, "ls800yuri.shp");
    assert_eq!(pal9, "mpyls.pal");
    let (_, pal_ra2) = country_assets(5, "ra2");
    assert_eq!(pal_ra2, "mpls.pal");
    let (shp_hi, _) = country_assets(99, "yuri");
    assert_eq!(shp_hi, "ls800yuri.shp");
}

#[test]
fn campaign_progress_width_clamps_and_scales_to_456() {
    assert_eq!(campaign_progress_width(0), 0);
    assert_eq!(campaign_progress_width(50), 228);
    assert_eq!(campaign_progress_width(100), 456);
    assert_eq!(campaign_progress_width(200), 456);
}

#[test]
fn scenario_metadata_uses_authored_labels_palette_and_local_coordinates() {
    let ini=Ini::parse(b"[odd.map]\nLSLoadMessage=title\nLSLoadBriefing=intro\nBriefing=orders\nLS800BkgdName=custom.shp\nLS800BkgdPal=night.pal\nLS800BriefLocX=78\nLS800BriefLocY=100\n[other.map]\nLS800BkgdName=LS800S10.SHP").unwrap();
    let m = MissionInfo::from_ini(&ini, "dir/ODD.MAP");
    assert_eq!(
        (&*m.title, &*m.load_brief, &*m.brief),
        ("title", "intro", "orders")
    );
    assert_eq!(
        (&*m.background, &*m.palette, m.origin),
        ("custom.shp", "night.pal", (78, 140))
    );
    assert_eq!(
        MissionInfo::from_ini(&ini, "other.map").palette,
        "ldscrns.pal"
    );
    assert!(
        MissionInfo::from_ini(&ini, "unknown.map")
            .background
            .is_empty()
    );
}

#[test]
fn seat_active_keeps_human_and_cpu_only() {
    let mut cfg = skirmish_config();
    cfg.setup.lan_humans = 0b101;
    cfg.setup.lan_local = 2;
    cfg.setup.lan_names = vec!["Host".into(), String::new(), "Guest".into()];
    let seats = collect_seats(&cfg, &HashMap::new(), 8, &Default::default(), "offline");
    assert_eq!(seats.len(), 3);
    assert_eq!(seats[0].name, "Host");
    assert!(seats[0].human && !seats[0].local);
    assert_eq!(seats[1].name, CPU_LABELS[2]);
    assert!(!seats[1].human);
    assert_eq!(seats[2].name, "Guest");
    assert!(seats[2].local && seats[2].human);
}

#[test]
fn accents_split_allied_soviet_yuri() {
    assert_eq!(accent_for_country(0), ALLIED_ACCENT);
    assert_eq!(accent_for_country(8), ALLIED_ACCENT);
    assert_eq!(accent_for_country(4), SOVIET_ACCENT);
    assert_eq!(accent_for_country(9), YURI_ACCENT);
}

fn skirmish_config() -> Config {
    Config {
        lobby_launch: Default::default(),
        manage_mods: false,
        mod_id: None,
        roots: vec![],
        profile: "yuri".into(),
        map: "load.map".into(),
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
        setup: Setup::default(),
    }
}

#[test]
fn loading_name_changes_only_the_local_label() {
    let mut cfg = skirmish_config();
    cfg.setup.rows[1].cpu = 2;
    let seed = cfg.match_seed();
    let countries = skirmish_countries(&cfg);
    for name in ["RERA2100042", "Test Pilot"] {
        let seats = collect_seats(&cfg, &HashMap::new(), 2, &Default::default(), name);
        assert_eq!(seats.len(), 2);
        assert_eq!(seats[0].name, name);
        assert_eq!(seats[1].name, CPU_LABELS[2]);
        assert_eq!(cfg.match_seed(), seed);
        assert_eq!(skirmish_countries(&cfg), countries);
    }
}

#[test]
fn skirmish_countries_follow_match_seed_not_seat_row() {
    let mut cfg = skirmish_config();
    cfg.setup.seed = Some(77);
    cfg.setup.rows[0].country = crate::config::RANDOM_COUNTRY;
    cfg.setup.rows[1].country = crate::config::RANDOM_COUNTRY;
    let a = skirmish_countries(&cfg);
    let b = skirmish_countries(&cfg);
    assert_eq!(a, b);
    assert_ne!(a[0], crate::config::RANDOM_COUNTRY);
    assert!(a[0] < 10);
    assert!(a[1] < 10);
    // Not locked to seat index.
    let mut differed = false;
    for seed in 1..40u32 {
        cfg.setup.seed = Some(seed);
        let c = skirmish_countries(&cfg);
        if c[1] != 1 {
            differed = true;
            break;
        }
    }
    assert!(differed);
}

#[test]
fn briefing_wrap_boxes_fit_cjk_latin_newline_and_long_word() {
    let adv = |ch: char| {
        if ch == ' ' {
            4
        } else if ch == '\n' || ch == '\r' {
            0
        } else if (ch as u32) > 0x7f {
            14
        } else {
            8
        }
    };
    // Skirmish 394×~46: CJK wraps by glyph (28 glyphs × 14px > 394).
    let skirmish = "这是一段会在遭遇战说明区域按像素宽度折行的中文加载简介文字";
    let sk = super::super::font::wrap_plain(skirmish, 394, adv);
    assert!(sk.len() >= 2, "expected CJK wrap inside 394, got {sk:?}");
    for line in &sk {
        let w: i32 = line.chars().map(adv).sum();
        assert!(w <= 394, "skirmish line wider than 394: {line:?} ({w})");
    }
    // ~46px / 15px line step → about 3 visible rows before the loading strip.
    assert!(
        sk.len() <= 3,
        "skirmish box holds about 3 lines, got {}",
        sk.len()
    );

    // Campaign 730×~70: preserve CSF newline; Latin wraps on words.
    let campaign = "任务目标：摧毁敌军基地。\nDestroy the enemy base before reinforcements arrive.";
    let camp = super::super::font::wrap_plain(campaign, 730, adv);
    assert!(camp.iter().any(|l| l.contains("摧毁")));
    assert!(camp.iter().any(|l| l.contains("Destroy")));
    assert!(
        camp.len() >= 2,
        "CSF newline must yield separate runs: {camp:?}"
    );

    // Overlong token splits per character inside the campaign width.
    let long = "A".repeat(200);
    let broken = super::super::font::wrap_plain(&long, 730, adv);
    assert!(broken.len() >= 2);
    for line in &broken {
        let w: i32 = line.chars().map(adv).sum();
        assert!(w <= 730, "long-word line wider than 730: {w}");
    }
}

fn test_screen() -> LoadingScreen {
    LoadingScreen {
        campaign: false,
        logic: RefCell::new(Canvas {
            labels: Default::default(),
            w: LOGIC_W as usize,
            h: LOGIC_H as usize,
            pixels: vec![0; (LOGIC_W as usize) * (LOGIC_H as usize) * 4],
        }),
        background: None,
        preview: None,
        map_label: "Test Map".into(),
        country_heading: "美國".into(),
        special_unit: String::new(),
        briefing: String::new(),
        loading_text: "加载中...".into(),
        waiting_text: "等待玩家",
        accent: ALLIED_ACCENT,
        seats: vec![SeatLine {
            row: 0,
            number: "1".into(),
            name: "Test Pilot".into(),
            color: crate::art::SeatPalette::default().0[0],
            team: "小队: --".into(),
            start: "位置: --".into(),
            local: true,
            human: true,
        }],
        title_art: None,
        mission_art: None,
        border_art: None,
        progress_frame: None,
        campaign_title: String::new(),
        campaign_briefing: String::new(),
        brief_origin: (0, 0),
    }
}

#[test]
fn empty_skirmish_draw_presents_without_art() {
    let screen = test_screen();
    let mut phys = Canvas::new();
    screen.draw(&mut phys, 37);
    // Local percent must paint into the logical buffer path (non-empty canvas).
    assert!(phys.pixels.iter().any(|b| *b != 0));
    screen.draw(&mut phys, 100);
}

#[test]
fn campaign_draw_crops_progress_by_frame_width() {
    let mut frame_px = vec![0u8; 456 * 25 * 4];
    for px in as_pixels_mut(&mut frame_px) {
        px.copy_from_slice(&[200, 40, 40, 255]);
    }
    let screen = LoadingScreen {
        campaign: true,
        logic: RefCell::new(Canvas {
            labels: Default::default(),
            w: LOGIC_W as usize,
            h: LOGIC_H as usize,
            pixels: vec![0; (LOGIC_W as usize) * (LOGIC_H as usize) * 4],
        }),
        background: None,
        preview: None,
        map_label: "ALL01".into(),
        country_heading: String::new(),
        special_unit: String::new(),
        briefing: String::new(),
        loading_text: String::new(),
        waiting_text: "",
        accent: WHITE,
        seats: Vec::new(),
        title_art: None,
        mission_art: None,
        border_art: None,
        progress_frame: Some(Image::new(456, 25, frame_px)),
        campaign_title: "mission".into(),
        campaign_briefing: String::new(),
        brief_origin: (0, 0),
    };
    let mut phys = Canvas::new();
    screen.draw(&mut phys, 25);
    assert_eq!(campaign_progress_width(25), 114);
    assert!(phys.pixels.iter().any(|b| *b != 0));
}

#[test]
fn lan_tracks_room_rows_across_vacancies_and_waits_only_for_other_people() {
    let mut cfg = skirmish_config();
    cfg.setup.lan_humans = 0b10101;
    cfg.setup.lan_local = 2;
    let mut screen = test_screen();
    screen.seats = collect_seats(&cfg, &HashMap::new(), 5, &Default::default(), "Guest");
    let progress = [100, 0, 30, 0, 45];
    assert_eq!(screen.seats.len(), 4);
    assert_eq!(screen.seats[0].percent(60, &progress), 100);
    assert_eq!(screen.seats[2].percent(60, &progress), 60);
    assert_eq!(screen.seats[3].percent(60, &progress), 45);
    assert_eq!(screen.seats[3].percent(60, &progress[..4]), 0);
    assert_eq!(screen.loading_status(60, &progress), "加载中...");
    assert_eq!(screen.loading_status(100, &progress), "等待玩家");
    assert_eq!(
        screen.loading_status(100, &[100, 0, 100, 0, 100]),
        "加载中..."
    );
    assert_eq!(screen.loading_status(100, &[]), "加载中...");
    let mut canvas = Canvas::new();
    screen.draw_lan(&mut canvas, 60, &progress);
    let color = screen.seats[3].color;
    let logic = screen.logic.borrow();
    let at = |x: i32| {
        let y = STATUS_Y + 3 + 3 * STATUS_ROW_H + 5;
        let off = ((y * LOGIC_W + STATUS_X + 3 + 140 + x) * 4) as usize;
        &logic.pixels[off..off + 4]
    };
    assert_eq!(at(20), color);
    assert_ne!(at(40), color);
}

#[test]
fn cooperative_loading_paints_a_separate_bar_for_every_connected_player() {
    use rera21_profiles::seats::{ONLINE_INITIAL_SEATS, SOLO_MAX_SEATS};
    let mut cfg = skirmish_config();
    cfg.setup.populate_generated(SOLO_MAX_SEATS);
    cfg.setup.lan_humans = (1 << ONLINE_INITIAL_SEATS) - 1;
    cfg.setup.lan_local = ONLINE_INITIAL_SEATS - 1;
    cfg.setup.lan_names = vec!["A very long player name 中文".into(); ONLINE_INITIAL_SEATS];
    for seat in &mut cfg.setup.rows[..ONLINE_INITIAL_SEATS] {
        seat.cpu = 0;
    }
    let mut screen = test_screen();
    screen.seats = collect_seats(
        &cfg,
        &HashMap::new(),
        SOLO_MAX_SEATS,
        &Default::default(),
        "Guest",
    );
    assert_eq!(screen.seats.len(), SOLO_MAX_SEATS);
    let mut canvas = Canvas::new();
    let progress = [45; ONLINE_INITIAL_SEATS];
    screen.draw_lan(&mut canvas, 100, &progress);
    let logical = screen.logic.borrow();
    for (i, seat) in screen.seats.iter().take(ONLINE_INITIAL_SEATS).enumerate() {
        let x = STATUS_X + 7 + (i as i32 % 2) * 218 + 108;
        let y = STATUS_Y + 5 + (i as i32 / 2) * STATUS_ROW_H + 5;
        let filled = |dx: i32| {
            let off = ((y * LOGIC_W + x + dx) * 4) as usize;
            logical.pixels[off..off + 4] == seat.color
        };
        assert!(filled(12));
        assert_eq!(filled(48), seat.local);
    }
}
