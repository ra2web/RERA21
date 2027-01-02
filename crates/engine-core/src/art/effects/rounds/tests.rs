use super::*;
use crate::art::{beam_cell_world3, beam_muzzle_world3};

#[test]
fn rounds_separate_ground_projection_height_and_shadow_displacement() {
    assert_eq!(project((13028., 327., 17249.)), (-494, 1727));
    assert_eq!(project((13038., 374., 17251.)), (-493, 1720));
    assert_eq!(height_pixels(727.), 104);
    assert_eq!(height_pixels(728.), 105);
    let land = crate::terrain::test_terrain_with_map(8, 8, [0, 0, 8, 8], vec![(4, 4, 2, 13)]);
    let high = flight_origin(&land, 4, 4, 4, 104);
    assert_eq!(high, (1024., 728., 1024.));
    assert_eq!(project(high), (0, 15));
    let shadow = |z| shadow_lift(&land, (1024., z, 1024.));
    assert_eq!(shadow(164.), None);
    assert_eq!(shadow(208.), None);
    assert_eq!(shadow(327.), Some(17));
}

#[test]
#[ignore = "requires a local game data directory in RERA21_ASSETS"]
fn mounted_rounds_do_not_share_the_animation_palette_cache() {
    let root = std::path::PathBuf::from(std::env::var_os("RERA21_ASSETS").unwrap());
    let lib = Library::open(&[root], "yuri").unwrap();
    let rules = crate::art::load_ini_chain(&lib, lib.rules_ini_names());
    let mut art = Art::new(&lib, "yuri", "urban", rules);
    let palette = Palette::parse(&lib.read("palette.pal").unwrap()).unwrap();
    let animation = Palette::parse(&lib.read("anim.pal").unwrap()).unwrap();
    for name in ["120MM", "DRAGON"] {
        let clip = art.clip(&lib, name).unwrap();
        let body = art.round_body(&lib, name).unwrap();
        assert_eq!(body.palette, palette);
        assert_eq!(clip.palette, animation);
        assert!(Rc::ptr_eq(&body, &art.round_body(&lib, name).unwrap()));
        assert!(Rc::ptr_eq(&clip, &art.clip(&lib, name).unwrap()));
    }
}

#[test]
fn vertical_trail_blends_each_depth_sample_from_the_new_end() {
    let line = Line {
        color: [216, 216, 255],
        decrement: 16,
    };
    let mut c = Canvas::new();
    c.clear([64, 64, 64, 255]);
    let segment = Segment {
        a: (5, 10),
        b: (5, 13),
        depth_steps: 4,
        tick: 30,
        line,
    };
    segment.paint(&mut c, (0, 0), 30);
    let pixel = |y: usize| &c.pixels[(y * c.w + 5) * 4..][..4];
    assert_eq!(pixel(10), [200, 200, 240, 255]);
    assert_eq!(pixel(11), [208, 212, 248, 255]);
    assert_eq!(pixel(12), pixel(10));
    assert_eq!(pixel(13), [64, 64, 64, 255]);
}

#[test]
fn trails_clip_to_the_active_field_without_crossing_the_sidebar() {
    let mut canvas = Canvas::new();
    let trail = Segment {
        a: (0, 0),
        b: (6, 0),
        depth_steps: 0,
        tick: 10,
        line: Line {
            color: [255; 3],
            decrement: 16,
        },
    };
    for (width, height) in [(1800, 1200), (520, 320)] {
        canvas.resize(width, height);
        canvas.clear([64, 64, 64, 255]);
        let (w, h) = canvas.field_size();
        trail.paint(&mut canvas, (w - 2, h - 1), 10);
        let edge = ((height - 1) * width + w as usize) * 4;
        assert_ne!(canvas.pixels[edge - 4], 64);
        assert_eq!(canvas.pixels[edge], 64);
        trail.paint(&mut canvas, (w - 3, h), 10);
    }
}

