use super::*;

#[test]
fn planning_prompts_are_posted_once_for_each_input() {
    let now = Instant::now();
    let mut plan = Plan::default();
    for (button, key) in [
        (true, "msg:planningmodeintro1button"),
        (false, "msg:planningmodeintro1key"),
    ] {
        plan.begin(now, button);
        let (when, label, _) = plan.take_prompt().unwrap();
        assert_eq!((when, label), (now, key));
        assert!(plan.take_prompt().is_none());
        assert!(plan.active);
        plan.cancel();
    }
}

#[test]
fn unsupported_actions_do_not_dispatch_while_editing_a_route() {
    let mut plan = Plan::default();
    let now = Instant::now();
    plan.begin(now, false);
    let session = BattleSession::new();
    for req in [
        Request::RepairTarget {
            ids: vec![1],
            target: 2,
        },
        Request::DisarmCharge {
            ids: vec![1],
            target: 2,
        },
        Request::Demolish { id: 1, target: 2 },
        Request::AttackTerrain {
            ids: vec![1],
            x: 1,
            y: 2,
            force: false,
        },
        Request::Guard { ids: vec![1] },
        Request::Stop { ids: vec![1] },
        Request::Deploy { id: 1 },
        Request::Unload { id: 1 },
        Request::Scatter { ids: vec![1] },
    ] {
        assert!(plan.record(req, Some(&session), now).is_ok());
        assert!(plan.steps.is_empty());
    }
    assert!(matches!(
        plan.record(Request::Cancel {}, Some(&session), now),
        Err(Request::Cancel {})
    ));
    assert!(matches!(
        plan.record(
            Request::Build {
                type_id: "GAPOWR".into()
            },
            Some(&session),
            now
        ),
        Err(Request::Build { .. })
    ));
}

fn route_step(id: u32, x: i32, y: i32) -> PlannedOrder {
    PlannedOrder::from_request(Request::Move {
        ids: vec![id],
        x,
        y,
    })
    .unwrap()
}

fn route() -> (Plan, Terrain, BattleView) {
    let mut plan = Plan::default();
    plan.begin(Instant::now(), false);
    let cells = [(48, 48), (50, 46), (51, 47)];
    for (x, y) in cells {
        plan.push(route_step(1, x, y));
    }
    let land = crate::terrain::test_terrain_with_map(
        50,
        50,
        [2, 4, 40, 40],
        cells.into_iter().map(|(x, y)| (x, y, 0, 1)).collect(),
    );
    let view = BattleView {
        tick: 0,
        pointer: (-1, -1),
        camera: land.world(48, 48),
        poses: vec![],
        hovered: None,
    };
    (plan, land, view)
}

fn color_at(c: &Canvas, x: usize, y: usize) -> Color {
    let i = (y * c.w + x) * 4;
    c.pixels[i..i + 4].try_into().unwrap()
}

#[test]
fn waypoint_requires_press_and_release_on_the_same_node() {
    let (mut plan, land, view) = route();
    let at = |p| plan.hit(p, &land, &view);
    assert_eq!(at((548, 472)), Some(0));
    assert_eq!(at((563, 487)), Some(0));
    assert_eq!(at((564, 480)), None);
    assert_eq!(at((556, 471)), None);
    let first = at((556, 480)).unwrap();
    let second = at((676, 480));
    let now = Instant::now();
    plan.pop();
    assert_eq!(plan.steps.len(), 3, "hover alone must not arm deletion");
    plan.release_node(first, second, now);
    plan.release_node(first, None, now);
    plan.pop();
    assert_eq!(
        plan.steps.len(),
        3,
        "dragging off a node cancels its capture"
    );
    plan.release_node(first, Some(first), now);
    plan.deselect();
    plan.pop();
    assert_eq!(plan.steps.len(), 3);
}

#[test]
fn deleting_a_waypoint_selects_the_same_squads_successor() {
    let mut plan = Plan::default();
    plan.begin(Instant::now(), false);
    for (id, x) in [(1, 1), (1, 2), (2, 3), (1, 4), (2, 5)] {
        plan.push(route_step(id, x, 1));
    }
    plan.release_node(1, Some(1), Instant::now());
    plan.pop();
    assert_eq!(plan.selected, Some(2));
    assert_eq!(plan.steps[2].cell(), Some((4, 1)));
    assert_eq!(plan.branches[0].nodes, [0, 2]);
    assert_eq!(plan.branches[1].nodes, [1, 3]);
    plan.pop();
    assert_eq!(plan.selected, None);
    assert_eq!(plan.branches[0].nodes, [0]);
    assert_eq!(plan.branches[1].nodes, [1, 2]);
    plan.cancel();
    assert!(plan.branches.is_empty());
}

