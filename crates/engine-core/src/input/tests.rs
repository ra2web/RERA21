use super::*;
use rera21_match::battle::Power;

fn unit(id: u32, side: u8, kind: u8, x: i32, y: i32) -> UnitDto {
    UnitDto {
        id,
        side,
        kind,
        x,
        y,
        hp: if kind == KIND_BASE {
            800
        } else if kind == KIND_VEHICLE {
            240
        } else {
            100
        },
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

fn with_type(mut u: UnitDto, tid: &str) -> UnitDto {
    u.type_id = Some(tid.into());
    u
}

fn state(units: Vec<UnitDto>) -> BattleResponse {
    state_with_catalog(units, Vec::new())
}

fn state_with_catalog(units: Vec<UnitDto>, catalog: Vec<Card>) -> BattleResponse {
    state_with_catalog_cargo(units, catalog, None)
}

fn state_with_catalog_cargo(
    units: Vec<UnitDto>,
    catalog: Vec<Card>,
    cargo: Option<Vec<CargoDto>>,
) -> BattleResponse {
    BattleResponse::State {
        tick: 0,
        winner: None,
        units: Box::new(units),
        credits: 0,
        queue: Box::new(Vec::new()),
        remaining: 0,
        stock: false,
        shots: Box::new(Vec::new()),
        impacts: None,
        catalog: Box::new(catalog),
        current: None,
        queues: None,
        power: Power::default(),
        depleted: Box::new(Vec::new()),
        vision: None,
        mission: None,
        cargo: cargo.map(Vec::into_boxed_slice),
        controls: None,
        deployed: None,
        support: None,
        descents: None,
    }
}

fn card(type_id: &str, w: i32, h: i32) -> Card {
    Card {
        type_id: type_id.into(),
        kind: KIND_BASE,
        tab: 0,
        cost: 0,
        ticks: 1,
        w,
        h,
        unlocked: true,
        enabled: true,
        water_bound: false,
        adjacent: 1,
    }
}

fn pose(id: u32, x: i32, y: i32) -> Pose {
    Pose {
        id,
        x,
        y,
        facing: 0,
        frame: 0,
        flash_q8: 0,
        cell_offset: (0, 0),
        surface: None,
        shadow_drop: 0,
        idle_ticks: 0,
        occupied: false,
    }
}

#[test]
fn body_score_uses_the_registered_anchor_but_cell_pick_follows_the_new_foot() {
    let mut p = pose(1, 585, 434);
    p.cell_offset = (-20, 0);
    assert_eq!(ground_hit(&p, 605, 430, (1, 1)), None);
    assert_eq!(
        ground_hit_from(&p, (592, 434), 605, 430, (1, 1), None),
        Some(177)
    );
    assert_eq!(
        ground_hit_from(&p, (592, 434), 565, 434, (1, 1), None),
        Some(PICK_SCORE)
    );
    assert_eq!(
        ground_hit_from(&p, (565, 434), 605, 430, (1, 1), None),
        None
    );
}

#[test]
fn captured_band_clips_to_the_field_and_cannot_fire_at_a_control() {
    let mut input = Input::default();
    let st = state(
        (1..=4)
            .map(|id| unit(id, SIDE_PLAYER, KIND_VEHICLE, 2, 2))
            .collect(),
    );
    let poses = [
        pose(1, 530, 440),
        pose(2, 1111, 927),
        pose(3, 1112, 600),
        pose(4, 510, 928),
    ];
    input.down(400, 350);
    input.motion(1221, 950);
    assert_eq!(input.drag, Some((400, 350, 1111, 927)));
    assert_eq!(input.hover, (1221, 950));
    assert!(
        input
            .up(1221, 950, false, false, &st, &poses, Some((4, 4)))
            .is_none()
    );
    assert_eq!(input.selected, [1, 2]);
    input.down(404, 490);
    input.motion(1200, 512);
    assert!(
        input
            .up(1200, 512, false, false, &st, &poses, Some((5, 5)))
            .is_none()
    );
    assert_eq!(input.selected, [1, 2]);
    assert!(input.drag.is_none() && input.press.is_none());
}

#[test]
fn captured_band_reenters_and_mode_cannot_open_a_marquee() {
    let mut input = Input::default();
    let st = state(vec![unit(1, SIDE_PLAYER, KIND_VEHICLE, 2, 2)]);
    let poses = [pose(1, 530, 440)];
    input.down(400, 350);
    input.motion(1220, 685);
    input.motion(638, 492);
    assert_eq!(input.drag, Some((400, 350, 638, 492)));
    assert!(
        input
            .up(638, 492, false, false, &st, &poses, None)
            .is_none()
    );
    assert_eq!(input.selected, [1]);
    input.mode = Mode::Place("B".to_string());
    input.down(400, 350);
    input.motion(1220, 685);
    assert!(input.drag.is_none());
    assert!(
        input
            .up(1220, 685, false, false, &st, &poses, Some((1, 1)))
            .is_none()
    );
    assert_eq!(input.mode, Mode::Place("B".to_string()));
}

#[test]
fn empty_drag_preserves_group_and_subsequent_box_replaces_it() {
    let mut input = Input {
        selected: vec![1],
        ..Default::default()
    };
    let st = state(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
    ]);
    let poses = [pose(1, 100, 100), pose(2, 200, 100)];
    // Releasing off the playable surface preserves the group without issuing a move.
    for end in [310, 450] {
        input.down(300, 280);
        input.motion(end, 290);
        assert!(
            input
                .up(end, 290, false, false, &st, &poses, None)
                .is_none()
        );
        assert_eq!(input.selected, [1]);
    }
    input.down(186, 80);
    input.motion(216, 104);
    input.up(216, 104, false, false, &st, &poses, None);
    assert_eq!(input.selected, [2]);
}

#[test]
fn committed_marquee_never_falls_through_to_a_move() {
    let mut input = Input {
        selected: vec![1],
        ..Default::default()
    };
    let st = state(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    let poses = [pose(1, 100, 100)];
    input.down(800, 500);
    input.commit_marquee();
    input.motion(600, 480);
    assert!(
        input
            .up(600, 480, false, false, &st, &poses, Some((5, 6)))
            .is_none()
    );
    assert_eq!(input.selected, [1]);
    input.down(600, 480);
    assert!(matches!(
        input.up(600, 480, false, false, &st, &poses, Some((5, 6))),
        Some(Request::Move { .. })
    ));
}

#[test]
fn empty_bands_dispatch_at_release_even_after_long_flicks() {
    let mut input = Input {
        selected: vec![1, 2],
        ..Default::default()
    };
    let st = state(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
    ]);
    let poses = [pose(1, 100, 100), pose(2, 200, 100)];
    for (dx, dy) in [
        (-101, -4),
        (-57, 8),
        (-133, 4),
        (-120, -6),
        (0, 16),
        (31, 0),
        (25, 10),
        (0, 0),
    ] {
        input.down(800, 500);
        input.motion(620, 500);
        input.motion(800 + dx, 500 + dy);
        assert!(input.drag.is_some());
        let req = input.up(800 + dx, 500 + dy, false, false, &st, &poses, Some((5, 6)));
        assert!(matches!(req, Some(Request::Move { ids, x: 5, y: 6 }) if ids == [1, 2]));
        assert!(input.drag.is_none());
    }
    input.down(800, 500);
    assert!(
        input
            .up(640, 500, true, false, &st, &poses, Some((5, 6)))
            .is_none()
    );
    assert_eq!(input.selected, [1, 2]);
}

#[test]
fn band_latches_at_five_and_only_empty_bands_fall_through() {
    let mut input = Input {
        selected: vec![1, 2],
        ..Default::default()
    };
    let st = state(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
        unit(3, SIDE_ENEMY, KIND_VEHICLE, 2, 0),
    ]);
    let poses = [pose(1, 100, 100), pose(2, 200, 100), pose(3, 300, 100)];
    input.down(96, 100);
    input.motion(99, 104);
    assert!(input.drag.is_some());
    input.motion(100, 100);
    assert!(input.drag.is_some());
    assert!(
        input
            .up(100, 100, false, false, &st, &poses, Some((7, 5)))
            .is_none()
    );
    assert_eq!(input.selected, [1]);
    input.down(320, 120);
    assert!(
        input
            .up(300, 100, false, false, &st, &poses, Some((7, 5)))
            .is_none()
    );
    assert!(input.selected.is_empty());
}

#[test]
fn painted_miss_cannot_select_through_a_covering_surface() {
    let st = state(vec![unit(1, SIDE_PLAYER, KIND_BASE, 0, 0)]);
    let poses = [pose(1, 100, 100)];
    for mode in [Mode::Normal, Mode::Repair, Mode::Sell] {
        let mut input = Input {
            mode,
            ..Default::default()
        };
        input.down(100, 100);
        let req = input.finish(
            100,
            100,
            false,
            false,
            &st,
            &poses,
            Some(SurfaceCell {
                xy: (0, 0),
                lift: 0,
            }),
            None,
            Some(PaintedPick(None)),
        );
        assert!(req.is_none() && input.selected.is_empty());
    }
}

#[test]
fn disarm_and_repair_have_distinct_cursors() {
    let action = TargetAction::Command(Request::DisarmCharge {
        ids: vec![3],
        target: 5,
    });
    assert_eq!(action.icon(), crate::cursor::Icon::Disarm);
}

#[test]
fn restorative_order_uses_the_field_repair_cursor() {
    let action = TargetAction::Command(Request::RepairTarget {
        ids: vec![3],
        target: 5,
    });
    assert_eq!(action.icon(), crate::cursor::Icon::EngineerRepair);
}

#[test]
fn mobile_selection_uses_the_anchor_then_the_visible_cell_even_between_frames() {
    let session = BattleSession::new();
    let land = crate::terrain::test_terrain_with_map(
        50,
        50,
        [0, 0, 50, 50],
        (35..=45)
            .flat_map(|x| (35..=45).map(move |y| (x, y, 2, 0)))
            .collect(),
    );
    let candidate = with_type(unit(1, SIDE_PLAYER, KIND_VEHICLE, 40, 40), "AMCV");
    let state = state(vec![candidate]);
    let camera = land.world(40, 40);
    let mut p = pose(1, 556, 480);
    p.surface = Some(SurfaceCell {
        xy: (40, 40),
        lift: 0,
    });
    for facing in [0, 3, 5, 7] {
        p.facing = facing;
        for (dx, dy, hit) in [
            (20, -11, false),
            (23, -9, false),
            (26, -6, false),
            (27, 1, true),
            (28, 1, false),
            (0, -19, true),
            (0, -20, false),
            (29, 0, true),
            (30, 0, false),
        ] {
            let point = (p.x + dx, p.y + dy);
            let (wx, wy) = crate::game::screen_to_world(camera, point.0, point.1);
            let surface = land.pointer_cell(wx, wy, &session);
            let hover = ground_hit_from(&p, (p.x, p.y), point.0, point.1, (1, 1), surface);
            assert_eq!(hover.is_some(), hit, "hover at {point:?}");
            for sampled in [None, Some(PaintedPick(hover.map(|_| p.id)))] {
                let target = press_target(point, &state, &[p], &session, &land, sampled, camera);
                assert_eq!(target, hit.then_some(1), "press at {point:?}");
                let mut input = Input::default();
                input.down(point.0, point.1);
                input.release(
                    point.0,
                    point.1,
                    false,
                    false,
                    &state,
                    &[p],
                    surface,
                    &session,
                    sampled,
                );
                assert_eq!(
                    input.selected.as_slice() == [1],
                    hit,
                    "release at {point:?}"
                );
            }
        }
    }
}

#[test]
fn pointer_region_combines_cell_and_origin_without_a_sprite_rectangle() {
    let p = pose(1, 100, 99);
    for (dx, dy, inside) in [
        (27, 0, true),
        (28, 0, false),
        (0, -20, true),
        (0, -21, false),
        (0, 18, true),
        (0, 19, false),
        (11, 11, true),
        (12, 10, false),
        (12, -10, true),
        (20, 4, false),
        (20, -5, true),
    ] {
        assert_eq!(
            ground_hit(&p, 100 + dx, 100 + dy, (1, 1)).is_some(),
            inside,
            "{dx},{dy}"
        );
    }
    for (dx, dy, inside) in [
        (57, 0, true),
        (58, 0, false),
        (0, -35, true),
        (0, -36, false),
        (0, 28, true),
        (0, 29, false),
        (30, -16, true),
        (30, -17, false),
        (10, -30, true),
        (10, -31, false),
    ] {
        assert_eq!(
            ground_hit(&p, 100 + dx, 115 + dy, (2, 2)).is_some(),
            inside,
            "{dx},{dy}"
        );
    }
    assert!(ground_hit(&p, 190, 145, (4, 1)).is_some());
    assert!(ground_hit(&p, 10, 145, (4, 1)).is_none());
}

#[test]
fn off_center_infantry_do_not_drag_a_whole_tile_over_the_adjacent_foundation() {
    let mut foot = pose(1, 451, 389);
    foot.cell_offset = (15, 0);
    let building = pose(2, 376, 374);
    for x in 428..=440 {
        let person = ground_hit(&foot, x, 390, (1, 1));
        let site = ground_hit(&building, x, 390, (2, 2));
        assert_eq!(person.is_some(), x >= 437, "person at {x}");
        assert_eq!(site.is_some(), x <= 433, "site at {x}");
    }
    // The far edge of the occupied cell also remains selectable.
    assert_eq!(ground_hit(&foot, 493, 390, (1, 1)), Some(PICK_SCORE));
    assert_eq!(ground_hit(&foot, 494, 390, (1, 1)), None);
}

#[test]
fn click_score_and_special_action_are_decided_at_release() {
    let st = state(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_ENEMY, KIND_VEHICLE, 1, 0),
    ]);
    let poses = [pose(1, 100, 100), pose(2, 200, 99)];
    for (x, y, attack) in [
        (173, 100, true),
        (172, 100, false),
        (200, 118, true),
        (200, 119, false),
    ] {
        let mut input = Input {
            selected: vec![1],
            ..Default::default()
        };
        input.down(if x < 200 { 345 - x } else { x }, y);
        let req = input.up(x, y, false, false, &st, &poses, Some((5, 6)));
        assert_eq!(
            matches!(req, Some(Request::Attack { target: 2, .. })),
            attack
        );
    }
}

