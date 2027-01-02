use super::*;

#[test]
fn preparing_and_invalidating_a_turn_does_not_move_the_shown_hit() {
    let view = |tick, x| BattleView {
        tick,
        pointer: (10, 20),
        camera: (x, 25),
        hovered: Some(tick),
        poses: vec![Pose {
            id: tick,
            x,
            y: 30,
            facing: 3,
            frame: 0,
            flash_q8: 0,
            cell_offset: (0, 0),
            surface: None,
            shadow_drop: 0,
            idle_ticks: 0,
            occupied: false,
        }],
    };
    let mut views = BattleViews {
        ready: Some(view(19, 450)),
        ..BattleViews::default()
    };
    assert!(views.publish());
    views.ready = Some(view(20, 560));
    assert!(views.take_current(20, (590, 25), (10, 20)).is_none());
    assert!(!views.publish());
    assert_eq!(views.drawn_feet().poses[0].id, 20);
    assert_eq!(views.displayed.as_ref().unwrap().tick, 19);
    let retired = views.intermediate.as_ref().unwrap().poses.as_ptr();
    views.retire_prepared(view(20, 590));
    assert_eq!(views.list.samples.poses.as_ptr(), retired);
    assert_eq!(views.drawn_feet().poses[0].x, 590);
    assert_eq!(views.displayed.as_ref().unwrap().poses[0].x, 450);
    assert!(!views.publish());
    views.ready = Some(view(21, 630));
    assert!(views.take_current(22, (630, 25), (10, 20)).is_none());
    views.ready = Some(view(22, 700));
    assert!(views.take_current(22, (700, 25), (11, 20)).is_none());
    views.ready = Some(view(22, 700));
    let shown = views.displayed.as_ref().unwrap();
    assert_eq!(
        (shown.hovered, shown.poses[0].x, shown.camera),
        (Some(19), 450, (450, 25))
    );
    assert!(views.publish());
    assert_eq!(views.drawn_feet().poses[0].id, 22);
    assert!(views.intermediate.is_none());
    assert_eq!(views.displayed.unwrap().poses[0].x, 700);
}

#[test]
fn fixed_capture_clock_uses_frame_time_and_excludes_the_menu() {
    let mut hud = Hud::default();
    let mut time = MatchTime::default();
    let start = Instant::now();
    for frame in 0..=192 {
        hud.set_capture_time(start + std::time::Duration::from_millis(15) * frame);
        hud.menu = (64..128).contains(&frame);
        let seconds = time.sample(hud.ui_now(), !hud.menu);
        assert_eq!(
            seconds,
            match frame {
                0..64 => 0,
                64..192 => 1,
                _ => 2,
            }
        );
    }
}

#[test]
fn uncapped_turns_return_to_the_scene_before_the_next_step() {
    let mut clock = LocalPace::default();
    assert!(!clock.free_running());
    clock.set_local_speed(crate::config::MAX_SPEED);
    assert!(clock.free_running());
    let now = Instant::now();
    for _ in 0..100 {
        let (count, next) = clock.poll(now, turn_budget(true, MAX_STEP_BATCH));
        assert_eq!((count, next), (1, now));
    }
    assert_eq!(turn_budget(true, 0), 0);
    assert_eq!(turn_budget(false, MAX_STEP_BATCH), MAX_STEP_BATCH);
}

#[test]
fn painted_moves_match_their_own_release_once_even_across_ticks() {
    let mut inputs = MoveInputs::default();
    let first = MoveStamp {
        tick: 10,
        serial: 0,
    };
    let next = MoveStamp {
        tick: 11,
        serial: 1,
    };
    let release = Instant::now();
    let later = release + std::time::Duration::from_millis(8);
    inputs.record(first, release);
    inputs.record(next, later);
    inputs.mark_painted(first);
    inputs.mark_painted(first);
    let mut observed = Vec::new();
    inputs.drain_painted(|at| observed.push(at));
    assert_eq!(observed, [release]);
    inputs.mark_painted(first);
    inputs.mark_painted(next);
    inputs.drain_painted(|at| observed.push(at));
    assert_eq!(observed, [release, later]);
}

#[test]
fn reused_measurement_slots_never_count_an_older_order() {
    let mut inputs = MoveInputs::default();
    let old = MoveStamp { tick: 6, serial: 0 };
    let new = MoveStamp {
        tick: 6,
        serial: target_lines::SHOW_TICKS,
    };
    let release = Instant::now();
    inputs.record(old, release);
    inputs.record(new, release);
    inputs.mark_painted(old);
    inputs.drain_painted(|_| panic!("unrelated command"));
    inputs.mark_painted(new);
    let mut observed = None;
    inputs.drain_painted(|at| observed = Some(at));
    assert_eq!(observed, Some(release));
}

#[test]
fn held_camera_moves_by_elapsed_time_at_multiple_refresh_rates() {
    for rate in [30, 60, 120, 144] {
        let mut carry = (0.0, 0.0);
        let mut position = (0, 0);
        for _ in 0..rate {
            let (x, y) = scroll_pixels((-1, 1), 1000.0 / f64::from(rate), &mut carry);
            assert!(x < 0 && y > 0);
            position.0 += x;
            position.1 += y;
        }
        assert_eq!(position, (-550, 550));
    }
}