#[test]
fn waypoint_hover_selection_and_moving_dashes_have_independent_art() {
    let (mut plan, land, mut view) = route();
    let mut input = Input::default();
    let mut canvas = Canvas::new();
    input.hover = (676, 480);
    plan.draw(&mut canvas, &land, &view, &input, None);
    assert_eq!(color_at(&canvas, 668, 472), WHITE);
    assert_eq!(color_at(&canvas, 670, 474), WHITE);
    assert_ne!(color_at(&canvas, 664, 468), WHITE);
    assert_eq!(color_at(&canvas, 676, 480), MOVE);
    assert_eq!(color_at(&canvas, 566, 479), BLACK);
    assert_eq!(color_at(&canvas, 566, 480), MOVE);
    assert_eq!(color_at(&canvas, 566, 481), MOVE);
    assert_eq!(color_at(&canvas, 566, 482), BLACK);
    input.hover = (0, 0);
    view.tick = 4;
    plan.release_node(1, Some(1), Instant::now());
    canvas.clear(BLACK);
    plan.draw(&mut canvas, &land, &view, &input, None);
    assert_eq!(color_at(&canvas, 664, 468), WHITE);
    assert_eq!(color_at(&canvas, 687, 491), WHITE);
    assert_eq!(color_at(&canvas, 566, 479), WHITE);
    assert_eq!(color_at(&canvas, 566, 480), WHITE);
    plan.pop();
    canvas.clear(BLACK);
    plan.draw(&mut canvas, &land, &view, &input, None);
    assert_eq!(color_at(&canvas, 664, 468), BLACK);
    assert_eq!(color_at(&canvas, 664, 498), WHITE);
    assert_eq!(
        color_at(&canvas, 616, 494),
        WHITE,
        "first and third nodes reconnect"
    );
}

#[test]
fn planning_add_cues_count_origins_only_on_a_new_branch() {
    let mut plan = Plan::default();
    for (x, ids, expected) in [
        (1, vec![1, 2, 2, 3], 3),
        (2, vec![4, 5], 2),
        (3, vec![1, 2, 3], 1),
        (4, vec![1, 2, 3], 1),
    ] {
        plan.push(PlannedOrder::from_request(Request::Move { ids, x, y: 6 }).unwrap());
        assert_eq!(plan.added_cues(), expected);
    }
    assert!(plan.close(&[1, 2, 3], 0, Instant::now(), |_| true));
    assert_eq!(plan.added_cues(), 1);
}

#[test]
fn patrol_requires_three_of_our_own_eligible_nodes() {
    let (mut plan, _, _) = route();
    let now = Instant::now();
    let rev = plan.revision();
    assert!(!plan.close(&[1], 1, now, |_| true));
    assert!(!plan.close(&[2], 0, now, |_| true));
    assert!(!plan.close(&[1], 0, now, |_| false));
    assert_eq!(plan.revision(), rev);
    assert!(!plan.steps.iter().any(PlannedOrder::advance));
    assert!(plan.close(&[1], 0, now, |_| true));
    assert!(plan.steps.iter().all(PlannedOrder::advance));
    assert!(!plan.close(&[1], 0, now, |_| true));
    assert_eq!(plan.revision(), rev + 1);
    assert_eq!(
        plan.compile(),
        [PlannedOrder::patrol(
            vec![1],
            vec![(48, 48), (50, 46), (51, 47)]
        )]
    );
}

#[test]
fn edit_shared_suffix_and_compile_both_prefixes_with_the_same_patrol() {
    let (mut plan, _, _) = route();
    let now = Instant::now();
    plan.push(route_step(2, 51, 44));
    assert!(plan.common_tail(&[2, 1]).is_err());
    assert!(!plan.join(&[2, 1], 1, now, |_| true));
    assert!(!plan.join(&[1], 1, now, |_| true));
    assert!(!plan.join(&[2], 1, now, |_| false));
    assert!(plan.join(&[2], 1, now, |_| true));
    assert_eq!(plan.common_tail(&[2, 1]), Ok(Some(2)));
    plan.push(route_step(1, 53, 41));
    plan.push(route_step(1, 55, 52));
    assert!(!plan.close(&[1], 0, now, |_| true), "private prefix");
    assert!(plan.close(&[1, 2], 1, now, |_| true));
    plan.release_node(2, Some(2), now);
    plan.pop();
    assert_eq!(plan.selected, Some(3));
    let ring = vec![(50, 46), (53, 41), (55, 52)];
    assert_eq!(
        plan.compile(),
        [
            route_step(1, 48, 48),
            route_step(2, 51, 44),
            PlannedOrder::patrol(vec![1, 2], ring),
        ]
    );
    plan.pop();
    assert!(plan.branches.iter().all(|b| b.repeat.is_none()));
    assert_eq!(plan.branches[0].nodes, [0, 1, 3]);
    assert_eq!(plan.branches[1].nodes, [2, 1, 3]);
    assert!(!plan.steps[0].advance());
    assert!(plan.steps[1].advance() && plan.steps[3].advance());
}

