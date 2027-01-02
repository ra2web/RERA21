use super::super::{Body, Config, Game, Header, Journal, Motion, Setup, View};
use super::*;
use crate::config::default_map_for_profile;
use crate::game::{Canvas, Request};
use tempfile::{TempDir, tempdir};

fn test_store(dir: &TempDir, profile: &str) -> Store {
    Store {
        root: dir.path().to_owned(),
        profile: profile.into(),
    }
}

fn fixture() -> (Header, Body) {
    let header = Header {
        opening_revision: super::super::OPENING_REVISION,
        name: "前线 / Δ".into(),
        time_ms: 12345,
        map: "tiny.map".into(),
        profile: "yuri".into(),
        faction: 0,
        campaign: false,
        difficulty: Default::default(),
        setup: Setup::default(),
        tick: 12,
        speed: 5,
        content: None,
        assets: 42,
        mission_globals: 1 << 13,
    };
    let view = View {
        elapsed: 143,
        paused: false,
        camera: (100, 400),
        script_camera: Default::default(),
        bookmarks: [None; 4],
        follow: None,
        groups: Default::default(),
        selected: vec![6, 3, 4],
        inspected: None,
        lines: None,
        sidebar: Default::default(),
        attachments: Default::default(),
        lobby_countries: None,
        lobby_faction: None,
        lobby_seed: None,
    };
    let body = Body {
        stamp: 1234,
        state_crc: 17,
        view,
        motion: Motion::default(),
        journal: Journal::default(),
    };
    (header, body)
}

#[test]
fn local_save_directory_unicode_overwrite_order_profile_and_delete() {
    let dir = tempdir().unwrap();
    let store = test_store(&dir, "yuri");
    let (mut header, body) = fixture();
    assert!(store.list().unwrap().is_empty());
    let a = store.write(&header, &body, None).unwrap();
    assert_eq!(store.list().unwrap(), [header.info(&a)]);
    assert!(test_store(&dir, "ra2").list().unwrap().is_empty());
    assert!(store.read("../outside").is_err());
    assert!(store.delete("outside").is_err());
    assert_eq!(
        store.read(&a).unwrap().decode().unwrap().1.view.selected,
        [6, 3, 4]
    );
    header.time_ms += 1;
    header.name = "同一张地图".into();
    let b = store.write(&header, &body, None).unwrap();
    assert_ne!(a, b);
    assert_eq!(store.list().unwrap()[0].id, b);
    header.time_ms += 1;
    header.name = "覆写".into();
    assert_eq!(store.write(&header, &body, Some(&a)).unwrap(), a);
    assert_eq!(store.list().unwrap()[0], header.info(&a));
    assert_eq!(store.list().unwrap().len(), 2);
    header.name.clear();
    assert!(store.write(&header, &body, Some(&a)).is_err());
    assert_eq!(store.read(&a).unwrap().header.name, "覆写");
    store.delete(&a).unwrap();
    assert_eq!(store.list().unwrap()[0].id, b);
    assert!(store.read(&a).is_err());
}

#[test]
fn generated_save_preserves_all_rows_and_requires_matching_lobby_choices() {
    use crate::scenario::generated;
    use rera21_profiles::seats::{CLASSIC_MAX_SEATS, COLOR_COUNT, MAX_TEAMS, SOLO_MAX_SEATS};
    for profile in ["ra2", "yuri"] {
        let dir = tempdir().unwrap();
        let store = test_store(&dir, profile);
        let (mut header, mut body) = fixture();
        header.profile = profile.into();
        header.map = generated::name(SOLO_MAX_SEATS, u32::MAX);
        header.setup.populate_generated(SOLO_MAX_SEATS);
        let last = header.setup.rows.last_mut().unwrap();
        last.start = SOLO_MAX_SEATS as u8;
        last.color = (COLOR_COUNT - 1) as u8;
        last.team = MAX_TEAMS as u8;
        let picks: Vec<_> = header.setup.rows.iter().map(|s| s.country).collect();
        body.view.lobby_countries = Some(picks.clone());
        let id = store.write(&header, &body, None).unwrap();
        let (loaded, data) = store.read(&id).unwrap().decode().unwrap();
        assert_eq!(loaded.map, header.map);
        assert_eq!(loaded.setup, header.setup);
        assert_eq!(data.view.lobby_countries, Some(picks));

        // A valid checksum does not imply a valid seat-to-country mapping.
        body.view
            .lobby_countries
            .as_mut()
            .unwrap()
            .truncate(CLASSIC_MAX_SEATS);
        let bad = store.write(&header, &body, None).unwrap();
        assert!(store.read(&bad).unwrap().decode().is_err());
        header.map = generated::name(SOLO_MAX_SEATS - 1, u32::MAX);
        assert!(store.write(&header, &body, None).is_err());
        header.map = default_map_for_profile(profile).into();
        assert!(store.write(&header, &body, None).is_err());
    }
}