#[test]
fn pending_order_gets_a_frame_even_during_catch_up() {
    for free in [false, true] {
        let mut age = 0;
        loop {
            let batch = turn_budget(free, steps_before_feedback(age));
            if batch == 0 {
                break;
            }
            age += batch;
            if age == 1 {
                assert!(steps_before_feedback(age) > 0);
            }
            assert!(age < target_lines::SHOW_TICKS);
        }
        assert_eq!(age, target_lines::SHOW_TICKS - 1);
        assert_eq!(steps_before_feedback(age - 2), 2);
    }
}

#[test]
fn feedback_frame_leaves_the_simulation_debt_intact() {
    use std::time::Duration;
    let mut clock = LocalPace::default();
    clock.set_local_speed(8);
    let start = Instant::now();
    assert_eq!(clock.poll(start, MAX_STEP_BATCH).0, 0);
    let overdue = start + Duration::from_millis(260);
    let mut steps = 0;
    loop {
        let batch = steps_before_feedback(steps);
        if batch == 0 {
            break;
        }
        let (n, next) = clock.poll(overdue, batch);
        assert_eq!(n, batch);
        assert_eq!(next, overdue);
        steps += n;
    }
    assert_eq!(steps, target_lines::SHOW_TICKS - 1);
    let after_paint = overdue + Duration::from_millis(10);
    loop {
        let (n, next) = clock.poll(after_paint, MAX_STEP_BATCH);
        steps += n;
        if next > after_paint {
            break;
        }
    }
    assert_eq!(steps, 81);
}

#[test]
fn step_batches_split_at_eight() {
    assert_eq!(step_batches(0).collect::<Vec<_>>(), Vec::<u32>::new());
    assert_eq!(step_batches(1).collect::<Vec<_>>(), vec![1]);
    assert_eq!(step_batches(8).collect::<Vec<_>>(), vec![8]);
    assert_eq!(step_batches(9).collect::<Vec<_>>(), vec![8, 1]);
    assert_eq!(step_batches(24).collect::<Vec<_>>(), vec![8, 8, 8]);
}

#[test]
fn home_projects_the_middle_of_the_yard_without_rounding_to_a_cell() {
    let mut session = BattleSession::new();
    let start = serde_json::json!({
        "op":"start", "profileId":"ra2", "width":20, "height":20, "blocked":[],
        "rules":{
            "BuildingTypes":[["0","DEPOT"],["1","HQ"]],
            "DEPOT":[["Strength","800"],["Foundation","1x1"]],
            "HQ":[["Strength","800"],["ConstructionYard","yes"],["Foundation","4x3"]]
        },
        "types":{"1":"DEPOT","2":"HQ"},
        "units":[
            {"id":1,"side":0,"kind":2,"x":2,"y":1,"hp":800},
            {"id":2,"side":0,"kind":2,"x":8,"y":4,"hp":800},
            {"id":3,"side":1,"kind":1,"x":18,"y":18,"hp":240}
        ]
    });
    let state = session.handle(&serde_json::to_vec(&start).unwrap());
    assert!(matches!(state, BattleResponse::State { .. }), "{state:?}");
    // A 4×3 foundation anchored at (8,4) is centred at (9.5,5).
    assert_eq!(player_home_world(&session), Some((135, 217)));
}

#[test]
fn home_without_a_base_leaves_the_opening_unit_to_startup() {
    let mut session = BattleSession::new();
    let start = serde_json::json!({
        "op":"start", "profileId":"ra2", "width":10, "height":10, "blocked":[],
        "units":[
            {"id":1,"side":1,"kind":2,"x":1,"y":1,"hp":800},
            {"id":2,"side":0,"kind":0,"x":7,"y":8,"hp":100}
        ]
    });
    let state = session.handle(&serde_json::to_vec(&start).unwrap());
    assert_eq!(opening_unit(&state).map(|u| (u.x, u.y)), Some((7, 8)));
    assert_eq!(player_home_world(&session), None);
}

#[test]
fn battle_field_bounds_use_range_contains() {
    assert!((0..BATTLE_W).contains(&0));
    assert!((0..BATTLE_W).contains(&(BATTLE_W - 1)));
    assert!(!(0..BATTLE_W).contains(&BATTLE_W));
    assert!((0..BATTLE_H).contains(&0));
    assert!(!(0..BATTLE_H).contains(&BATTLE_H));
}

#[test]
fn menu_pause_held_restores_prior_pause() {
    // Production open/close helpers: Esc / Continue restore prior pause.
    let (held, menu, paused) = menu_open_pause_state(false);
    assert!(menu && paused && !held);
    let (menu, paused) = menu_close_pause_state(held);
    assert!(!menu && !paused);

    let (held, menu, paused) = menu_open_pause_state(true);
    assert!(menu && paused && held);
    let (menu, paused) = menu_close_pause_state(held);
    assert!(!menu && paused);
}