#[test]
fn first_guided_sample_does_not_connect_to_the_launcher() {
    let mut missile = flight(0.);
    missile.sampled = true;
    Rc::get_mut(&mut missile.plan).unwrap().line = Some(Line {
        color: [255; 3],
        decrement: 16,
    });
    let first = MissileSample {
        motor_age: None,
        drop_facing: None,
        takeoff_puffs: 0,
        trail: false,
        from: missile.id,
        slot: 0,
        launched: missile.tick,
        tick: missile.tick,
        position: [13028, 17249, 327],
        velocity: [0, 0, 0],
    };
    let samples = [
        first,
        MissileSample {
            tick: first.tick + 1,
            ..first
        },
        MissileSample {
            tick: first.tick + 2,
            position: [13032, 17250, 349],
            ..first
        },
    ];
    let mut segments = Vec::new();
    for _ in 0..2 {
        missile.progress_samples(first.tick + 2, &samples, false, |e| {
            if let Trail::Line(seg) = e {
                segments.push(seg)
            }
        });
    }
    assert_eq!(segments.len(), 1);
    assert_eq!((segments[0].a, segments[0].b), ((-494, 1724), (-494, 1727)));
}

#[test]
fn shroud_gap_preserves_flight_without_connecting_across_hidden_ticks() {
    let check = |batched: bool| {
        let mut missile = flight(0.);
        missile.sampled = true;
        Rc::get_mut(&mut missile.plan).unwrap().line = Some(Line {
            color: [255; 3],
            decrement: 16,
        });
        let start = MissileSample {
            motor_age: None,
            drop_facing: None,
            takeoff_puffs: 0,
            trail: false,
            from: missile.id,
            slot: missile.slot,
            launched: missile.tick,
            tick: missile.tick,
            position: [13028, 17249, 327],
            velocity: [0; 3],
        };
        let next = MissileSample {
            tick: start.tick + 2,
            position: [13100, 17250, 349],
            ..start
        };
        let end = MissileSample {
            tick: start.tick + 3,
            position: [13140, 17250, 355],
            ..start
        };
        let mut lines = Vec::new();
        let mut emit = |e: Trail<'_>| {
            if let Trail::Line(seg) = e {
                lines.push((seg.a, seg.b));
            }
        };
        if batched {
            assert_eq!(
                missile.progress_samples(end.tick, &[start, next, end], false, &mut emit),
                Some(true)
            );
        } else {
            assert_eq!(
                missile.progress_samples(start.tick, &[start], false, &mut emit),
                Some(true)
            );
            assert_eq!(
                missile.progress_samples(start.tick + 1, &[], true, &mut emit),
                Some(true)
            );
            assert!(!missile.has_position_at(start.tick + 1));
            assert_eq!(
                missile.progress_samples(next.tick, &[next], false, &mut emit),
                Some(true)
            );
            assert_eq!(
                missile.progress_samples(end.tick, &[end], false, &mut emit),
                Some(true)
            );
        }
        assert!(missile.has_position_at(end.tick));
        assert_eq!(
            missile.progress_samples(end.tick + 1, &[], false, &mut emit),
            Some(false)
        );
        assert_eq!(lines.len(), 1);
        lines
    };
    assert_eq!(check(false), check(true));
}

#[test]
fn projectile_can_borrow_house_colors_unless_art_uses_animation_colors() {
    let rules = Ini::parse(
        b"[A]\nImage=Body\nFirersPalette=yes\n[B]\nImage=Trail\nFirersPalette=true\n[C]\nImage=Body",
    ).unwrap();
    let art = Ini::parse(b"[Body]\nRotates=yes\n[Trail]\nAnimPalette=yes").unwrap();
    assert!(uses_firer_palette(&rules, &art, "A"));
    assert!(!uses_firer_palette(&rules, &art, "B"));
    assert!(!uses_firer_palette(&rules, &art, "C"));
}

#[test]
fn direct_voxels_use_the_image_layer_and_the_projectile_shadow_flag() {
    let rules =
        Ini::parse(b"[Launcher]\nProjectile=Round\n[Round]\nImage=Hull\nShadow=no").unwrap();
    let art =
        Ini::parse(b"[Hull]\nVoxel=yes\nFlat=yes\n[Pod]\nVoxel=yes\n[Sheet]\nFlat=yes").unwrap();
    let (_, image, shadow) = weapon_parts(&rules, Some("Launcher"), false);
    let hull = FlightModel::projectile(&art, image.unwrap(), shadow).unwrap();
    assert_eq!(hull.kind, FlightKind::Surface);
    assert!(!hull.shadow);
    let pod = FlightModel::projectile(&art, "Pod", true).unwrap();
    assert_eq!(pod.kind, FlightKind::Air);
    assert!(pod.shadow);
    assert!(FlightModel::projectile(&art, "Sheet", true).is_none());
}

