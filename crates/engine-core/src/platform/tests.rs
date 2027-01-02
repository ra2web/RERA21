use super::*;

#[test]
fn overlapping_hide_events_resume_once_after_the_last_blocker() {
    let start = Instant::now();
    let later = start + Duration::from_secs(9);
    let mut visibility = Visibility::default();
    assert!(visibility.drawable());
    visibility.occluded = true;
    assert_eq!(visibility.update(800, 600, false, start), None);
    assert!(!visibility.drawable());
    visibility.suspended = true;
    visibility.occluded = false;
    assert_eq!(visibility.update(800, 600, false, later), None);
    visibility.suspended = false;
    assert_eq!(visibility.update(0, 600, false, later), None);
    assert_eq!(visibility.update(800, 0, false, later), None);
    assert!(!visibility.drawable());
    assert_eq!(visibility.update(800, 600, false, later), Some(start));
    assert!(visibility.drawable());
    assert_eq!(visibility.update(800, 600, false, later), None);
}

#[test]
fn measurements_allow_occlusion_but_require_a_surface() {
    let mut visibility = Visibility {
        occluded: true,
        ..Visibility::default()
    };
    let now = Instant::now();
    visibility.update(800, 600, true, now);
    assert!(visibility.drawable());
    visibility.update(0, 0, true, now);
    assert!(!visibility.drawable());
}

#[test]
fn timer_rechecks_converge_without_spinning_or_rebasing_the_deadline() {
    let start = Instant::now();
    let end = start + Duration::from_millis(16);
    assert_eq!(timer_wake(start, end, false), end);
    assert_eq!(timer_wake(end, end, true), end);
    if cfg!(target_os = "macos") {
        let wake = timer_wake(start, end, true);
        let sleep = wake - start;
        assert_eq!(wake + sleep / 4, end);
        // A late timer must never create a catch-up wait.
        let late = end + Duration::from_millis(2);
        assert_eq!(timer_wake(late, end, true), end);
        let short = end - Duration::from_micros(200);
        assert_eq!(timer_wake(short, end, true), end);
    }
    let mut time = start;
    let mut wakes = 0;
    while time < end {
        let next = timer_wake(time, end, true);
        assert!(next > time && next <= end);
        time = next;
        wakes += 1;
    }
    assert_eq!(wakes, if cfg!(target_os = "macos") { 4 } else { 1 });
    assert_eq!(time, end);
}

#[test]
fn due_batches_share_a_wake_and_yield_to_paint_and_input() {
    let start = Instant::now();
    for period in [INPUT_SLICE / 2, PAINT_PERIOD] {
        let mut elapsed = Duration::ZERO;
        let mut batches = 0;
        let next = pump_due(
            start,
            start + period,
            true,
            |limit| {
                assert_eq!(limit, start + period);
                batches += 1;
                Some(start)
            },
            || {
                elapsed += Duration::from_micros(250);
                start + elapsed
            },
        );
        assert_eq!(next, Some(start));
        assert_eq!(
            Duration::from_micros(250) * batches,
            period.min(INPUT_SLICE)
        );
    }
}

#[test]
fn blocking_present_allows_one_shared_slice_without_postponing_ready_feedback() {
    let shown_at = Instant::now();
    let paint = shown_at + PAINT_PERIOD;
    let now = shown_at + Duration::from_millis(33);
    for catch_up in [true, false] {
        let mut elapsed = Duration::ZERO;
        let mut batches = 0;
        let next = pump_due(
            now,
            paint,
            catch_up,
            |deadline| {
                assert_eq!(deadline, if catch_up { now + INPUT_SLICE } else { paint });
                batches += 1;
                Some(now)
            },
            || {
                elapsed += INPUT_SLICE / 4;
                now + elapsed
            },
        );
        assert_eq!(next, Some(now));
        assert_eq!(batches, if catch_up { 4 } else { 1 });
        assert!(presentation_due(now + elapsed, paint, false, false, 0, 1));
    }
}

#[test]
fn a_future_tick_or_feedback_barrier_ends_the_slice_immediately() {
    let start = Instant::now();
    for stop in [None, Some(start + Duration::from_millis(1))] {
        let mut deadlines = [Some(start), stop].into_iter();
        let next = pump_due(
            start,
            start + PAINT_PERIOD,
            false,
            |_| deadlines.next().expect("advanced past the barrier"),
            || start,
        );
        assert_eq!(next, stop);
        assert_eq!(deadlines.len(), 0);
    }
}