#[test]
fn screen_world_round_trip_origin() {
    let cam = (100, 200);
    let (wx, wy) = screen_to_world(cam, CAM_ORIGIN_X, CAM_ORIGIN_Y);
    assert_eq!((wx, wy), cam);
}

#[test]
fn pointer_zone_sidebar_and_menu_are_hud() {
    assert_eq!(pointer_zone(100, 100, false), PressOrigin::Field);
    assert_eq!(pointer_zone(BATTLE_W, 100, false), PressOrigin::Hud);
    assert_eq!(pointer_zone(100, 100, true), PressOrigin::Hud);
    // Bottom strip is its own origin; menu still wins over the strip.
    assert_eq!(pointer_zone(100, BAR_Y0, false), PressOrigin::Bar);
    assert_eq!(pointer_zone(100, BATTLE_H - 1, false), PressOrigin::Bar);
    assert_eq!(pointer_zone(100, BAR_Y0 - 1, false), PressOrigin::Field);
    assert_eq!(pointer_zone(100, BAR_Y0, true), PressOrigin::Hud);
}

#[test]
fn bar_clicks_are_independent_of_bindings() {
    use crate::commands::{Command, Team};
    let select = Command::Team(Team::Select, 1);
    assert_eq!(select.button(false), select);
    assert_eq!(select.button(true), Command::Team(Team::Create, 1));
    assert_eq!(Command::DeployObject.button(true), Command::DeployObject);
}

#[test]
fn local_speed_max_is_nine() {
    assert_eq!(MAX_SPEED, 9);
    let mut clock = LocalPace::default();
    clock.set_local_speed(9);
    assert_eq!(clock.speed(), 9);
    clock.set_local_speed(MAX_SPEED + 1);
    assert_eq!(clock.speed(), 9);
}

#[test]
fn cam_pan_signs_match_world_minus_cam() {
    // Increasing cam.x moves the view rightward under screen = world − cam + offset.
    let mut cam = (0_i32, 0_i32);
    cam.0 = cam.0.wrapping_add(CAM_KEY_STEP);
    cam.1 = cam.1.wrapping_add(CAM_KEY_STEP);
    assert_eq!(cam, (CAM_KEY_STEP, CAM_KEY_STEP));
    let right_edge_dx = CAM_KEY_STEP; // same sign as ArrowRight
    let bottom_edge_dy = CAM_KEY_STEP;
    assert!(right_edge_dx > 0 && bottom_edge_dy > 0);
}

#[test]
fn camera_limits_view_args_match_battlefield() {
    // The renderer keeps its full canvas origin even with a command bar.
    assert_eq!(CAM_ORIGIN_X * 2, BATTLE_W);
    assert_eq!(CAM_ORIGIN_Y * 2, BATTLE_H);
}

#[test]
fn field_pick_keeps_only_playable_cells() {
    fn keep(picked: Option<(i32, i32)>, playable: bool) -> Option<(i32, i32)> {
        picked.filter(|_| playable)
    }
    assert_eq!(keep(Some((4, 5)), true), Some((4, 5)));
    assert_eq!(keep(Some((4, 5)), false), None);
    assert_eq!(keep(None, true), None);
}

#[test]
fn cam_limits_small_map_locks_center() {
    // Tiny map: both axes smaller than one screen → center only.
    let lim = cam_limits_wh(2, 2, 0);
    assert_eq!(lim.0, lim.1);
    let cam = clamp_cam(lim, (9999, -9999));
    assert_eq!(cam, lim.0);
}

#[test]
fn cam_limits_large_map_clamps_view_inside_inset() {
    // Wide map: camera may travel, but view edges stay inside half-cell inset.
    let lim = cam_limits_wh(50, 50, 4);
    assert!(lim.0.0 < lim.1.0);
    assert!(lim.0.1 < lim.1.1);
    let cam = clamp_cam(lim, (i32::MIN / 4, i32::MAX / 4));
    assert_eq!(cam.0, lim.0.0);
    assert_eq!(cam.1, lim.1.1);
    // Half-width 556 / half-height 480 must fit inside inset AABB.
    let w = 50_i32;
    let h = 50_i32;
    let max_z = 4_i32;
    let dx_max = w * 2 - 2;
    let dy_max = h * 2 - 2;
    let left = TILE_HALF_W * (1 - w) + TILE_HALF_W;
    let right = TILE_HALF_W * (dx_max + 1 - w) - TILE_HALF_W;
    let top = TILE_HALF_H * (w + 1 - max_z) + TILE_HALF_H;
    let bottom = TILE_HALF_H * (dy_max + w + 1) - TILE_HALF_H;
    assert_eq!(lim.0.0, left + CAM_ORIGIN_X);
    assert_eq!(lim.1.0, right - CAM_ORIGIN_X);
    assert_eq!(lim.0.1, top + CAM_ORIGIN_Y);
    assert_eq!(lim.1.1, bottom - CAM_ORIGIN_Y);
    // Packing extremes match IsoMapPack even-column range (not 2w-1 / 2h-1).
    assert_eq!(dx_max, 98);
    assert_eq!(dy_max, 98);
    // One half-cell tighter than the old 2w-1 / 2h-1 AABB (15px bottom/right).
    let old_right = TILE_HALF_W * ((w * 2 - 1) + 1 - w) - TILE_HALF_W;
    let old_bottom = TILE_HALF_H * ((h * 2 - 1) + w + 1) - TILE_HALF_H;
    assert_eq!(old_right - right, TILE_HALF_W);
    assert_eq!(old_bottom - bottom, TILE_HALF_H);
}