#[test]
fn weapon_slot_separates_muzzle_flight_and_impact() {
    let rules = Ini::parse(
        b"[Unit]\nPrimary=Gun\nSecondary=MG\n\
            [Gun]\nProjectile=Shell\nWarhead=Hit\nAnim=Flash\n[Shell]\nImage=Body\nArcing=yes\n\
            [Hit]\nAnimList=Blast\n[MG]\nProjectile=Ray\nAnim=N,NE,E,SE,S,SW,W,NW\n\
            [Ray]\nImage=Hidden\nInviso=yes",
    )
    .unwrap();
    assert_eq!(
        weapon_parts(
            &rules,
            LaunchWeapon::new(false, None, None, false).name(&rules, "Unit"),
            false
        ),
        ("Flash", Some("Body"), true)
    );
    assert_eq!(
        weapon_parts(
            &rules,
            LaunchWeapon::new(true, None, None, false).name(&rules, "Unit"),
            false
        ),
        ("N,NE,E,SE,S,SW,W,NW", None, false)
    );
    assert_eq!(
        weapon_parts(
            &rules,
            LaunchWeapon::new(false, None, None, false).name(&rules, "Missing"),
            false
        ),
        ("", None, false)
    );
}

#[test]
fn launch_rank_controls_ordinary_weapons_independently_per_slot() {
    let rules = Ini::parse(
        b"[Unit]\nPrimary=A\nSecondary=B\nElitePrimary=C\n[A]\nAnim=One\n[B]\nAnim=Two\n[C]\nAnim=Three",
    ).unwrap();
    assert_eq!(
        weapon_parts(
            &rules,
            LaunchWeapon::new(false, None, None, false).name(&rules, "Unit"),
            false
        )
        .0,
        "One"
    );
    assert_eq!(
        weapon_parts(
            &rules,
            LaunchWeapon::new(false, None, None, true).name(&rules, "Unit"),
            false
        )
        .0,
        "Three"
    );
    assert_eq!(
        weapon_parts(
            &rules,
            LaunchWeapon::new(true, None, None, true).name(&rules, "Unit"),
            false
        )
        .0,
        "Two"
    );
}

#[test]
fn infantry_muzzle_cache_separates_rank_and_firing_platform() {
    let rules = Ini::parse(
        b"[Crew]
Primary=Open
ElitePrimary=Rapid
OccupyWeapon=Guard
EliteOccupyWeapon=Sharp",
    )
    .unwrap();
    let mut keys = std::collections::HashSet::new();
    for (elite, direct, sheltered) in [(false, "Open", "Guard"), (true, "Rapid", "Sharp")] {
        let gun = LaunchWeapon::new(false, None, None, elite);
        let post = LaunchWeapon {
            occupied: true,
            ..gun
        };
        assert_eq!(gun.name(&rules, "Crew"), Some(direct));
        assert_eq!(post.name(&rules, "Crew"), Some(sheltered));
        assert!(keys.insert(gun.slot(false)));
        assert!(keys.insert(gun.slot(true)));
        assert!(keys.insert(post.slot(false)));
    }
}

#[test]
fn numbered_loadouts_do_not_reuse_the_default_muzzle() {
    let rules = Ini::parse(b"[Car]\nPrimary=A\nWeapon1=B\nWeapon7=C\nEliteWeapon7=D").unwrap();
    let names = [
        (None, false, "A"),
        (Some(0), true, "B"),
        (Some(6), false, "C"),
        (Some(6), true, "D"),
    ];
    let mut keys = std::collections::HashSet::new();
    for (mode, elite, expected) in names {
        let weapon = LaunchWeapon::new(false, None, mode, elite);
        assert_eq!(weapon.name(&rules, "Car"), Some(expected));
        assert!(keys.insert(weapon.slot(false)));
        assert!(keys.insert(weapon.slot(true)));
    }
}