#[test]
fn checksummed_files_still_require_valid_scenario_and_view_parameters() {
    let dir = tempdir().unwrap();
    let store = test_store(&dir, "yuri");
    let (mut header, mut body) = fixture();
    body.view.lobby_faction = Some(u8::MAX);
    let id = store.write(&header, &body, None).unwrap();
    assert!(store.read(&id).unwrap().decode().is_err());
    header.setup.unit_count = u32::MAX;
    assert!(store.write(&header, &body, None).is_err());
    header.setup = Setup::default();
    header.map = "../outside.map".into();
    assert!(store.write(&header, &body, None).is_err());
}

#[test]
fn prior_journals_remain_on_disk_but_are_not_offered_for_replay() {
    let dir = tempdir().unwrap();
    let store = test_store(&dir, "yuri");
    let (header, body) = fixture();
    let id = store.write(&header, &body, None).unwrap();
    let path = store.path(&id).unwrap();
    let mut bytes = fs::read(&path).unwrap();
    for version in 1..VERSION {
        bytes[8..12].copy_from_slice(&version.to_le_bytes());
        fs::write(&path, &bytes).unwrap();
        assert!(matches!(store.read(&id), Err(err) if err == VERSION_MISMATCH));
        assert!(store.list().unwrap().is_empty());
        assert!(store.write(&header, &body, Some(&id)).is_err());
        assert!(store.delete(&id).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn damaged_version_truncation_lengths_and_body_are_detected() {
    let dir = tempdir().unwrap();
    let store = test_store(&dir, "yuri");
    let (header, body) = fixture();
    let id = store.write(&header, &body, None).unwrap();
    let path = store.path(&id).unwrap();
    let bytes = fs::read(&path).unwrap();
    for i in [0, 8, 12, 16, 24, 32, bytes.len() - 1] {
        let mut damaged = bytes.clone();
        damaged[i] ^= 1;
        fs::write(&path, &damaged).unwrap();
        assert!(
            store.read(&id).and_then(Source::decode).is_err(),
            "byte {i}"
        );
    }
    for n in [0, 31, 48, bytes.len() - 1] {
        fs::write(&path, &bytes[..n]).unwrap();
        assert!(store.read(&id).is_err());
    }
}

#[test]
#[ignore = "requires mounted game resources in RERA21_ASSETS"]
fn mounted_saved_game_rebuilds_and_continues_then_rejects_asset_drift() {
    let root = PathBuf::from(std::env::var_os("RERA21_ASSETS").unwrap());
    let installed = std::env::var("RERA21_TEST_MOD").ok();
    for profile in ["ra2", "yuri"] {
        let mod_id = (profile == "ra2").then(|| installed.clone()).flatten();
        let dir = tempdir().unwrap();
        let store = test_store(&dir, profile);
        let cfg = Config {
            lobby_launch: Default::default(),
            manage_mods: false,
            mod_id: mod_id.clone(),
            profile: profile.into(),
            roots: vec![root.clone()],
            map: default_map_for_profile(profile).into(),
            campaign: false,
            difficulty: Default::default(),
            mission_globals: 0,
            faction_pinned: false,
            campaign_speed: crate::config::DEFAULT_CAMPAIGN_SPEED,
            faction: 0,
            speed: 6,
            direct: true,
            offscreen: true,
            frames: Some(8),
            present_mode: Default::default(),
            receipt: None,
            snapshot: None,
            script: None,
            setup: Setup {
                seed: Some(526),
                assists: rera21_match::battle::SkirmishAssists {
                    miner_lane: true,
                    ai_exit: true,
                },
                ..Setup::default()
            },
        };
        let mut game = Game::new(cfg).unwrap();
        let (id, x, y) = match &game.state {
            Some(crate::game::BattleResponse::State { units, .. }) => {
                let unit = units.iter().find(|u| u.side == 0 && u.kind == 1).unwrap();
                (unit.id, unit.x, unit.y)
            }
            _ => panic!("no live units"),
        };
        game.input.selected = vec![id];
        game.input.groups[1] = vec![id];
        game.dispatch(Request::Move {
            ids: vec![id],
            x: x + 3,
            y: y + 3,
        });
        game.run_steps(11);
        game.open_battle_menu();
        let saved_cam = game.cam;
        game.save_to(&store, "侧翼", None).unwrap();
        let slot = store.list().unwrap().pop().unwrap();
        if let Some(id) = mod_id.as_deref() {
            let active = Store::for_session(&game.cfg).unwrap();
            let stock = Store::open(profile).unwrap();
            assert_ne!(active.root, stock.root);
            assert_eq!(
                store.read(&slot.id).unwrap().header.content.unwrap().mod_id,
                id
            );
            let mut wrong = store.read(&slot.id).unwrap();
            wrong.header.content = None;
            assert!(game.start_restore(wrong).is_err());
            let mut wrong = store.read(&slot.id).unwrap();
            wrong.header.content.as_mut().unwrap().mod_id = "f".repeat(64);
            assert!(game.start_restore(wrong).is_err());
        } else {
            let mut wrong = store.read(&slot.id).unwrap();
            wrong.header.content = Some(super::super::SaveContent {
                mod_id: "a".repeat(64),
                library: [0; 32],
            });
            assert!(game.start_restore(wrong).is_err());
        }
        assert_eq!(slot.tick, 11);
        game.close_battle_menu();
        game.run_steps(37);
        let original = game.session.as_ref().unwrap().saved_state();
        let signature = game.session.as_ref().unwrap().save_stamp();
        game.input.groups[1].clear();
        game.pan_cam(100, 100);
        game.open_battle_menu();
        let mut canvas = Canvas::new();
        // A loaded journal has its own policies, independent of local options.
        game.cfg.setup.assists = Default::default();
        game.start_restore(store.read(&slot.id).unwrap()).unwrap();
        for _ in 0..3 {
            game.frame_save_load(&mut canvas);
        }
        assert_eq!(game.tick(), 11);
        assert!(game.cfg.setup.assists.miner_lane && game.cfg.setup.assists.ai_exit);
        assert!(!game.hud.menu && !game.hud.paused);
        assert_eq!(game.input.groups[1], [id]);
        assert_eq!(game.cam, saved_cam);
        game.run_steps(37);
        assert_eq!(signature, game.session.as_ref().unwrap().save_stamp());
        assert_eq!(original, game.session.as_ref().unwrap().saved_state());
        game.start_restore(store.read(&slot.id).unwrap()).unwrap();
        game.saves.cancel_load();
        for _ in 0..3 {
            game.frame_save_load(&mut canvas);
        }
        assert!(!game.saves.loading());
        assert_eq!(signature, game.session.as_ref().unwrap().save_stamp());
        assert_eq!(original, game.session.as_ref().unwrap().saved_state());
        let mut bad = store.read(&slot.id).unwrap();
        bad.header.assets ^= 1;
        game.start_restore(bad).unwrap();
        for _ in 0..3 {
            game.frame_save_load(&mut canvas);
        }
        assert!(!game.is_loading());
        assert_eq!(game.tick(), 48);
        assert_eq!(signature, game.session.as_ref().unwrap().save_stamp());
        game.leave_battle();
        assert!(game.cfg.setup.assists.disabled());
    }
}

#[test]
fn chained_loads_return_to_the_original_unresolved_lobby() {
    use crate::library::{Library, ProfileId};
    let root = tempdir().unwrap();
    let mut host = crate::config::parse_from(
        ["--vanilla", "--profile=yuri"].map(str::to_owned),
        Some(root.path().into()),
    )
    .unwrap();
    host.setup.skirmish_map = Some(crate::settings::SkirmishMap {
        name: "arena.mpr".into(),
        mode: 1,
    });
    host.setup.rows[2].cpu = 3;
    host.setup.credits = 7000;
    host.speed = 8;
    let mut game = Game::with_library(host.clone(), Library::empty(ProfileId::Yuri), None).unwrap();
    game.commit_skirmish_countries();
    assert!(game.cfg.setup.seed.is_some());
    let (mut header, _) = fixture();
    header.setup.seed = Some(79);
    game.enter_loaded_match(header.config(&game.cfg));
    assert_eq!(game.cfg.setup.seed, Some(79));
    assert_eq!(game.cfg.speed, header.speed);
    assert_eq!(game.cfg.setup.rows[2].cpu, 0);

    header.campaign = true;
    game.enter_loaded_match(header.config(&game.cfg));
    assert!(game.cfg.campaign);
    game.lobby_faction = Some(1);
    game.leave_battle();
    assert_eq!(game.cfg, host);
    assert!(game.lobby_faction.is_none());
}

#[test]
fn loading_a_save_restores_only_its_own_speed() {
    let root = tempdir().unwrap();
    let host = crate::config::parse_from(Vec::new(), Some(root.path().into())).unwrap();
    let (mut header, _) = fixture();
    header.campaign = true;
    header.speed = 8;
    let campaign = header.config(&host);
    assert_eq!(campaign.local_speed(), 8);
    assert_eq!(campaign.speed, host.speed);
    header.campaign = false;
    header.speed = 3;
    let skirmish = header.config(&campaign);
    assert_eq!(skirmish.local_speed(), 3);
    assert_eq!(skirmish.campaign_speed, 8);
}

#[test]
fn old_openings_stay_listed_and_do_not_block_campaign_replays() {
    let dir = tempdir().unwrap();
    let store = test_store(&dir, "yuri");
    let (header, body) = fixture();
    assert!(header.check_opening().is_ok());
    let mut legacy = serde_json::to_value(header).unwrap();
    legacy.as_object_mut().unwrap().remove("opening_revision");
    let mut previous: Header = serde_json::from_value(legacy).unwrap();
    let id = store.write(&previous, &body, None).unwrap();
    assert_eq!(store.list().unwrap(), [previous.info(&id)]);
    assert!(store.read(&id).unwrap().header.check_opening().is_err());
    previous.campaign = true;
    assert!(previous.check_opening().is_ok());
    store.delete(&id).unwrap();
}