#[test]
fn held_action_is_visual_only_and_release_picks_the_current_body() {
    use crate::cursor::Icon;
    let mut input = Input {
        selected: vec![1],
        ..Default::default()
    };
    let st = state(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_ENEMY, KIND_VEHICLE, 3, 2),
    ]);
    input.begin_press(40, 40, Icon::NoEnter);
    input.motion(44, 42);
    assert_eq!(input.held_icon(), Some(Icon::NoEnter));
    let away = [pose(1, 100, 100), pose(2, 200, 200)];
    let req = input.up(44, 42, false, false, &st, &away, Some((5, 6)));
    assert!(matches!(req, Some(Request::Move { x: 5, y: 6, .. })));
    assert_eq!(input.held_icon(), None);

    input.begin_press(40, 40, Icon::Move);
    let arrived = [pose(1, 100, 100), pose(2, 40, 40)];
    let req = input.up(40, 40, false, false, &st, &arrived, Some((5, 6)));
    assert!(matches!(req, Some(Request::Attack { target: 2, .. })));
    assert_eq!(input.held_icon(), None);
}

#[test]
fn marquee_and_interruption_release_the_icon_without_losing_inspection() {
    use crate::cursor::Icon;
    let mut input = Input {
        inspected: Some(7),
        ..Default::default()
    };
    input.begin_press(40, 40, Icon::Enter);
    input.motion(43, 44);
    input.motion(40, 40);
    assert!(input.drag.is_some());
    assert_eq!(input.held_icon(), None);
    input.abort_press();
    assert!(input.drag.is_none());
    assert_eq!(input.inspected, Some(7));
    input.begin_press(40, 40, Icon::Attack);
    input.abort_press();
    assert_eq!(input.held_icon(), None);
    assert_eq!(input.inspected, Some(7));
    input.begin_press(40, 40, Icon::Enter);
    input.cancel();
    assert_eq!(input.held_icon(), None);
    assert_eq!(input.inspected, None);
}

#[test]
fn mission_lock_ends_sidebar_targeting_without_clearing_selection() {
    let mut input = Input {
        selected: vec![3, 8],
        mode: Mode::Repair,
        inspected: Some(3),
        ..Default::default()
    };
    input.begin_press(10, 10, crate::cursor::Icon::Repair(true));
    input.abort_press();
    input.end_sidebar_targeting();
    assert_eq!(input.mode, Mode::Normal);
    assert_eq!(input.selected, vec![3, 8]);
    assert_eq!(input.inspected, Some(3));
    for mode in [
        Mode::Sell,
        Mode::Place("power".into()),
        Mode::Support("strike".into()),
        Mode::ChronoTarget {
            key: "transfer".into(),
            source: [1, 2],
            tick: 10,
        },
    ] {
        input.mode = mode;
        input.end_sidebar_targeting();
        assert_eq!(input.mode, Mode::Normal);
        assert_eq!(input.selected, [3, 8]);
    }
}

#[test]
fn click_jitter_under_drag_threshold_still_issues_move() {
    let mut input = Input {
        selected: vec![1],
        ..Default::default()
    };
    let st = state(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    let poses = [pose(1, 100, 100)];
    // Rapid re-order with a few px of pointer noise must stay a click.
    input.down(40, 40);
    input.motion(44, 42); // 4px < DRAG_PX
    assert!(input.drag.is_none());
    let r = input.up(44, 42, false, false, &st, &poses, Some((5, 6)));
    assert!(matches!(
        r,
        Some(Request::Move {
            ids,
            x: 5,
            y: 6
        }) if ids == vec![1]
    ));
    assert_eq!(input.selected, vec![1]);

    // Second quick destination change still issues Move.
    input.down(80, 80);
    input.motion(83, 81);
    let r = input.up(83, 81, false, false, &st, &poses, Some((9, 2)));
    assert!(matches!(
        r,
        Some(Request::Move {
            ids,
            x: 9,
            y: 2
        }) if ids == vec![1]
    ));
}

#[test]
fn near_body_click_on_selected_issues_move_not_reselect() {
    let mut input = Input {
        selected: vec![1, 3],
        last_select: Some(1),
        ..Default::default()
    };
    let st = state(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
        unit(3, SIDE_PLAYER, KIND_INFANTRY, 2, 0),
    ]);
    // Click near an already-selected foot → Move, keep multi-select.
    let poses = [pose(1, 200, 200), pose(2, 400, 200), pose(3, 500, 200)];
    input.down(210, 205);
    let r = input.up(210, 205, false, false, &st, &poses, Some((7, 8)));
    assert!(matches!(
        r,
        Some(Request::Move {
            ids,
            x: 7,
            y: 8
        }) if ids == vec![1, 3]
    ));
    assert_eq!(
        input.selected,
        vec![1, 3],
        "near-body must not collapse multi-select"
    );

    // Off-map / no cell on selected body: keep selection, no request.
    input.down(210, 205);
    let r = input.up(210, 205, false, false, &st, &poses, None);
    assert!(r.is_none());
    assert_eq!(input.selected, vec![1, 3]);

    // Unselected own body still replaces selection (no move).
    input.down(400, 200);
    let r = input.up(400, 200, false, false, &st, &poses, Some((3, 3)));
    assert!(r.is_none());
    assert_eq!(input.selected, vec![2]);
}

#[test]
fn delegated_commands_are_independent_of_team_color_and_expire_on_transfer() {
    let mut input = Input::default();
    let mut units = vec![
        unit(1, 2, KIND_INFANTRY, 0, 0),
        unit(2, 2, KIND_INFANTRY, 1, 0),
    ];
    units[1].shared_control = true;
    let poses = vec![pose(1, 100, 100), pose(2, 120, 100)];
    input.down(90, 90);
    input.motion(150, 120);
    input.up(150, 120, false, false, &state(units.clone()), &poses, None);
    assert_eq!(input.selected, vec![2]);
    input.sync_live_selection(&units, None);
    assert_eq!(input.selected, vec![2]);
    units[1].shared_control = false;
    input.sync_live_selection(&units, None);
    assert!(input.selected.is_empty());
}

#[test]
fn box_select_own_mobile_excludes_building_and_enemy() {
    let mut input = Input::default();
    let units = vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
        unit(3, SIDE_PLAYER, KIND_BASE, 2, 0),
        unit(4, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
    ];
    let poses = vec![
        pose(1, 100, 100),
        pose(2, 120, 100),
        pose(3, 140, 100),
        pose(4, 160, 100),
    ];
    let st = state(units);
    input.down(90, 90);
    input.motion(170, 120); // past DRAG_PX
    assert!(input.drag.is_some());
    let req = input.up(170, 120, false, false, &st, &poses, None);
    assert!(req.is_none());
    assert!(input.selected.contains(&1));
    assert!(input.selected.contains(&2));
    assert!(!input.selected.contains(&3), "building excluded");
    assert!(!input.selected.contains(&4), "enemy excluded");
}

#[test]
fn shift_box_appends_union_and_drag_needs_drag_threshold() {
    let mut input = Input {
        selected: vec![1],
        ..Default::default()
    };
    let units = vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
    ];
    let poses = vec![pose(1, 50, 50), pose(2, 80, 50)];
    let st = state(units);

    input.down(40, 40);
    input.motion(44, 40); // 4px — still under DRAG_PX
    assert!(input.drag.is_none());
    input.motion(47, 40); // 7px ≥ DRAG_PX
    assert_eq!(input.drag, Some((40, 40, 47, 40)));

    // Expand box to cover both; Shift appends as union (keeps 1, adds 2).
    input.motion(100, 70);
    let _ = input.up(100, 70, true, false, &st, &poses, None);
    assert!(input.selected.contains(&1), "shift box must not toggle off");
    assert!(input.selected.contains(&2), "shift box appends new hit");
    assert_eq!(input.selected, vec![1, 2]);
    assert_eq!(input.selection_speaker, Some(2));
    input.down(40, 40);
    input.motion(100, 70);
    let _ = input.up(100, 70, true, false, &st, &poses, None);
    assert_eq!(input.selection_speaker, None);
}

#[test]
fn box_select_excludes_passengers_and_shift_keeps_stable_order() {
    // Units list order 1,2,3,4; 2 is boarded. Marquee covers all feet.
    let units = vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
        unit(3, SIDE_PLAYER, KIND_INFANTRY, 2, 0),
        unit(4, SIDE_PLAYER, KIND_VEHICLE, 3, 0),
    ];
    let poses = vec![
        pose(1, 100, 100),
        pose(2, 120, 100),
        pose(3, 140, 100),
        pose(4, 160, 100),
    ];
    let st = state_with_catalog_cargo(
        units,
        Vec::new(),
        Some(vec![CargoDto {
            carrier: 4,
            passengers: vec![2],
            used: 1,
        }]),
    );

    let mut input = Input::default();
    input.down(90, 90);
    input.motion(180, 120);
    let req = input.up(180, 120, false, false, &st, &poses, None);
    assert!(req.is_none());
    assert_eq!(
        input.selected,
        vec![1, 3, 4],
        "hit order follows units; passenger excluded"
    );
    assert!(
        !input.selected.contains(&2),
        "boarded rider must not enter marquee selection"
    );

    // Prior order [4, 1]; Shift appends new hits in units order without shuffle.
    input.selected = vec![4, 1];
    input.down(90, 90);
    input.motion(180, 120);
    let _ = input.up(180, 120, true, false, &st, &poses, None);
    assert_eq!(
        input.selected,
        vec![4, 1, 3],
        "shift keeps prior order and appends remaining hits stably"
    );
}

#[test]
fn marquee_ending_on_parked_hull_does_not_deploy_it() {
    let mut session = BattleSession::new();
    let start = serde_json::json!({
        "op":"start", "profileId":"ra2", "width":12, "height":10, "blocked":[],
        "rules":{
            "BuildingTypes":[["0","PAD"]], "VehicleTypes":[["0","CAR"]],
            "PAD":[["Strength","800"],["Bunker","yes"],["NumberImpassableRows","0"]],
            "CAR":[["Strength","300"],["Speed","6"],["Sight","6"],["Turret","yes"],["Primary","105mm"]]
        },
        "types":{"1":"CAR","2":"PAD","3":"CAR"}, "foundations":{"2":[2,2]},
        "units":[
            {"id":1,"side":0,"kind":1,"x":2,"y":3,"hp":240},
            {"id":2,"side":0,"kind":2,"x":3,"y":3,"hp":800},
            {"id":3,"side":1,"kind":1,"x":10,"y":8,"hp":240}
        ]
    });
    let mut st = session.handle(&serde_json::to_vec(&start).unwrap());
    let enter = session.contextual_order(&[1], 2).unwrap();
    session.dispatch(enter);
    for _ in 0..160 {
        st = session.dispatch(Request::Step {
            ticks: 1,
            selected: vec![],
        });
        if session.in_tank_berth(1) {
            break;
        }
    }
    assert!(session.in_tank_berth(1));
    let mut input = Input {
        selected: vec![1],
        ..Default::default()
    };
    let poses = [pose(1, 400, 400), pose(2, 400, 385)];
    let release = |i: &mut Input, y| {
        i.release_with(
            400,
            y,
            false,
            false,
            &st,
            &poses,
            Some((3, 3)),
            Some(&session),
        )
    };
    input.down(354, 358);
    input.motion(400, 396);
    assert!(release(&mut input, 396).is_none());
    assert!(input.selected.is_empty());
    input.down(400, 381);
    assert!(release(&mut input, 381).is_none());
    assert_eq!(input.selected, [2]);
    input.down(400, 396);
    assert!(release(&mut input, 396).is_none());
    assert_eq!(input.selected, [1]);
    input.down(400, 396);
    assert!(matches!(
        release(&mut input, 396),
        Some(Request::Deploy { id: 1 })
    ));
}

#[test]
fn ordinary_building_consumes_band_without_joining_group() {
    // Ordinary buildings use click selection.
    let sole_units = vec![with_type(unit(3, SIDE_PLAYER, KIND_BASE, 10, 10), "GACNST")];
    let sole_poses = vec![pose(3, 400, 400)];
    let sole_st = state(sole_units);
    let mut input = Input::default();
    input.down(300, 300);
    input.motion(500, 500);
    let req = input.up(500, 500, false, false, &sole_st, &sole_poses, None);
    assert!(req.is_none());
    assert!(input.selected.is_empty());

    // Building + mobile under one marquee → drop base building.
    let mixed = vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
        with_type(unit(3, SIDE_PLAYER, KIND_BASE, 2, 0), "GACNST"),
    ];
    let mixed_poses = vec![pose(1, 100, 100), pose(2, 120, 100), pose(3, 140, 100)];
    let mixed_st = state(mixed);
    input.selected.clear();
    input.down(90, 90);
    input.motion(170, 120);
    let _ = input.up(170, 120, false, false, &mixed_st, &mixed_poses, None);
    assert!(input.selected.contains(&1));
    assert!(input.selected.contains(&2));
    assert!(
        !input.selected.contains(&3),
        "multi-hit must drop base building"
    );

    // Shift preserves prior selection over ordinary buildings.
    input.selected = vec![1];
    input.down(300, 300);
    input.motion(500, 500);
    let _ = input.up(500, 500, true, false, &sole_st, &sole_poses, None);
    assert_eq!(input.selected, [1]);
}

#[test]
fn click_select_and_move_attack_and_cancel() {
    let mut input = Input::default();
    let units = vec![
        with_type(unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0), "E1"),
        unit(9, SIDE_ENEMY, KIND_INFANTRY, 5, 5),
    ];
    let poses = vec![pose(1, 200, 200), pose(9, 400, 400)];
    let st = state(units);

    input.down(200, 200);
    let r = input.up(200, 200, false, false, &st, &poses, None);
    assert!(r.is_none());
    assert_eq!(input.selected, vec![1]);

    input.down(400, 400);
    let r = input.up(400, 400, false, false, &st, &poses, None);
    assert!(matches!(
        r,
        Some(Request::Attack {
            ids,
            target: 9
        }) if ids == vec![1]
    ));

    input.down(10, 10);
    let r = input.up(10, 10, false, false, &st, &poses, Some((3, 4)));
    assert!(matches!(
        r,
        Some(Request::Move {
            ids,
            x: 3,
            y: 4
        }) if ids == vec![1]
    ));

    // Ctrl+Shift attack-move to ground.
    input.down(10, 10);
    let r = input.up(10, 10, true, true, &st, &poses, Some((7, 8)));
    assert!(matches!(
        r,
        Some(Request::AttackMove {
            ids,
            x: 7,
            y: 8
        }) if ids == vec![1]
    ));

    input.cancel();
    assert!(input.selected.is_empty());
}