#[test]
fn rotary_flash_uses_the_launch_pair_and_rank() {
    let rules = Ini::parse(
        b"[Unit]\nPrimary=A\nWeapon3=B\nWeapon4=C\nEliteWeapon4=D\n[A]\nAnim=Spin1\n[B]\nAnim=Spin2\n[C]\nAnim=Air2\n[D]\nAnim=EliteAir2",
    ).unwrap();
    assert_eq!(
        weapon_parts(
            &rules,
            LaunchWeapon::new(false, Some((1, false)), None, false).name(&rules, "Unit"),
            false
        )
        .0,
        "Spin2"
    );
    assert_eq!(
        weapon_parts(
            &rules,
            LaunchWeapon::new(true, Some((1, false)), None, false).name(&rules, "Unit"),
            false
        )
        .0,
        "Air2"
    );
    assert_eq!(
        weapon_parts(
            &rules,
            LaunchWeapon::new(true, Some((1, true)), None, false).name(&rules, "Unit"),
            false
        )
        .0,
        "EliteAir2"
    );
}

#[test]
fn map_bearings_pick_clockwise_flash_and_counterclockwise_missile() {
    assert_eq!(flash_index(45 * 32, 8), 0);
    assert_eq!(flash_index(0, 8), 1);
    assert_eq!(flash_index(270 * 32, 8), 3);
    assert_eq!(flash_index(270 * 32, 1), 0);
    let at = (0.0, 0.0, 0.0);
    assert_eq!(shell_index(at, (-1.0, 0.0, -1.0)), 0);
    assert_eq!(shell_index(at, (0.0, 0.0, -1.0)), 28);
    assert_eq!(shell_index(at, (1.0, 0.0, 0.0)), 20);
}

fn flight(gravity: f64) -> Round {
    Round {
        owner: 0.into(),
        slot: 0,
        sampled: false,
        pending_launch: false,
        drop_facing: None,
        direction: None,
        id: 7,
        tracking: None,
        arc: (gravity > 0.0).then_some([74, 0, 26, gravity as i32]),
        tick: 90_000,
        duration: 8,
        elapsed: 0,
        held: 0,
        last_hold: 0,
        at: beam_muzzle_world3(2, 2, 4, 0, 100, -150),
        aim: beam_cell_world3(6, 2, 2),
        plan: Rc::new(Plan { ..Plan::default() }),
    }
}

#[test]
fn vertical_voxel_uses_its_downward_sample_without_tracking_the_aim_cell() {
    let rules = Ini::parse(
        b"[Release]\nProjectile=Payload\n[Payload]\nVertical=yes\nImage=Body\nShadow=no",
    )
    .unwrap();
    let art = Ini::parse(b"[Body]\nVoxel=yes").unwrap();
    let (_, image, shadow) = weapon_parts(&rules, Some("Release"), false);
    let model = FlightModel::projectile(&art, image.unwrap(), shadow).unwrap();
    assert_eq!(model.kind, FlightKind::Air);
    assert!(!model.shadow);
    let mut shell = flight(1.0);
    shell.arc = Some([0, 0, 0, 1]);
    let sample = MissileSample {
        motor_age: None,
        drop_facing: Some(25),
        takeoff_puffs: 0,
        trail: false,
        from: shell.id,
        slot: shell.slot,
        launched: shell.tick,
        tick: shell.tick + 2,
        position: [151, 271, 544],
        velocity: [0, 0, -3 * 4096],
    };
    assert_eq!(
        shell.progress_samples(sample.tick, &[sample], false, |_| {}),
        Some(true)
    );
    assert_eq!(shell.at, (151., 544., 271.));
    assert_eq!(shell.drop_facing, Some(25));
    assert_eq!(shell.direction, Some((151., 541., 271.)));
}

