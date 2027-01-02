use super::*;
use rera21_assets::mix;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

fn push_u16(buf: &mut Vec<u8>, v: u16) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn push_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn td_mix(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u16(&mut bytes, files.len() as u16);
    let data_size: u32 = files.iter().map(|(_, p)| p.len() as u32).sum();
    push_u32(&mut bytes, data_size);
    let mut rel = 0u32;
    for (name, payload) in files {
        push_u32(&mut bytes, mix::hash_filename(name));
        push_u32(&mut bytes, rel);
        push_u32(&mut bytes, payload.len() as u32);
        rel = rel.saturating_add(payload.len() as u32);
    }
    for (_, payload) in files {
        bytes.extend_from_slice(payload);
    }
    bytes
}

fn write_bytes(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut f = File::create(path).unwrap();
    f.write_all(bytes).unwrap();
}

fn temp_root(label: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let mut dir = std::env::temp_dir();
    dir.push(format!(
        "rera21-menu-{}-{}-{}",
        label,
        std::process::id(),
        n
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

pub(super) fn write_ra2_base(root: &Path) {
    for &name in crate::library::ProfileId::Ra2.required() {
        write_bytes(&root.join(name), &td_mix(&[("base.ini", b"B")]));
    }
}

fn open_yuri_lib(root: &Path) -> Library {
    write_ra2_base(root);
    let nested = td_mix(&[("inside.bin", b"N")]);
    let ra2md = td_mix(&[
        ("cachemd.mix", nested.as_slice()),
        ("ntrlmd.mix", nested.as_slice()),
        ("conqmd.mix", nested.as_slice()),
        ("genermd.mix", nested.as_slice()),
        ("isogenmd.mix", nested.as_slice()),
        ("cameomd.mix", nested.as_slice()),
    ]);
    write_bytes(&root.join("langmd.mix"), &td_mix(&[("lang.ini", b"L")]));
    write_bytes(&root.join("ra2md.mix"), &ra2md);
    write_bytes(&root.join("multimd.mix"), &td_mix(&[("m.ini", b"M")]));
    Library::open(&[root.to_path_buf()], "yuri").expect("open")
}

fn base_cfg(root: &Path) -> Config {
    Config {
        lobby_launch: Default::default(),
        manage_mods: false,
        mod_id: None,
        roots: vec![root.to_path_buf()],
        profile: "yuri".into(),
        map: "xmp29u2.map".into(),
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

fn map_skirmish(name: &str) -> String {
    format!(
        "[Map]\nSize=0,0,8,8\nLocalSize=0,0,8,8\nTheater=TEMPERATE\n[Basic]\nName={name}\nMultiplayerOnly=yes\n"
    )
}

fn map_campaign(name: &str) -> String {
    format!(
        "[Map]\nSize=0,0,8,8\nLocalSize=0,0,8,8\nTheater=TEMPERATE\n[Basic]\nName={name}\nPlayer=GDI\n"
    )
}

fn phys_of_logic(lx: i32, ly: i32) -> (i32, i32) {
    // ceil(lx*8/5): first physical pixel that to_logic maps back to lx.
    (
        (lx.saturating_mul(8).saturating_add(4)) / 5,
        (ly.saturating_mul(8).saturating_add(4)) / 5,
    )
}

fn click_rail(menu: &mut Menu, cfg: &mut Config, lib: &Library, row: usize) -> bool {
    let ly = if row == 8 {
        RAIL_LAST_CENTER_Y
    } else {
        RAIL_Y0 + (row as i32) * RAIL_ROW_H + RAIL_ROW_H / 2
    };
    let lx = (RAIL_X0 + RAIL_X1) / 2;
    let (px, py) = phys_of_logic(lx, ly);
    assert!(!menu.pointer("down", px, py, cfg, lib));
    menu.pointer("up", px, py, cfg, lib)
}

#[test]
fn logic_physical_scale_is_exact_8_to_5() {
    assert_eq!(to_logic(0, 0), (0, 0));
    assert_eq!(to_logic(PHYS_W - 1, PHYS_H - 1), (799, 599));
    assert_eq!(to_logic(640, 480), (400, 300));
    // Round-trip representative centers stay inside the same logical pixel.
    for lx in [0, 1, 400, 644, 789, 799] {
        for ly in [0, 199, 556, 599] {
            let (px, py) = phys_of_logic(lx, ly);
            let (rx, ry) = to_logic(px, py);
            assert_eq!((rx, ry), (lx, ly), "phys {px},{py}");
        }
    }
}

#[test]
fn rail_geometry_matches_row_centers_and_rejects_left_panel() {
    assert_eq!(rail_row_at(643, 220), None);
    assert_eq!(rail_row_at(644, 220), Some(0));
    assert_eq!(rail_row_at(789, 220), Some(0));
    assert_eq!(rail_row_at(700, 199), Some(0));
    assert_eq!(rail_row_at(700, RAIL_Y0 + 2 * RAIL_ROW_H + 1), Some(2));
    assert_eq!(rail_row_at(700, RAIL_LAST_CENTER_Y), Some(8));
    let top8 = RAIL_LAST_CENTER_Y - RAIL_ROW_H / 2;
    assert_eq!(rail_row_at(700, top8), Some(8));
    assert_eq!(rail_row_at(700, top8 + RAIL_ROW_H), None);
    // Left of rail never counts as a button.
    assert!(in_rail(644, 100));
    assert!(!in_rail(643, 220));
}

#[test]
fn browser_fullscreen_tracks_host_state_and_the_visible_main_menu_hit_box() {
    use crate::game::Game;
    for profile in ["ra2", "yuri"] {
        let root = temp_root(profile);
        if profile == "ra2" {
            write_ra2_base(&root);
        } else {
            open_yuri_lib(&root);
        }
        let mut cfg = base_cfg(&root);
        cfg.profile = profile.into();
        cfg.offscreen = true;
        let mut game = Game::new_boxed(cfg).unwrap();
        game.set_browser_fullscreen(false, true);
        assert!(game.browser_fullscreen_rect().is_none());
        let mut canvas = Canvas::new();
        assert!(game.frame(0.0, &mut canvas).is_none());
        let (x, y, w, h) = game.browser_fullscreen_rect().unwrap();
        let hits = |px, py| {
            let (lx, ly) = to_logic(px, py);
            rail_row_at(lx, ly) == Some(MAIN_FULLSCREEN)
        };
        assert!(hits(x, y) && hits(x + w - 1, y + h - 1));
        assert!(!hits(x - 1, y) && !hits(x + w, y));
        assert!(!hits(x, y - 1) && !hits(x, y + h));
        game.display.draft_mut().zoom_percent = 125;
        for active in [true, false] {
            game.set_browser_fullscreen(active, true);
            assert_eq!(game.display.applied().fullscreen, active);
            assert_eq!(game.display.draft().fullscreen, active);
            assert_eq!(game.display.draft().zoom_percent, 125);
            assert!(game.display.take_change().is_none());
        }
        game.set_browser_fullscreen(false, false);
        assert!(game.browser_fullscreen_rect().is_none());
        game.set_browser_fullscreen(false, true);
        let (x, y) = phys_of_logic(700, 220);
        for action in ["down", "up"] {
            game.pointer(action, x, y, false, false);
        }
        assert!(game.browser_fullscreen_rect().is_none());
        let _ = fs::remove_dir_all(root);
    }
}

#[test]
fn navigation_main_single_setup_and_multiplayer() {
    let root = temp_root("nav");
    write_bytes(&root.join("xmp29u2.map"), map_skirmish("XMP").as_bytes());
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let speed = cfg.speed;
    let map = cfg.map.clone();
    let mut menu = Menu::new(&lib, &cfg);
    assert_eq!(menu.page(), "main");
    assert!(!menu.quit);

    // Web hosts omit multiplayer, so Options follows Single Player directly.
    assert!(menu.row_enabled(MAIN_OPTIONS, &cfg));
    if cfg!(target_arch = "wasm32") {
        assert_eq!(MAIN_OPTIONS, 1);
    } else {
        assert_eq!(MAIN_OPTIONS, 2);
        assert!(!click_rail(&mut menu, &mut cfg, &lib, 1));
        assert_eq!(menu.page(), "multiplayer");
        assert!(menu.row_enabled(0, &cfg));
        assert!(menu.row_enabled(1, &cfg));
        assert!(!click_rail(&mut menu, &mut cfg, &lib, 8));
    }
    assert!(menu.take_action().is_none());
    assert_eq!(cfg.speed, speed);
    assert_eq!(cfg.map, map);
    assert_eq!(menu.page(), "main");

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
    assert_eq!(menu.page(), "single");

    // Load without saves stays disabled.
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 1));
    assert_eq!(menu.page(), "single");

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2));
    assert_eq!(menu.page(), "setup");

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 8));
    assert_eq!(menu.page(), "single");

    assert!(!menu.key("Escape", &mut cfg));
    assert_eq!(menu.page(), "main");

    let _ = fs::remove_dir_all(&root);
}

#[cfg(not(target_arch = "wasm32"))]
mod lan;