#[test]
fn the_small_map_gives_orders_but_does_not_select() {
    let (session, state) = session_with_neutral_shelter();
    let order = |mode: Mode, selected: &[u32], unit, (x, y), state: &BattleResponse| {
        let mut input = Input {
            mode,
            selected: selected.to_vec(),
            ..Default::default()
        };
        let request = input.unit_order_on_map(unit, Some((x, y)), state, &session);
        request.map(|r| format!("{r:?}"))
    };
    let expect = |r: Request| Some(format!("{r:?}"));
    let ids = || vec![1];
    let (x, y) = (6, 6);
    assert_eq!(
        order(Mode::Normal, &[1], None, (x, y), &state),
        expect(Request::Move { ids: ids(), x, y })
    );
    let (target, attack) = (2, order(Mode::Normal, &[1], Some(2), (10, 8), &state));
    assert_eq!(attack, expect(Request::Attack { ids: ids(), target }));
    assert_eq!(
        order(Mode::AttackMove, &[1], None, (x, y), &state),
        expect(Request::AttackMove { ids: ids(), x, y })
    );
    // Nothing to command: the click moves the view instead.
    assert_eq!(order(Mode::Normal, &[], None, (x, y), &state), None);
    assert_eq!(order(Mode::Normal, &[1], Some(4), (1, 1), &state), None);
    assert_eq!(order(Mode::Sell, &[1], Some(4), (1, 1), &state), None);
    let place = Mode::Place("GAPOWR".into());
    assert_eq!(order(place, &[], None, (x, y), &state), None);

    assert_eq!(
        order(Mode::Support("Drop".into()), &[1], Some(2), (x, y), &state),
        None
    );
    let destination = Mode::ChronoTarget {
        key: "Shift".into(),
        source: [x, y],
        tick: 1,
    };
    assert_eq!(order(destination, &[1], Some(2), (x, y), &state), None);
}

#[test]
fn the_small_map_does_not_deploy_the_selected_unit() {
    let body = serde_json::json!({
        "op": "start",
        "profileId": "ra2",
        "width": 16,
        "height": 12,
        "blocked": [],
        "rules": {
            "VehicleTypes": [["0", "AMCV"]],
            "BuildingTypes": [["0", "GACNST"]],
            "AMCV": [["Strength", "1000"], ["Speed", "4"], ["DeploysInto", "GACNST"]],
            "GACNST": [["Strength", "1000"], ["UndeploysInto", "AMCV"]]
        },
        "types": { "1": "AMCV", "2": "AMCV" },
        "units": [
            {"id": 1, "side": 0, "kind": 1, "x": 6, "y": 6, "hp": 1000},
            {"id": 2, "side": 1, "kind": 1, "x": 13, "y": 9, "hp": 1000}
        ]
    });
    let mut session = BattleSession::new();
    let state = session.handle(&serde_json::to_vec(&body).unwrap());
    let BattleResponse::State { units, .. } = &state else {
        panic!("expected state, got {state:?}")
    };
    let mut input = Input {
        selected: vec![1],
        ..Default::default()
    };
    // On the battlefield, the same click deploys the vehicle.
    assert!(matches!(
        input.target_action(&units[0], &session, None),
        TargetAction::Command(Request::Deploy { id: 1 })
    ));
    let order = input.unit_order_on_map(Some(1), Some((6, 6)), &state, &session);
    assert!(order.is_none(), "{order:?}");
}

#[test]
fn configured_mobile_base_uses_the_same_deploy_order_for_clicks_and_hotkeys() {
    let body = serde_json::json!({
        "op": "start",
        "profileId": "ra2",
        "width": 16,
        "height": 12,
        "blocked": [],
        "rules": {
            "General": [["BaseUnit", "AMCV,FIELDTRUCK"]],
            "VehicleTypes": [["0", "FIELDTRUCK"]],
            "BuildingTypes": [["0", "FIELDYARD"]],
            "FIELDTRUCK": [["Strength", "1000"], ["Speed", "4"], ["DeploysInto", "FIELDYARD"]],
            "FIELDYARD": [["Strength", "1000"], ["ConstructionYard", "yes"], ["UndeploysInto", "FIELDTRUCK"]]
        },
        "types": { "1": "FIELDTRUCK", "2": "FIELDTRUCK" },
        "units": [
            {"id": 1, "side": 0, "kind": 1, "x": 6, "y": 6, "hp": 1000},
            {"id": 2, "side": 1, "kind": 1, "x": 13, "y": 9, "hp": 1000}
        ]
    });
    let mut session = BattleSession::new();
    let state = session.handle(&serde_json::to_vec(&body).unwrap());
    let BattleResponse::State { units, .. } = &state else {
        panic!("expected state, got {state:?}")
    };
    let mut input = Input::default();
    let poses = [pose(1, 300, 300), pose(2, 500, 500)];
    let click = |input: &mut Input| {
        input.down(300, 300);
        input.release_with(300, 300, false, false, &state, &poses, None, Some(&session))
    };
    assert!(click(&mut input).is_none());
    assert_eq!(input.selected, [1]);
    let world = WorldView {
        units,
        poses: &poses,
        cargo: None,
        deployed: None,
        catalog: &[],
        session: Some(&session),
    };
    assert!(matches!(
        input.click_select(&units[0], false, &world),
        Some(Request::Deploy { id: 1 })
    ));
    assert!(matches!(
        input.target_action(&units[0], &session, None),
        TargetAction::Command(Request::Deploy { id: 1 })
    ));
    assert!(matches!(click(&mut input), Some(Request::Deploy { id: 1 })));
    assert!(matches!(
        input.command(Command::DeployObject, &state),
        Some(Request::Deploy { id: 1 })
    ));
    assert!(
        input
            .unit_order_on_map(Some(1), Some((6, 6)), &state, &session)
            .is_none()
    );
}

#[test]
fn engineer_capture_and_mcv_double_select_deploy() {
    let mut input = Input::default();
    let units = vec![
        with_type(unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0), "ENGINEER"),
        with_type(unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0), "AMCV"),
        unit(3, SIDE_ENEMY, KIND_BASE, 4, 4),
    ];
    let poses = vec![pose(1, 100, 100), pose(2, 300, 300), pose(3, 500, 500)];
    let st = state(units);

    input.down(100, 100);
    let _ = input.up(100, 100, false, false, &st, &poses, None);
    assert_eq!(input.selected, vec![1]);
    input.down(500, 500);
    let r = input.up(500, 500, false, false, &st, &poses, None);
    assert!(matches!(r, Some(Request::Capture { id: 1, target: 3 })));

    input.selected.clear();
    input.down(300, 300);
    let _ = input.up(300, 300, false, false, &st, &poses, None);
    assert_eq!(input.selected, vec![2]);
    // Second click on same sole MCV → deploy.
    input.down(300, 300);
    let r = input.up(300, 300, false, false, &st, &poses, None);
    assert!(matches!(r, Some(Request::Deploy { id: 2 })));
}

#[test]
fn hotkeys_stop_guard_scatter_and_place_mode() {
    let mut input = Input {
        selected: vec![1, 2],
        ..Default::default()
    };
    let st = state(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
    ]);
    assert!(matches!(
        input.command(Command::StopObject, &st),
        Some(Request::Stop { ids }) if ids == vec![1, 2]
    ));
    assert!(matches!(
        input.command(Command::GuardObject, &st),
        Some(Request::Guard { ids }) if ids == vec![1, 2]
    ));
    assert!(matches!(
        input.command(Command::ScatterObject, &st),
        Some(Request::Scatter { ids }) if ids == vec![1, 2]
    ));

    // The card is no longer in the catalog. A ready footprint still
    // supplies the size to both the pointer preview and place request.
    let mut st = st;
    if let BattleResponse::State { current, .. } = &mut st {
        *current = Some(Box::new(rera21_match::battle::Current {
            type_id: "GAPILE".into(),
            remaining: 0,
            total: 12,
            ready: true,
            w: 4,
            h: 2,
            water_bound: false,
            adjacent: 0,
        }));
    }
    input.mode = Mode::Place("GAPILE".into());
    let poses: Vec<Pose> = Vec::new();
    input.down(0, 0);
    let r = input.up(0, 0, false, false, &st, &poses, Some((2, 3)));
    assert!(matches!(
        r,
        Some(Request::Place {
            x: 1,
            y: 3,
            type_id: Some(ref t)
        }) if t == "GAPILE"
    ));
    input.cancel();
    assert_eq!(input.mode, Mode::Normal);
}

#[test]
fn key_d_multi_deploy_selected_single_unload_and_deploy() {
    // Multi-select: one DeploySelected with stable selection order (no name filter).
    let mut input = Input {
        selected: vec![3, 1, 2],
        ..Default::default()
    };
    let st = state(vec![
        with_type(unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0), "GI"),
        with_type(unit(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0), "E1"),
        with_type(unit(3, SIDE_PLAYER, KIND_VEHICLE, 2, 0), "AMCV"),
    ]);
    assert!(matches!(
        input.command(Command::DeployObject, &st),
        Some(Request::DeploySelected { ids }) if ids == vec![3, 1, 2]
    ));

    // Single MCV / brace → Deploy; loaded carrier → Unload.
    input.selected = vec![3];
    assert!(matches!(
        input.command(Command::DeployObject, &st),
        Some(Request::Deploy { id: 3 })
    ));
    input.selected = vec![1];
    assert!(matches!(
        input.command(Command::DeployObject, &st),
        Some(Request::Deploy { id: 1 })
    ));

    let st_cargo = state_with_catalog_cargo(
        vec![
            with_type(unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0), "GI"),
            with_type(unit(4, SIDE_PLAYER, KIND_VEHICLE, 1, 0), "APC"),
        ],
        Vec::new(),
        Some(vec![CargoDto {
            carrier: 4,
            passengers: vec![1],
            used: 1,
        }]),
    );
    input.selected = vec![4];
    assert!(matches!(
        input.command(Command::DeployObject, &st_cargo),
        Some(Request::Unload { id: 4 })
    ));
    // Multi still uses DeploySelected even when one id is a carrier.
    input.selected = vec![4, 3];
    // Prune drops boarded passenger 1 if present; keep carrier+MCV.
    let st_multi = state_with_catalog_cargo(
        vec![
            with_type(unit(3, SIDE_PLAYER, KIND_VEHICLE, 2, 0), "AMCV"),
            with_type(unit(4, SIDE_PLAYER, KIND_VEHICLE, 1, 0), "APC"),
        ],
        Vec::new(),
        Some(vec![CargoDto {
            carrier: 4,
            passengers: vec![9],
            used: 1,
        }]),
    );
    assert!(matches!(
        input.command(Command::DeployObject, &st_multi),
        Some(Request::DeploySelected { ids }) if ids == vec![4, 3]
    ));
}

#[test]
fn support_mode_map_click_emits_once_cancel_clears_without_move() {
    let mut input = Input {
        selected: vec![1],
        mode: Mode::Support("ParaDrop".into()),
        ..Default::default()
    };
    let st = state(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    let poses: Vec<Pose> = Vec::new();

    // Off-map / non-playable cell: no request, mode stays armed.
    input.down(10, 10);
    assert!(input.up(10, 10, false, false, &st, &poses, None).is_none());
    assert_eq!(input.mode, Mode::Support("ParaDrop".into()));

    // Playable cell: exactly one Support request with the armed key.
    input.down(20, 20);
    let r = input.up(20, 20, false, false, &st, &poses, Some((7, 8)));
    assert!(matches!(
        r,
        Some(Request::Support {
            ref key,
            x: 7,
            y: 8
        }) if key == "ParaDrop"
    ));
    // Mode exit is the caller's receipt handler; release itself does not clear.
    assert_eq!(input.mode, Mode::Support("ParaDrop".into()));
    assert_eq!(input.selected, vec![1], "support click must not reselect");

    // Right-click cancel: no move request, selection kept, mode cleared.
    input.cancel();
    assert_eq!(input.mode, Mode::Normal);
    assert_eq!(input.selected, vec![1]);

    // Esc clears support targeting the same way.
    input.mode = Mode::Support("AmerParaDrop".into());
    input.cancel();
    assert_eq!(input.mode, Mode::Normal);
    assert_eq!(input.selected, vec![1]);
}

#[test]
fn attack_move_mode_ground_cancel_and_ctrl_shift() {
    let mut input = Input::default();
    let units = vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(3, SIDE_PLAYER, KIND_BASE, 2, 0),
    ];
    let poses = vec![pose(1, 100, 100), pose(3, 200, 200)];
    let st = state(units);

    // Building-only selection: AttackMove must not enter attack-move.
    input.selected = vec![3];
    assert!(input.command(Command::AttackMove, &st).is_none());
    assert_eq!(input.mode, Mode::Normal);

    // Own mobile selected → AttackMove enters Mode::AttackMove.
    input.selected = vec![1];
    assert!(input.command(Command::AttackMove, &st).is_none());
    assert_eq!(input.mode, Mode::AttackMove);

    // Ground left-click issues AttackMove.
    input.down(10, 10);
    let r = input.up(10, 10, false, false, &st, &poses, Some((4, 5)));
    assert!(matches!(
        r,
        Some(Request::AttackMove {
            ids,
            x: 4,
            y: 5
        }) if ids == vec![1]
    ));

    // Right-click cancels mode (selection kept).
    input.cancel();
    assert_eq!(input.mode, Mode::Normal);
    assert_eq!(input.selected, vec![1]);

    // Classic Ctrl+Shift left-click still attack-moves without KeyA mode.
    input.down(10, 10);
    let r = input.up(10, 10, true, true, &st, &poses, Some((6, 7)));
    assert!(matches!(
        r,
        Some(Request::AttackMove {
            ids,
            x: 6,
            y: 7
        }) if ids == vec![1]
    ));
    assert_eq!(input.mode, Mode::Normal);
}