#[test]
fn physical_shell_visits_replace_analytic_ticks_and_outlive_the_estimate() {
    let mut shell = flight(6.0);
    shell.pending_launch = true;
    shell.duration = 1;
    shell.plan = Rc::new(Plan {
        smoke: Some(("trail".into(), 1)),
        ..Plan::default()
    });
    let launch = MissileSample {
        motor_age: None,
        drop_facing: None,
        takeoff_puffs: 0,
        trail: false,
        from: shell.id,
        slot: shell.slot,
        launched: shell.tick,
        tick: shell.tick,
        position: [1000, 2000, 300],
        velocity: [61, -41, 36].map(|v| v * 4096),
    };
    let samples = [
        launch,
        MissileSample {
            tick: 90_001,
            ..launch
        },
        MissileSample {
            tick: 90_002,
            position: [1061, 1959, 330],
            ..launch
        },
    ];
    let mut particles = Vec::new();
    for _ in 0..2 {
        assert_eq!(
            shell.progress_samples(90_002, &samples, false, |event| {
                if let Trail::Smoke(_, _, tick, _) = event {
                    particles.push(tick);
                }
            }),
            Some(true)
        );
        assert_eq!(shell.at, (1061., 330., 1959.));
        assert_eq!(shell.direction, Some((1122., 366., 1918.)));
        assert!(!shell.pending_launch);
    }
    assert_eq!(particles, [90_000, 90_001, 90_002]);
    assert_eq!(
        shell.progress_samples(90_003, &[], false, |_| {}),
        Some(false)
    );
}

#[test]
fn physical_samples_are_scoped_to_one_launch_and_slot() {
    let mut shell = flight(6.0);
    let other = MissileSample {
        motor_age: None,
        drop_facing: None,
        takeoff_puffs: 0,
        trail: false,
        from: shell.id,
        slot: 1,
        launched: shell.tick,
        tick: shell.tick,
        position: [1, 2, 3],
        velocity: [4096, 0, 0],
    };
    let at = shell.at;
    assert_eq!(
        shell.progress_samples(90_000, &[other], false, |_| {}),
        None
    );
    assert_eq!(shell.at, at);
    assert!(shell.progress_with_holds(90_001, &[], |_| {}));
    assert_eq!(shell.at.0, at.0 + 74.);
    let mut missile = flight(0.);
    missile.sampled = true;
    missile.slot = 1;
    assert_eq!(
        missile.progress_samples(90_000, &[other], false, |_| {}),
        Some(true)
    );
    assert_eq!(missile.at, (1., 3., 2.));
    assert_eq!(
        missile.progress_samples(90_001, &[], false, |_| {}),
        Some(false)
    );
}

#[test]
fn consecutive_holds_can_delay_the_first_visible_sample() {
    let mut shell = flight(6.0);
    shell.pending_launch = true;
    let at = shell.at;
    let first = RoundHold {
        launched: shell.tick,
        from: shell.id,
        slot: 0,
        tick: shell.tick,
    };
    let holds = [
        first,
        RoundHold {
            tick: first.tick + 1,
            ..first
        },
    ];
    for now in [90_000, 90_001, 90_001] {
        assert!(shell.progress_with_holds(now, &holds, |_| {}));
        assert_eq!(shell.elapsed, 0);
        assert_eq!(shell.at, at);
    }
    assert_eq!(shell.held, 2);
    for _ in 0..2 {
        assert!(shell.progress_with_holds(90_002, &holds, |_| {}));
        assert_eq!(shell.at, (at.0 + 74., at.1 + 20., at.2));
    }
    assert!(shell.progress_with_holds(90_003, &holds, |_| {}));
    assert_eq!(shell.elapsed, 1);
}

#[test]
fn repeated_batch_holds_only_the_matching_round_and_never_advances_on_repaint() {
    let mut shell = flight(6.0);
    let mut expected = flight(6.0);
    let hold = RoundHold {
        launched: 90_000,
        from: 7,
        slot: 0,
        tick: 90_003,
    };
    let holds = [
        RoundHold { from: 6, ..hold },
        hold,
        RoundHold { slot: 1, ..hold },
    ];
    expected.advance_to(2);
    for _ in 0..2 {
        assert!(shell.progress_with_holds(90_003, &holds, |_| {}));
        assert_eq!(shell.at, expected.at);
        assert_eq!(shell.held, 1);
    }
    expected.advance_to(7);
    assert!(shell.progress_with_holds(90_008, &holds, |_| {}));
    assert_eq!(shell.at, expected.at);
    assert!(!shell.progress_with_holds(90_009, &holds, |_| {}));
}