#[test]
fn crossing_a_paired_deadline_requires_a_new_simulation_step() {
    let due = Instant::now();
    let late = due + Duration::from_nanos(1);
    assert!(!presentation_due(late, due, false, true, 12, 12));
    assert!(presentation_due(late, due, false, true, 12, 13));
    assert!(!presentation_due(due, late, false, true, 12, 13));
    assert!(presentation_due(due, late, true, true, 12, 12));
    assert!(presentation_due(late, due, false, false, 12, 12));
}

#[test]
fn frame_deadlines_do_not_accumulate_small_wake_delays() {
    let start = Instant::now();
    let phase = start + Duration::from_micros(321);
    assert_eq!(paint_deadline(start, phase), start + PAINT_PERIOD);
    let late = start + PAINT_PERIOD * 6;
    assert_eq!(paint_deadline(start, late), late + PAINT_PERIOD);
    assert_eq!(paint_deadline(late, phase), phase + PAINT_PERIOD);
}

#[test]
fn realtime_offscreen_is_explicit_and_never_mixes_with_capture_steps() {
    let clock = parse_script("0 realtime\n1 report").unwrap();
    assert!(!fixed_capture(true, &clock).unwrap());
    assert!(fixed_capture(false, &clock).is_err());
    assert!(fixed_capture(true, &[]).unwrap());
    assert!(!fixed_capture(false, &[]).unwrap());
    let both = parse_script("0 fixed-step\n0 realtime").unwrap();
    assert!(fixed_capture(true, &both).is_err());
    assert!(parse_script("1 realtime").is_err());
    assert!(parse_script("0 realtime 100").is_err());
}

#[test]
fn fixed_capture_requires_a_frame_zero_directive() {
    assert!(parse_script("0 fixed-step").is_ok());
    assert!(parse_script("1 fixed-step").is_err());
    assert!(parse_script("0 fixed-step 3").is_err());
}

#[test]
fn resize_script_uses_physical_pixels() {
    let step = parse_script_line("15 resize 1294 962").unwrap();
    assert_eq!(step.kind, ScriptKind::Resize(PhysicalSize::new(1294, 962)));
    for bad in [
        "0 resize 0 962",
        "1 resize -1 2",
        "2 resize 4",
        "3 resize 4 5 6",
        "4 resize 4294967295 4294967295",
    ] {
        assert!(parse_script_line(bad).is_err());
    }
}

#[test]
fn parse_script_accepts_pointer_key_report() {
    let script = parse_script(
        "\
0 move 10 20
0 down 10 20 shift
1 up 11 21 shift ctrl
2 right 0 0
3 key KeyD
4 report
",
    )
    .unwrap();
    assert_eq!(script.len(), 6);
    assert_eq!(script[0].frame, 0);
    assert!(matches!(
        &script[0].kind,
        ScriptKind::Pointer {
            action,
            x: 10,
            y: 20,
            shift: false,
            ctrl: false,
            alt: false
        } if action == "move"
    ));
    assert!(matches!(
        &script[1].kind,
        ScriptKind::Pointer {
            action,
            shift: true,
            ctrl: false,
            ..
        } if action == "down"
    ));
    assert!(matches!(
        &script[2].kind,
        ScriptKind::Pointer {
            action,
            shift: true,
            ctrl: true,
            ..
        } if action == "up"
    ));
    assert!(matches!(&script[4].kind, ScriptKind::Key(k) if k == "KeyD"));
    assert!(matches!(&script[5].kind, ScriptKind::Report));
}

#[test]
fn parse_script_rejects_illegal_lines() {
    assert!(parse_script("x move 1 2").is_err());
    assert!(parse_script("0 jump 1 2").is_err());
    assert!(parse_script("0 down 1").is_err());
    assert!(parse_script("0 key").is_err());
    assert!(parse_script("0 key KeyD extra").is_err());
    assert!(parse_script("0 report now").is_err());
    assert!(parse_script("0 move 1 2 invalid").is_err());
    assert!(matches!(
        parse_script("0 move 1 2 alt").unwrap()[0].kind,
        ScriptKind::Pointer { alt: true, .. }
    ));
}

#[test]
fn parse_script_accepts_capture() {
    let script = parse_script("18 capture\n4 report\n18 capture\n").unwrap();
    assert_eq!(script.len(), 3);
    assert_eq!(script[0].frame, 4);
    assert!(matches!(script[0].kind, ScriptKind::Report));
    assert_eq!(script[1].frame, 18);
    assert!(matches!(script[1].kind, ScriptKind::Capture));
    assert_eq!(script[2].frame, 18);
    assert!(matches!(script[2].kind, ScriptKind::Capture));
}