#[test]
fn xmp29u2_conyard_iso_pick_roof_sides_and_miss_outside() {
    // XMP29U2 construction yard: footpoint (390,480), ~x286..493 y449..584.
    let mut input = Input::default();
    let yard = with_type(unit(1, SIDE_PLAYER, KIND_BASE, 10, 10), "GACNST");
    let poses = vec![pose(1, 390, 480)];
    let st = state_with_catalog(vec![yard], vec![card("GAPOWR", 2, 2)]);

    // Roof / deck and left tower — outside r=28, must still select.
    input.down(441, 505);
    let _ = input.up(441, 505, false, false, &st, &poses, None);
    assert_eq!(input.selected, vec![1], "deck (441,505) selects yard");

    input.selected.clear();
    input.down(334, 516);
    let _ = input.up(334, 516, false, false, &st, &poses, None);
    assert_eq!(input.selected, vec![1], "left tower (334,516) selects yard");

    // Corner-outside empty ground must not hit the r=28-era false positive either.
    input.selected.clear();
    input.down(286, 449);
    let _ = input.up(286, 449, false, false, &st, &poses, None);
    assert!(
        input.selected.is_empty(),
        "outside corner empty ground must miss"
    );
    input.down(200, 480);
    let _ = input.up(200, 480, false, false, &st, &poses, None);
    assert!(input.selected.is_empty(), "far side empty ground must miss");
}

#[test]
fn repair_and_sell_hit_conyard_iso_not_radius() {
    let yard = with_type(unit(1, SIDE_PLAYER, KIND_BASE, 10, 10), "GACNST");
    let poses = vec![pose(1, 390, 480)];
    let st = state(vec![yard]);

    let mut input = Input {
        mode: Mode::Repair,
        ..Default::default()
    };
    input.down(441, 505);
    let r = input.up(441, 505, false, false, &st, &poses, None);
    assert!(matches!(r, Some(Request::Repair { id: 1 })));

    input.mode = Mode::Sell;
    input.down(334, 516);
    let r = input.up(334, 516, false, false, &st, &poses, None);
    assert!(matches!(r, Some(Request::Sell { id: 1 })));

    input.mode = Mode::Repair;
    input.down(286, 449);
    let r = input.up(286, 449, false, false, &st, &poses, None);
    assert!(r.is_none(), "repair must miss outside corner");
}

#[test]
fn mobile_beats_background_building_and_enemy_yard_iso() {
    let mut input = Input::default();
    let units = vec![
        with_type(unit(1, SIDE_PLAYER, KIND_BASE, 10, 10), "GACNST"),
        with_type(unit(2, SIDE_PLAYER, KIND_INFANTRY, 11, 10), "E1"),
        with_type(unit(9, SIDE_ENEMY, KIND_BASE, 20, 20), "NACNST"),
    ];
    // Infantry stands on the yard deck; circle pick must win over the building.
    let poses = vec![pose(1, 390, 480), pose(2, 441, 505), pose(9, 700, 500)];
    let st = state(units);

    input.down(441, 505);
    let _ = input.up(441, 505, false, false, &st, &poses, None);
    assert_eq!(input.selected, vec![2], "mobile preferred over yard");

    // Enemy conyard left tower via type foundation (not in player catalog).
    input.selected = vec![2];
    input.down(644, 536);
    let r = input.up(644, 536, false, false, &st, &poses, None);
    assert!(matches!(
        r,
        Some(Request::Attack {
            ids,
            target: 9
        }) if ids == vec![2]
    ));
}

#[test]
fn catalog_card_size_overrides_type_table_for_pick() {
    let mut input = Input::default();
    // Type table would be 4×4; catalog shrinks to 1×1 so deck click misses.
    let yard = with_type(unit(1, SIDE_PLAYER, KIND_BASE, 10, 10), "GACNST");
    let poses = vec![pose(1, 390, 480)];
    let st = state_with_catalog(vec![yard], vec![card("GACNST", 1, 1)]);

    input.down(441, 505);
    let _ = input.up(441, 505, false, false, &st, &poses, None);
    assert!(
        input.selected.is_empty(),
        "catalog 1×1 must not cover distant deck"
    );

    input.down(390, 480);
    let _ = input.up(390, 480, false, false, &st, &poses, None);
    assert_eq!(input.selected, vec![1], "footpoint still selectable");
}

#[test]
fn launch_selection_restores_only_owned_returnees_unless_replaced() {
    let mut input = Input {
        selected: vec![1, 2, 3],
        ..Default::default()
    };
    let mut units = [
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 2),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
        unit(3, SIDE_PLAYER, KIND_INFANTRY, 3, 2),
        unit(4, SIDE_PLAYER, KIND_VEHICLE, 4, 2),
    ];
    input.sync_launch_selection(&units[3..], None, |id| id == 1 || id == 2);
    assert!(input.selected.is_empty());
    assert_eq!(input.returning, [1, 2]);
    units[1].side = SIDE_ENEMY;
    input.sync_launch_selection(&units, None, |_| false);
    assert_eq!(input.selected, [1]);
    assert!(input.returning.is_empty());
    input.sync_launch_selection(&units[1..], None, |id| id == 1);
    input.replace_selection([4]);
    input.sync_launch_selection(&units, None, |_| false);
    assert_eq!(input.selected, [4]);
    input.replace_selection([1]);
    input.sync_launch_selection(&units[1..], None, |id| id == 1);
    input.cancel();
    input.sync_launch_selection(&units, None, |_| false);
    assert!(input.selected.is_empty());
}

#[test]
fn sync_live_selection_drops_dead_keeps_groups_and_skips_empty() {
    let mut input = Input {
        selected: vec![1, 2, 3],
        ..Default::default()
    };
    input.groups[2] = vec![1, 2, 3];
    input.last_select = Some(2);

    let mut units = vec![
        unit(1, SIDE_PLAYER, KIND_VEHICLE, 0, 0),
        unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
        unit(3, SIDE_PLAYER, KIND_VEHICLE, 2, 0),
    ];
    // Mid-fight: one tank destroyed — leave groups alone.
    units[1].hp = 0;
    input.sync_live_selection(&units, None);
    assert_eq!(input.selected, vec![1, 3]);
    assert_eq!(input.groups[2], vec![1, 2, 3], "groups unchanged");
    assert_eq!(input.last_select, None, "stale sole-select cleared");

    // Same selection after cell move — no churn.
    units[0].x = 5;
    units[2].y = 7;
    input.last_select = Some(3);
    input.sync_live_selection(&units, None);
    assert_eq!(input.selected, vec![1, 3]);
    assert_eq!(input.last_select, Some(3));

    // Missing / boarded / flipped / sortie ids leave the selection.
    let mut boarded = unit(4, SIDE_PLAYER, KIND_INFANTRY, 3, 0);
    boarded.hp = 100;
    let mut sortie = unit(5, SIDE_PLAYER, KIND_VEHICLE, 4, 0);
    sortie.sortie = true;
    let live = vec![
        unit(1, SIDE_PLAYER, KIND_VEHICLE, 0, 0),
        unit(3, SIDE_ENEMY, KIND_VEHICLE, 2, 0),
        boarded,
        sortie,
    ];
    input.selected = vec![1, 3, 4, 5, 99];
    input.groups[2] = vec![1, 99];
    input.sync_live_selection(
        &live,
        Some(&[CargoDto {
            carrier: 1,
            passengers: vec![4],
            used: 1,
        }]),
    );
    assert_eq!(
        input.selected,
        vec![1],
        "lost / enemy / cargo / sortie dropped"
    );
    assert_eq!(input.groups[2], vec![1, 99], "groups still untouched");

    // Empty selection: early return, capacity untouched.
    input.selected.clear();
    let cap = input.selected.capacity();
    input.sync_live_selection(&live, None);
    assert!(input.selected.is_empty());
    assert_eq!(input.selected.capacity(), cap);
}

#[test]
fn selection_priority_is_per_type_for_even_odd_and_appended_groups() {
    let units = [
        with_type(unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0), "Scout"),
        with_type(unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0), "tank"),
        with_type(unit(3, SIDE_PLAYER, KIND_VEHICLE, 2, 0), "Tank"),
        with_type(unit(4, SIDE_PLAYER, KIND_VEHICLE, 3, 0), "Tank"),
        with_type(unit(5, SIDE_PLAYER, KIND_VEHICLE, 4, 0), "Tank"),
    ];
    let mut input = Input::default();
    for count in 2..=4 {
        input.selected = (2..2 + count).collect();
        input.order_selection(&units);
        assert!(input.selected.is_sorted());
    }
    input.front_types = vec!["TANK".into()];
    for count in 2..=4 {
        input.selected = (2..2 + count).collect();
        input.order_selection(&units);
        assert_eq!(input.selected, (2..2 + count).rev().collect::<Vec<_>>());
    }
    input.selected = vec![2, 3, 1, 4, 5];
    input.order_additions(&units, 2);
    assert_eq!(input.selected, [5, 4, 2, 3, 1]);
    input.selected = vec![1, 2];
    let world = WorldView {
        units: &units,
        poses: &[],
        cargo: None,
        deployed: None,
        catalog: &[],
        session: None,
    };
    let _ = input.click_select(&units[2], true, &world);
    assert_eq!(input.selected, [3, 1, 2]);
}

#[test]
fn control_groups_assign_recall_append_and_prune() {
    let mut input = Input {
        selected: vec![1, 2],
        front_types: vec!["E1".into()],
        ..Default::default()
    };
    let alive = vec![
        with_type(unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0), "E1"),
        with_type(unit(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0), "E1"),
        with_type(unit(3, SIDE_PLAYER, KIND_VEHICLE, 2, 0), "HTNK"),
        with_type(unit(4, SIDE_PLAYER, KIND_INFANTRY, 3, 0), "E1"),
    ];
    let st = state(alive.clone());

    assert!(input.command(Command::Team(Team::Create, 1), &st).is_none());
    assert_eq!(input.groups[1], vec![1, 2]);

    input.selected = vec![3];
    assert!(input.command(Command::Team(Team::Select, 1), &st).is_none());
    assert_eq!(input.selected, vec![2, 1]);

    assert!(input.command(Command::Team(Team::Add, 1), &st).is_none());
    assert_eq!(input.selected, vec![2, 1], "append dedupes existing ids");

    input.selected = vec![3];
    assert!(input.command(Command::Team(Team::Add, 1), &st).is_none());
    assert_eq!(input.selected, vec![2, 1, 3]);

    assert_eq!(input.groups[1], [1, 2]);
    input.selected = vec![1];
    input.command(Command::Team(Team::Create, 2), &st);
    assert_eq!(input.groups[1], [2]);
    assert_eq!(input.groups[2], [1]);
    input.command(Command::Team(Team::Select, 3), &st);
    assert_eq!(input.selected, [1]);
    input.command(Command::Team(Team::Select, 1), &st);
    input.command(Command::Team(Team::Add, 2), &st);
    assert_eq!(input.selected, [1, 2]);

    // Dead / flipped / passenger dropped from selection and stored groups.
    let mut dead = alive;
    dead[0].hp = 0;
    dead[1].side = SIDE_ENEMY;
    let st = state_with_catalog_cargo(
        dead,
        Vec::new(),
        Some(vec![CargoDto {
            carrier: 3,
            passengers: vec![4],
            used: 1,
        }]),
    );
    input.selected = vec![1, 2, 3, 4];
    input.groups[1] = vec![1, 2, 3, 4];
    assert!(input.command(Command::Team(Team::Select, 1), &st).is_none());
    assert_eq!(input.selected, vec![3]);
    assert_eq!(input.groups[1], vec![3]);
    assert!(
        input.command(Command::StopObject, &st).is_some(),
        "prior hotkeys still work"
    );
}

#[test]
fn key_t_selects_controllable_same_type() {
    let mut input = Input {
        selected: vec![1],
        ..Default::default()
    };
    let mut sortie = with_type(unit(5, SIDE_PLAYER, KIND_INFANTRY, 4, 0), "E1");
    sortie.sortie = true;
    let st = state_with_catalog_cargo(
        vec![
            with_type(unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0), "e1"),
            with_type(unit(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0), "E1"),
            with_type(unit(3, SIDE_PLAYER, KIND_VEHICLE, 2, 0), "HTNK"),
            with_type(unit(4, SIDE_ENEMY, KIND_INFANTRY, 3, 0), "E1"),
            sortie,
            with_type(unit(6, SIDE_PLAYER, KIND_INFANTRY, 5, 0), "E1"),
        ],
        Vec::new(),
        Some(vec![CargoDto {
            carrier: 3,
            passengers: vec![6],
            used: 1,
        }]),
    );
    let BattleResponse::State { units, cargo, .. } = &st else {
        unreachable!()
    };
    let eligible = crate::game::selection::eligible(units, cargo.as_deref())
        .map(|u| u.id)
        .collect::<Vec<_>>();
    assert_eq!(eligible, [1, 2, 3]);
    input.extend_by_type(units, &eligible);
    assert_eq!(input.selected, [1, 2]);
    input.selected.clear();
    input.extend_by_type(units, &eligible);
    assert!(input.selected.is_empty());
}

#[test]
fn marquee_uses_inclusive_anchors_in_both_directions() {
    let mut input = Input::default();
    let st = state(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
    ]);
    let poses = [pose(1, 390, 345), pose(2, 390, 355)];
    for (a, b) in [(345, 355), (355, 345)] {
        input.down(390, a);
        input.up(390, b, false, false, &st, &poses, None);
        assert_eq!(input.selected, [1, 2]);
    }
    input.down(380, 320);
    input.up(390, 345, false, false, &st, &poses, None);
    assert_eq!(input.selected, [1]);
}