#[test]
fn multi_tick_arc_matches_single_steps_and_preserves_the_launch_velocity() {
    let mut batch = flight(6.0);
    let mut single = flight(6.0);
    let start = batch.at;
    batch.advance_to(4);
    for tick in 1..=4 {
        single.advance_to(tick);
    }
    assert_eq!(project(batch.at), project(single.at));
    assert_eq!(batch.at.1 - start.1, 20.0);
    assert_eq!(batch.at.0 - start.0, 296.0);
    batch.advance_to(8);
    assert_eq!(batch.at.1 - start.1, -56.0);
}

#[test]
fn guidance_uses_remaining_time_and_never_restarts_from_the_muzzle() {
    let mut round = flight(0.0);
    round.advance_to(4);
    let at = round.at;
    round.aim = beam_cell_world3(3, 4, 0);
    round.advance_to(6);
    assert_eq!(round.at.0, (at.0 + round.aim.0) / 2.0);
    round.advance_to(8);
    assert_eq!(project(round.at), project(round.aim));
}

#[test]
fn batched_trail_ticks_are_emitted_once_and_stop_before_impact() {
    let mut round = flight(0.0);
    Rc::get_mut(&mut round.plan).unwrap().smoke = Some(("Smoke".into(), 2));
    let mut ticks = Vec::new();
    let mut capture = |sample: Trail<'_>| {
        if let Trail::Smoke(name, _, tick, id) = sample {
            assert_eq!((name, id), ("Smoke", 7));
            ticks.push(tick);
        }
    };
    assert!(round.progress(90_005, &mut capture));
    assert!(round.progress(90_005, &mut capture));
    assert!(!round.progress(90_011, &mut capture));
    assert_eq!(ticks, [90_002, 90_004, 90_006]);
}

fn single_pixel_clip(name: &str, full_light: bool) -> Rc<Clip> {
    use super::super::{Cel, Image, OnceCell, Palette};
    let frame = Cel {
        dx: 0,
        dy: 0,
        image: Image::new(1, 1, vec![80, 160, 240, 255]),
    };
    Rc::new(Clip {
        running_frames: 0,
        full_light,
        above_fog: false,
        name: name.to_owned(),
        bounds: Vec::new(),
        bytes: Vec::new(),
        palette: Palette::parse(&[0; 768]).unwrap(),
        first: 0,
        rate: 900,
        normalized: false,
        opacity: Some(255),
        frames: vec![OnceCell::from(Some(frame))],
    })
}

#[test]
fn elevated_animation_trails_sample_the_current_map_light_on_repaint() {
    let lib = Library::empty(crate::library::ProfileId::Yuri);
    let land = crate::terrain::test_terrain_with_map(8, 8, [0, 0, 8, 8], vec![(2, 2, 0, 13)]);
    let at = (512., 600., 512.);
    for (literal, red) in [(false, 40), (true, 80)] {
        let mut art = Art::bare_beams_host();
        art.effects.clips.insert(
            "Trail".to_owned(),
            Some(single_pixel_clip("Trail", literal)),
        );
        art.trail_particle(&lib, "Trail", at, 0, 1);
        let mut view = View::unlit(&land, project(at), 0);
        for (light, expected) in [(512, red), (1024, 80)] {
            view.light = crate::lighting::FrameLight::test_ambient(light);
            let mut canvas = Canvas::new();
            art.paint_particles(&mut canvas, &view);
            assert_eq!(canvas.pixels[(480 * canvas.w + 556) * 4], expected);
        }
    }
}