#[test]
fn capture_effect_requires_a_clip_and_does_not_limit_fixed_frames() {
    let mut script = parse_script("2 capture-effect BURST 4\n").unwrap();
    assert_eq!(script[0].kind, ScriptKind::CaptureEffect("BURST".into(), 4));
    assert!(parse_script("0 capture-effect BURST").is_err());
    assert!(parse_script("0 capture-effect BURST 0 file.png").is_err());
    assert!(plan_capture_frames(&script, true, true).is_empty());
    for frame in 0..32 {
        script.push(ScriptEvent {
            frame,
            kind: ScriptKind::Capture,
        });
    }
    assert_eq!(plan_capture_frames(&script, true, true).len(), 32);
    assert!(plan_capture_frames(&script, false, true).is_empty());
}

#[test]
fn parse_script_rejects_capture_path() {
    assert!(parse_script("18 capture out.png").is_err());
    assert!(parse_script("0 capture ./shots/a.png").is_err());
    assert!(parse_script("1 capture extra").is_err());
}

#[test]
fn capture_frame_path_uses_stem_beside_snapshot() {
    assert_eq!(
        capture_frame_path(Path::new("out.png"), 18),
        PathBuf::from("out-f18.png")
    );
    assert_eq!(
        capture_frame_path(Path::new("artifacts/shot.png"), 0),
        PathBuf::from("artifacts/shot-f0.png")
    );
    assert_eq!(
        capture_frame_path(Path::new("/tmp/menu.png"), 7),
        PathBuf::from("/tmp/menu-f7.png")
    );
}

#[test]
fn plan_capture_merges_duplicates_and_supports_a_whole_return_flight() {
    let mut text = String::from("1 capture\n2 capture\n");
    for frame in 0..320u32 {
        text.push_str(&format!("{frame} capture\n"));
    }
    let script = parse_script(&text).unwrap();
    let planned = plan_capture_frames(&script, true, true);
    assert_eq!(planned.len(), 320);
    assert!((0..320).all(|frame| planned.contains(&frame)));
    assert!(plan_capture_frames(&script, false, true).is_empty());
    assert!(plan_capture_frames(&script, true, false).is_empty());
}