#[test]
fn sparse_far_and_large_map_click_uses_sorted_poses() {
    // Dead id omitted from poses; living ids sparse and ascending.
    let mut far = unit(9000, SIDE_PLAYER, KIND_INFANTRY, 0, 0);
    far.hp = 0;
    let mut units = Vec::new();
    for id in 1u32..=64 {
        units.push(unit(id, SIDE_PLAYER, KIND_INFANTRY, 0, 0));
    }
    units.push(far);
    units.push(unit(9001, SIDE_PLAYER, KIND_INFANTRY, 0, 0));
    units.push(unit(9002, SIDE_PLAYER, KIND_BASE, 0, 0));

    let mut poses = Vec::new();
    for id in 1u32..=64 {
        // Spread across a huge map; only #37 sits under the cursor.
        let x = if id == 37 {
            100
        } else {
            50_000 + id as i32 * 40
        };
        let y = if id == 37 {
            200
        } else {
            50_000 + id as i32 * 40
        };
        poses.push(pose(id, x, y));
    }
    poses.push(pose(9001, 60_000, 60_000));
    poses.push(pose(9002, 390, 480));

    let st = state_with_catalog(units, vec![card("GACNST", 4, 4)]);
    let mut input = Input::default();
    input.down(100, 200);
    let _ = input.up(100, 200, false, false, &st, &poses, None);
    assert_eq!(
        input.selected,
        vec![37],
        "binary pose lookup still picks the near GI among sparse far units"
    );

    // Far click must miss without overflowing i32 on dx*dx.
    input.selected.clear();
    input.down(0, 0);
    let _ = input.up(0, 0, false, false, &st, &poses, None);
    assert!(
        input.selected.is_empty(),
        "far feet cannot overflow the pick score"
    );

    // Pan to the sparse far GI. The selection band uses viewport
    // coordinates and is clipped to the battlefield during capture.
    input.selected.clear();
    for pose in &mut poses {
        pose.x -= 60_000 - 556;
        pose.y -= 60_000 - 480;
    }
    input.down(546, 450);
    input.motion(566, 485);
    let _ = input.up(566, 485, false, false, &st, &poses, None);
    assert_eq!(input.selected, vec![9001], "sparse far infantry box-select");
}

fn skirmish_setup_with_side4(ally_seat1: bool) -> crate::config::Setup {
    let mut setup = crate::config::Setup::default();
    // Row 2 → side 4 independent hostile.
    setup.rows[2].cpu = 1;
    setup.rows[2].team = 0;
    if ally_seat1 {
        setup.rows[0].team = 1;
        setup.rows[1].team = 1;
    }
    setup
}

#[test]
fn skirmish_side4_hostile_ally_blocks_and_legacy_unchanged() {
    let units = vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        unit(4, 4, KIND_INFANTRY, 2, 0),
    ];
    let poses = vec![pose(1, 100, 100), pose(2, 200, 200), pose(4, 300, 300)];
    let st = state(units);

    // Legacy (no set_skirmish): side 1 attackable, side 4 is not.
    let mut legacy = Input {
        selected: vec![1],
        ..Default::default()
    };
    legacy.down(200, 200);
    let r = legacy.up(200, 200, false, false, &st, &poses, None);
    assert!(matches!(
        r,
        Some(Request::Attack {
            ids,
            target: 2
        }) if ids == vec![1]
    ));
    legacy.selected = vec![1];
    legacy.down(300, 300);
    let r = legacy.up(300, 300, false, false, &st, &poses, Some((9, 9)));
    assert!(
        matches!(
            r,
            Some(Request::Move {
                ids,
                x: 9,
                y: 9
            }) if ids == vec![1]
        ),
        "legacy must not treat side 4 as hostile"
    );

    // Configured: side 4 is a legal attack target.
    let mut input = Input::default();
    input.set_skirmish(&skirmish_setup_with_side4(false));
    input.selected = vec![1];
    input.down(300, 300);
    let r = input.up(300, 300, false, false, &st, &poses, None);
    assert!(matches!(
        r,
        Some(Request::Attack {
            ids,
            target: 4
        }) if ids == vec![1]
    ));

    // Same-team seat 1 is not selectable and does not issue attack/move.
    let mut allied = Input::default();
    allied.set_skirmish(&skirmish_setup_with_side4(true));
    allied.down(200, 200);
    let r = allied.up(200, 200, false, false, &st, &poses, None);
    assert!(r.is_none());
    assert!(
        allied.selected.is_empty(),
        "allied seat must not be commanded/selected"
    );
    allied.selected = vec![1];
    allied.down(200, 200);
    let r = allied.up(200, 200, false, false, &st, &poses, Some((5, 5)));
    assert!(r.is_none(), "ally body must not penetrate to move/attack");
    assert_eq!(allied.selected, vec![1]);
    // Hostile side 4 still works while seat 1 is allied.
    allied.down(300, 300);
    let r = allied.up(300, 300, false, false, &st, &poses, None);
    assert!(matches!(
        r,
        Some(Request::Attack {
            ids,
            target: 4
        }) if ids == vec![1]
    ));
}

/// Start a skirmish with an explicit multi-cell foundation (not in type table).
fn session_with_custom_pad(w: i32, h: i32) -> (BattleSession, BattleResponse) {
    let body = serde_json::json!({
        "op": "start",
        "profileId": "ra2",
        "width": 12,
        "height": 10,
        "blocked": [],
        "rules": {
            "BuildingTypes": [["0", "CUSTPAD"]],
            "VehicleTypes": [["0", "HTK"]],
            "CUSTPAD": [
                ["Strength", "800"],
                ["Sight", "4"],
                ["Foundation", "1x1"]
            ],
            "HTK": [
                ["Strength", "300"],
                ["Speed", "6"],
                ["Sight", "6"]
            ]
        },
        "types": { "1": "CUSTPAD", "2": "HTK" },
        "foundations": { "1": [w, h] },
        "units": [
            {"id": 1, "side": 0, "kind": 2, "x": 3, "y": 3, "hp": 800},
            {"id": 2, "side": 1, "kind": 1, "x": 10, "y": 8, "hp": 240}
        ]
    });
    let mut session = BattleSession::new();
    let started = session.handle(&serde_json::to_vec(&body).unwrap());
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "expected state, got {started:?}"
    );
    assert_eq!(session.structure_size(1), Some((w, h)));
    (session, started)
}

#[test]
fn structure_size_beats_catalog_one_by_one_for_pick_and_box() {
    // Unknown type → catalog/type table would be 1×1; session pad is 3×2.
    let (session, st) = session_with_custom_pad(3, 2);
    let BattleResponse::State { units, .. } = &st else {
        panic!("state");
    };
    let mut dto = units.iter().find(|u| u.id == 1).expect("pad").clone();
    dto.type_id = Some("CUSTPAD".into());
    let st = state_with_catalog(vec![dto.clone()], vec![card("CUSTPAD", 1, 1)]);
    // Foot at (390,480); deck offset needs >1×1 coverage (same as conyard cases).
    let poses = vec![pose(1, 390, 480)];
    let mut input = Input::default();

    // Catalog alone (legacy up): 1×1 misses the deck.
    input.down(441, 505);
    let _ = input.up(441, 505, false, false, &st, &poses, None);
    assert!(
        input.selected.is_empty(),
        "catalog 1×1 must miss deck without session size"
    );

    // Session structure_size(3×2) covers the deck without hardcoding the type name.
    input.selected.clear();
    input.down(441, 505);
    let _ = input.release_with(441, 505, false, false, &st, &poses, None, Some(&session));
    assert_eq!(
        input.selected,
        vec![1],
        "session footprint must win over catalog 1×1"
    );

    // The band grazes the deck but ends beyond the last occupied cell.
    input.selected.clear();
    input.down(430, 490);
    input.motion(450, 530);
    let _ = input.up(450, 530, false, false, &st, &poses, None);
    assert!(
        input.selected.is_empty(),
        "1×1 catalog box must miss deck-only marquee"
    );
    input.down(430, 490);
    input.motion(450, 530);
    let _ = input.release_with(450, 530, false, false, &st, &poses, None, Some(&session));
    assert!(
        input.selected.is_empty(),
        "roof overlap alone is not a band hit"
    );

    // An empty band ending on the deck falls through to the release click.
    input.down(430, 490);
    input.motion(450, 520);
    let _ = input.release_with(450, 520, false, false, &st, &poses, None, Some(&session));
    assert_eq!(input.selected, [1]);
}

/// An airship that makes room can end up over the border of the play area.
/// The player still sees it there, and everything in view can be picked.
#[test]
fn a_craft_outside_the_play_area_can_be_selected_and_attacked() {
    let land = crate::terrain::test_terrain_with_map(16, 16, [2, 2, 10, 8], vec![]);
    let outside = (1..15).find(|&x| !land.in_playable(x, 1)).unwrap();
    let poses = vec![pose(1, 100, 100), pose(2, 500, 500), pose(9, 700, 500)];
    let st = state(vec![
        unit(1, SIDE_PLAYER, KIND_VEHICLE, 8, 8),
        unit(2, SIDE_PLAYER, KIND_VEHICLE, outside, 1),
        unit(9, SIDE_ENEMY, KIND_VEHICLE, outside, 1),
    ]);
    let session = BattleSession::new();
    let press = press_target((500, 500), &st, &poses, &session, &land, None, (0, 0));
    assert_eq!(press, Some(2));

    let mut input = Input::default();
    input.down(500, 500);
    let _ = input.release_with(500, 500, false, false, &st, &poses, None, None);
    assert_eq!(input.selected, [2]);

    input.selected.clear();
    input.down(450, 450);
    input.motion(560, 560);
    let _ = input.release_with(560, 560, false, false, &st, &poses, None, None);
    assert_eq!(input.selected, [2]);

    input.selected = vec![1];
    input.down(700, 500);
    let order = input.release_with(700, 500, false, false, &st, &poses, None, None);
    assert!(matches!(order, Some(Request::Attack { target: 9, .. })));
}

fn session_with_neutral_shelter() -> (BattleSession, BattleResponse) {
    neutral_shelter_with_health(400)
}

fn shelter_body(hp: i32) -> serde_json::Value {
    serde_json::json!({
        "op": "start",
        "profileId": "ra2",
        "width": 16,
        "height": 12,
        "blocked": [],
        "credits": 10000,
        "rules": {
            "InfantryTypes": [["0", "GI"], ["1", "ENG"]],
            "VehicleTypes": [["0", "HTK"]],
            "BuildingTypes": [["0", "CIVH"], ["1", "GACNST"]],
            "GI": [
                ["Strength", "125"],
                ["Speed", "4"],
                ["Sight", "5"],
                ["Occupier", "yes"],
                ["Primary", "M1Carbine"]
            ],
            "ENG": [
                ["Strength", "100"],
                ["Speed", "4"],
                ["Sight", "5"],
                ["Engineer", "yes"],
                ["Primary", "none"]
            ],
            "HTK": [
                ["Strength", "300"],
                ["Speed", "6"],
                ["Sight", "6"],
                ["Primary", "105mm"]
            ],
            "CIVH": [
                ["Strength", "400"],
                ["Sight", "4"],
                ["CanBeOccupied", "yes"],
                ["MaxNumberOccupants", "5"],
                ["TechLevel", "-1"]
            ],
            "GACNST": [
                ["Strength", "1000"],
                ["Sight", "4"],
                ["Primary", "none"]
            ],
            "M1Carbine": [
                ["Damage", "25"],
                ["Range", "5"],
                ["ROF", "20"],
                ["Warhead", "SA"]
            ],
            "105mm": [
                ["Damage", "40"],
                ["Range", "4"],
                ["ROF", "40"],
                ["Warhead", "AP"]
            ],
            "SA": [["Verses", "100%,100%,100%,50%,25%,100%,100%,100%,100%,100%,100%"]],
            "AP": [["Verses", "20%,20%,20%,80%,100%,100%,10%,100%,50%,100%,100%"]]
        },
        "types": { "1": "GI", "2": "HTK", "3": "CIVH", "4": "ENG", "9": "GACNST" },
        "foundations": { "3": [1, 1] },
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
            {"id": 2, "side": 1, "kind": 1, "x": 10, "y": 8, "hp": 240},
            {"id": 3, "side": 3, "kind": 2, "x": 4, "y": 2, "hp": hp},
            {"id": 4, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
            {"id": 9, "side": 1, "kind": 2, "x": 12, "y": 7, "hp": 1000}
        ]
    })
}

fn neutral_shelter_with_health(hp: i32) -> (BattleSession, BattleResponse) {
    let body = shelter_body(hp);
    let mut session = BattleSession::new();
    let started = session.handle(&serde_json::to_vec(&body).unwrap());
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "expected state, got {started:?}"
    );
    (session, started)
}

#[test]
fn one_depot_click_sends_both_the_engineer_and_the_damaged_vehicle() {
    use rera21_match::battle::OrderTarget;

    for profile in ["ra2", "yuri"] {
        let mut body = shelter_body(400);
        body["profileId"] = profile.into();
        body["rules"]["CIVH"] = serde_json::json!([
            ["Strength", "800"],
            ["UnitRepair", "yes"],
            ["NumberImpassableRows", "1"],
            ["Repairable", "yes"]
        ]);
        body["foundations"]["3"] = serde_json::json!([3, 3]);
        body["units"][1]["side"] = 0.into();
        body["units"][1]["hp"] = 180.into();
        body["units"][2]["side"] = 0.into();
        let mut session = BattleSession::new();
        let state = session.handle(&serde_json::to_vec(&body).unwrap());
        let BattleResponse::State { units, .. } = &state else {
            panic!("{state:?}")
        };
        let depot = units.iter().find(|u| u.id == 3).unwrap();
        let mut input = Input {
            selected: vec![4, 2],
            ..Default::default()
        };
        assert!(matches!(
            input.target_action(depot, &session, None),
            TargetAction::Group(crate::cursor::Icon::Enter)
        ));
        let order = input
            .unit_order_on_map(Some(3), Some((5, 3)), &state, &session)
            .unwrap();
        assert!(matches!(&order, Request::GroupTarget { ids, target: 3 } if ids == &[4, 2]));
        assert!(matches!(
            session.dispatch(order),
            BattleResponse::State { .. }
        ));
        for id in [2, 4] {
            assert_eq!(
                session.player_order_target(id),
                Some(OrderTarget::Approach { target: 3 }),
                "{profile}, actor {id}"
            );
        }
    }
}