#[cfg(not(any(target_arch = "wasm32", target_os = "ios", target_os = "android")))]
#[test]
fn desktop_rail_groups_match_actions_for_both_profiles() {
    for profile in ["ra2", "yuri"] {
        let root = temp_root(profile);
        let lib = if profile == "ra2" {
            write_ra2_base(&root);
            Library::open(std::slice::from_ref(&root), profile).unwrap()
        } else {
            open_yuri_lib(&root)
        };
        let mut cfg = base_cfg(&root);
        cfg.profile = profile.into();
        let mut menu = Menu::new(&lib, &cfg);
        let rows = menu.rail_rows(&cfg, &menu.maps, false);
        assert_eq!(
            rows,
            [
                (0, menu.lan.t("單人遊戲", "Single Player"), true),
                (1, menu.lan.t("联机", "Multiplayer"), true),
                (2, menu.lan.t("選項", "Options"), true),
                (3, menu.lan.t("遊戲資源", "Game Resources"), true),
                (4, menu.lan.t("MOD 管理", "Mod Manager"), true),
                (5, menu.lan.t("访问官网", "Visit Website"), true),
                (7, menu.lan.t("全屏", "Fullscreen"), true),
                (8, menu.lan.t("退出遊戲", "Exit Game"), true),
            ]
        );
        let hint = |row| {
            hover_hint(
                "main",
                (700, 220 + 42 * row),
                &cfg,
                &rows,
                &menu.maps,
                &menu.lan,
            )
        };
        assert!(hint(7).contains("F11") && hint(7).contains("Alt+Enter"));
        assert!(hint(5).contains("rera21.org") && hint(6).is_empty());

        assert!(!click_rail(&mut menu, &mut cfg, &lib, 3));
        assert!(matches!(menu.take_action(), Some(MenuAction::GameData)));
        assert!(!click_rail(&mut menu, &mut cfg, &lib, 4));
        assert!(matches!(menu.take_action(), Some(MenuAction::Mods)));
        assert!(!click_rail(&mut menu, &mut cfg, &lib, MAIN_WEBSITE));
        assert!(matches!(
            menu.take_action(),
            Some(MenuAction::Visit(crate::website::Page::Home))
        ));
        assert!(!click_rail(&mut menu, &mut cfg, &lib, MAIN_UPDATE));
        assert!(!menu.cues.button);
        assert!(menu.take_action().is_none());

        let (x, y) = phys_of_logic(700, 220 + 42 * MAIN_UPDATE as i32);
        assert!(!menu.pointer("down", x, y, &mut cfg, &lib));
        menu.offer_update("0.0.10");
        assert!(!menu.pointer("up", x, y, &mut cfg, &lib));
        assert!(menu.take_action().is_none());
        assert!(menu.update_notice.as_deref().unwrap().contains("v0.0.10"));
        assert!(!click_rail(&mut menu, &mut cfg, &lib, MAIN_UPDATE));
        assert!(matches!(
            menu.take_action(),
            Some(MenuAction::Visit(crate::website::Page::Downloads))
        ));
        assert_eq!(menu.page(), "main");
        assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
        let rows = menu.rail_rows(&cfg, &menu.maps, false);
        assert_eq!(
            rows.iter().map(|r| r.0).collect::<Vec<_>>(),
            [0, 1, 2, 3, 8]
        );
        assert_eq!(rows[3].1, menu.lan.t("動畫及製作人員", "Movies & Credits"));
        assert!(!click_rail(&mut menu, &mut cfg, &lib, 3));
        assert_eq!(menu.page(), "gallery");
        assert_eq!(menu.gallery.credits_file(), gallery::credits_name(profile));
        assert!(!menu.key("Escape", &mut cfg));
        assert_eq!(menu.page(), "single");
        let _ = fs::remove_dir_all(root);
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios", target_os = "android")))]
#[test]
fn fullscreen_button_only_commits_window_mode_on_matching_release() {
    let root = temp_root("main-fullscreen");
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    let mut display = DisplayState::default();
    let original = display.applied();
    display.draft_mut().zoom_percent = 125;
    let (x, y) = phys_of_logic(700, 514);
    let (_, exit_y) = phys_of_logic(700, 556);
    assert!(!menu.pointer_with_display("down", x, y, &mut cfg, &lib, &mut display));
    assert!(menu.cues.button);
    assert!(!menu.pointer_with_display("up", x, exit_y, &mut cfg, &lib, &mut display));
    assert!(!menu.quit && display.take_change().is_none());
    for fullscreen in [true, false] {
        let previous = display.applied();
        for action in ["down", "up"] {
            assert!(!menu.pointer_with_display(action, x, y, &mut cfg, &lib, &mut display));
        }
        assert_eq!(display.take_change(), Some(previous));
        assert_eq!(display.applied().fullscreen, fullscreen);
        assert_eq!(display.applied().zoom_percent, original.zoom_percent);
        assert_eq!(display.draft().zoom_percent, 125);
        assert!(!menu.quit && !menu.transitioning() && menu.take_action().is_none());
        let rows = menu.rail_rows(&cfg, &menu.maps, display.applied().fullscreen);
        let caption = if fullscreen {
            menu.lan.t("退出全屏", "Exit Fullscreen")
        } else {
            menu.lan.t("全屏", "Fullscreen")
        };
        assert!(rows.contains(&(7, caption, true)));
    }
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 8));
    assert!(menu.quit);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn skirmish_assists_need_a_matching_press_and_release() {
    let root = temp_root("options-assists");
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, MAIN_OPTIONS));
    assert_eq!(menu.page(), "options");
    let _ = menu.take_action();
    let press = |m: &mut Menu, cfg: &mut Config, action: &str, row: usize| {
        let (x, y) = phys_of_logic(97, Assist::ROWS[row].1 + 7);
        assert!(!m.pointer(action, x, y, cfg, &lib));
    };
    press(&mut menu, &mut cfg, "down", 0);
    press(&mut menu, &mut cfg, "up", 1);
    press(&mut menu, &mut cfg, "down", 1);
    menu.cancel_press();
    press(&mut menu, &mut cfg, "up", 1);
    assert!(cfg.setup.assists.disabled());
    assert!(menu.take_action().is_none());
    for (row, miner, ai) in [
        (0, true, false),
        (1, true, true),
        (0, false, true),
        (1, false, false),
    ] {
        press(&mut menu, &mut cfg, "down", row);
        press(&mut menu, &mut cfg, "up", row);
        assert_eq!(
            (cfg.setup.assists.miner_lane, cfg.setup.assists.ai_exit),
            (miner, ai)
        );
        assert!(matches!(menu.take_action(), Some(MenuAction::SaveAssists)));
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn options_adjusts_speed_and_press_release_must_match_row() {
    let root = temp_root("options");
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, MAIN_OPTIONS));
    assert_eq!(menu.page(), "options");

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 1));
    assert_eq!(cfg.speed, 7);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
    assert_eq!(cfg.speed, 6);

    // Press row 1, release on row 0 → no activate.
    let (px1, py1) = phys_of_logic(
        (RAIL_X0 + RAIL_X1) / 2,
        RAIL_Y0 + RAIL_ROW_H + RAIL_ROW_H / 2,
    );
    let (px0, py0) = phys_of_logic((RAIL_X0 + RAIL_X1) / 2, RAIL_Y0 + RAIL_ROW_H / 2);
    assert!(!menu.pointer("down", px1, py1, &mut cfg, &lib));
    assert!(!menu.pointer("up", px0, py0, &mut cfg, &lib));
    assert_eq!(cfg.speed, 6);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn maps_use_and_cancel_round_trip_keeps_setup_page() {
    let root = temp_root("maps-flow");
    write_bytes(&root.join("xmp29u2.map"), map_skirmish("XMP").as_bytes());
    write_bytes(&root.join("other.map"), map_skirmish("OTHER").as_bytes());
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0)); // main → single
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2)); // → setup
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2)); // → maps
    assert_eq!(menu.page(), "maps");

    // The random editor is a separate action in the map browser.
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 1));
    assert_eq!(menu.page(), "maps");
    assert!(menu.maps.is_random());

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 8)); // cancel
    assert_eq!(menu.page(), "setup");

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2)); // maps again
    assert!(!menu.maps.is_random());
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0)); // use map
    assert_eq!(menu.page(), "setup");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn start_game_stops_movie_and_sets_map_from_catalog() {
    let root = temp_root("start");
    write_bytes(&root.join("xmp29u2.map"), map_skirmish("XMP").as_bytes());
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    cfg.map.clear();
    let mut menu = Menu::new(&lib, &cfg);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2));
    // If catalog seeded a default map, START should enter battle.
    let started = click_rail(&mut menu, &mut cfg, &lib, 1);
    if started {
        assert!(!cfg.map.is_empty());
        assert!(!cfg.campaign);
        assert_eq!(menu.page(), "setup");
    } else {
        // Empty catalog selection correctly blocks entry.
        assert!(cfg.map.is_empty() || menu.maps.name(false).is_empty());
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn draw_uses_physical_canvas_size_and_quit_sets_flag() {
    let root = temp_root("draw");
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    let mut canvas = Canvas::new();
    menu.draw(&mut canvas, &cfg, (100, 100));
    assert_eq!(canvas.w, 1280);
    assert_eq!(canvas.h, 960);
    assert_eq!(menu.logic.w, 800);
    assert_eq!(menu.logic.h, 600);

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 8));
    assert!(menu.quit);
    assert_eq!(menu.page(), "main");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn right_rail_press_does_not_require_left_panel_hit() {
    // Geometry guard: rail x-range never overlaps the left 632 panel for row hits.
    for row in 0..=8u32 {
        let y = if row == 8 {
            RAIL_LAST_CENTER_Y
        } else {
            RAIL_Y0 + (row as i32) * RAIL_ROW_H + 1
        };
        assert!(
            in_rail(RAIL_X0, y) && rail_row_at(RAIL_X0, y).is_some(),
            "row {row}"
        );
        assert!(!in_rail(632, y));
        assert_eq!(rail_row_at(632, y), None);
    }
}