#[test]
fn parse_script_sorts_by_zero_based_frame() {
    let script = parse_script("2 report\n0 key KeyA\n1 move 1 2\n").unwrap();
    assert_eq!(
        script.iter().map(|e| e.frame).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
}

#[test]
fn percentile_p95_matches_nearest_rank() {
    let samples = [10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0];
    assert_eq!(percentile_ms(&samples, 0.95), 100.0);
    assert_eq!(percentile_ms(&[], 0.95), 0.0);
    assert_eq!(percentile_ms(&[7.0], 0.95), 7.0);
}

#[test]
fn p95_sample_range_is_zero_based_half_open() {
    assert_eq!(p95_sample_range(0), (0, 0));
    assert_eq!(p95_sample_range(12), (0, 12));
}

#[test]
fn focus_gates_input_while_visible_battles_and_movies_keep_running() {
    let visibility = Visibility::default();
    assert!(!visibility.accepts_input(false));
    assert!(visibility.accepts_input(true));
    assert!(visibility.needs_frames(true));
    assert!(visibility.needs_frames(false));
}

#[test]
fn hidden_battle_keeps_frames_except_while_suspended_or_zero_sized() {
    let mut v = Visibility {
        occluded: true,
        ..Visibility::default()
    };
    let now = Instant::now();
    assert_eq!(v.update(800, 600, false, now), None);
    assert!(!v.drawable() && !v.accepts_input(true));
    assert!(v.needs_frames(true));
    assert!(!v.needs_frames(false)); // menu, loading, pause or game over
    v.suspended = true;
    let later = now + Duration::from_secs(4);
    assert_eq!(v.update(800, 600, false, later), None);
    assert!(!v.needs_frames(true));
    v.suspended = false;
    assert_eq!(v.update(0, 600, false, later), None);
    assert!(!v.needs_frames(true));
    assert_eq!(v.update(800, 600, false, later), None);
    assert!(v.needs_frames(true));
    assert!(!v.drawable());
    v.occluded = false;
    assert_eq!(v.update(800, 600, false, later), Some(now));
    assert!(v.drawable() && v.needs_frames(true));
}

#[test]
fn lan_lobby_and_battle_survive_focus_loss_occlusion_and_minimize() {
    let mut v = Visibility::default();
    let now = Instant::now();
    assert!(!v.background_lan(true, true));
    // An unfocused compositor may suppress redraws without an occlusion event.
    assert!(v.background_lan(false, true));
    assert!(!v.background_lan(false, false));
    v.occluded = true;
    v.update(800, 600, false, now);
    assert!(!v.needs_frames(false)); // no local game clock in a lobby or loading
    assert!(v.background_lan(true, true));
    assert!(!v.background_lan(true, false));
    v.occluded = false;
    v.update(0, 0, false, now);
    assert!(!v.drawable() && !v.host_available());
    assert!(v.background_lan(true, true) && v.can_advance(true));
    assert!(!v.can_advance(false));
    v.suspended = true;
    v.update(800, 600, false, now);
    assert!(!v.background_lan(false, true) && !v.can_advance(true));
    v.suspended = false;
    assert_eq!(v.update(800, 600, false, now), Some(now));
    assert!(v.drawable() && v.can_advance(false));
    assert!(!v.background_lan(true, true));
}

#[test]
fn background_lan_always_sleeps_even_when_uncapped_or_behind() {
    let now = Instant::now();
    let late = now - Duration::from_millis(50);
    for step in [Some(now), Some(late), None] {
        let wake = lan_deadline(now, step, true);
        assert!(wake > now && wake <= now + PAINT_PERIOD);
        assert!(lan_deadline(now, step, false) > now + PAINT_PERIOD);
    }
    let step = now + Duration::from_millis(8);
    assert_eq!(lan_deadline(now, Some(step), true), step);
    assert_eq!(
        lan_deadline(now, Some(now + PAINT_PERIOD * 2), true),
        now + PAINT_PERIOD
    );
}

#[test]
fn physical_and_script_chords_preserve_modifiers() {
    use winit::keyboard::KeyCode;
    let both = ModifiersState::CONTROL | ModifiersState::SHIFT;
    assert_eq!(
        Chord::physical(KeyCode::KeyT, both),
        Chord::script("Ctrl+Shift+KeyT")
    );
    assert_ne!(Chord::physical(KeyCode::KeyT, both), Chord::script("KeyT"));
    assert_eq!(
        Chord::physical(KeyCode::Digit3, ModifiersState::ALT),
        Chord::script("Alt+Digit3")
    );
    let script = parse_script("0 key Ctrl+Digit1\n1 key Shift+Digit9\n2 key Digit0\n").unwrap();
    assert!(matches!(&script[0].kind, ScriptKind::Key(k) if k == "Ctrl+Digit1"));
    assert!(matches!(&script[1].kind, ScriptKind::Key(k) if k == "Shift+Digit9"));
    assert!(matches!(&script[2].kind, ScriptKind::Key(k) if k == "Digit0"));
}

#[test]
fn wheel_moves_the_sidebar_and_allows_both_right_button_edges() {
    let script =
        parse_script("0 rightdown 300 400\n1 move 350 400\n2 rightup 350 400\n3 wheel down")
            .unwrap();
    assert_eq!(script[3].kind, ScriptKind::Wheel(-1.0));
    assert!(parse_script("4 wheel down up").is_err());
    assert!(parse_script("4 wheel left").is_err());
    assert_eq!(wheel_lines(MouseScrollDelta::LineDelta(0.0, 1.0)), Some(1.));
    assert_eq!(
        wheel_lines(MouseScrollDelta::LineDelta(0.0, -1.0)),
        Some(-1.)
    );
    assert_eq!(wheel_lines(MouseScrollDelta::LineDelta(3.0, 0.0)), None);
    let pixels = |y| MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, y));
    assert_eq!(wheel_lines(pixels(15.0)), Some(0.5));
    assert_eq!(wheel_lines(pixels(-7.5)), Some(-0.25));
    assert_eq!(wheel_lines(pixels(f64::NAN)), None);
}

#[test]
fn fractional_scroll_and_zoom_have_separate_script_routes() {
    let script = parse_script("0 wheel 0.25\n1 wheel down ctrl\n2 wheel -0.5 ctrl").unwrap();
    assert_eq!(script[0].kind, ScriptKind::Wheel(0.25));
    assert_eq!(script[1].kind, ScriptKind::Zoom(-1.));
    assert_eq!(script[2].kind, ScriptKind::Zoom(-0.5));
    for bad in [
        "0 wheel NaN",
        "0 wheel 0 ctrl",
        "0 wheel inf ctrl",
        "0 wheel up ctrl shift",
    ] {
        assert!(parse_script(bad).is_err());
    }
}