#[test]
fn a_tank_approaches_an_allied_bunker_without_gaining_entry() {
    let mut body = shelter_body(400);
    body["profileId"] = "yuri".into();
    body["campaign"] = true.into();
    body["rules"]["CIVH"] = serde_json::json!([
        ["Strength", "400"],
        ["Bunker", "yes"],
        ["NumberImpassableRows", "0"]
    ]);
    body["units"][1]["side"] = 0.into();
    body["units"][2]["side"] = 2.into();
    let mut session = BattleSession::new();
    let state = session.handle(&serde_json::to_vec(&body).unwrap());
    let BattleResponse::State { units, .. } = &state else {
        panic!("{state:?}")
    };
    let bunker = units.iter().find(|u| u.id == 3).unwrap();
    let mut input = Input {
        selected: vec![2],
        ..Default::default()
    };
    assert!(session.contextual_order(&[2], 3).is_none());
    assert!(matches!(
        input.target_action(bunker, &session, None),
        TargetAction::Group(crate::cursor::Icon::Blocked)
    ));
    let order = input.unit_order_on_map(Some(3), Some((4, 2)), &state, &session);
    assert!(matches!(order, Some(Request::GroupTarget { ids, target: 3 }) if ids == [2]));
}

#[test]
fn enemy_depot_keeps_tank_and_engineer_actions_in_the_same_order() {
    for profile in ["ra2", "yuri"] {
        let mut body = shelter_body(400);
        body["profileId"] = profile.into();
        body["rules"]["CIVH"] = serde_json::json!([
            ["Strength", "400"],
            ["UnitRepair", "yes"],
            ["NumberImpassableRows", "1"],
            ["Capturable", "yes"]
        ]);
        body["units"][1]["side"] = 0.into();
        body["units"][2]["side"] = 1.into();
        let mut session = BattleSession::new();
        let state = session.handle(&serde_json::to_vec(&body).unwrap());
        let BattleResponse::State { units, .. } = &state else {
            panic!("{state:?}")
        };
        let depot = units.iter().find(|u| u.id == 3).unwrap();
        let mut input = Input {
            selected: vec![4],
            ..Default::default()
        };
        assert!(matches!(
            input.target_action(depot, &session, None),
            TargetAction::Command(Request::Capture { id: 4, target: 3 })
        ));
        input.selected.push(2);
        assert!(matches!(
            input.target_action(depot, &session, None),
            TargetAction::Group(_)
        ));
    }
}

#[test]
fn airstrike_pointer_preserves_attack_and_force_fire_requests() {
    use crate::cursor::Icon;
    use rera21_match::battle::OrderTarget;
    let enemy = (false, false);
    let force_enemy = (false, true);
    let force_own = (true, true);
    let neither = ("no", "no");
    for (cursor, can_c4, range, (own, force), roles, expected) in [
        ("yes", "yes", "5", enemy, neither, Icon::Airstrike),
        ("yes", "yes", "1", enemy, neither, Icon::Airstrike),
        ("no", "yes", "5", enemy, neither, Icon::Attack),
        ("yes", "no", "5", enemy, neither, Icon::Attack),
        ("yes", "yes", "5", force_enemy, neither, Icon::Airstrike),
        ("yes", "yes", "5", force_own, neither, Icon::Airstrike),
        ("no", "yes", "5", force_own, neither, Icon::AttackInRange),
        ("yes", "yes", "5", enemy, ("yes", "no"), Icon::Airstrike),
        ("yes", "yes", "5", enemy, ("no", "yes"), Icon::Airstrike),
        ("yes", "yes", "5", enemy, ("yes", "yes"), Icon::Attack),
    ] {
        let mut body = shelter_body(400);
        body["profileId"] = serde_json::json!("yuri");
        body["units"][2]["side"] = serde_json::json!(if own { 0 } else { 1 });
        body["units"][1]["x"] = serde_json::json!(2);
        body["units"][1]["y"] = serde_json::json!(4);
        body["rules"]["GI"] = serde_json::json!([
            ["Strength", "125"],
            ["Sight", "8"],
            ["Speed", "4"],
            ["Primary", "M1Carbine"],
            ["Secondary", "Beacon"],
            ["AirstrikeTeam", "1"],
            ["AirstrikeTeamType", "Fighter"]
        ]);
        body["rules"]["AircraftTypes"] = serde_json::json!([["0", "Fighter"]]);
        body["rules"]["Fighter"] = serde_json::json!([
            ["Strength", "100"],
            ["Spawned", "yes"],
            ["Speed", "12"],
            ["Primary", "105mm"]
        ]);
        body["rules"]["CIVH"] = serde_json::json!([
            ["Strength", "400"],
            ["Armor", "wood"],
            ["CanC4", can_c4],
            ["ResourceDestination", roles.0],
            ["ResourceGatherer", roles.1]
        ]);
        body["rules"]["Beacon"] = serde_json::json!([
            ["Damage", "1"],
            ["Range", range],
            ["ROF", "60"],
            ["Warhead", "Signal"],
            ["MigAttackCursor", cursor]
        ]);
        body["rules"]["Signal"] = serde_json::json!([
            ["Airstrike", "yes"],
            ["Verses", "0%,0%,0%,0%,0%,0%,1%,1%,1%,0%,0%"]
        ]);
        let mut session = BattleSession::new();
        let state = session.handle(&serde_json::to_vec(&body).unwrap());
        let BattleResponse::State { units, .. } = &state else {
            panic!("{state:?}")
        };
        let mut input = Input {
            selected: vec![1],
            ..Default::default()
        };
        let building = units.iter().find(|u| u.id == 3).unwrap();
        let tank = units.iter().find(|u| u.id == 2).unwrap();
        assert_eq!(
            input.target_action(tank, &session, None).icon(),
            Icon::Attack
        );
        let cell = Some((4, 2));
        if force {
            input.set_modifiers(false, true, false);
            assert_eq!(
                input.pointer_override(Some(building), &session, units, cell),
                Some(PointerOverride::Fire(3, expected))
            );
        } else {
            assert_eq!(
                input.target_action(building, &session, None).icon(),
                expected
            );
        }
        let order = input
            .unit_order_on_map(Some(3), cell, &state, &session)
            .unwrap();
        let marker = can_c4 == "yes" && roles != ("yes", "yes");
        assert_eq!(session.attack_slot(1, &order), Some(u8::from(marker)));
        if force {
            assert!(matches!(&order, Request::ForceAttack { ids, target: 3 } if ids == &[1]));
        } else {
            assert!(matches!(&order, Request::Attack { ids, target: 3 } if ids == &[1]));
        }
        assert!(matches!(
            session.dispatch(order),
            BattleResponse::State { .. }
        ));
        assert_eq!(
            session.player_order_target(1),
            Some(OrderTarget::Attack { target: 3 })
        );
    }
}

#[test]
fn hostile_bridge_hut_separates_service_approach_and_weapons() {
    use crate::cursor::Icon;
    let mut body = shelter_body(400);
    body["units"][2]["side"] = serde_json::json!(1);
    body["rules"]["CIVH"] = serde_json::json!([
        ["Strength", "400"],
        ["BridgeRepairHut", "yes"],
        ["Immune", "yes"],
        ["Selectable", "yes"],
        ["LegalTarget", "yes"]
    ]);
    for immune in [true, false] {
        body["rules"]["CIVH"][2][1] = serde_json::json!(if immune { "yes" } else { "no" });
        let mut session = BattleSession::new();
        let state = session.handle(&serde_json::to_vec(&body).unwrap());
        let BattleResponse::State { units, .. } = &state else {
            panic!("{state:?}")
        };
        let hut = units.iter().find(|u| u.id == 3).unwrap();
        let mut input = Input {
            selected: vec![4],
            ..Default::default()
        };
        assert_eq!(
            input.target_action(hut, &session, None).icon(),
            Icon::Repair(false)
        );
        input.selected = vec![1];
        let action = input.target_action(hut, &session, None);
        if immune {
            assert!(matches!(action, TargetAction::Group(Icon::Blocked)));
            input.selected.push(4);
            assert_eq!(
                input.target_action(hut, &session, None).icon(),
                Icon::Repair(false)
            );
        } else {
            assert!(matches!(action, TargetAction::Attack(Icon::Attack)));
        }
    }
}

#[test]
fn group_click_does_not_require_every_member_to_occupy() {
    let (mut session, state) =
        neutral_shelter_with_health(rera21_match::battle::default_map_hp(KIND_BASE, 256));
    let BattleResponse::State { units, .. } = &state else {
        unreachable!()
    };
    let shelter = units.iter().find(|u| u.id == 3).unwrap();
    let mut input = Input {
        selected: vec![4],
        ..Input::default()
    };
    assert_eq!(shelter.max_hp, Some(shelter.hp));
    assert_eq!(
        input.target_action(shelter, &session, None).icon(),
        crate::cursor::Icon::Repair(false)
    );
    input.selected.push(1);
    assert_eq!(
        input.target_action(shelter, &session, None).icon(),
        crate::cursor::Icon::Enter
    );
    assert!(matches!(
        session.dispatch(Request::GroupTarget {
            ids: vec![4, 1],
            target: 3
        }),
        BattleResponse::State { .. }
    ));
    assert!(matches!(
        session.player_order_target(1),
        Some(rera21_match::battle::OrderTarget::Approach { target: 3 })
    ));
    assert_eq!(session.player_order_target(4), None);
    assert!(
        session.group_pointer(&[1, 2], 3).is_none(),
        "reject foreign members"
    );
    assert!(session.group_pointer(&[1, 2], 0).is_none());
}

#[test]
fn damaged_shelter_gets_both_the_repair_and_occupy_orders() {
    use rera21_match::battle::{MemberAction, OrderTarget};
    let (mut session, _) = session_with_neutral_shelter();
    assert_eq!(session.group_pointer(&[4], 3), Some(MemberAction::Repair));
    assert_eq!(session.group_pointer(&[1], 3), Some(MemberAction::Occupy));
    assert!(matches!(
        session.dispatch(Request::GroupTarget {
            ids: vec![1, 4],
            target: 3
        }),
        BattleResponse::State { .. }
    ));
    for id in [1, 4] {
        assert_eq!(
            session.player_order_target(id),
            Some(OrderTarget::Approach { target: 3 })
        );
    }
}

#[test]
fn inspection_is_visible_only_and_never_commandable() {
    let (session, _) = session_with_neutral_shelter();
    for side in [SIDE_PLAYER, SIDE_ENEMY, SIDE_NEUTRAL] {
        for kind in [KIND_INFANTRY, KIND_VEHICLE, KIND_BASE] {
            let mut input = Input::default();
            let t = unit(3, side, kind, 4, 2);
            let st = state(vec![t.clone()]);
            let pos = [pose(3, 100, 100)];
            assert_eq!(
                input.target_action(&t, &session, None).icon(),
                crate::cursor::Icon::Select
            );
            input.down(100, 100);
            assert!(
                input
                    .release_with(100, 100, false, false, &st, &pos, None, Some(&session),)
                    .is_none()
            );
            if side == SIDE_PLAYER {
                assert_eq!(input.selected, [3]);
                assert_eq!(input.inspected, None);
            } else {
                assert!(input.selected.is_empty());
                assert_eq!(input.inspected, Some(3));
                for key in [
                    Command::StopObject,
                    Command::GuardObject,
                    Command::DeployObject,
                    Command::Team(Team::Create, 1),
                ] {
                    assert!(input.command(key, &st).is_none());
                }
                assert!(input.groups.iter().all(Vec::is_empty));
                input.sync_live_selection(&[], None);
                assert_eq!(input.inspected, None);
            }
            input.cancel();
            assert!(input.selected.is_empty() && input.inspected.is_none());
        }
    }
}

#[test]
fn mirage_or_empty_ground_preserves_inspection_until_a_new_selection() {
    let (session, _) = session_with_neutral_shelter();
    let mut input = Input {
        inspected: Some(3),
        ..Default::default()
    };
    let st = state(vec![
        unit(1, SIDE_PLAYER, KIND_VEHICLE, 1, 2),
        unit(3, SIDE_ENEMY, KIND_VEHICLE, 4, 2),
    ]);
    let pos = [pose(1, 100, 100), pose(3, 300, 100)];
    for (x, y, expected) in [(200, 100, Some(3)), (100, 100, None)] {
        input.down(x, y);
        assert!(
            input
                .release_with(x, y, false, false, &st, &pos, Some((2, 2)), Some(&session),)
                .is_none()
        );
        assert_eq!(input.inspected, expected);
    }
    assert_eq!(input.selected, [1]);
}

#[test]
fn mixed_move_near_selected_vehicle_does_not_attempt_boarding() {
    let mut input = Input {
        selected: vec![1, 2],
        ..Default::default()
    };
    let st = state(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
    ]);
    let poses = [pose(1, 220, 200), pose(2, 300, 200)];
    input.down(300, 200);
    let order = input.up(300, 200, false, false, &st, &poses, Some((1, 0)));
    assert!(matches!(order, Some(Request::Move { ids, x: 1, y: 0 }) if ids == [1, 2]));
    assert_eq!(input.selected, [1, 2]);
}