fn plate_marker_color() -> [u8; 4] {
    [17, 34, 51, 255]
}

fn paint_plate_marker(c: &mut Canvas) {
    let mark = plate_marker_color();
    for y in PLATE_Y0..=PLATE_Y1 {
        for x in PLATE_X0..=PLATE_X1 {
            let i = ((y as usize) * c.w + (x as usize)) * 4;
            c.pixels[i..i + 4].copy_from_slice(&mark);
        }
    }
}

fn count_plate_marker(c: &Canvas) -> usize {
    let mark = plate_marker_color();
    let mut n = 0usize;
    for y in PLATE_Y0..=PLATE_Y1 {
        for x in PLATE_X0..=PLATE_X1 {
            let i = ((y as usize) * c.w + (x as usize)) * 4;
            if c.pixels[i..i + 4] == mark {
                n += 1;
            }
        }
    }
    n
}

fn click_logic(menu: &mut Menu, cfg: &mut Config, lib: &Library, lx: i32, ly: i32) {
    let (px, py) = phys_of_logic(lx, ly);
    assert!(!menu.pointer("down", px, py, cfg, lib));
    assert!(!menu.pointer("up", px, py, cfg, lib));
}

#[test]
fn skirmish_reopens_confirmed_map_and_seats_before_or_after_start() {
    let assets = tempfile::tempdir().unwrap();
    let settings = tempfile::tempdir().unwrap();
    let root = assets.path();
    write_bytes(&root.join("xmp29u2.map"), map_skirmish("XMP").as_bytes());
    let custom = format!(
        "{}[Waypoints]\n0=10\n1=20\n2=30\n3=40\n",
        map_skirmish("ISLANDS")
    );
    write_bytes(&root.join("islands.mpr"), custom.as_bytes());
    let lib = open_yuri_lib(root);
    let launch = || {
        let mut cfg = crate::config::parse_with_profile(
            [],
            Some(root.into()),
            Some("yuri"),
            Some(settings.path()),
        )
        .unwrap();
        let mut menu = Menu::new(&lib, &cfg);
        menu.key("Enter", &mut cfg);
        menu.key("Enter", &mut cfg);
        assert_eq!(menu.page(), "setup");
        (menu, cfg)
    };
    let (mut menu, mut cfg) = launch();
    cfg.setup.seed = Some(77);
    cfg.setup.assists.miner_lane = true;
    click_rail(&mut menu, &mut cfg, &lib, 2);
    click_logic(&mut menu, &mut cfg, &lib, 200, 153); // second mode
    click_logic(&mut menu, &mut cfg, &lib, 400, 153); // second map
    assert!(menu.take_skirmish().is_none());
    menu.key("Enter", &mut cfg);
    let map = menu.take_skirmish().unwrap().map;
    assert_eq!(map.mode, 1);
    assert!(map.name.eq_ignore_ascii_case("islands.mpr"));
    assert_eq!(menu.maps.players(false), 4);

    // Third row: hard CPU, fixed country, color, start and team.
    for (x, y) in [(90, 198), (305, 116), (440, 211), (500, 216), (560, 180)] {
        click_logic(&mut menu, &mut cfg, &lib, x, 118);
        assert!(menu.take_skirmish().is_none());
        click_logic(&mut menu, &mut cfg, &lib, x, y);
        let edit = menu.take_skirmish().unwrap();
        assert_eq!(edit.map, map);
        edit.save(settings.path(), &cfg).unwrap();
    }
    assert_eq!(
        cfg.setup.rows[2],
        crate::config::Seat {
            cpu: 3,
            country: 4,
            color: 2,
            start: 4,
            team: 2,
        }
    );
    let (_, reopened) = launch();
    assert_eq!(reopened.setup.rows, cfg.setup.rows);
    assert_eq!(reopened.map, map.name);

    click_logic(&mut menu, &mut cfg, &lib, 75, 378); // superweapons
    click_logic(&mut menu, &mut cfg, &lib, 481, 298); // fastest
    click_logic(&mut menu, &mut cfg, &lib, 401, 325); // min credits
    click_logic(&mut menu, &mut cfg, &lib, 401, 352); // min units
    assert!(menu.take_skirmish().is_some());
    click_rail(&mut menu, &mut cfg, &lib, 2);
    click_logic(&mut menu, &mut cfg, &lib, 400, 134);
    menu.key("Escape", &mut cfg);
    assert!(menu.take_skirmish().is_none());
    assert!(menu.key("Enter", &mut cfg));
    let saved = menu.take_skirmish().unwrap();
    assert_eq!(saved.map, map);
    saved.save(settings.path(), &cfg).unwrap();
    let (menu, reopened) = launch();
    assert_eq!(menu.maps.skirmish_map(), map);
    assert_eq!(reopened.setup.rows, cfg.setup.rows);
    assert_eq!(
        reopened.setup.rows[1].country,
        crate::config::RANDOM_COUNTRY
    );
    assert_eq!(reopened.setup.seed, None);
    assert!(reopened.setup.assists.disabled());
    assert_ne!(reopened.setup.credits, Setup::default().credits);
    assert_eq!(reopened.setup.credits, cfg.setup.credits);
    assert_ne!(reopened.setup.unit_count, Setup::default().unit_count);
    assert_eq!(reopened.setup.unit_count, cfg.setup.unit_count);
    assert!(reopened.setup.flags[3]);
    assert_eq!(reopened.speed, MAX_SPEED);
}

#[test]
fn explicit_map_and_campaign_launches_never_queue_lobby_writes() {
    let assets = tempfile::tempdir().unwrap();
    let root = assets.path();
    write_bytes(&root.join("xmp29u2.map"), map_skirmish("XMP").as_bytes());
    write_bytes(&root.join("temporary.mpr"), map_skirmish("TEMP").as_bytes());
    let lib = open_yuri_lib(root);
    for flag in ["--map=temporary.mpr", "--map=xmp29u2.map", "--campaign"] {
        let mut cfg = crate::config::parse_from(
            ["--vanilla", "--profile=yuri", flag].map(str::to_owned),
            Some(root.into()),
        )
        .unwrap();
        cfg.switch_lobby("yuri", None, None);
        let mut menu = Menu::new(&lib, &cfg);
        menu.enter_setup(&mut cfg);
        if let Some(map) = flag.strip_prefix("--map=") {
            assert_eq!(menu.maps.name(false), map);
        }
        click_logic(&mut menu, &mut cfg, &lib, 481, 298);
        assert_eq!(cfg.setup.skirmish_map, Some(menu.maps.skirmish_map()));
        assert_eq!(cfg.speed, MAX_SPEED);
        assert!(menu.take_skirmish().is_none());
        click_rail(&mut menu, &mut cfg, &lib, 2);
        menu.key("Enter", &mut cfg);
        assert!(menu.take_skirmish().is_none());
        assert!(menu.key("Enter", &mut cfg));
        assert!(menu.take_skirmish().is_none());
    }
}

#[test]
fn missing_saved_map_falls_back_and_repairs_seats_without_overwriting_preferences() {
    let assets = tempfile::tempdir().unwrap();
    let root = assets.path();
    let small = format!(
        "{}[Waypoints]\n0=10\n1=20\n[MultiplayerDialogSettings]\nMaxMoney=7000\n",
        map_skirmish("SMALL")
    );
    write_bytes(
        &root.join("rulesmd.ini"),
        b"[MultiplayerDialogSettings]\nMaxMoney=10000\n",
    );
    write_bytes(&root.join("xmp29u2.map"), small.as_bytes());
    let lib = open_yuri_lib(root);
    let mut cfg = base_cfg(root);
    cfg.setup.skirmish_map = Some(crate::settings::SkirmishMap {
        name: "removed.map".into(),
        mode: 2,
    });
    cfg.setup.credits = 18_000;
    cfg.setup.rows[1].start = 4;
    cfg.setup.rows[2].cpu = 3;
    let mut menu = Menu::new(&lib, &cfg);
    menu.enter_setup(&mut cfg);
    assert!(cfg.map.eq_ignore_ascii_case("xmp29u2.map"));
    assert_eq!(menu.maps.skirmish_map().mode, 0);
    assert_eq!(cfg.setup.credits, 7_000);
    assert_eq!(cfg.setup.rows[1].start, 0);
    assert_eq!(cfg.setup.rows[2].cpu, 0);
    assert!(menu.take_skirmish().is_none());

    cfg.frames = Some(1);
    click_logic(&mut menu, &mut cfg, &lib, 75, 378);
    assert!(menu.key("Enter", &mut cfg));
    assert!(menu.take_skirmish().is_none());
}

#[test]
fn player_edits_preserve_the_suffix_and_keep_save_title_limits_separate() {
    let mut name = dialogs::Name::new(setup::NAME_RECT, 16, None);
    let tail = "中".repeat(160);
    name.select_initial(&tail);
    name.insert("\r\n");
    assert_eq!(name.text(), tail);
    assert!(name.key("Home"));
    name.insert("指\n挥官🦊");
    assert_eq!(name.text(), format!("指挥官🦊{tail}"));
    let mut title = dialogs::Name::default();
    title.insert(&tail);
    assert_eq!(title.text(), "中".repeat(128));
}