#[test]
fn window_shortcuts_leave_plain_enter_to_the_active_dialog() {
    let enter = PhysicalKey::Code(KeyCode::Enter);
    assert!(!fullscreen_key(enter, ModifiersState::empty()));
    assert!(fullscreen_key(enter, ModifiersState::ALT));
    assert!(fullscreen_key(
        PhysicalKey::Code(KeyCode::NumpadEnter),
        ModifiersState::ALT
    ));
    assert!(fullscreen_key(
        PhysicalKey::Code(KeyCode::F11),
        ModifiersState::empty()
    ));
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
#[test]
fn live_window_prefers_canvas_logical_and_floors_at_800x600() {
    let full = live_window_logical(1920.0, 1200.0);
    assert_eq!(full.width, 1280.0);
    assert_eq!(full.height, 960.0);

    // Same 4:3 as the canvas: largest fit stays ≥800×600 when the display allows.
    let tight = live_window_logical(900.0, 700.0);
    assert!((tight.width - 900.0).abs() < 0.01);
    assert!((tight.height - 675.0).abs() < 0.01);
    assert!(tight.width >= 800.0 && tight.height >= 600.0);

    let tiny = live_window_logical(640.0, 480.0);
    assert!(tiny.width <= 640.0 + 0.01);
    assert!(tiny.height <= 480.0 + 0.01);
    assert!((tiny.width / tiny.height - 1280.0 / 960.0).abs() < 0.001);
}

#[test]
fn stationary_pointer_changes_logical_position_when_a_pause_panel_opens() {
    let point = |x, canvas| crate::present::logical_for(1920, 1080, x, 540., canvas);
    let battle = (1707, 960);
    let panel = (1280, 960);
    assert_eq!(point(960., battle), Some((853, 480)));
    assert_eq!(point(960., panel), Some((640, 480)));
    assert!(point(1850., battle).is_some());
    assert_eq!(point(1850., panel), None);
}

#[test]
fn suspended_visibility_blocks_drawing() {
    let visibility = Visibility {
        suspended: true,
        ..Visibility::default()
    };
    assert!(!visibility.drawable());
}

#[test]
fn winit_input_conversions_match_tactum() {
    let key = tactum::PhysicalKey::from_hid_usage(0x04).expect("KeyA");
    assert_eq!(physical_key_to_winit(key), Some(KeyCode::KeyA));
    assert_eq!(
        physical_key_to_winit(tactum::PhysicalKey::ArrowRight),
        Some(KeyCode::ArrowRight)
    );
    assert_eq!(
        modifiers_to_winit(tactum::Modifiers::empty()),
        ModifiersState::empty()
    );
    let all = modifiers_to_winit(tactum::Modifiers::from_bits(0b1111));
    assert!(all.shift_key());
    assert!(all.control_key());
    assert!(all.alt_key());
    assert!(all.super_key());
}

#[test]
fn host_input_queue_preserves_fifo_order() {
    use crate::host_hooks::{
        HostEvent, HostInputEvent, MouseButton, PointerKind, push_host_input, take_host_inputs,
    };
    let _ = take_host_inputs();
    let e1 = HostInputEvent::CursorMoved {
        x: 10.0,
        y: 20.0,
        kind: PointerKind::Unknown,
    };
    let e2 = HostInputEvent::MouseButton {
        button: MouseButton::Right,
        pressed: true,
        kind: PointerKind::Unknown,
    };
    let e3 = HostInputEvent::Key {
        hid_usage: 0x29,
        pressed: true,
        repeat: false,
    };
    let e4 = HostInputEvent::PointerDelta { dx: 4.5, dy: -3.0 };
    let e5 = HostInputEvent::PointerLockChanged { locked: true };
    let events = [
        HostEvent::HardwareChanged(true),
        e1.into(),
        e2.into(),
        HostEvent::CancelPointer,
        e3.into(),
        HostEvent::CancelKeys,
        e4.into(),
        e5.into(),
        HostEvent::HardwareChanged(false),
    ];
    for event in events {
        push_host_input(event);
    }
    assert_eq!(take_host_inputs(), events);
    assert!(take_host_inputs().is_empty());
}

#[test]
fn format_refresh_hz_handles_known_and_unknown_rates() {
    assert_eq!(format_refresh_hz(Some(120_000)), "120.000");
    assert_eq!(format_refresh_hz(Some(59_940)), "59.940");
    assert_eq!(format_refresh_hz(Some(0)), "unknown");
    assert_eq!(format_refresh_hz(None), "unknown");
}