#[test]
fn boarding_click_uses_live_capacity_and_pending_seats() {
    let start = serde_json::json!({
        "op":"start", "profileId":"ra2", "width":16, "height":12, "blocked":[],
        "credits":10000,
        "rules":{
            "InfantryTypes":[["0","GI"]],
            "VehicleTypes":[["0","TRUCK"],["1","TANK"]],
            "GI":[["Strength","125"],["Speed","4"],["Size","1"]],
            "TRUCK":[["Strength","300"],["Speed","6"],["Passengers","1"]],
            "TANK":[["Strength","300"],["Speed","6"]]
        },
        "types":{"1":"GI","2":"TRUCK","3":"TANK","4":"GI","5":"TANK"},
        "units":[
            {"id":1,"side":0,"kind":0,"x":2,"y":2,"hp":100},
            {"id":2,"side":0,"kind":1,"x":6,"y":2,"hp":200},
            {"id":3,"side":0,"kind":1,"x":4,"y":1,"hp":200},
            {"id":4,"side":0,"kind":0,"x":1,"y":1,"hp":100},
            {"id":5,"side":1,"kind":1,"x":12,"y":8,"hp":200}
        ]
    });
    let mut session = BattleSession::new();
    let st = session.handle(&serde_json::to_vec(&start).unwrap());
    assert!(matches!(st, BattleResponse::State { .. }), "{st:?}");
    assert!(session.contextual_order(&[1], 3).is_none());
    assert!(session.contextual_order(&[1, 2], 2).is_none());
    let mut input = Input {
        selected: vec![1, 4],
        ..Default::default()
    };
    let poses = [
        pose(1, 200, 200),
        pose(2, 450, 200),
        pose(3, 350, 100),
        pose(4, 100, 100),
        pose(5, 750, 500),
    ];
    input.down(450, 200);
    let order = input
        .release_with(
            450,
            200,
            false,
            false,
            &st,
            &poses,
            Some((6, 2)),
            Some(&session),
        )
        .unwrap();
    assert!(matches!(&order, Request::Board { ids, target: 2 } if ids == &[1]));
    assert!(matches!(
        session.dispatch(order),
        BattleResponse::State { .. }
    ));
    assert!(session.contextual_order(&[4], 2).is_none());
    let BattleResponse::State { units, .. } = &st else {
        panic!("state")
    };
    let host = units.iter().find(|u| u.id == 2).unwrap();
    assert!(session.contextual_order(&[1, 4], 2).is_none());
    assert!(session.boarding_approach(&[1], 2));
    assert!(!session.boarding_approach(&[4], 2));
    assert!(!session.boarding_approach(&[1], 3));
    assert_eq!(
        input.target_action(host, &session, None).icon(),
        crate::cursor::Icon::Enter
    );
    input.down(450, 200);
    assert!(
        input
            .release_with(
                450,
                200,
                false,
                false,
                &st,
                &poses,
                Some((6, 2)),
                Some(&session),
            )
            .is_none()
    );
    assert_eq!(input.selected, [1, 4]);
    assert_eq!(
        session.player_order_target(1),
        Some(rera21_match::battle::OrderTarget::Approach { target: 2 })
    );
    input.selected = vec![4];
    assert_eq!(
        input.target_action(host, &session, None).icon(),
        crate::cursor::Icon::NoEnter
    );
    input.down(450, 200);
    assert!(
        input
            .release_with(
                450,
                200,
                false,
                false,
                &st,
                &poses,
                Some((6, 2)),
                Some(&session),
            )
            .is_none()
    );
    assert_eq!(input.selected, [4]);
    session.dispatch(Request::Stop { ids: vec![1] });
    assert!(!session.boarding_approach(&[1], 2));
    assert_eq!(session.player_order_target(1), None);
    assert_eq!(
        input.target_action(host, &session, None).icon(),
        crate::cursor::Icon::Enter
    );

    let mut allied = start;
    allied["campaign"] = serde_json::json!(true);
    allied["units"][1]["side"] = serde_json::json!(2);
    let mut session = BattleSession::new();
    let state = session.handle(&serde_json::to_vec(&allied).unwrap());
    input.down(450, 200);
    let command = input
        .release_with(
            450,
            200,
            false,
            false,
            &state,
            &poses,
            Some((6, 2)),
            Some(&session),
        )
        .unwrap();
    assert!(matches!(&command, Request::Board { ids, target: 2 } if ids == &[4]));
    assert!(matches!(
        session.dispatch(command),
        BattleResponse::State { .. }
    ));
    assert!(session.boarding_approach(&[4], 2));
}

#[test]
fn occupied_cell_keeps_approach_and_harvesting_keeps_its_own_command() {
    use crate::cursor::Icon;
    let approach = PointerOverride::Approach(2, 3);
    assert_eq!(approach.icon(), Icon::Blocked);
    assert!(
        matches!(approach.request(&[9]), Some(Request::Move { ids, x: 2, y: 3 }) if ids == [9])
    );
    assert!(PointerOverride::Blocked.request(&[9]).is_none());
    let gather = PointerOverride::Gather(4, 5);
    assert_eq!(gather.icon(), Icon::Gather);
    assert!(
        matches!(gather.request(&[7]), Some(Request::Gather { ids, x: 4, y: 5 }) if ids == [7])
    );
}

#[test]
fn demolition_feedback_keeps_the_forced_object_command() {
    let click = PointerOverride::Fire(7, crate::cursor::Icon::Demolish);
    assert_eq!(click.icon(), crate::cursor::Icon::Demolish);
    assert!(
        matches!(click.request(&[2]), Some(Request::ForceAttack { ids, target: 7 }) if ids == [2])
    );
}

#[test]
fn fixed_guns_inspect_only_selectable_targets_when_they_cannot_fire() {
    use crate::cursor::Icon;
    for (weapon, air_only, selectable, expected) in [
        ("105mm", false, true, Icon::Arrow),
        ("105mm", true, true, Icon::Arrow),
        ("105mm", false, false, Icon::Arrow),
        ("none", false, true, Icon::Select),
    ] {
        let mut body = shelter_body(400);
        if !selectable {
            body["rules"]["HTK"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!(["Selectable", "no"]));
        }
        body["rules"]["GACNST"] =
            serde_json::json!([["Strength", "1000"], ["Sight", "12"], ["Primary", weapon]]);
        body["units"][4]["side"] = serde_json::json!(0);
        if air_only {
            // AG controls cell fire. The launcher rejects land objects.
            body["rules"]["GACNST"].as_array_mut().unwrap().extend([
                serde_json::json!(["LandTargeting", "1"]),
                serde_json::json!(["NavalTargeting", "6"]),
            ]);
            body["rules"]["105mm"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!(["Projectile", "AAOnly"]));
            body["rules"]["AAOnly"] = serde_json::json!([["AA", "yes"], ["AG", "no"]]);
        } else {
            body["units"][1]["x"] = serde_json::json!(5);
        }
        let mut session = BattleSession::new();
        let state = session.handle(&serde_json::to_vec(&body).unwrap());
        let BattleResponse::State { units, .. } = &state else {
            panic!("{state:?}")
        };
        let target = units.iter().find(|u| u.id == 2).unwrap();
        for ctrl in [false, true] {
            let mut input = Input {
                selected: vec![9],
                ..Default::default()
            };
            input.set_modifiers(false, ctrl, false);
            let cell = Some((target.x, target.y));
            let icon = input
                .pointer_override(Some(target), &session, units, cell)
                .map_or_else(
                    || input.target_action(target, &session, None).icon(),
                    PointerOverride::icon,
                );
            assert_eq!(icon, expected, "{weapon} air_only={air_only} ctrl={ctrl}");
            if ctrl {
                assert_eq!(
                    input
                        .pointer_override(None, &session, units, cell)
                        .map(PointerOverride::icon),
                    Some(Icon::Arrow)
                );
            }
            input.down(200, 200);
            assert!(
                input
                    .release_with(
                        200,
                        200,
                        false,
                        ctrl,
                        &state,
                        &[pose(2, 200, 200)],
                        cell,
                        Some(&session)
                    )
                    .is_none()
            );
            if selectable {
                assert!(input.selected.is_empty());
                assert_eq!(input.inspected, Some(2));
                input.set_modifiers(false, false, false);
                assert_eq!(
                    input.target_action(target, &session, None).icon(),
                    Icon::Arrow
                );
                input.inspected = None;
                assert_eq!(
                    input.target_action(target, &session, None).icon(),
                    Icon::Select
                );
            } else {
                assert_eq!(input.selected, [9]);
                assert_eq!(input.inspected, None);
            }
        }
    }
}

#[test]
fn grouped_sentry_guns_keep_the_arrow_when_no_shot_is_available() {
    for profile in ["ra2", "yuri"] {
        check_grouped_sentry_guns(profile);
    }
}

fn check_grouped_sentry_guns(profile: &str) {
    use crate::cursor::Icon;
    let body = serde_json::json!({
        "op": "start", "profileId": profile, "width": 16, "height": 12,
        "blocked": [], "credits": 10000,
        "rules": {
            "BuildingTypes": [["0", "NALASR"]],
            "VehicleTypes": [["0", "HTNK"]],
            "NALASR": [["Strength", "400"], ["Sight", "10"], ["Primary", "Gun"]],
            "HTNK": [["Strength", "300"], ["Speed", "6"], ["Sight", "6"], ["Primary", "Gun"]],
            "Gun": [["Damage", "40"], ["Range", "4"], ["ROF", "40"], ["Warhead", "AP"]],
            "AP": [["Verses", "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"]]
        },
        "types": {"1": "NALASR", "2": "NALASR", "3": "HTNK", "4": "HTNK", "5": "HTNK"},
        "foundations": {"1": [1, 1], "2": [1, 1]},
        "units": [
            {"id": 1, "side": 0, "kind": 2, "x": 2, "y": 2, "hp": 400},
            {"id": 2, "side": 0, "kind": 2, "x": 5, "y": 2, "hp": 400},
            {"id": 3, "side": 0, "kind": 1, "x": 5, "y": 8, "hp": 300},
            {"id": 4, "side": 1, "kind": 1, "x": 8, "y": 2, "hp": 300},
            {"id": 5, "side": 1, "kind": 1, "x": 11, "y": 2, "hp": 300}
        ]
    });
    let mut session = BattleSession::new();
    let state = session.handle(&serde_json::to_vec(&body).unwrap());
    let BattleResponse::State { units, .. } = &state else {
        panic!("{state:?}")
    };
    let unit = |id| units.iter().find(|u| u.id == id).unwrap();
    let near = unit(4);
    let far = unit(5);
    let hover = |input: &Input, target: Option<&UnitDto>, cell| {
        input
            .pointer_override(target, &session, units, Some(cell))
            .map(PointerOverride::icon)
            .or_else(|| target.map(|u| input.target_action(u, &session, None).icon()))
    };
    let click = |input: &mut Input, target: Option<&UnitDto>, cell, ctrl| {
        let pose = target.map(|u| pose(u.id, 200, 200));
        input.down(200, 200);
        input.release_with(
            200,
            200,
            false,
            ctrl,
            &state,
            pose.as_slice(),
            Some(cell),
            Some(&session),
        )
    };

    for (target, cell, ctrl) in [
        (Some(far), (far.x, far.y), false),
        (Some(far), (far.x, far.y), true),
        (None, (11, 4), true),
    ] {
        let mut input = Input {
            selected: vec![1, 2],
            ..Default::default()
        };
        input.set_modifiers(false, ctrl, false);
        assert_eq!(
            hover(&input, target, cell),
            Some(Icon::Arrow),
            "ctrl={ctrl}, cell={cell:?}"
        );
        assert!(click(&mut input, target, cell, ctrl).is_none());
        if let Some(target) = target {
            assert!(input.selected.is_empty());
            assert_eq!(input.inspected, Some(target.id));
        } else {
            assert_eq!(input.selected, [1, 2]);
            assert_eq!(input.inspected, None);
        }
    }
    let mut input = Input {
        selected: vec![1, 2],
        ..Default::default()
    };
    let cell = (near.x, near.y);
    assert_eq!(hover(&input, Some(near), cell), Some(Icon::Attack));
    assert!(matches!(
        click(&mut input, Some(near), cell, false),
        Some(Request::GroupTarget { ids, target: 4 }) if ids == [1, 2]
    ));
    input.set_modifiers(false, true, false);
    assert_eq!(hover(&input, Some(near), cell), Some(Icon::Attack));
    assert!(matches!(
        click(&mut input, Some(near), cell, true),
        Some(Request::ForceAttack { ids, target: 4 }) if ids == [1, 2]
    ));
    let friendly = unit(3);
    let cell = (friendly.x, friendly.y);
    assert_eq!(hover(&input, Some(friendly), cell), Some(Icon::Select));
    assert!(click(&mut input, Some(friendly), cell, true).is_none());
    assert_eq!(input.selected, [friendly.id]);
    assert_eq!(input.inspected, None);

    input.selected = vec![2, 3];
    input.set_modifiers(false, false, false);
    assert_eq!(hover(&input, Some(far), (far.x, far.y)), Some(Icon::Attack));
}