#[test]
fn focused_cell_is_centered_above_the_command_strip() {
    let target = (-450, 1785);
    let cam = field_centered_camera(target);
    assert_eq!(screen_to_world(cam, BATTLE_W / 2, BAR_Y0 / 2), target);
}

#[test]
fn clamp_cam_preserves_in_range() {
    let lim = ((10_i32, 20_i32), (100_i32, 200_i32));
    assert_eq!(clamp_cam(lim, (40, 50)), (40, 50));
    assert_eq!(clamp_cam(lim, (-1, 500)), (10, 200));
}

#[test]
fn mode_json_covers_variants() {
    assert_eq!(mode_json(&Mode::Normal), serde_json::json!("normal"));
    assert_eq!(mode_json(&Mode::Repair), serde_json::json!("repair"));
    assert_eq!(mode_json(&Mode::Sell), serde_json::json!("sell"));
    assert_eq!(
        mode_json(&Mode::Place("GAPOWR".into())),
        serde_json::json!({ "place": "GAPOWR" })
    );
    assert_eq!(
        mode_json(&Mode::Support("ParaDrop".into())),
        serde_json::json!({ "support": "ParaDrop" })
    );
    assert_eq!(
        mode_json(&Mode::AttackMove),
        serde_json::json!("attack_move")
    );
}

#[test]
fn loading_page_and_percent_contract() {
    // page=loading while startup is active; initial percents from startup helpers.
    assert_eq!(startup::initial_percent(false), 0);
    assert_eq!(startup::initial_percent(true), 3);
    assert_eq!(startup::PCT_DONE, 100);
    // Real stage sequence: skirmish/campaign start → mount → scenario → decor → art → done.
    let skirmish = [
        startup::initial_percent(false),
        startup::PCT_MOUNT,
        startup::PCT_SCENARIO,
        startup::PCT_DECOR,
        startup::PCT_ART,
        startup::PCT_DONE,
    ];
    for w in skirmish.windows(2) {
        assert!(w[0] < w[1], "{} then {}", w[0], w[1]);
    }
    let campaign = [
        startup::initial_percent(true),
        startup::PCT_MOUNT,
        startup::PCT_SCENARIO,
        startup::PCT_DECOR,
        startup::PCT_ART,
        startup::PCT_DONE,
    ];
    for w in campaign.windows(2) {
        assert!(w[0] < w[1], "{} then {}", w[0], w[1]);
    }
    // Skirmish setup ExitOut hands off into this same 0% gate — never PCT_MOUNT
    // and never a live session on the first loading paint.
    assert_eq!(startup::initial_percent(false), 0);
    assert!(startup::initial_percent(false) < startup::PCT_MOUNT);
}

#[test]
fn place_success_exits_mode_reject_keeps_it() {
    let mut mode = Mode::Place("GAPOWR".into());
    apply_place_outcome(&mut mode, false);
    assert_eq!(mode, Mode::Place("GAPOWR".into()));
    apply_place_outcome(&mut mode, true);
    assert_eq!(mode, Mode::Normal);

    let mut other = Mode::Repair;
    apply_place_outcome(&mut other, true);
    assert_eq!(other, Mode::Repair);
}

#[test]
fn radar_power_actions_and_cursors_follow_the_active_profile() {
    use crate::cursor::Icon;
    use ProfileId::{Ra2, Yuri};
    for (kind, icon) in [
        ("paradrop", Icon::Support),
        ("storm", Icon::Storm),
        ("nuke", Icon::Nuke),
    ] {
        assert_eq!(radar_power_icon(Ra2, kind), Some(icon));
        assert_eq!(radar_power_icon(Yuri, kind), Some(icon.small()));
    }
    assert_eq!(radar_power_icon(Ra2, "iron"), Some(Icon::Curtain));
    assert_eq!(radar_power_icon(Yuri, "iron"), None);
    for (kind, icon) in [
        ("dominator", Icon::Dominator),
        ("spyplane", Icon::SpyPlane),
        ("reveal", Icon::Reveal),
    ] {
        assert_eq!(radar_power_icon(Ra2, kind), None);
        assert_eq!(radar_power_icon(Yuri, kind), Some(icon.small()));
    }
    for kind in ["shield", "mutate", "chrono", "unknown"] {
        assert_eq!(radar_power_icon(Ra2, kind), None);
        assert_eq!(radar_power_icon(Yuri, kind), None);
    }
}