#[test]
fn repaint_moves_with_the_camera_without_restarting_a_flash_or_advancing_a_shell() {
    let clip = |name: &str| single_pixel_clip(name, true);
    let mut art = Art::bare_beams_host();
    art.enable_effect_report();
    let mut shell = flight(6.0);
    Rc::get_mut(&mut shell.plan).unwrap().body = Some(clip("Body"));
    let origin = project(shell.at);
    art.effects.rounds.flashes.push(Flash {
        at: origin,
        cell: (2, 2),
        id: shell.id,
        tick: shell.tick,
        clock: 0,
        age: 0,
        clip: clip("Flash"),
    });
    art.effects.rounds.flying.push(shell);
    let land = crate::terrain::test_terrain_with_map(8, 8, [0, 0, 8, 8], vec![(2, 2, 0, 13)]);
    let mut canvas = Canvas::new();
    let mut dusk = View::unlit(&land, origin, 90_000);
    dusk.light = crate::lighting::FrameLight::test_ambient(512);
    art.effects.rounds.flashes[0].at.0 += 10;
    for (normal, red) in [(false, 40), (true, 80)] {
        art.reset_effect_report();
        Rc::get_mut(&mut art.effects.rounds.flashes[0].clip)
            .unwrap()
            .full_light = normal;
        art.paint_rounds(&mut canvas, &dusk);
        assert_eq!(canvas.pixels[(480 * canvas.w + 566) * 4], red);
        assert_eq!(canvas.pixels[(480 * canvas.w + 556) * 4], 80);
    }
    art.effects.rounds.flashes[0].at = origin;
    art.reset_effect_report();
    art.paint_rounds(&mut canvas, &View::unlit(&land, origin, 90_000));
    assert_eq!(
        art.effect_report(),
        [(7, "Flash", 0, 556, 480), (7, "Body", 0, 556, 480)]
    );
    art.reset_effect_report();
    art.paint_rounds(
        &mut canvas,
        &View::unlit(&land, (origin.0 + 10, origin.1), 90_000),
    );
    assert_eq!(
        art.effect_report(),
        [(7, "Flash", 0, 546, 480), (7, "Body", 0, 546, 480)]
    );
    let shell = &mut art.effects.rounds.flying[0];
    assert!(shell.progress(90_004, |_| unreachable!()));
    let now = project(shell.at);
    assert_ne!(now, origin);
    art.reset_effect_report();
    art.paint_rounds(&mut canvas, &View::unlit(&land, now, 90_004));
    assert_eq!(art.effect_report(), [(7, "Body", 0, 556, 480)]);
}

#[test]
fn trailers_require_authored_art_and_expire_on_sim_ticks() {
    let art = Ini::parse(
        b"[Rocket]\nUseLineTrail=yes\nLineTrailColor=216,216,255\n\
            LineTrailColorDecrement=16\n[Other]\nTrailer=Smoke\nSpawnDelay=2\n",
    )
    .unwrap();
    assert_eq!(smoke_spec(&art, "Rocket"), None);
    assert_eq!(smoke_spec(&art, "Other"), Some(("Smoke".into(), 2)));
    assert_eq!(line_spec(&art, "Other"), None);
    let line = line_spec(&art, "Rocket").unwrap();
    assert_eq!(line.color, [216, 216, 255]);
    let seg = Segment {
        a: (0, 0),
        b: (2, 3),
        depth_steps: 4,
        tick: 90_000,
        line,
    };
    assert_eq!(seg.alpha(90_000), 239);
    assert_eq!(seg.alpha(90_014), 15);
    assert_eq!(seg.alpha(90_015), 0);
}