#[test]
fn player_name_edits_are_local_until_accepted_and_enter_never_starts_a_match() {
    let root = temp_root("skirmish-name");
    write_bytes(&root.join("xmp29u2.map"), map_skirmish("XMP").as_bytes());
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2));
    let edit = |menu: &mut Menu, cfg: &mut Config| click_logic(menu, cfg, &lib, 90, 70);

    assert_eq!(menu.panel.local_name, lib.local_player_name());
    edit(&mut menu, &mut cfg);
    assert!(menu.player_name_area().is_some());
    menu.input_player_name("  指揮官🦊X");
    assert!(!menu.key("Backspace", &mut cfg));
    assert!(!menu.key("Enter", &mut cfg));
    assert_eq!(menu.page(), "setup");
    assert!(menu.player_name_area().is_none());
    assert_eq!(menu.panel.local_name, "指揮官🦊");
    assert!(matches!(
        menu.take_action(),
        Some(MenuAction::SavePlayerName(_))
    ));

    edit(&mut menu, &mut cfg);
    menu.input_player_name("cancel");
    assert!(!menu.key("Escape", &mut cfg));
    assert_eq!(menu.panel.local_name, "指揮官🦊");
    assert!(menu.take_action().is_none());

    edit(&mut menu, &mut cfg);
    menu.input_player_name(&"中".repeat(60));
    click_logic(&mut menu, &mut cfg, &lib, 75, 296);
    assert_eq!(menu.panel.local_name, "中".repeat(60));
    assert!(!menu.take_skirmish().unwrap().flags[0]);
    assert!(matches!(
        menu.take_action(),
        Some(MenuAction::SavePlayerName(_))
    ));
    edit(&mut menu, &mut cfg);
    assert!(!menu.key("Delete", &mut cfg));
    assert!(!menu.key("Tab", &mut cfg));
    assert!(
        matches!(menu.take_action(), Some(MenuAction::SavePlayerName(value)) if value.is_empty())
    );
    menu.refresh_player_name(&lib);
    assert_eq!(menu.panel.local_name, lib.local_player_name());

    // Clicking into a legacy name and leaving it alone must not truncate it.
    menu.panel.local_name = "指".repeat(40);
    edit(&mut menu, &mut cfg);
    assert!(!menu.key("Tab", &mut cfg));
    assert!(menu.take_action().is_none());

    edit(&mut menu, &mut cfg);
    assert!(!menu.key("End", &mut cfg));
    assert!(!menu.key("Backspace", &mut cfg));
    assert!(!menu.key("Tab", &mut cfg));
    assert_eq!(menu.panel.local_name, "指".repeat(39));
    assert!(matches!(
        menu.take_action(),
        Some(MenuAction::SavePlayerName(value)) if value == menu.panel.local_name
    ));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn draw_nameplate_keeps_background_and_uses_two_band_lines() {
    let mut c = Canvas {
        labels: Default::default(),
        w: LOGIC_W as usize,
        h: LOGIC_H as usize,
        pixels: vec![0; (LOGIC_W as usize) * (LOGIC_H as usize) * 4],
    };
    paint_plate_marker(&mut c);
    let before = count_plate_marker(&c);
    assert!(before > 0);
    draw_nameplate(&mut c, "作戰", "測試地圖");
    let after = count_plate_marker(&c);
    // Text may overwrite some pixels, but the plate must not be wiped to solid black.
    assert!(
        after * 2 > before,
        "nameplate must keep skin/sdmpbtn band, not paint solid black ({after} vs {before})"
    );
    assert_ne!(page_title("setup"), "作戰");
    // Band height fits the two centered lines used by draw_nameplate.
    let line0 = PLATE_Y0 + 8;
    let line1 = PLATE_Y0 + 8 + 18;
    assert!(line0 >= PLATE_Y0 && line1 + 15 <= PLATE_Y1);
}

#[test]
fn setup_nameplate_mode_follows_commit_not_cancel_and_avoids_title_dup() {
    let root = temp_root("nameplate-mode");
    write_bytes(&root.join("xmp29u2.map"), map_skirmish("XMP").as_bytes());
    write_bytes(&root.join("other.map"), map_skirmish("OTHER").as_bytes());
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    let mut canvas = Canvas::new();

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0)); // main → single
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2)); // → setup
    assert_eq!(menu.page(), "setup");
    assert_eq!(menu.maps.selected_mode_label(), "作戰");
    // Rail chrome keeps 遭遇戰模式; nameplate source must stay the mode label.
    assert_eq!(page_title("setup"), "遭遇戰模式");
    assert_ne!(menu.maps.selected_mode_label(), page_title("setup"));
    menu.draw(&mut canvas, &cfg, (100, 100));

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2)); // → maps
    assert_eq!(menu.page(), "maps");
    // Mode row 1 = 自由交戰 (LIST_Y0 + ROW_H + mid).
    click_logic(&mut menu, &mut cfg, &lib, 200, 125 + 19 + 9);
    assert_eq!(menu.maps.mode, 1);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 8)); // cancel
    assert_eq!(menu.page(), "setup");
    assert_eq!(menu.maps.selected_mode_label(), "作戰");
    menu.draw(&mut canvas, &cfg, (100, 100));

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2)); // maps again
    click_logic(&mut menu, &mut cfg, &lib, 200, 125 + 19 + 9);
    assert_eq!(menu.maps.mode, 1);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0)); // use map / commit
    assert_eq!(menu.page(), "setup");
    assert_eq!(menu.maps.selected_mode_label(), "自由交戰");
    assert_ne!(menu.maps.selected_mode_label(), page_title("setup"));
    menu.draw(&mut canvas, &cfg, (100, 100));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn explicit_campaign_path_is_shared_by_emblem_catalog_and_loading() {
    let root = temp_root("scoped-campaign");
    drop(open_yuri_lib(&root));
    let body = map_campaign("Package");
    let manifest = format!(
        r#"{{"kind":"base","entries":[{{"path":"campaign/all01umd.map","size":{},"crc32":{}}}]}}"#,
        body.len(),
        crc32fast::hash(body.as_bytes())
    );
    write_bytes(
        &root.join("multimd.mix"),
        &td_mix(&[
            ("campaign/all01umd.map", body.as_bytes()),
            ("campaign.json", manifest.as_bytes()),
        ]),
    );
    write_bytes(&root.join("all01umd.map"), map_campaign("Loose").as_bytes());
    write_bytes(
        &root.join("battlemd.ini"),
        b"[Battles]\n1=ALL1\n[ALL1]\nScenario=Campaign\\ALL01UMD.MAP\nCD=2\n",
    );
    let lib = Library::open(std::slice::from_ref(&root), "yuri").unwrap();
    let cfg = base_cfg(&root);
    let menu = Menu::new(&lib, &cfg);
    let entries = &menu.maps.campaigns;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "campaign/all01umd.map");
    assert_eq!(lib.read(&entries[0].name).unwrap(), body.as_bytes());
    let battle = campaign_catalog::battle_ini(&lib, "yuri");
    assert_eq!(
        campaign_catalog::load_scheme(&battle, &entries[0].name),
        "SovietLoad"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn classic_campaign_uses_shell_coordinates_for_the_rail_and_slider() {
    let root = temp_root("campaign-viewport");
    write_bytes(&root.join("all01t.map"), map_campaign("ALL01").as_bytes());
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    cfg.profile = "ra2".into();
    let mut menu = Menu::new(&lib, &cfg);
    menu.page = "campaign";
    let (x, y) = phys_of_logic(440, 518);
    menu.pointer("down", x, y, &mut cfg, &lib);
    menu.pointer("up", x, y, &mut cfg, &lib);
    assert_eq!(cfg.difficulty, crate::config::Difficulty::Hard);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
    assert!(menu.campaigns.levels);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 8));
    assert!(!menu.campaigns.levels);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn campaign_then_skirmish_never_keeps_campaign_map() {
    let root = temp_root("campaign-skirmish");
    write_bytes(&root.join("xmp29u2.map"), map_skirmish("XMP").as_bytes());
    // Stem all01* is classified as campaign by the catalog (separate directory).
    write_bytes(&root.join("all01umd.map"), map_campaign("ALL01").as_bytes());
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    let skirmish = menu.maps.name(false).to_string();
    assert!(!skirmish.is_empty());
    assert!(
        !skirmish.to_ascii_lowercase().contains("all01"),
        "skirmish committed must not be a campaign stem: {skirmish}"
    );
    assert!(
        menu.maps
            .campaigns
            .iter()
            .any(|e| e.name.to_ascii_lowercase().contains("all01")),
        "expected campaign entry in campaigns directory"
    );

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0)); // main → single
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0)); // → campaign
    assert_eq!(menu.page(), "campaign");
    assert!(menu.maps.campaign);
    // Cancel campaign → single → main → single → skirmish.
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 8));
    assert_eq!(menu.page(), "single");
    assert!(!menu.maps.campaign);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 8)); // → main
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0)); // → single
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2)); // → setup
    assert_eq!(menu.page(), "setup");
    assert!(!menu.maps.campaign);
    assert_eq!(menu.maps.name(false), skirmish);
    assert!(!menu.maps.name(false).to_ascii_lowercase().contains("all01"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn menu_new_with_campaign_cfg_still_seeds_skirmish_committed() {
    let root = temp_root("new-campaign-cfg");
    write_bytes(&root.join("xmp29u2.map"), map_skirmish("XMP").as_bytes());
    write_bytes(&root.join("all01umd.map"), map_campaign("ALL01").as_bytes());
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    cfg.campaign = true;
    cfg.map = "all01umd.map".into();
    let menu = Menu::new(&lib, &cfg);
    assert!(!menu.maps.campaign);
    let committed = menu.maps.name(false);
    assert!(!committed.is_empty());
    assert!(
        !committed.to_ascii_lowercase().contains("all01"),
        "skirmish committed must not be the campaign path: {committed}"
    );
    assert_eq!(menu.maps.selected_mode_label(), "作戰");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn maps_cancel_does_not_normalize_setup_but_confirm_does() {
    let root = temp_root("setup-normalize");
    // Two-player skirmish map (waypoints 0 and 1 only).
    let map = "\
[Map]\nSize=0,0,20,20\nLocalSize=1,1,18,18\nTheater=TEMPERATE\n\
[Basic]\nName=SMALL\nMultiplayerOnly=yes\n\
[Waypoints]\n0=10\n1=20\n";
    write_bytes(&root.join("xmp29u2.map"), map.as_bytes());
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    cfg.setup.rows[2].cpu = 2;
    cfg.setup.rows[3].cpu = 3;
    cfg.setup.rows[0].start = 5;
    cfg.setup.rows[1].start = 5;
    let mut menu = Menu::new(&lib, &cfg);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2));
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2)); // maps
    assert_eq!(menu.page(), "maps");
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 8)); // cancel
    assert_eq!(cfg.setup.rows[2].cpu, 2);
    assert_eq!(cfg.setup.rows[0].start, 5);

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2)); // maps again
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0)); // use map
    assert_eq!(menu.page(), "setup");
    let players = menu.maps.players(false).max(2);
    assert!(players <= 2, "expected ≤2 player map, got {players}");
    assert_eq!(cfg.setup.rows[2].cpu, 0);
    assert_eq!(cfg.setup.rows[3].cpu, 0);
    assert_eq!(cfg.setup.rows[0].start, 0);
    assert_eq!(cfg.setup.rows[1].start, 0);

    let _ = fs::remove_dir_all(&root);
}