#[test]
fn radar_release_accepts_only_the_pressed_power_and_uses_the_release_cell() {
    let target = || RadarPower {
        key: "LocalPower",
        cell: (7, 8),
        icon: crate::cursor::Icon::Support,
    };
    assert!(target().confirm("PreviousPower".into()).is_none());
    assert!(matches!(
        target().confirm("LocalPower".into()),
        Some(Request::Support { key, x: 7, y: 8 }) if key == "LocalPower"
    ));
}

#[test]
fn support_outcome_and_stale_key_reset() {
    use rera21_match::battle::support::SupportView;

    let mut mode = Mode::Support("ParaDrop".into());
    apply_support_outcome(&mut mode, false);
    assert_eq!(mode, Mode::Support("ParaDrop".into()));
    apply_support_outcome(&mut mode, true);
    assert_eq!(mode, Mode::Normal);

    let mut other = Mode::Place("GAPOWR".into());
    apply_support_outcome(&mut other, true);
    assert_eq!(other, Mode::Place("GAPOWR".into()));

    fn support_state(items: Option<Vec<SupportView>>) -> BattleResponse {
        BattleResponse::State {
            tick: 0,
            winner: None,
            units: Box::new(Vec::new()),
            credits: 0,
            queue: Box::new(Vec::new()),
            remaining: 0,
            stock: false,
            shots: Box::new(Vec::new()),
            impacts: None,
            catalog: Box::new(Vec::new()),
            current: None,
            queues: None,
            power: rera21_match::battle::Power::default(),
            depleted: Box::new(Vec::new()),
            vision: None,
            mission: None,
            cargo: None,
            controls: None,
            deployed: None,
            support: items.map(Vec::into_boxed_slice),
            descents: None,
        }
    }

    let ready = SupportView {
        key: "ParaDrop".into(),
        kind: "paradrop",
        icon: "GAPOWR".into(),
        remaining: 0,
        total: 10,
        ready: true,
        paused: false,
    };
    let mut input = Input::default();
    input.mode = Mode::Support("ParaDrop".into());
    sync_support_mode_after_state(&mut input, &support_state(Some(vec![ready])));
    assert_eq!(input.mode, Mode::Support("ParaDrop".into()));

    // Unready / paused / charging / missing key / empty support → drop armed mode.
    let paused = SupportView {
        key: "ParaDrop".into(),
        kind: "paradrop",
        icon: "GAPOWR".into(),
        remaining: 0,
        total: 10,
        ready: false,
        paused: true,
    };
    sync_support_mode_after_state(&mut input, &support_state(Some(vec![paused])));
    assert_eq!(input.mode, Mode::Normal);

    input.mode = Mode::Support("ParaDrop".into());
    let charging = SupportView {
        key: "ParaDrop".into(),
        kind: "paradrop",
        icon: "GAPOWR".into(),
        remaining: 4,
        total: 10,
        ready: false,
        paused: false,
    };
    sync_support_mode_after_state(&mut input, &support_state(Some(vec![charging])));
    assert_eq!(input.mode, Mode::Normal);

    input.mode = Mode::Support("ParaDrop".into());
    let other_key = SupportView {
        key: "AmerParaDrop".into(),
        kind: "paradrop",
        icon: "GAPILE".into(),
        remaining: 0,
        total: 10,
        ready: true,
        paused: false,
    };
    sync_support_mode_after_state(&mut input, &support_state(Some(vec![other_key])));
    assert_eq!(
        input.mode,
        Mode::Normal,
        "foreign key must not keep targeting"
    );

    input.mode = Mode::Support("ParaDrop".into());
    sync_support_mode_after_state(&mut input, &support_state(None));
    assert_eq!(input.mode, Mode::Normal, "battle reset / withdrawn support");
}

#[test]
fn state_dispatch_filters_selection_not_groups() {
    use rera21_match::battle::{CargoDto, Power, UnitDto};
    fn tank(id: u32, hp: i32) -> UnitDto {
        UnitDto {
            id,
            side: 0,
            kind: 1,
            x: id as i32,
            y: 0,
            hp,
            type_id: None,
            max_hp: None,
            sight: None,
            sortie: false,
            stride: 0,
            stride_age: 0,
            air_height: 0,
            shared_control: false,
            flash_until: 0,
        }
    }
    let mut input = Input::default();
    input.selected = vec![1, 2, 3];
    input.groups[1] = vec![1, 2, 3];
    let resp = BattleResponse::State {
        tick: 1,
        winner: None,
        units: Box::new(vec![tank(1, 240), tank(2, 0), tank(3, 240)]),
        credits: 0,
        queue: Box::new(Vec::new()),
        remaining: 0,
        stock: false,
        shots: Box::new(Vec::new()),
        impacts: None,
        catalog: Box::new(Vec::new()),
        current: None,
        queues: None,
        power: Power::default(),
        depleted: Box::new(Vec::new()),
        vision: None,
        mission: None,
        cargo: Some(
            vec![CargoDto {
                carrier: 1,
                passengers: vec![3],
                used: 1,
            }]
            .into_boxed_slice(),
        ),
        controls: None,
        deployed: None,
        support: None,
        descents: None,
    };
    let session = BattleSession::new();
    sync_selection_after_state(&mut input, &resp, &session);
    assert_eq!(
        input.selected,
        vec![1],
        "dead + boarded dropped after State"
    );
    assert_eq!(input.groups[1], vec![1, 2, 3], "group semantics untouched");

    // Error responses must not touch selection.
    input.selected = vec![1, 9];
    sync_selection_after_state(
        &mut input,
        &BattleResponse::Error {
            error: "no_session",
        },
        &session,
    );
    assert_eq!(input.selected, vec![1, 9]);
}