/// The colours of all rounds in a mission in which two computer houses share
/// side 1, and the number of shots from cells that the player has not explored.
fn mission_round_inks(shroud: bool) -> (std::collections::BTreeMap<u32, [u8; 3]>, usize) {
    use rera21_match::battle::{BattleResponse, BattleSession};
    use serde_json::json;
    let rules = Ini::parse(
        b"[Countries]\n0=West\n1=East\n\
          [Colors]\nLightGold=25,255,255\nGreen=104,241,195\nPurple=201,201,189\n\
          [General]\nV3RocketType=ROCKET\nV3RocketDamage=1\nV3RocketAltitude=768\n\
          V3RocketTurnRate=0.05\nV3RocketAcceleration=0.4\nV3RocketBodyLength=256\n\
          [CombatDamage]\nV3Warhead=Heat\n\
          [VehicleTypes]\n0=RACK\n1=GUN\n2=PLATE\n[AircraftTypes]\n0=ROCKET\n\
          [PLATE]\nStrength=9000\nSight=3\n\
          [RACK]\nStrength=300\nSight=8\nPrimary=Launch\nSpawns=ROCKET\nSpawnsNumber=1\n\
          SpawnRegenRate=20\n\
          [ROCKET]\nMissileSpawn=yes\nStrength=50\nSpeed=20\nROT=4\n\
          [Launch]\nRevealOnFire=no\nDamage=1\nRange=10\nROF=60\nSpawner=yes\nWarhead=Heat\nProjectile=Hidden\n\
          [Hidden]\nInviso=yes\n\
          [GUN]\nStrength=300\nSight=8\nPrimary=Mortar\n\
          [Mortar]\nRevealOnFire=no\nDamage=1\nRange=10\nROF=60\nSpeed=20\nWarhead=Heat\nProjectile=Shell\n\
          [Shell]\nArcing=yes\nImage=BOMB\n\
          [Heat]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n",
    )
    .unwrap();
    let map = Ini::parse(
        b"[Basic]\nPlayer=Local\n[Houses]\n0=Local\n1=First\n2=Second\n\
          [Local]\nCountry=West\nPlayerControl=yes\n\
          [First]\nCountry=East\nColor=Green\nAllies=First,Second\n\
          [Second]\nCountry=East\nColor=Purple\nAllies=First,Second\n",
    )
    .unwrap();
    let sections = |ini: &Ini| -> serde_json::Value {
        ini.sections()
            .map(|(name, entries)| (name.to_owned(), json!(entries)))
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    let unit = |id: u32, side: u8, x: i32, y: i32| json!({"id": id, "side": side, "kind": 1, "x": x, "y": y, "hp": 300});
    let mut session = BattleSession::new();
    let mut handle = |request: serde_json::Value| {
        let state = session.handle(&serde_json::to_vec(&request).unwrap());
        assert!(matches!(state, BattleResponse::State { .. }), "{state:?}");
        state
    };
    let mut state = handle(json!({
        "op": "start", "profileId": "yuri", "width": 20, "height": 20, "blocked": [],
        "campaign": true, "shroud": shroud, "scenario": sections(&map), "rules": sections(&rules),
        "types": {"1": "PLATE", "2": "RACK", "3": "RACK", "4": "GUN"},
        "owners": {"1": "Local", "2": "First", "3": "Second", "4": "First"},
        "units": [unit(1, 0, 10, 10), unit(2, 1, 4, 10), unit(3, 1, 16, 10), unit(4, 1, 10, 4)]
    }));
    let (_root, lib) = crate::art::building::tests::bib_fixture_lib(&[]);
    let cells = (0..400).map(|i| (i % 20, i / 20, 0, 0)).collect();
    let land = crate::terrain::test_terrain_with_map(20, 20, [0, 0, 20, 20], cells);
    let mut art = Art::bare_beams_with_art_ini(Ini::parse(b"[BOMB]\nVoxel=yes\n").unwrap());
    art.rules = rules;
    art.palette = Some(Palette {
        colors: [[0; 3]; 256],
    });
    art.bind_campaign_colors(&map, &session);
    let (mut seen, mut covered) = (std::collections::BTreeMap::new(), 0);
    for _ in 0..200 {
        let next = session.handle(br#"{"op":"step","ticks":1}"#);
        let batch = session.round_batch();
        covered += batch.masked_launches().count();
        crate::scene::accept_effects(&mut art, &lib, &land, &next, Some(&state), batch);
        state = next;
        for round in &art.effects.rounds.flying {
            let paint = round.owner.paint(&art);
            seen.insert(round.id, art.house_palettes[paint.0].colors[16]);
        }
    }
    (seen, covered)
}

#[test]
fn rockets_have_the_color_of_their_house_and_shells_have_their_own() {
    let ink = |hsv| crate::art::house_ramp::ramp(hsv).unwrap()[0];
    let expected = [(2, "104,241,195"), (3, "201,201,189"), (4, "25,255,255")];
    let expected = expected.map(|(id, hsv)| (id, ink(hsv))).into();
    let (open, covered) = mission_round_inks(false);
    assert_eq!((&open, covered), (&expected, 0));
    let (shrouded, covered) = mission_round_inks(true);
    assert_eq!(shrouded, expected);
    assert!(covered > 0);
}