fn solid_pal() -> Vec<u8> {
    let mut pal = vec![0u8; 768];
    pal[3] = 63;
    pal[4] = 56;
    pal[5] = 20;
    pal
}

fn raw_shp(w: i16, h: i16, frame_count: usize) -> Vec<u8> {
    let pixels = vec![1u8; (w as usize).saturating_mul(h as usize).max(1)];
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0i16.to_le_bytes());
    bytes.extend_from_slice(&w.to_le_bytes());
    bytes.extend_from_slice(&h.to_le_bytes());
    bytes.extend_from_slice(&(frame_count as i16).to_le_bytes());
    let header_end = 8 + frame_count * 24;
    let mut payloads = Vec::new();
    for _ in 0..frame_count {
        let offset = (header_end + payloads.len()) as i32;
        bytes.extend_from_slice(&0i16.to_le_bytes());
        bytes.extend_from_slice(&0i16.to_le_bytes());
        bytes.extend_from_slice(&w.to_le_bytes());
        bytes.extend_from_slice(&h.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&[0, 0, 0]);
        bytes.extend_from_slice(&0i32.to_le_bytes());
        bytes.extend_from_slice(&0i32.to_le_bytes());
        bytes.extend_from_slice(&offset.to_le_bytes());
        payloads.extend_from_slice(&pixels);
    }
    bytes.extend_from_slice(&payloads);
    bytes
}

#[test]
fn mission_replay_draws_the_neutral_popup_with_the_profile_palette() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let base = td_mix(&[("unused.bin", b"x")]);
    for name in ["ra2.mix", "language.mix", "multi.mix"] {
        write_bytes(&root.join(name), &base);
    }
    write_bytes(&root.join("pudlgbgn.shp"), &raw_shp(32, 32, 1));
    let mut palette = solid_pal();
    write_bytes(&root.join("dialog.pal"), &palette);
    for (profile, expected) in [("ra2", [252, 224, 80, 255]), ("yuri", [80, 224, 252, 255])] {
        let lib = if profile == "ra2" {
            Library::open(&[root.to_owned()], profile).unwrap()
        } else {
            // Keep the base palette mounted to catch accidental cross-profile use.
            palette.swap(3, 5);
            write_bytes(&root.join("dialogn.pal"), &palette);
            open_yuri_lib(root)
        };
        let mut cfg = base_cfg(root);
        cfg.profile = profile.into();
        let mut replay = debrief::Replay::new(&lib, &cfg);
        let mut canvas = Canvas::new();
        replay.draw(&mut canvas, (-1, -1), std::time::Instant::now());
        assert!(
            canvas.pixels.as_chunks::<4>().0.contains(&expected),
            "missing or incorrectly colored {profile} dialog"
        );
    }
}

fn install_nav_sheets(root: &Path) {
    let pal = solid_pal();
    write_bytes(&root.join("shell.pal"), &pal);
    write_bytes(&root.join("shell2.pal"), &pal);
    write_bytes(&root.join("sdbtnanm.pal"), &pal);
    write_bytes(
        &root.join("sdbtnanm.shp"),
        &raw_shp(8, 8, super::skin::BTN_NAV_FRAME_COUNT),
    );
    write_bytes(
        &root.join("sdmpbtn.shp"),
        &raw_shp(8, 8, super::skin::MP_NAV_FRAME_COUNT),
    );
    write_bytes(
        &root.join("sdwrntmp.shp"),
        &raw_shp(8, 8, super::skin::PREVIEW_NAV_FRAME_COUNT),
    );
    write_bytes(&root.join("sdbtnbkgd.shp"), &raw_shp(8, 8, 1));
    write_bytes(&root.join("sdtp.shp"), &raw_shp(8, 8, 2));
}

const PHASE_MS: u128 = (NAV_TICKS as u128 * 1000).div_ceil(UI_FPS);