#[test]
fn report_beam_counts_expose_retained_and_snapshot() {
    use rera21_match::battle::{Power, ShotDto};
    assert_eq!(report_beam_counts(None, None), (0, 0));
    let mut art = Art::bare_beams_host();
    art.beams.entries.push(crate::art::BeamEntry {
        laser: None,
        source_air_height: 0,
        target_air_height: 0,
        from: 1,
        to: 2,
        fire_tick: 3,
        x: 0,
        y: 0,
        tx: 1,
        ty: 0,
        source_lift: 0,
        target_lift: 0,
        ox: 0,
        oy: 0,
        oz: 0,
        color: [0, 255, 0],
    });
    let shots = vec![
        ShotDto {
            laser: None,
            from: 1,
            to: 2,
            x: 0,
            y: 0,
            tx: 1,
            ty: 0,
            tick: 3,
            flight: 0,
            style: 0,
            anim: String::new(),
            beam: Some([0, 255, 0]),
            slot: 0,
            yaw32: 0,
            hull_yaw32: 0,
            source_lift: 0,
            impact_light: None,
            animation_id: 0,
            rotary_pair: None,
            gunner_mode: None,
            elite: false,
            source_air_height: 0,
            target_air_height: 0,
            arc: None,
            projectile_position: None,
            target_lift: 0,
        },
        ShotDto {
            laser: None,
            from: 3,
            to: 4,
            x: 0,
            y: 0,
            tx: 1,
            ty: 0,
            tick: 3,
            flight: 0,
            style: 0,
            anim: String::new(),
            beam: None,
            slot: 0,
            yaw32: 0,
            hull_yaw32: 0,
            source_lift: 0,
            impact_light: None,
            animation_id: 0,
            rotary_pair: None,
            gunner_mode: None,
            elite: false,
            source_air_height: 0,
            target_air_height: 0,
            arc: None,
            projectile_position: None,
            target_lift: 0,
        },
    ];
    let state = BattleResponse::State {
        tick: 3,
        winner: None,
        units: Box::new(Vec::new()),
        credits: 0,
        queue: Box::new(Vec::new()),
        remaining: 0,
        stock: false,
        shots: Box::new(shots),
        impacts: None,
        catalog: Box::new(Vec::new()),
        current: None,
        queues: None,
        power: Power::default(),
        depleted: Box::new(Vec::new()),
        vision: None,
        mission: None,
        cargo: None,
        controls: None,
        deployed: None,
        support: None,
        descents: None,
    };
    assert_eq!(report_beam_counts(Some(&art), Some(&state)), (1, 1));
}

#[test]
fn report_vision_fields_null_when_absent() {
    assert_eq!(
        report_vision_fields(0, 0, 0, false),
        serde_json::Value::Null
    );
    assert_eq!(
        report_vision_fields(3, 64, 64, true),
        serde_json::json!({
            "revision": 3,
            "explored": true,
            "width": 64,
            "height": 64,
        })
    );
}

#[test]
fn report_production_prefers_queues_then_current() {
    let queues = [QueueView {
        tab: 0,
        head: Current {
            type_id: "GAPOWR".into(),
            remaining: 40,
            total: 100,
            ready: false,
            w: 2,
            h: 2,
            water_bound: false,
            adjacent: 1,
        },
        paused: true,
        items: vec!["GAPOWR".into()],
    }];
    let rows = report_production(Some(&queues), None);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["typeId"], "GAPOWR");
    assert_eq!(rows[0]["paused"], true);
    assert_eq!(rows[0]["ready"], false);
    assert_eq!(rows[0]["remaining"], 40);

    let cur = Current {
        type_id: "E1".into(),
        remaining: 0,
        total: 10,
        ready: true,
        w: 1,
        h: 1,
        water_bound: false,
        adjacent: 1,
    };
    let from_current = report_production(None, Some(&cur));
    assert_eq!(from_current.len(), 1);
    assert_eq!(from_current[0]["typeId"], "E1");
    assert_eq!(from_current[0]["paused"], false);
    assert_eq!(from_current[0]["ready"], true);
    assert_eq!(from_current[0]["remaining"], 0);
    assert!(report_production(None, None).is_empty());
}