#[test]
fn joining_inside_a_ring_rotates_only_the_new_route() {
    let (mut plan, _, _) = route();
    let now = Instant::now();
    assert!(plan.close(&[1], 0, now, |_| true));
    assert!(plan.join(&[9, 8], 1, now, |_| true));
    assert_eq!(
        plan.compile(),
        [
            PlannedOrder::patrol(vec![1], vec![(48, 48), (50, 46), (51, 47)]),
            PlannedOrder::patrol(vec![9, 8], vec![(50, 46), (51, 47), (48, 48)])
        ]
    );
    assert!(!plan.join(&[1], 1, now, |_| true));
    plan.release_node(2, Some(2), now);
    plan.pop();
    let legs = plan.compile();
    assert_eq!(legs.len(), 2);
    assert_eq!(legs[0].members(), [1]);
    assert_eq!(legs[1].members(), [1, 9, 8]);
    assert_eq!(legs[1].cell(), Some((50, 46)));
    plan.cancel();
    assert!(plan.branch_of(8).is_none());
}

#[test]
fn a_late_prefix_precedes_its_shared_suffix_without_restarting_the_route() {
    let (mut plan, _, _) = route();
    let now = Instant::now();
    plan.push(route_step(2, 47, 47));
    assert!(plan.join(&[2], 1, now, |_| true));
    let orders = plan.take_program();
    assert_eq!(orders.len(), 4);
    assert_eq!(orders[0], route_step(1, 48, 48));
    assert_eq!(orders[1], route_step(2, 47, 47));
    assert_eq!(orders[2].members(), [1, 2]);
    assert_eq!(orders[2].cell(), Some((50, 46)));
    assert_eq!(orders[3].members(), [1, 2]);
    assert_eq!(orders[3].cell(), Some((51, 47)));
}

#[test]
fn attack_order_cannot_silently_change_to_patrol_or_switch_actors() {
    let (mut plan, _, _) = route();
    let now = Instant::now();
    plan.push(
        PlannedOrder::from_request(Request::AttackGround {
            ids: vec![1],
            x: 53,
            y: 44,
        })
        .unwrap(),
    );
    assert!(!plan.close(&[1], 0, now, |_| true));
    assert!(!plan.join(&[2], 0, now, |_| true));
    assert_eq!(plan.compile().last().unwrap().cell(), Some((53, 44)));
}

#[test]
fn patrol_closing_leg_and_full_size_glyph_use_mounted_pixels() {
    let (mut plan, land, view) = route();
    assert!(plan.close(&[1], 0, Instant::now(), |_| true));
    let mut c = Canvas::new();
    let mut pixels = vec![0; 55 * 43 * 4];
    let offset = (21 * 55 + 28) * 4;
    let ink = [130, 54, 109, 255];
    pixels[offset..offset + 4].copy_from_slice(&ink);
    let image = Image::new(55, 43, pixels);
    plan.draw(&mut c, &land, &view, &Input::default(), Some(&image));
    assert_eq!(color_at(&c, 616, 480), ink);
    assert_eq!(
        color_at(&c, 616, 495),
        ink,
        "last node links back to the first"
    );
    assert_eq!(color_at(&c, 606, 495), MOVE);
    assert_ne!(color_at(&c, 676, 495), ink, "short leg has no glyph");
}

#[test]
fn planning_feedback_is_scoped_to_each_rejection() {
    use crate::commands::Command::*;
    let mut plan = Plan::default();
    let now = Instant::now();
    plan.begin(now, false);
    assert_eq!(plan.scold, None);
    for cmd in [StopObject, ScatterObject, DeployObject] {
        assert!(plan.reject(cmd, now));
        assert_eq!(plan.scold.take(), Some(Scold::OrderAndNotice));
        assert_eq!(plan.scold.take(), None);
    }
    assert!(plan.reject(GuardObject, now));
    assert_eq!(plan.scold.take(), Some(Scold::Notice));
    assert!(!plan.reject(PlanningMode, now));
    assert_eq!(plan.scold, None);
    plan.error(now, INVALID);
    plan.cancel();
    assert_eq!(plan.scold, None);
}