#[test]
fn modifier_feedback_and_release_share_the_live_target() {
    let (mut session, state) = session_with_neutral_shelter();
    let BattleResponse::State { units, .. } = &state else {
        panic!("state")
    };
    let mut input = Input {
        selected: vec![1],
        ..Default::default()
    };
    let poses = [pose(1, 100, 100), pose(4, 200, 200)];
    let friend = units.iter().find(|u| u.id == 4).unwrap();
    input.set_modifiers(false, true, false);
    let fire = input
        .pointer_override(Some(friend), &session, units, Some((1, 1)))
        .unwrap();
    assert_eq!(fire.icon(), crate::cursor::Icon::AttackInRange);
    input.down(200, 200);
    let order = input
        .release_with(
            200,
            200,
            false,
            true,
            &state,
            &poses,
            Some((1, 1)),
            Some(&session),
        )
        .unwrap();
    assert!(matches!(&order, Request::ForceAttack { ids, target:4 } if ids == &[1]));
    assert!(matches!(
        session.dispatch(order),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        session.player_order_target(1),
        Some(rera21_match::battle::OrderTarget::Attack { target: 4 })
    );
    input.down(30, 30);
    let order = input
        .release_with(
            30,
            30,
            false,
            true,
            &state,
            &poses,
            Some((3, 2)),
            Some(&session),
        )
        .unwrap();
    assert!(matches!(&order, Request::AttackGround { ids, x:3, y:2 } if ids == &[1]));
    assert!(matches!(
        session.dispatch(order),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        session.player_order_target(1),
        Some(rera21_match::battle::OrderTarget::AttackGround { x: 3, y: 2 })
    );
    input.set_modifiers(false, false, true);
    assert_eq!(
        input.pointer_override(Some(friend), &session, units, Some((1, 1))),
        Some(PointerOverride::Blocked)
    );
    assert_eq!(
        input.pointer_override(None, &session, units, Some((3, 2))),
        Some(PointerOverride::Move(3, 2))
    );
    input.down(200, 200);
    assert!(
        input
            .release_with(
                200,
                200,
                false,
                false,
                &state,
                &poses,
                Some((1, 1)),
                Some(&session),
            )
            .is_none()
    );
    assert_eq!(input.selected, [1]);
}

#[test]
fn ctrl_shift_tracks_hostiles_and_keeps_area_orders_for_terrain() {
    let (session, state) = session_with_neutral_shelter();
    let BattleResponse::State { units, .. } = &state else {
        panic!("state")
    };
    let mut input = Input {
        selected: vec![1],
        ..Default::default()
    };
    let poses = [pose(1, 100, 100), pose(2, 400, 400), pose(9, 700, 500)];
    for (id, x, y) in [(2, 400, 400), (9, 700, 500)] {
        let target = units.iter().find(|u| u.id == id).unwrap();
        assert_eq!(
            input.target_action(target, &session, None).icon(),
            crate::cursor::Icon::Attack
        );
        input.down(x, y);
        let order = input.release_with(
            x,
            y,
            true,
            true,
            &state,
            &poses,
            Some((5, 6)),
            Some(&session),
        );
        assert!(
            matches!(order, Some(Request::Attack { ids, target }) if ids == [1] && target == id)
        );
    }
    input.down(10, 10);
    let order = input.release_with(
        10,
        10,
        true,
        true,
        &state,
        &poses,
        Some((5, 6)),
        Some(&session),
    );
    assert!(matches!(order, Some(Request::AttackMove { ids, x: 5, y: 6 }) if ids == [1]));
    assert_eq!(input.selected, [1]);
}

#[test]
fn a_selected_building_keeps_its_click_action_without_a_select_cursor() {
    use crate::cursor::Icon;
    let session = BattleSession::new();
    let building = unit(1, SIDE_PLAYER, KIND_BASE, 1, 1);
    let mut input = Input::default();
    assert_eq!(
        input.target_action(&building, &session, None).icon(),
        Icon::Select
    );
    input.selected.push(1);
    for _ in 0..2 {
        let action = input.target_action(&building, &session, None);
        assert!(matches!(action, TargetAction::Select(Icon::Arrow)));
        input.selected.push(2);
    }
    input.selected = vec![2];
    let tank = unit(2, SIDE_PLAYER, KIND_VEHICLE, 3, 1);
    assert_eq!(
        input.target_action(&tank, &session, None).icon(),
        Icon::Blocked
    );
}

#[test]
fn a_plain_click_attacks_civilians_unless_nobody_carries_a_weapon() {
    use crate::cursor::Icon;
    use rera21_match::battle::OrderTarget;
    let body = serde_json::json!({
        "op": "start", "profileId": "yuri", "width": 24, "height": 12,
        "blocked": [], "credits": 10000,
        "rules": {
            "VehicleTypes": [["0", "TANK"], ["1", "VAN"], ["2", "CAR"]],
            "BuildingTypes": [["0", "DRUM"]],
            "TANK": [["Strength", "300"], ["Speed", "6"], ["Sight", "9"], ["Primary", "Gun"]],
            "VAN": [["Strength", "300"], ["Speed", "6"], ["Sight", "9"]],
            "CAR": [["Strength", "100"], ["Speed", "6"], ["Insignificant", "yes"], ["TechLevel", "-1"]],
            "DRUM": [["Strength", "10"], ["Insignificant", "yes"], ["TechLevel", "-1"], ["Selectable", "no"]],
            "Gun": [["Damage", "40"], ["Range", "5"], ["ROF", "40"], ["Warhead", "AP"]],
            "AP": [["Verses", "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"]]
        },
        "types": { "1": "TANK", "2": "VAN", "3": "CAR", "4": "CAR", "5": "DRUM", "9": "TANK" },
        "owners": { "3": "Neutral", "4": "Special", "5": "Neutral" },
        "foundations": { "5": [1, 1] },
        "units": [
            {"id": 1, "side": 0, "kind": 1, "x": 2, "y": 2, "hp": 300},
            {"id": 2, "side": 0, "kind": 1, "x": 2, "y": 4, "hp": 300},
            {"id": 3, "side": 3, "kind": 1, "x": 5, "y": 2, "hp": 100},
            {"id": 4, "side": 3, "kind": 1, "x": 5, "y": 4, "hp": 100},
            {"id": 5, "side": 3, "kind": 2, "x": 5, "y": 6, "hp": 10},
            {"id": 9, "side": 1, "kind": 1, "x": 23, "y": 11, "hp": 300}
        ]
    });
    let mut session = BattleSession::new();
    let state = session.handle(&serde_json::to_vec(&body).unwrap());
    let BattleResponse::State { units, .. } = &state else {
        panic!("{state:?}")
    };
    let poses = [pose(3, 300, 100), pose(4, 300, 200), pose(5, 300, 300)];
    let icon = |ids: &[u32], id: u32| {
        let input = Input {
            selected: ids.to_vec(),
            ..Default::default()
        };
        input
            .target_action(units.iter().find(|u| u.id == id).unwrap(), &session, None)
            .icon()
    };
    // The gun, the unarmed van, both together, and no selection.
    for (id, icons) in [
        (3, [Icon::Attack, Icon::Select, Icon::Attack, Icon::Select]),
        (
            4,
            [Icon::Blocked, Icon::Select, Icon::Blocked, Icon::Select],
        ),
        (5, [Icon::Attack, Icon::Blocked, Icon::Attack, Icon::Arrow]),
    ] {
        let groups: [&[u32]; 4] = [&[1], &[2], &[1, 2], &[]];
        for (ids, expected) in groups.into_iter().zip(icons) {
            assert_eq!(icon(ids, id), expected, "{ids:?} over {id}");
        }
    }
    let click = |input: &mut Input, y, chase| {
        input.down(300, y);
        input.release_with(
            300,
            y,
            chase,
            chase,
            &state,
            &poses,
            Some((5, 6)),
            Some(&session),
        )
    };
    for chase in [false, true] {
        let mut input = Input {
            selected: vec![1],
            ..Default::default()
        };
        let order = click(&mut input, 100, chase);
        assert!(
            matches!(&order, Some(Request::GroupTarget { ids, target: 3 }) if ids == &[1]),
            "{order:?}"
        );
        assert_eq!((input.selected, input.inspected), (vec![1], None));
    }
    let mut input = Input {
        selected: vec![2],
        ..Default::default()
    };
    assert!(click(&mut input, 100, false).is_none());
    assert_eq!((input.selected, input.inspected), (vec![], Some(3)));
    let mut input = Input {
        selected: vec![2],
        ..Default::default()
    };
    assert!(matches!(click(&mut input, 300, false), Some(Request::Move { ids, .. }) if ids == [2]));
    let mut input = Input::default();
    assert!(click(&mut input, 300, false).is_none());
    assert_eq!(input.inspected, None);

    session.dispatch(Request::GroupTarget {
        ids: vec![1],
        target: 3,
    });
    assert_eq!(
        session.player_order_target(1),
        Some(OrderTarget::Attack { target: 3 })
    );
    session.dispatch(Request::GroupTarget {
        ids: vec![1],
        target: 4,
    });
    assert!(matches!(
        session.player_order_target(1),
        Some(OrderTarget::Move { .. })
    ));
}

#[test]
fn garrison_issues_after_board_before_engineer_keeps_attack() {
    let (session, st) = session_with_neutral_shelter();
    let BattleResponse::State { units, .. } = &st else {
        panic!("state");
    };
    // Map DTO poses: GI at (100,100), shelter at (500,500), eng at (150,150), enemy yard far.
    let mut gi = units.iter().find(|u| u.id == 1).expect("gi").clone();
    gi.type_id = Some("GI".into());
    let mut shelter = units.iter().find(|u| u.id == 3).expect("civh").clone();
    shelter.type_id = Some("CIVH".into());
    let mut eng = units.iter().find(|u| u.id == 4).expect("eng").clone();
    eng.type_id = Some("ENG".into());
    let enemy = units.iter().find(|u| u.id == 9).unwrap().clone();
    let dto = vec![gi, shelter.clone(), eng, enemy];
    let poses = vec![
        pose(1, 100, 100),
        pose(3, 500, 500),
        pose(4, 150, 150),
        pose(9, 700, 500),
    ];
    let st = state(dto);

    assert!(session.can_garrison(&[1], 3));

    // Occupier + neutral shelter → Garrison (session admission).
    let mut input = Input {
        selected: vec![1],
        ..Default::default()
    };
    input.down(500, 500);
    let r = input.release_with(500, 500, false, false, &st, &poses, None, Some(&session));
    assert!(matches!(
        r,
        Some(Request::Garrison {
            ids,
            target: 3
        }) if ids == vec![1]
    ));

    // Without session, same click must not invent Garrison.
    let mut bare = Input {
        selected: vec![1],
        ..Default::default()
    };
    bare.down(500, 500);
    let r = bare.release_with(500, 500, false, false, &st, &poses, Some((6, 6)), None);
    assert!(
        !matches!(r, Some(Request::Garrison { .. })),
        "no session → no Garrison, got {r:?}"
    );

    // GI + hostile building keeps Attack ahead of any garrison path.
    let mut atk = Input {
        selected: vec![1],
        ..Default::default()
    };
    atk.down(700, 500);
    let r = atk.release_with(700, 500, false, false, &st, &poses, None, Some(&session));
    assert!(matches!(
        r,
        Some(Request::Attack {
            ids,
            target: 9
        }) if ids == vec![1]
    ));
}

#[test]
fn forced_control_of_an_enemy_keeps_cursor_command_and_feedback_together() {
    use crate::cursor::Icon;
    use rera21_match::battle::OrderFeedback;
    for profile in ["ra2", "yuri"] {
        let body = serde_json::json!({
            "op": "start", "profileId": profile, "width": 12, "height": 8, "blocked": [],
            "rules": {
                "InfantryTypes": [["0","Caster"],["1","Troop"],["2","Immune"]],
                "Caster": [["Strength","100"],["Primary","Link"],["Speed","4"]],
                "Troop": [["Strength","100"]],
                "Immune": [["Strength","100"],["ImmuneToPsionics","yes"]],
                "Link": [["Damage","1"],["Range","5"],["ROF","30"],["Warhead","Control"]],
                "Control": [["Verses","10%"],["MindControl","yes"]]
            },
            "types": {"1":"Caster", "2":"Troop", "3":"Immune"},
            "units": [
                {"id":1,"side":0,"kind":0,"x":2,"y":2,"hp":100},
                {"id":2,"side":1,"kind":0,"x":4,"y":2,"hp":100},
                {"id":3,"side":1,"kind":0,"x":4,"y":4,"hp":100}
            ]
        });
        let mut session = BattleSession::new();
        let state = session.handle(&serde_json::to_vec(&body).unwrap());
        let BattleResponse::State { units, .. } = &state else {
            panic!("state")
        };
        let mut input = Input {
            selected: vec![1],
            ..Default::default()
        };
        input.set_modifiers(false, true, false);
        let target = units.iter().find(|u| u.id == 2).unwrap();
        let immune = units.iter().find(|u| u.id == 3).unwrap();
        let fire = input
            .pointer_override(Some(target), &session, units, Some((4, 2)))
            .unwrap();
        assert_eq!(fire.icon(), Icon::AttackInRange);
        assert_eq!(
            input.pointer_override(Some(immune), &session, units, Some((4, 4))),
            Some(PointerOverride::Fire(3, Icon::AttackInRange))
        );
        assert!(!session.can_attack(&[1], 3));
        let poses = [pose(1, 100, 100), pose(2, 200, 200)];
        input.down(200, 200);
        let order = input
            .release_with(
                200,
                200,
                false,
                true,
                &state,
                &poses,
                Some((4, 2)),
                Some(&session),
            )
            .unwrap();
        assert!(matches!(&order, Request::ForceAttack { ids, target: 2 } if ids == &[1]));
        assert!(matches!(
            session.dispatch(order),
            BattleResponse::State { .. }
        ));
        let pulses = session.drain_feedback();
        assert!(
            pulses
                .iter()
                .any(|p| p.target == 2 && p.kind == OrderFeedback::SpecialAttack)
        );
    }
}

#[test]
fn boarding_swaps_reuse_scratch_without_reusing_membership() {
    let units = [
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
        unit(3, SIDE_PLAYER, KIND_VEHICLE, 2, 0),
    ];
    let mut input = Input::default();
    let mut cargo = [CargoDto {
        carrier: 3,
        passengers: vec![1],
        used: 1,
    }];
    for (boarded, free) in [(1, 2), (2, 1), (1, 2)] {
        cargo[0].passengers[0] = boarded;
        for _ in 0..2 {
            input.selected = vec![boarded, free];
            input.groups[1] = vec![free, boarded];
            input.last_select = Some(boarded);
            input.prune_selection(&units, Some(&cargo));
            assert_eq!(input.selected, [free]);
            assert_eq!(input.groups[1], [free]);
            assert_eq!(input.last_select, None);
            assert!(input.passenger_scratch.is_empty());
        }
        input.selected = vec![1, 2];
        input.filter_selection(&units, None, false, |_| false);
        assert_eq!(input.selected, [1, 2]);
    }
}

#[test]
fn unload_checks_visible_carrier_ids_and_skips_empty_seats() {
    let entries = [2, 8, 99].map(|carrier| CargoDto {
        carrier,
        passengers: if carrier == 8 { vec![] } else { vec![7] },
        used: 1,
    });
    for id in 0..=100 {
        assert_eq!(carrier_has_cargo(Some(&entries), id), matches!(id, 2 | 99));
    }
    assert!(!carrier_has_cargo(None, 2));
}

#[test]
fn selected_guns_agree_on_force_fire_without_masking_an_in_range_shot() {
    use crate::cursor::Icon;
    use serde_json::json;
    for profile in ["ra2", "yuri"] {
        let mut body = shelter_body(400);
        body["profileId"] = json!(profile);
        body["rules"]["GACNST"] =
            json!([["Strength", "1000"], ["Sight", "12"], ["Primary", "105mm"]]);
        body["units"][4]["side"] = json!(0);
        body["types"]["10"] = json!("GACNST");
        body["units"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":10,"side":0,"kind":2,"x":13,"y":10,"hp":1000}));
        for (x, icon) in [(5, Icon::Arrow), (10, Icon::Attack)] {
            body["units"][1]["x"] = json!(x);
            let mut session = BattleSession::new();
            let state = session.handle(&serde_json::to_vec(&body).unwrap());
            let BattleResponse::State { units, .. } = &state else {
                panic!("{state:?}")
            };
            let target = units.iter().find(|u| u.id == 2).unwrap();
            let mut input = Input {
                selected: vec![10, 9],
                ..Default::default()
            };
            let cell = Some((target.x, target.y));
            assert_eq!(input.target_action(target, &session, None).icon(), icon);
            input.set_modifiers(false, true, false);
            let over = input
                .pointer_override(Some(target), &session, units, cell)
                .unwrap();
            assert_eq!(over.icon(), icon);
            assert_eq!(over.request(&input.selected).is_some(), x == 10);
            if x == 5 {
                assert_eq!(
                    input
                        .pointer_override(None, &session, units, cell)
                        .map(PointerOverride::icon),
                    Some(Icon::Arrow)
                );
            }
        }
    }
}