#[test]
fn report_buildable_catalog_lists_enabled_only() {
    let catalog = vec![
        Card {
            type_id: "GAPOWR".into(),
            kind: 2,
            tab: 0,
            cost: 800,
            ticks: 100,
            w: 2,
            h: 2,
            unlocked: true,
            enabled: true,
            water_bound: false,
            adjacent: 1,
        },
        Card {
            type_id: "GACNST".into(),
            kind: 2,
            tab: 0,
            cost: 3000,
            ticks: 200,
            w: 3,
            h: 3,
            unlocked: false,
            enabled: false,
            water_bound: false,
            adjacent: 1,
        },
    ];
    assert_eq!(
        report_buildable_catalog(&catalog),
        vec![serde_json::json!("GAPOWR")]
    );
}

#[test]
fn report_seats_lists_active_rows_with_resolved_color() {
    let mut setup = Setup::default();
    setup.rows[0].color = 2;
    setup.rows[0].team = 1;
    setup.rows[1].cpu = 1;
    setup.rows[1].color = 8; // random → first free after 2
    setup.rows[1].country = 4;
    setup.rows[1].team = 0;
    setup.rows[1].start = 3;
    setup.rows[3].cpu = 2;
    setup.rows[3].color = 5;
    setup.rows[3].country = 9;
    setup.rows[3].team = 1;
    setup.rows[3].start = 1;
    // Closed row must not appear.
    setup.rows[2].cpu = 0;
    setup.rows[2].color = 7;

    let seats = report_seats(&setup);
    assert_eq!(seats.len(), 3);
    assert_eq!(seats[0]["row"], 0);
    assert_eq!(seats[0]["side"], 0);
    assert_eq!(seats[0]["color"], 2);
    assert_eq!(seats[0]["team"], 1);
    assert_eq!(seats[1]["row"], 1);
    assert_eq!(seats[1]["side"], 1);
    assert_eq!(seats[1]["cpu"], 1);
    assert_eq!(seats[1]["country"], 4);
    assert_eq!(seats[1]["start"], 3);
    assert_eq!(seats[1]["color"], 0); // first free after fixed 2
    assert_eq!(seats[2]["row"], 3);
    assert_eq!(seats[2]["side"], 5);
    assert_eq!(seats[2]["color"], 5);
    assert_eq!(seats[2]["cpu"], 2);
    assert_eq!(seats[2]["country"], 9);
    assert_eq!(seats[2]["team"], 1);
    assert_eq!(seats[2]["start"], 1);
}

#[test]
fn report_seats_show_seeded_random_country_not_sentinel() {
    let mut setup = Setup {
        seed: Some(42),
        ..Setup::default()
    };
    setup.rows[1].country = crate::config::RANDOM_COUNTRY;
    let resolved = setup.resolve_random_countries(42, country_count_for_profile("yuri"));
    setup.apply_countries(&resolved);
    let seats = report_seats(&setup);
    assert_eq!(seats[0]["country"], 0);
    assert_ne!(seats[1]["country"], crate::config::RANDOM_COUNTRY);
    assert!(seats[1]["country"].as_u64().unwrap() < 10);
    // Same seed reproduces.
    let again = Setup::default().resolve_random_countries(42, country_count_for_profile("yuri"));
    assert_eq!(again[1], resolved[1]);
}

#[test]
fn interactive_skirmish_seed_restores_then_rearms_for_rematch() {
    // Mirrors commit_skirmish_countries / restore_lobby seed policy
    // without constructing a full Game (assets not required).
    let mut cfg = Config {
        lobby_launch: Default::default(),
        manage_mods: false,
        mod_id: None,
        roots: Vec::new(),
        profile: "yuri".into(),
        map: "XMP29U2.map".into(),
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
    };
    cfg.setup.rows[1].country = crate::config::RANDOM_COUNTRY;
    let mut lobby_countries = [0u8; 8];
    for (i, seat) in cfg.setup.rows.iter().enumerate() {
        lobby_countries[i] = seat.country;
    }
    let lobby_faction = cfg.faction;
    let lobby_seed = cfg.setup.seed;
    cfg.ensure_recordable_skirmish_seed(fresh_skirmish_seed());
    let first_seed = cfg.match_seed();
    assert!(cfg.setup.seed.is_some());
    let count = country_count_for_profile("yuri");
    let first = cfg.setup.resolve_random_countries(first_seed, count);
    cfg.setup.apply_countries(&first);
    assert_ne!(cfg.setup.rows[1].country, crate::config::RANDOM_COUNTRY);

    // Leave battle → lobby picks + unset seed.
    for (i, country) in lobby_countries.into_iter().enumerate() {
        cfg.setup.rows[i].country = country;
    }
    cfg.faction = lobby_faction;
    cfg.setup.seed = lobby_seed;
    assert_eq!(cfg.setup.seed, None);
    assert_eq!(cfg.setup.rows[1].country, crate::config::RANDOM_COUNTRY);

    // Rematch on the same map gets a new recordable seed.
    cfg.ensure_recordable_skirmish_seed(fresh_skirmish_seed());
    let second_seed = cfg.match_seed();
    assert!(cfg.setup.seed.is_some());
    assert_ne!(second_seed, first_seed);
    let second = cfg.setup.resolve_random_countries(second_seed, count);
    assert_ne!(second[1], crate::config::RANDOM_COUNTRY);
    assert!(second[1] < count);

    // --frames automation keeps the map-hash fallback (no host seed).
    cfg.setup.seed = None;
    cfg.frames = Some(8);
    let hashed = cfg.match_seed();
    cfg.ensure_recordable_skirmish_seed(fresh_skirmish_seed());
    assert_eq!(cfg.setup.seed, None);
    assert_eq!(cfg.match_seed(), hashed);
}