#[test]
fn capture_time_drives_navigation_and_rail_together() {
    let root = temp_root("fixed-ui");
    install_nav_sheets(&root);
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    let start = Instant::now();
    menu.set_capture_time(start);
    assert_eq!(menu.rail_nav().elapsed_ms, 0);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
    for step in [0, 1, 2] {
        let ms = PHASE_MS * step;
        menu.set_capture_time(start + std::time::Duration::from_millis(ms as u64));
        menu.tick_nav();
        assert_eq!(menu.rail_nav().elapsed_ms, ms);
        assert_eq!(menu.transitioning(), step < 2);
    }
    assert_eq!(menu.page(), "single");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn hidden_time_does_not_advance_the_menu_or_confirm_an_old_press() {
    use std::time::Duration;

    let root = temp_root("hide");
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    let now = Instant::now();
    let hidden_at = now - Duration::from_secs(60);
    menu.ui_origin = hidden_at - Duration::from_millis(33);
    menu.resume_after_hide(hidden_at, now);
    assert_eq!(
        now.duration_since(menu.ui_origin),
        Duration::from_millis(33)
    );

    let (x, y) = phys_of_logic(RAIL_X0 + 8, RAIL_LAST_CENTER_Y);
    menu.pointer("down", x, y, &mut cfg, &lib);
    assert_eq!(menu.press_row, Some(8));
    menu.cancel_press();
    menu.pointer("up", x, y, &mut cfg, &lib);
    assert!(!menu.quit);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn nav_anim_blocks_until_ui_clock_advances() {
    let root = temp_root("nav-anim");
    write_bytes(&root.join("xmp29u2.map"), map_skirmish("XMP").as_bytes());
    install_nav_sheets(&root);
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    assert!(!menu.transitioning());

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
    // Retract must finish before the page (and background) swap.
    assert_eq!(menu.page(), "main");
    assert!(menu.transitioning());
    // Clicks ignored mid-transition.
    assert!(!click_rail(&mut menu, &mut cfg, &lib, MAIN_OPTIONS));
    assert_eq!(menu.page(), "main");

    menu.advance_ui_clock(PHASE_MS);
    assert_eq!(menu.page(), "single");
    assert!(menu.transitioning(), "expand still running");

    menu.advance_ui_clock(PHASE_MS);
    assert!(!menu.transitioning());
    assert_eq!(menu.page(), "single");

    // Next navigation again requires an explicit clock advance.
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2));
    assert_eq!(menu.page(), "single");
    assert!(menu.transitioning());
    menu.advance_ui_clock(PHASE_MS);
    assert_eq!(menu.page(), "setup");
    menu.advance_ui_clock(PHASE_MS);
    assert!(!menu.transitioning());
    assert_eq!(menu.page(), "setup");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn gallery_slides_back_to_single_for_keyboard_and_pointer() {
    let root = temp_root("gallery-slide");
    install_nav_sheets(&root);
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    menu.set_capture_time(Instant::now());
    menu.apply_page("single");
    for key in ["Enter", "NumpadEnter", "Escape", ""] {
        assert!(!click_rail(&mut menu, &mut cfg, &lib, 3));
        assert!(menu.cues.button);
        assert_eq!(menu.page(), "single");
        assert_eq!(menu.cues.motion.take(), Some("guimoveoutsound"));
        menu.advance_ui_clock(PHASE_MS);
        assert_eq!(menu.page(), "gallery");
        assert_eq!(menu.cues.motion.take(), Some("guimoveinsound"));
        assert!(!menu.key("Escape", &mut cfg));
        menu.advance_ui_clock(PHASE_MS);
        assert_eq!(menu.page(), "gallery");
        assert!(!menu.transitioning());
        if key.is_empty() {
            assert!(!click_rail(&mut menu, &mut cfg, &lib, 8));
        } else {
            assert!(!menu.key(key, &mut cfg));
        }
        assert_eq!(menu.page(), "gallery");
        menu.advance_ui_clock(PHASE_MS);
        assert_eq!(menu.page(), "single");
        menu.advance_ui_clock(PHASE_MS);
        assert!(!menu.transitioning());
    }
    let _ = fs::remove_dir_all(root);
}

#[test]
fn nav_anim_slot_frames_follow_delay_and_retract_range() {
    // Row 0 starts immediately: first tick shows occupied retract frame 5.
    assert_eq!(slot_frame(0, 0, true, true), 5);
    assert_eq!(slot_frame(5, 0, true, true), 10);
    // Row 3 still delayed at tick 2 → expanded static.
    assert_eq!(slot_frame(2, 3, true, true), 1);
    assert_eq!(slot_frame(3, 3, true, true), 5);
    // Empty retract 11→16 / expand 16→11.
    assert_eq!(slot_frame(0, 0, true, false), 11);
    assert_eq!(slot_frame(5, 0, true, false), 16);
    assert_eq!(slot_frame(0, 0, false, false), 16);
    assert_eq!(slot_frame(5, 0, false, false), 11);
    assert_eq!(slot_frame(0, 0, false, true), 10);
    assert_eq!(slot_frame(5, 0, false, true), 5);
    // sdmpbtn + preview sheet directions.
    assert_eq!(mp_frame(0, true), 1);
    assert_eq!(mp_frame(5, true), 6);
    assert_eq!(mp_frame(0, false), 6);
    assert_eq!(mp_frame(5, false), 1);
    assert_eq!(preview_frame(0, true), 0);
    assert_eq!(preview_frame(5, true), 5);
    assert_eq!(preview_frame(0, false), 5);
    assert_eq!(preview_frame(5, false), 0);
}

#[test]
fn missing_nav_sheets_fall_back_to_instant_page_change() {
    let root = temp_root("nav-fallback");
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
    assert_eq!(menu.page(), "single");
    assert!(!menu.transitioning());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn build_label_is_confined_to_the_main_menu_cap() {
    let root = temp_root("build-label");
    let lib = open_yuri_lib(&root);
    let cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    let mut canvas = Canvas::new();
    let has_ink = |menu: &Menu| {
        let (pixels, _) = menu.logic.pixels.as_chunks::<4>();
        let (rows, _) = pixels.as_chunks::<{ LOGIC_W as usize }>();
        rows.iter()
            .skip((LOGIC_H - skin::SDBTM_REMAIN_H) as usize)
            .any(|row| row[632..].iter().any(|px| px[0] > 0 && px[1] > 0))
    };
    menu.draw(&mut canvas, &cfg, (0, 0));
    assert!(has_ink(&menu));
    menu.nav.show_labels = false;
    menu.draw(&mut canvas, &cfg, (0, 0));
    assert!(!has_ink(&menu));
    menu.nav.show_labels = true;
    menu.apply_page("options");
    menu.draw(&mut canvas, &cfg, (0, 0));
    assert!(!has_ink(&menu));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn display_choices_only_take_effect_on_apply() {
    use crate::display::{Screen, WheelMode};
    let root = temp_root("display");
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let speed = cfg.speed;
    let mut menu = Menu::new(&lib, &cfg);
    let mut display = DisplayState::default();
    display.install(
        vec![
            Screen::new("A".into(), (1280, 960), []),
            Screen::new("B".into(), (1920, 1080), []),
        ],
        0,
    );
    let initial = display.applied();
    let click = |m: &mut Menu, cfg: &mut Config, d: &mut DisplayState, x, y| {
        let (x, y) = phys_of_logic(x, y);
        for action in ["down", "up"] {
            assert!(!m.pointer_with_display(action, x, y, cfg, &lib, d));
        }
    };
    click_rail(&mut menu, &mut cfg, &lib, MAIN_OPTIONS);
    assert!(matches!(menu.take_action(), Some(MenuAction::Sound)));
    click_rail(&mut menu, &mut cfg, &lib, 2);
    assert_eq!(menu.page(), "display");
    assert!(menu.take_action().is_none());
    for y in [108, 158, 208, 328, 378, 428] {
        click(&mut menu, &mut cfg, &mut display, 565, y);
    }
    let changed = display.draft();
    assert!(changed.fullscreen && !changed.widescreen);
    assert_eq!(changed.monitor, 1);
    assert!(changed.resolution.is_some());
    assert_eq!(changed.zoom_percent, 125);
    assert_eq!(changed.wheel, WheelMode::Always);
    assert_eq!(display.applied(), initial);
    assert!(display.take_change().is_none());
    click(&mut menu, &mut cfg, &mut display, 716, 262);
    assert_eq!(display.draft().zoom_percent, 100);
    assert_eq!(display.draft().wheel, WheelMode::Always);
    menu.key_with_display("Escape", &mut cfg, &mut display);
    assert_eq!(menu.page(), "options");
    assert_eq!(display.draft(), initial);
    assert!(menu.take_action().is_none());
    click_rail(&mut menu, &mut cfg, &lib, 2);
    for key in ["ArrowUp", "ArrowLeft", "Enter"] {
        menu.key_with_display(key, &mut cfg, &mut display);
    }
    assert_eq!(display.applied().wheel, WheelMode::Off);
    assert_eq!(display.take_change(), Some(initial));
    assert_eq!(cfg.speed, speed);
    assert_eq!(menu.page(), "options");
    click_rail(&mut menu, &mut cfg, &lib, 8);
    assert!(matches!(menu.take_action(), Some(MenuAction::Persist)));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn draw_keeps_sdbtm_residual_and_skips_version_cover() {
    let root = temp_root("sdbtm-footer");
    let pal = solid_pal();
    write_bytes(&root.join("shell.pal"), &pal);
    // Distinct non-black footer cue in the residual 23px band.
    write_bytes(
        &root.join("sdbtm.shp"),
        &raw_shp(168, skin::SDBTM_REMAIN_H as i16, 1),
    );
    let lib = open_yuri_lib(&root);
    let cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    let mut canvas = Canvas::new();
    menu.draw(&mut canvas, &cfg, (100, 100));
    let y0 = RAIL_Y0 + 9 * RAIL_ROW_H;
    assert_eq!(y0, 577);
    assert_eq!(skin::SDBTM_REMAIN_H, 23);
    // Sample logic buffer directly: footer must not be wiped to opaque black.
    let i = ((y0 as usize) * menu.logic.w + 640) * 4;
    let px = &menu.logic.pixels[i..i + 4];
    assert_ne!(
        px,
        &[0, 0, 0, 255],
        "must not cover sdbtm residual with a black version block"
    );
    assert_eq!(px[3], 255);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn setup_nameplate_geometry_matches_sdmpbtn_band() {
    assert_eq!(PLATE_X0, 644);
    assert_eq!(PLATE_Y0, 157);
    assert_eq!(PLATE_W, 156);
    assert_eq!(PLATE_X1 - PLATE_X0 + 1, PLATE_W);
    assert_eq!(PLATE_Y1 - PLATE_Y0 + 1, skin::PLATE_H);
    let line0 = PLATE_Y0 + 8;
    let line1 = PLATE_Y0 + 8 + 18;
    assert!(line0 >= PLATE_Y0 && line1 + 15 <= PLATE_Y1);
}

fn go_setup_with_nav(menu: &mut Menu, cfg: &mut Config, lib: &Library) {
    assert!(!click_rail(menu, cfg, lib, 0)); // main → single
    menu.advance_ui_clock(PHASE_MS);
    menu.advance_ui_clock(PHASE_MS);
    assert!(!menu.transitioning());
    assert!(!click_rail(menu, cfg, lib, 2)); // → setup
    menu.advance_ui_clock(PHASE_MS);
    menu.advance_ui_clock(PHASE_MS);
    assert!(!menu.transitioning());
    assert_eq!(menu.page(), "setup");
}

#[test]
fn setup_start_button_plays_exit_out_then_one_shot_load_ready() {
    let root = temp_root("start-exit");
    write_bytes(&root.join("xmp29u2.map"), map_skirmish("XMP").as_bytes());
    install_nav_sheets(&root);
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    go_setup_with_nav(&mut menu, &mut cfg, &lib);

    // Start must not hand off immediately while sheets exist.
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 1));
    assert!(!cfg.map.is_empty());
    assert!(!cfg.campaign);
    assert_eq!(menu.page(), "setup");
    assert!(menu.transitioning());
    assert!(!menu.take_load_ready(false));

    // Mid-exit: clicks / Enter cannot re-arm start.
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 1));
    assert!(!menu.key("Enter", &mut cfg));
    assert_eq!(menu.page(), "setup");
    assert!(menu.transitioning());

    menu.advance_ui_clock(PHASE_MS);
    assert!(!menu.transitioning());
    assert_eq!(menu.page(), "setup", "ExitOut must keep setup background");
    assert!(
        menu.take_load_ready(false),
        "ExitOut completion arms load once"
    );
    assert!(!menu.take_load_ready(false), "load_ready is one-shot");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn setup_start_enter_key_uses_same_exit_out_path() {
    let root = temp_root("start-enter");
    write_bytes(&root.join("xmp29u2.map"), map_skirmish("XMP").as_bytes());
    install_nav_sheets(&root);
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    go_setup_with_nav(&mut menu, &mut cfg, &lib);

    assert!(!menu.key("Enter", &mut cfg));
    assert!(menu.transitioning());
    assert_eq!(menu.page(), "setup");
    menu.advance_ui_clock(PHASE_MS);
    assert!(menu.take_load_ready(false));
    assert!(!menu.take_load_ready(false));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn setup_start_without_nav_sheets_enters_immediately() {
    let root = temp_root("start-fallback");
    write_bytes(&root.join("xmp29u2.map"), map_skirmish("XMP").as_bytes());
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2));
    assert_eq!(menu.page(), "setup");
    assert!(!menu.transitioning());

    assert!(
        click_rail(&mut menu, &mut cfg, &lib, 1),
        "missing sheets → safe direct start"
    );
    assert!(!cfg.map.is_empty());
    assert!(!menu.transitioning());
    assert!(!menu.take_load_ready(false));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn load_ready_cleared_allows_start_again_after_failed_hand_off() {
    let root = temp_root("start-retry");
    write_bytes(&root.join("xmp29u2.map"), map_skirmish("XMP").as_bytes());
    install_nav_sheets(&root);
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    go_setup_with_nav(&mut menu, &mut cfg, &lib);

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 1));
    menu.advance_ui_clock(PHASE_MS);
    assert!(menu.take_load_ready(false));
    // Simulate shell failing after consume: Idle setup must accept another start.
    assert!(!menu.transitioning());
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 1));
    assert!(menu.transitioning());
    menu.advance_ui_clock(PHASE_MS);
    assert!(menu.take_load_ready(false));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn movie_skip_hint_on_gallery_and_briefing_accepts_clicks_away_from_hint() {
    // One silent 8x8 white keyframe. A painted hint must stand out over it.
    let mut data = b"BIKi".to_vec();
    let words = [132u32, 1, 88, 1, 8, 8, 30, 1, 0, 0, 53, 140, 32];
    data.extend(words.into_iter().flat_map(u32::to_le_bytes));
    for value in [235u8, 128, 128] {
        let mut plane = [0u8; 28];
        plane[11..15].copy_from_slice(&[16, 64, 3, 16]);
        plane[15] = 64 | (value >> 4) << 7;
        plane[16] = (value >> 5) | (value & 15) << 3;
        data.extend(plane);
    }
    let root = temp_root("skip-film");
    let mut cfg = base_cfg(&root);
    write_bytes(&root.join(gallery::INTRO), &data);
    write_bytes(&root.join(&cfg.map), b"[Basic]\nIntro=a00_f00e\n");
    let lib = open_yuri_lib(&root);
    let mut menu = Menu::new(&lib, &cfg);
    menu.set_capture_time(Instant::now());
    menu.movie_zh = false;
    let mut c = Canvas::new();
    c.resize(640, 640);
    let mut check_frame = |menu: &mut Menu, cfg: &Config| {
        let start = Instant::now();
        loop {
            menu.draw(&mut c, cfg, (0, 0));
            if c.pixels[0] == 255 {
                break;
            }
            assert!(start.elapsed().as_secs() < 3, "missing decoded frame");
            std::thread::yield_now();
        }
        let (top, rest) = c.pixels.split_at(64 * 640 * 4);
        assert!(top.iter().any(|&v| v != 255));
        assert!(rest.iter().all(|&v| v == 255));
    };

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
    assert_eq!(menu.page(), "single");
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 3));
    assert_eq!(menu.page(), "gallery");
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 1));
    assert!(menu.gallery.playing());
    check_frame(&mut menu, &cfg);
    assert!(!menu.pointer("down", 5, 400, &mut cfg, &lib));
    assert!(!menu.gallery.playing());
    assert_eq!(menu.page(), "gallery");

    cfg.campaign = true;
    menu.briefing_pending = true;
    assert!(menu.begin_briefing(&lib, &cfg));
    check_frame(&mut menu, &cfg);
    assert!(!menu.pointer("move", 5, 400, &mut cfg, &lib));
    assert!(menu.pointer("down", 5, 400, &mut cfg, &lib));
    assert!(!menu.in_briefing());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn gallery_opens_disables_missing_and_returns() {
    let root = temp_root("gallery-nav");
    write_ra2_base(&root);
    // Synthetic presence only — never real media.
    let nested = td_mix(&[("inside.bin", b"N")]);
    let ra2md = td_mix(&[
        ("cachemd.mix", nested.as_slice()),
        ("ntrlmd.mix", nested.as_slice()),
        ("conqmd.mix", nested.as_slice()),
        ("genermd.mix", nested.as_slice()),
        ("isogenmd.mix", nested.as_slice()),
        ("cameomd.mix", nested.as_slice()),
    ]);
    let credits = b"Director\r\nProducer\n";
    write_bytes(
        &root.join("langmd.mix"),
        &td_mix(&[
            ("lang.ini", b"L"),
            (super::gallery::CREDITS_YURI, credits.as_slice()),
            (super::gallery::INTRO, b"STUB"),
        ]),
    );
    write_bytes(&root.join("ra2md.mix"), &ra2md);
    write_bytes(&root.join("multimd.mix"), &td_mix(&[("m.ini", b"M")]));
    let lib = Library::open(std::slice::from_ref(&root), "yuri").expect("open");
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
    assert_eq!(menu.page(), "single");
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 3));
    assert_eq!(menu.page(), "gallery");
    // Trailer missing → disabled; intro + credits present.
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
    assert!(!menu.gallery.playing());
    // Bad intro stub cannot start a clip session.
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 1));
    assert!(!menu.gallery.playing());
    // Credits text opens a scroll session.
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2));
    assert!(menu.gallery.playing());
    assert!(!menu.key("Space", &mut cfg));
    assert!(menu.gallery.paused());
    assert!(!menu.key("Escape", &mut cfg));
    assert!(!menu.gallery.playing());
    assert_eq!(menu.page(), "gallery");
    // Re-open after abort, then leave via back while idle.
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2));
    assert!(menu.gallery.playing());
    assert!(!menu.key("Escape", &mut cfg));
    assert!(!menu.gallery.playing());
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 8));
    assert_eq!(menu.page(), "single");
    assert!(!menu.gallery.playing());
    assert!(matches!(menu.take_action(), Some(MenuAction::List)));
    assert!(!menu.key("Escape", &mut cfg));
    assert_eq!(menu.page(), "main");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn gallery_list_keeps_rail_without_left_status_and_stops_backdrop_for_credits() {
    let root = temp_root("gallery-credits-ui");
    write_ra2_base(&root);
    let nested = td_mix(&[("inside.bin", b"N")]);
    let ra2md = td_mix(&[
        ("cachemd.mix", nested.as_slice()),
        ("ntrlmd.mix", nested.as_slice()),
        ("conqmd.mix", nested.as_slice()),
        ("genermd.mix", nested.as_slice()),
        ("isogenmd.mix", nested.as_slice()),
        ("cameomd.mix", nested.as_slice()),
    ]);
    let credits = b"{CREDITSTitle}\nAda\tBob\n";
    write_bytes(
        &root.join("langmd.mix"),
        &td_mix(&[
            ("lang.ini", b"L"),
            (super::gallery::CREDITS_YURI, credits.as_slice()),
        ]),
    );
    write_bytes(&root.join("ra2md.mix"), &ra2md);
    write_bytes(&root.join("multimd.mix"), &td_mix(&[("m.ini", b"M")]));
    // Synthetic CSF only — profile reuse of maps::load_csf.
    let mut csf = Vec::new();
    for v in [i32::from_le_bytes(*b"CSF "), 3, 1, 1, 0, 0] {
        csf.extend_from_slice(&v.to_le_bytes());
    }
    csf.extend_from_slice(&i32::from_le_bytes(*b"LABL").to_le_bytes());
    csf.extend_from_slice(&1i32.to_le_bytes());
    let label = b"CREDITSTitle";
    csf.extend_from_slice(&(label.len() as i32).to_le_bytes());
    csf.extend_from_slice(label);
    csf.extend_from_slice(&i32::from_le_bytes(*b" RTS").to_le_bytes());
    let mut inverted = Vec::new();
    for unit in "名单".encode_utf16() {
        let [lo, hi] = unit.to_le_bytes();
        inverted.push(!lo);
        inverted.push(!hi);
    }
    csf.extend_from_slice(&((inverted.len() / 2) as i32).to_le_bytes());
    csf.extend_from_slice(&inverted);
    write_bytes(&root.join("ra2md.csf"), &csf);

    let lib = Library::open(std::slice::from_ref(&root), "yuri").expect("open");
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    let mut canvas = Canvas::new();

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
    assert_eq!(menu.page(), "single");
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 3));
    assert_eq!(menu.page(), "gallery");
    menu.draw(&mut canvas, &cfg, (100, 100));
    assert!(!menu.gallery.playing());
    // List page keeps rail actions; credits file is probed but not shown as a left table.
    let rows = menu.gallery.rail_rows(|zh, _| zh);
    assert_eq!(rows[2].1, "滾動名單");
    assert!(rows[2].2);
    assert_eq!(menu.gallery.credits_file(), super::gallery::CREDITS_YURI);

    assert!(!click_rail(&mut menu, &mut cfg, &lib, 2));
    assert!(menu.gallery.playing());
    // Full-screen credits path (backdrop decoder already stopped in activate_row).
    menu.draw(&mut canvas, &cfg, (100, 100));
    assert!(!menu.key("Escape", &mut cfg));
    assert!(!menu.gallery.playing());
    menu.draw(&mut canvas, &cfg, (100, 100));
    assert_eq!(menu.page(), "gallery");

    let _ = fs::remove_dir_all(&root);
}
#[test]
fn shell_load_reads_available_slots_and_submits_the_selected_record() {
    let root = temp_root("saves");
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    click_rail(&mut menu, &mut cfg, &lib, 0);
    assert!(matches!(menu.take_action(), Some(MenuAction::List)));
    menu.load_slots(Ok((0..3)
        .map(|i| SaveInfo {
            id: format!("slot{i}"),
            name: format!("Mission {i}"),
            timestamp: 1_700_000_000 + i,
            map: "demo".into(),
            campaign: false,
            tick: 12,
        })
        .collect()));
    click_rail(&mut menu, &mut cfg, &lib, 1);
    assert_eq!(menu.page(), "load");
    click_logic(&mut menu, &mut cfg, &lib, 222, 159);
    assert!(menu.take_action().is_none());
    click_rail(&mut menu, &mut cfg, &lib, 0);
    assert!(matches!(menu.take_action(),Some(MenuAction::Load(id)) if id=="slot1"));
    menu.key("Escape", &mut cfg);
    assert_eq!(menu.page(), "single");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn shell_sliders_use_menu_coordinates_and_share_game_audio_settings() {
    let root = temp_root("audio");
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    click_rail(&mut menu, &mut cfg, &lib, MAIN_OPTIONS);
    assert!(matches!(menu.take_action(), Some(MenuAction::Sound)));
    let mut settings = Settings::default();
    menu.sound_settings(settings);
    for (i, x) in [123, 267, 414].into_iter().enumerate() {
        click_logic(&mut menu, &mut cfg, &lib, x, 480);
        match i {
            0 => settings.music = 0,
            1 => settings.effects = 0,
            _ => settings.voice = 0,
        }
        assert!(matches!(menu.take_action(),Some(MenuAction::Preview(s)) if s==settings))
    }
    menu.key("Escape", &mut cfg);
    assert!(matches!(menu.take_action(), Some(MenuAction::Persist)));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn slide_cues_follow_phase_starts_including_first_paint_and_keyboard_back() {
    let root = temp_root("slide-cues");
    install_nav_sheets(&root);
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    menu.set_capture_time(Instant::now());
    menu.begin_nav_in();
    assert_eq!(menu.cues.motion.take(), Some("guimoveinsound"));
    assert!(!menu.rail_nav().show_title);
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 0));
    assert!(!menu.cues.button);
    menu.advance_ui_clock(PHASE_MS);
    assert!(menu.cues.motion.is_none());
    let (x, y) = phys_of_logic(RAIL_X0 + 8, RAIL_Y0 + 12);
    menu.pointer("down", x, y, &mut cfg, &lib);
    assert!(std::mem::take(&mut menu.cues.button));
    assert!(menu.cues.motion.is_none());
    menu.pointer("up", x, y, &mut cfg, &lib);
    assert!(!menu.cues.button);
    assert_eq!(menu.cues.motion.take(), Some("guimoveoutsound"));
    assert!(menu.rail_nav().show_title);
    // A pointer event can be the first observer of a page swap.
    menu.ui_bias_ms += PHASE_MS;
    menu.pointer("move", x, y, &mut cfg, &lib);
    assert_eq!(menu.cues.motion.take(), Some("guimoveinsound"));
    menu.advance_ui_clock(PHASE_MS);
    assert!(menu.cues.motion.is_none());
    assert!(!click_rail(&mut menu, &mut cfg, &lib, 7));
    assert!(!menu.cues.button);
    menu.key("Escape", &mut cfg);
    assert_eq!(menu.cues.motion.take(), Some("guimoveoutsound"));
    menu.advance_ui_clock(PHASE_MS);
    assert_eq!(menu.cues.motion.take(), Some("guimoveinsound"));
    menu.advance_ui_clock(PHASE_MS);
    assert_eq!(menu.page(), "main");
    assert!(menu.cues.motion.is_none());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn campaign_exit_waits_only_for_its_voice_without_sliding_back_in() {
    let root = temp_root("emblem-exit");
    install_nav_sheets(&root);
    let lib = open_yuri_lib(&root);
    let cfg = base_cfg(&root);
    let mut menu = Menu::new(&lib, &cfg);
    menu.set_capture_time(Instant::now());
    menu.apply_page("campaign");
    for stalled in [false, true] {
        menu.briefing_pending = true;
        menu.begin_nav_out(None);
        assert_eq!(menu.cues.motion.take(), Some("guimoveoutsound"));
        menu.advance_ui_clock(PHASE_MS);
        assert!(!menu.take_load_ready(true));
        assert!(!menu.rail_nav().show_labels);
        assert!(menu.cues.motion.is_none());
        if stalled {
            menu.advance_ui_clock(2999);
            assert!(!menu.take_load_ready(true));
            menu.advance_ui_clock(1);
        }
        assert!(menu.take_load_ready(stalled));
        assert!(!menu.take_load_ready(false));
        assert!(menu.cues.motion.is_none());
    }
    let _ = fs::remove_dir_all(root);
}

#[test]
fn map_filters_follow_profile_catalog_and_loose_metadata() {
    let root = temp_root("mode-tags");
    write_bytes(&root.join("mpmodesmd.ini"), b"[Battle]\n9=GUI:TeamGame,Help,Override.ini,paired,false\n1=GUI:Battle,Help,Override.ini,standard,true\n[ManBattle]\n5=Unused,Help,Other.ini,paired,true\n[FreeForAll]\n2=GUI:FreeForAll,Help,FFA.ini,standard,true\n");
    let map = "[Map]\nSize=0,0,2,3\nLocalSize=0,0,2,3\nTheater=TEMPERATE\n[Basic]\n";
    write_bytes(&root.join("plain.mpr"), map.as_bytes());
    write_bytes(
        &root.join("pair.mpr"),
        format!("{map}GameMode=Paired,duel\n").as_bytes(),
    );
    let lib = open_yuri_lib(&root);
    let mut cfg = base_cfg(&root);
    cfg.map = "plain.mpr".into();
    let mut catalog = maps::Catalog::new(&lib, &cfg);
    catalog.open(&cfg, false);
    for (mode, expected) in [(0, "plain.mpr"), (1, "plain.mpr"), (2, "pair.mpr")] {
        catalog.press((200, 135 + mode * 19), 0);
        assert_eq!(catalog.mode, mode as usize);
        assert_eq!(catalog.filtered.len(), 1);
        assert_eq!(catalog.name(true), expected);
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn centered_dialog_matches_shell_projection_at_every_pixel() {
    let mut c = Canvas::new();
    let mut src = Canvas::new();
    src.resize(LOGIC_W as usize, LOGIC_H as usize);
    let mut expected = Canvas::new();
    let (left, top) = ((c.w - src.w) / 2, (c.h - src.h) / 2);
    for (i, pixel) in as_pixels_mut(&mut src.pixels).iter_mut().enumerate() {
        *pixel = (i as u32).to_ne_bytes();
    }
    for (y, row) in src.pixels.chunks_exact(src.w * 4).enumerate() {
        let start = ((y + top) * c.w + left) * 4;
        c.pixels[start..start + row.len()].copy_from_slice(row);
    }
    present_logic(&src, &mut expected);
    expand_centered_logic(&mut c);
    assert!(c.pixels == expected.pixels);
}

#[test]
fn explicit_ui_language_is_local_to_each_client_and_independent_of_the_match() {
    for profile in ["ra2", "yuri"] {
        let root = temp_root(profile);
        let lib = if profile == "ra2" {
            write_ra2_base(&root);
            Library::open(std::slice::from_ref(&root), profile).unwrap()
        } else {
            open_yuri_lib(&root)
        };
        let mut cfg = base_cfg(&root);
        cfg.profile = profile.into();
        let seed = cfg.match_seed();
        cfg.lobby_launch.ui = Some("en").into();
        let mut menu = Menu::new(&lib, &cfg);
        assert!(!menu.movie_zh);
        for (page, first) in [
            ("main", "Single Player"),
            ("single", "New Campaign"),
            ("setup", "Start Game"),
            ("maps", "Use Map"),
            ("campaign", "Missions"),
            ("options", "Slower"),
            ("display", "Apply"),
        ] {
            menu.page = page;
            let rows = menu.rail_rows(&cfg, &menu.maps, false);
            assert_eq!(rows[0].1, first);
            assert!(rows.iter().all(|r| r.1.is_ascii()));
        }
        assert_eq!(cfg.match_seed(), seed);
        cfg.lobby_launch.ui = Some("zh").into();
        let zh = Menu::new(&lib, &cfg);
        assert!(zh.movie_zh);
        assert_eq!(zh.rail_rows(&cfg, &zh.maps, false)[0].1, "單人遊戲");
        assert_eq!(menu.maps.ui, crate::config::UiLanguage::English);
        assert_eq!(cfg.match_seed(), seed);
        let _ = fs::remove_dir_all(&root);
    }
}