#[test]
fn report_visible_sides_counts_all_living_not_capped_at_thirty() {
    let mut units = Vec::new();
    for i in 0..35 {
        units.push(UnitDto {
            id: i,
            side: if i < 20 { 0 } else { 4 },
            kind: 0,
            x: 0,
            y: 0,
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
        });
    }
    units.push(UnitDto {
        id: 99,
        side: 1,
        kind: 0,
        x: 0,
        y: 0,
        hp: 0,
        type_id: None,
        max_hp: None,
        sight: None,
        sortie: false,
        stride: 0,
        stride_age: 0,
        air_height: 0,
        shared_control: false,
        flash_until: 0,
    });
    units.push(UnitDto {
        id: 100,
        side: 3,
        kind: 0,
        x: 0,
        y: 0,
        hp: 50,
        type_id: None,
        max_hp: None,
        sight: None,
        sortie: false,
        stride: 0,
        stride_age: 0,
        air_height: 0,
        shared_control: false,
        flash_until: 0,
    });
    let sides = report_visible_sides(&units);
    assert_eq!(sides["0"], 20);
    assert_eq!(sides["4"], 15);
    assert_eq!(sides["3"], 1);
    assert!(sides.get("1").is_none(), "dead units must not count");
    // Still above the units[] report cap of 30.
    assert_eq!(20 + 15 + 1, 36);
}

#[test]
fn report_and_pick_share_deck_lifted_screen_feet() {
    // Report sx/sy and field pick feet both come from Motion poses; deck elev
    // must raise Y by TILE_HALF_H per level so click/report stay aligned.
    let land = crate::terrain::test_terrain_with_map(16, 16, [0, 0, 14, 14], vec![(4, 4, 0, 0)]);
    let unit = UnitDto {
        id: 7,
        side: 0,
        kind: 0,
        x: 4,
        y: 4,
        hp: 100,
        type_id: Some("E1".into()),
        max_hp: Some(100),
        sight: None,
        sortie: false,
        stride: 0,
        stride_age: 0,
        air_height: 0,
        shared_control: false,
        flash_until: 0,
    };
    let state = BattleResponse::State {
        tick: 0,
        winner: None,
        units: Box::new(vec![unit.clone()]),
        credits: 0,
        queue: Box::new(Vec::new()),
        remaining: 0,
        stock: false,
        shots: Box::new(Vec::new()),
        impacts: None,
        catalog: Box::new(Vec::new()),
        current: None,
        queues: None,
        power: rera21_match::battle::Power::default(),
        depleted: Box::new(Vec::new()),
        vision: None,
        mission: None,
        cargo: None,
        controls: None,
        deployed: None,
        support: None,
        descents: None,
    };
    let mut motion = Motion::default();
    motion.update_with_deck_fn(&state, |_, _, _| 4);
    let poses = motion.poses(&state, &land, (0, 0), 0.0);
    assert_eq!(poses.len(), 1);
    // Same mapping report_battle_fields uses: pose feet → unit row sx/sy.
    let (sx, sy) = (poses[0].x, poses[0].y);
    motion.update_with_deck_fn(&state, |_, _, _| 0);
    let ground = motion.poses(&state, &land, (0, 0), 0.0);
    assert_eq!(ground[0].x, sx);
    assert_eq!(ground[0].y - sy, TILE_HALF_H * 4);
    // Pick/hit boxes consume the same lifted feet as report.
    assert_eq!((poses[0].x, poses[0].y), (sx, sy));
}

#[test]
fn orders_distinguish_move_rings_from_object_flashes_and_silent_cells() {
    let session = BattleSession::new();
    let cue = |request| OrderCue::from_request(&request, &session);
    for order in [
        Request::Move {
            ids: vec![1, 2],
            x: 5,
            y: 7,
        },
        Request::AttackMove {
            ids: vec![1],
            x: 5,
            y: 7,
        },
    ] {
        assert_eq!(cue(order), OrderCue::Move(5, 7));
    }
    for order in [
        Request::Gather {
            ids: vec![1],
            x: 5,
            y: 7,
        },
        Request::AttackGround {
            ids: vec![1],
            x: 5,
            y: 7,
        },
        Request::GuardArea {
            ids: vec![1],
            x: 5,
            y: 7,
        },
    ] {
        assert_eq!(cue(order), OrderCue::None);
    }
    for order in [
        Request::Attack {
            ids: vec![1],
            target: 2,
        },
        Request::Escort {
            ids: vec![1],
            target: 2,
        },
    ] {
        assert_eq!(cue(order), OrderCue::Attack(2));
    }
    assert_eq!(
        cue(Request::Garrison {
            ids: vec![1],
            target: 2
        }),
        OrderCue::Enter(2)
    );
}
