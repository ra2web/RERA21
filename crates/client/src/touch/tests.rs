use super::{
    Action::*,
    Phase::*,
    Zone::{Aim, Field, Ignore, Modifier, RadarAction, Ui},
    *,
};

#[derive(Default)]
struct Replay {
    input: Touch,
    actions: Vec<Action>,
}

impl Replay {
    fn event(&mut self, id: u64, phase: Phase, p: Point, hit: Zone, ms: u64) {
        self.input
            .handle(id, phase, p, hit, ms, |a| self.actions.push(a));
    }

    fn frame(&mut self, ms: u64) {
        self.input.tick(ms, |a| self.actions.push(a));
    }

    fn expect(&mut self, actions: &[Action]) {
        assert_eq!(self.actions, actions);
        self.actions.clear();
    }
}

const A: Point = (300, 260);
const B: Point = (500, 260);

#[test]
fn tap_force_and_marquee_have_exclusive_boundaries() {
    for (elapsed, expected) in [(499, None), (500, Some(1))] {
        let mut r = Replay::default();
        r.event(8, Start, A, Field, 0);
        r.event(8, Move, (314, 246), Field, 10);
        r.frame(elapsed);
        r.expect(&[]);
        r.event(8, End, (314, 246), Field, elapsed);
        r.expect(&[Tap(A, expected)]);
    }
    let mut r = Replay::default();
    r.event(4, Start, A, Field, 0);
    r.event(4, Move, (315, 260), Field, 450);
    r.frame(800);
    r.event(4, End, A, Field, 820);
    r.expect(&[DragStart(A), Drag((315, 260)), Drag(A), DragEnd(A)]);
}

#[test]
fn empty_release_or_crossing_onto_hud_cannot_issue_tap() {
    let mut r = Replay::default();
    r.event(1, Start, A, Field, 0);
    r.event(2, End, A, Field, 10);
    r.event(1, End, B, Zone::Button(5), 20);
    r.event(1, End, B, Zone::Button(5), 21);
    r.expect(&[DragStart(A), Drag(B), DragEnd(B)]);
    r.event(2, Start, A, Field, 30);
    r.event(2, End, (A.0 + 1, A.1), Zone::Scroll, 40);
    r.event(3, Start, A, Zone::Button(6), 50);
    r.event(3, End, B, Field, 51);
    r.expect(&[]);
}

#[test]
fn field_marquee_keeps_capture_over_controls_until_release_or_cancel() {
    for hud in [
        Zone::Scroll,
        Zone::Radar,
        RadarAction,
        Zone::Stick(B, 100),
        Modifier(CANCEL),
        Zone::Button(5),
        Ignore,
    ] {
        let mut r = Replay::default();
        r.event(1, Start, A, Field, 0);
        r.event(1, Move, B, hud, 10);
        r.event(1, End, B, hud, 20);
        r.expect(&[DragStart(A), Drag(B), DragEnd(B)]);

        r.event(1, Start, A, Field, 30);
        r.event(1, Move, B, hud, 40);
        r.event(1, Cancel, B, hud, 50);
        r.event(1, End, B, hud, 60);
        r.expect(&[DragStart(A), Drag(B), Abort]);

        r.event(1, Start, A, Aim, 70);
        r.event(1, End, B, hud, 80);
        r.expect(&[Preview(A), Abort]);
    }
}

#[test]
fn cancel_and_reset_never_release_an_order() {
    for hit in [
        Field,
        Aim,
        RadarAction,
        Zone::Scroll,
        Ui,
        Modifier(1),
        Zone::Button(2),
    ] {
        let mut r = Replay::default();
        r.event(1, Start, A, hit, 0);
        r.actions.clear();
        r.event(1, Cancel, A, hit, 25);
        r.event(1, End, A, hit, 26);
        r.frame(1000);
        r.expect(&[Abort]);
        r.event(1, Start, A, hit, 2000);
        r.input.reset();
        r.actions.clear();
        r.event(1, End, A, hit, 2500);
        r.expect(&[]);
    }
}

#[test]
fn stick_and_battle_contact_are_independent() {
    let mut r = Replay::default();
    let stick = Zone::Stick(A, 100);
    r.event(0, Start, (312, 260), stick, 0);
    assert_eq!(r.input.stick(), (0., 0.));
    r.event(0, Move, B, Field, 15);
    assert_eq!(r.input.stick(), (1., 0.));
    r.event(1, Start, B, Field, 30);
    r.event(1, End, B, Field, 65);
    r.expect(&[Tap(B, None)]);
    r.event(0, Move, (356, 260), stick, 82);
    assert_eq!(r.input.stick(), (0.5, 0.));
    r.event(0, End, A, stick, 100);
    assert_eq!(r.input.stick(), (0., 0.));
    r.expect(&[]);
}

#[test]
fn chord_is_latched_across_release_order_and_repeated_taps() {
    let mut r = Replay::default();
    for code in 0..=2 {
        let key = Modifier(code);
        r.event(1, Start, A, key, 0);
        assert!(r.input.held(code));
        r.event(2, Start, B, Field, 20);
        r.event(2, End, B, Field, 30);
        r.event(3, Start, B, Field, 50);
        r.event(1, End, A, key, 55);
        assert!(!r.input.held(code));
        r.event(3, End, B, Field, 60);
        r.expect(&[Tap(B, Some(code)), Tap(B, Some(code))]);
        r.event(1, Start, A, key, 100);
        r.event(1, End, A, key, 130);
        r.expect(&[Action::Button(code, false)]);
    }
}

#[test]
fn held_group_is_dispatched_once() {
    let mut r = Replay::default();
    r.event(1, Start, A, Zone::Button(3), 10);
    r.frame(600);
    r.event(1, End, A, Zone::Button(3), 601);
    r.expect(&[Action::Button(3, true)]);
}

#[test]
fn two_finger_tap_waits_for_both_and_excludes_cancel() {
    for (last, elapsed, tap) in [(End, 280, true), (End, 281, false), (Cancel, 200, false)] {
        let mut r = Replay::default();
        r.event(0, Start, A, Field, 10);
        r.event(1, Start, B, Field, 20);
        r.event(1, End, B, Field, 30);
        r.expect(&[]);
        r.event(0, last, A, Field, elapsed + 10);
        if tap {
            r.expect(&[Right(A)]);
        } else if last == Cancel {
            r.expect(&[Abort]);
        } else {
            r.expect(&[]);
        }
    }
}

#[test]
fn second_contact_aborts_marquee_and_remaining_finger_cannot_attack() {
    let mut r = Replay::default();
    r.event(8, Start, A, Field, 10);
    r.event(8, Move, B, Field, 30);
    r.event(9, Start, A, Field, 50);
    r.expect(&[DragStart(A), Drag(B), Abort]);
    r.event(8, End, B, Field, 70);
    r.event(9, Move, B, Field, 80);
    r.event(9, End, B, Field, 120);
    r.expect(&[]);
}

#[test]
fn marquee_and_aim_yield_to_pinch_in_either_release_order() {
    for zone in [Field, Aim] {
        for first_up in [0, 1] {
            let mut r = Replay::default();
            r.event(0, Start, A, zone, 0);
            r.event(0, Move, B, zone, 10);
            r.event(1, Start, A, zone, 20);
            if zone == Field {
                r.expect(&[DragStart(A), Drag(B), Abort]);
            } else {
                r.expect(&[Preview(A), Preview(B), Abort]);
            }

            // The first finger anchors the pinch at its current position.
            let spread = (200, 260);
            r.event(1, Move, spread, zone, 30);
            r.frame(32);
            r.expect(&[Pan((400, 260), (350, 260)), Zoom((350, 260), 1.5)]);

            let up = if first_up == 0 { B } else { spread };
            r.event(first_up, End, up, zone, 40);
            r.event(1 - first_up, Move, A, zone, 50);
            r.event(1 - first_up, End, A, zone, 60);
            r.frame(600);
            r.expect(&[]);
            r.event(0, Start, A, Field, 610);
            r.event(0, End, A, Field, 620);
            r.expect(&[Tap(A, None)]);
        }
    }
}

#[test]
fn replacing_a_target_drops_its_press_but_not_a_camera_pair() {
    let mut r = Replay::default();
    r.event(1, Start, A, Aim, 0);
    assert!(r.input.active());
    r.input.cancel_field_press();
    assert!(!r.input.active());
    r.event(1, End, A, Aim, 20);
    r.expect(&[Preview(A)]);
    r.event(2, Start, A, Field, 30);
    r.event(3, Start, B, Field, 40);
    r.input.cancel_field_press();
    assert!(r.input.active());
    r.event(2, End, A, Field, 50);
    r.event(3, End, B, Field, 60);
    assert!(!r.input.active());
    r.expect(&[]);
}

#[test]
fn replacing_a_radar_order_invalidates_a_tap_but_keeps_radar_panning() {
    let mut r = Replay::default();
    r.event(1, Start, A, RadarAction, 0);
    r.input.cancel_field_press();
    r.event(1, End, A, RadarAction, 20);
    r.expect(&[]);
    r.event(2, Start, A, RadarAction, 25);
    r.frame(600);
    r.input.cancel_field_press();
    r.event(2, Move, B, RadarAction, 620);
    r.expect(&[Radar(A), Radar(B)]);
}

#[test]
fn simultaneous_swipe_is_a_single_pan_without_intermediate_zoom() {
    for order in [[0, 1], [1, 0]] {
        let mut r = Replay::default();
        r.event(0, Start, A, Field, 0);
        r.event(1, Start, B, Field, 7);
        for id in order {
            r.event(id, Move, (350 + id as i32 * 200, 280), Field, 15);
        }
        r.frame(16);
        r.frame(32);
        r.expect(&[Pan((400, 260), (450, 280))]);
    }
}

#[test]
fn symmetric_and_fixed_anchor_pinches_both_zoom() {
    let mut r = Replay::default();
    r.event(0, Start, A, Field, 0);
    r.event(1, Start, B, Field, 7);
    r.event(0, Move, (275, 260), Field, 10);
    r.event(1, Move, (525, 260), Field, 11);
    r.frame(16);
    r.expect(&[Zoom((400, 260), 1.25)]);
    r.event(1, Move, (575, 260), Field, 20);
    r.event(1, End, (575, 260), Field, 21);
    r.event(0, End, (275, 260), Field, 22);
    r.expect(&[Pan((400, 260), (425, 260)), Zoom((425, 260), 1.2)]);
}

#[test]
fn near_coincident_fingers_zoom_without_requiring_a_pan_or_dividing_by_zero() {
    let mut r = Replay::default();
    r.event(0, Start, A, Field, 0);
    r.event(1, Start, A, Field, 1);
    r.event(0, Move, (288, 260), Field, 5);
    r.event(1, Move, (312, 260), Field, 7);
    r.frame(16);
    r.expect(&[Zoom(A, 1.2)]);
    r.event(0, Move, A, Field, 24);
    r.event(1, Move, A, Field, 25);
    r.frame(32);
    r.expect(&[Zoom(A, 20. / 24.)]);
    r.event(0, Move, (285, 260), Field, 40);
    r.event(1, Move, (315, 260), Field, 45);
    r.frame(48);
    r.expect(&[Zoom(A, 1.5)]);
}

#[test]
fn sidebar_swipe_keeps_remainder_and_prevents_build() {
    let mut r = Replay::default();
    r.event(1, Start, A, Zone::Scroll, 0);
    r.event(1, Move, (305, 200), Zone::Scroll, 20);
    r.event(1, Move, (305, 148), Zone::Scroll, 40);
    r.event(1, End, (305, 148), Zone::Scroll, 60);
    r.expect(&[Action::Scroll(-1.), Action::Scroll(-1.)]);
    r.event(1, Start, A, Zone::Scroll, 200);
    r.frame(700);
    r.frame(710);
    r.event(1, End, A, Zone::Scroll, 760);
    r.expect(&[Right(A)]);
}

#[test]
fn menus_accept_slider_drags_and_vertical_swipes() {
    let mut r = Replay::default();
    r.event(0, Start, A, Ui, 0);
    r.event(0, Move, B, Ui, 30);
    r.event(0, End, B, Ui, 40);
    r.expect(&[DragStart(A), Drag(B), DragEnd(B)]);
    r.event(0, Start, A, Ui, 100);
    r.event(0, End, (300, 370), Ui, 200);
    r.expect(&[Action::Scroll(1.)]);
}

#[test]
fn aim_preview_can_be_discarded_by_dragging_away() {
    let mut r = Replay::default();
    r.event(0, Start, A, Aim, 0);
    r.event(0, Move, B, Aim, 100);
    r.event(0, End, B, Aim, 120);
    r.expect(&[Preview(A), Preview(B), AimEnd(B)]);
    r.event(0, Start, A, Aim, 180);
    r.event(0, End, B, Ignore, 230);
    r.expect(&[Preview(A), Abort]);
}

#[test]
fn radar_drag_never_dispatches_an_armed_order() {
    let mut r = Replay::default();
    r.event(1, Start, A, Zone::Radar, 0);
    r.event(1, Move, B, RadarAction, 30);
    r.event(1, End, B, RadarAction, 40);
    r.expect(&[Action::Radar(A), Action::Radar(B)]);
    r.event(1, Start, A, RadarAction, 60);
    r.event(1, End, A, RadarAction, 70);
    r.expect(&[Tap(A, None)]);
    r.event(1, Start, A, RadarAction, 80);
    r.event(1, End, B, RadarAction, 100);
    r.expect(&[Action::Radar(B)]);
}

#[test]
fn cancel_chord_over_a_placement_cannot_confirm_it() {
    let mut r = Replay::default();
    r.event(1, Start, A, Modifier(2), 0);
    r.event(2, Start, B, Aim, 10);
    r.event(1, End, A, Modifier(2), 20);
    r.event(2, End, B, Aim, 30);
    r.expect(&[Tap(B, Some(2))]);
}

#[test]
fn stick_and_battle_contact_cancel_independently() {
    let stick = Zone::Stick(A, 100);
    let mut r = Replay::default();
    r.event(0, Start, A, stick, 0);
    r.event(0, Move, B, stick, 5);
    r.event(1, Start, B, Field, 10);
    r.event(1, Move, A, Field, 20);
    r.event(0, Cancel, (0, 0), Ignore, 30);
    assert_eq!(r.input.stick(), (0., 0.));
    r.event(1, End, A, Field, 40);
    r.expect(&[DragStart(B), Drag(A), DragEnd(A)]);

    r.event(0, Start, A, stick, 100);
    r.event(0, Move, B, stick, 105);
    r.event(1, Start, B, Field, 110);
    r.event(1, Move, A, Field, 120);
    r.event(1, Cancel, (0, 0), Ignore, 130);
    r.expect(&[DragStart(B), Drag(A), Abort]);
    assert_eq!(r.input.stick(), (1., 0.));
    r.event(0, Move, (356, 260), stick, 140);
    assert_eq!(r.input.stick(), (0.5, 0.));
}

#[test]
fn cancelled_target_keeps_the_held_modifier_for_the_next_tap() {
    let mut r = Replay::default();
    r.event(1, Start, A, Modifier(1), 0);
    r.event(2, Start, B, Field, 10);
    r.event(2, Cancel, (0, 0), Ignore, 20);
    r.expect(&[Abort]);
    assert!(r.input.held(1));
    r.event(3, Start, B, Field, 30);
    r.event(3, End, B, Field, 40);
    r.event(1, End, A, Modifier(1), 50);
    r.expect(&[Tap(B, Some(1))]);
}

#[test]
fn cancelled_modifier_withdraws_its_order_but_not_a_camera_gesture() {
    let mut r = Replay::default();
    r.event(1, Start, A, Modifier(1), 0);
    r.event(2, Start, B, Field, 10);
    r.event(1, Cancel, (0, 0), Ignore, 20);
    r.event(2, End, B, Field, 30);
    r.expect(&[Abort]);

    r.event(1, Start, A, Modifier(1), 100);
    r.event(2, Start, A, Field, 110);
    r.event(3, Start, B, Field, 120);
    r.event(1, Cancel, (0, 0), Ignore, 130);
    r.expect(&[Abort]);
    assert!(!r.input.held(1));
    r.event(2, Move, (350, 280), Field, 140);
    r.event(3, Move, (550, 280), Field, 141);
    r.frame(150);
    r.expect(&[Pan((400, 260), (450, 280))]);
}

#[test]
fn cancelling_half_a_pair_retains_the_survivor_until_it_lifts() {
    for lost in [0, 1] {
        let mut r = Replay::default();
        r.event(0, Start, A, Field, 0);
        r.event(1, Start, B, Field, 5);
        r.event(lost, Move, (400, 400), Field, 10);
        r.event(lost, Cancel, (0, 0), Ignore, 12);
        r.frame(16);
        r.expect(&[Abort]);
        // Putting the lost finger back down must not become an order.
        r.event(2, Start, B, Field, 30);
        r.event(2, End, B, Field, 40);
        r.event(1 - lost, Move, (400, 300), Field, 50);
        r.event(1 - lost, End, (400, 300), Field, 60);
        r.frame(70);
        r.expect(&[]);
        r.event(2, Start, B, Field, 80);
        r.event(2, End, B, Field, 90);
        r.expect(&[Tap(B, None)]);
    }
}

#[test]
fn system_interruption_in_any_order_leaves_nothing_held() {
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let mut r = Replay::default();
        r.event(0, Start, B, Zone::Stick(A, 100), 0);
        r.event(1, Start, A, Modifier(1), 5);
        r.event(2, Start, B, Field, 10);
        for id in order {
            r.event(id, Cancel, (0, 0), Ignore, 20);
        }
        assert!(r.actions.iter().all(|a| *a == Abort));
        r.actions.clear();
        assert_eq!(r.input.stick(), (0., 0.));
        assert!(!r.input.held(1));
        for id in order {
            r.event(id, End, B, Field, 600);
        }
        r.frame(700);
        r.expect(&[]);
        r.event(3, Start, B, Field, 800);
        r.event(3, End, B, Field, 810);
        r.expect(&[Tap(B, None)]);
    }
}

#[test]
fn aim_withdrawn_under_the_finger_cannot_become_a_click() {
    let mut r = Replay::default();
    r.event(0, Start, A, Aim, 0);
    r.event(0, End, A, Field, 100);
    r.expect(&[Preview(A), Abort]);
}

#[test]
fn targeting_started_under_a_pending_tap_or_marquee_requires_a_fresh_press() {
    let mut r = Replay::default();
    r.event(0, Start, A, Field, 0);
    r.event(0, End, A, Aim, 10);
    r.expect(&[]);
    r.event(0, Start, A, Field, 20);
    r.event(0, Move, B, Field, 30);
    r.event(0, End, B, Aim, 40);
    r.expect(&[DragStart(A), Drag(B), Abort]);
    r.event(0, Start, B, Aim, 50);
    r.event(0, End, B, Aim, 60);
    r.expect(&[Preview(B), AimEnd(B)]);
}

#[test]
fn third_finger_suppresses_pair_tap_without_stealing_a_contact() {
    let mut r = Replay::default();
    r.event(0, Start, A, Field, 0);
    r.event(1, Start, B, Field, 10);
    r.event(2, Start, (400, 260), Field, 20);
    r.event(1, End, B, Field, 30);
    r.event(0, End, A, Field, 40);
    r.event(2, End, (400, 260), Field, 50);
    r.expect(&[]);
    r.event(1, Start, A, Field, 60);
    r.event(1, End, A, Field, 70);
    r.expect(&[Tap(A, None)]);
}

#[test]
fn sidebar_reflow_cancels_pending_card_without_losing_field_input() {
    let mut r = Replay::default();
    for zone in [Zone::Scroll, RadarAction, Field] {
        r.event(1, Start, (60, 60), zone, 0);
        r.input.cancel_sidebar();
        r.event(1, End, (60, 60), zone, 30);
    }
    r.expect(&[Tap((60, 60), None)]);
}

#[test]
fn held_cancel_emits_one_secondary_press_per_card_in_either_release_order() {
    let mut r = Replay::default();
    let key = Modifier(CANCEL);
    r.event(1, Start, A, key, 0);
    r.event(2, Start, B, Zone::Scroll, 10);
    r.event(2, End, B, Zone::Scroll, 20);
    r.expect(&[Right(B)]);
    r.event(3, Start, B, Zone::Scroll, 30);
    r.frame(600);
    r.expect(&[]);
    r.event(1, End, A, key, 610);
    r.event(3, End, B, Zone::Scroll, 620);
    r.expect(&[Right(B)]);
}

#[test]
fn cancel_chord_cannot_activate_a_card_after_a_scroll_or_interruption() {
    let key = Modifier(CANCEL);
    let mut r = Replay::default();
    r.event(1, Start, A, key, 0);
    r.event(2, Start, B, Zone::Scroll, 1);
    r.event(2, Move, (500, 180), Zone::Scroll, 2);
    r.event(2, End, (500, 180), Zone::Scroll, 3);
    r.expect(&[Action::Scroll(-1.)]);
    r.event(3, Start, B, Zone::Scroll, 5);
    r.input.cancel_sidebar();
    r.event(3, End, B, Zone::Scroll, 10);
    r.event(4, Start, B, Zone::Scroll, 15);
    r.event(1, Cancel, A, key, 16);
    r.event(4, End, B, Zone::Scroll, 19);
    r.expect(&[Abort]);
}

#[test]
fn cancelling_an_existing_preview_or_card_contact_eats_the_old_release() {
    let key = Modifier(CANCEL);
    for target in [Aim, Zone::Scroll] {
        for cancel_first in [true, false] {
            let mut r = Replay::default();
            r.event(1, Start, A, target, 0);
            if target == Aim {
                r.event(1, Move, B, target, 5);
                r.expect(&[Preview(A), Preview(B)]);
            }
            r.event(2, Start, B, key, 10);
            r.expect(&[Abort]);
            assert!(r.input.held(CANCEL));
            if cancel_first {
                r.event(2, End, B, key, 20);
                r.event(1, End, A, target, 30);
            } else {
                r.event(1, End, A, target, 20);
                r.event(2, End, B, key, 30);
            }
            r.expect(&[Button(CANCEL, false)]);
        }
    }
}

#[test]
fn reflow_drops_only_a_moved_or_hidden_stick() {
    for region in [None, Some((B, 90)), Some((A, 70))] {
        let mut r = Replay::default();
        r.event(1, Start, (360, 260), Zone::Stick(A, 90), 0);
        r.event(2, Start, B, Field, 1);
        r.input.retain_stick(Some((A, 90)));
        assert!(r.input.stick().0 > 0.);
        r.input.retain_stick(region);
        r.event(1, Move, (374, 260), Field, 12);
        assert_eq!(r.input.stick(), (0., 0.));
        r.event(2, End, B, Field, 30);
        r.expect(&[Tap(B, None)]);
    }
}

#[test]
fn stick_handle_takes_immediate_exclusive_capture_until_lift_or_cancel() {
    for phase in [End, Cancel] {
        let mut r = Replay::default();
        r.event(1, Start, (375, 260), Zone::Stick(A, 100), 0);
        r.event(2, Start, A, Zone::StickHandle, 10);
        assert_eq!(r.input.stick(), (0., 0.));
        r.expect(&[StickDrag(A, Start)]);
        r.event(2, Move, (301, 260), Field, 11);
        r.event(3, Start, B, Zone::Scroll, 12);
        r.event(4, Start, A, Zone::Stick(A, 100), 13);
        r.event(4, Move, B, Field, 16);
        r.frame(800);
        assert_eq!(r.input.stick(), (0., 0.));
        r.event(2, phase, B, Zone::Button(8), 825);
        r.event(3, End, B, Zone::Scroll, 830);
        r.event(2, End, B, Zone::Button(8), 840);
        r.expect(&[StickDrag((301, 260), Move), StickDrag(B, phase)]);
        r.event(2, Start, A, Field, 900);
        r.event(2, End, A, Field, 940);
        r.expect(&[Tap(A, None)]);
    }
}

#[test]
fn production_pinch_steps_once_and_captures_both_fingers_even_outside() {
    let grid = Zone::Production;
    for (end_x, enlarge) in [(560, true), (440, false)] {
        let mut r = Replay::default();
        r.event(1, Start, A, grid, 0);
        r.event(2, Start, B, grid, 10);
        r.event(2, Move, (end_x, B.1), Field, 20);
        r.frame(30);
        r.expect(&[ResizeCards { enlarge }]);
        r.event(1, Move, (10, A.1), Field, 40);
        r.frame(600);
        r.event(2, End, B, grid, 610);
        r.event(1, End, A, grid, 620);
        r.expect(&[]);
        r.event(3, Start, A, grid, 650);
        r.event(3, End, A, grid, 680);
        r.expect(&[Tap(A, None)]);
    }
}

#[test]
fn production_pair_ignores_two_finger_scroll_taps_and_cancelled_pinches() {
    let grid = Zone::Production;
    let mut r = Replay::default();
    for y in [260, 160] {
        r.event(1, Start, A, grid, 0);
        r.event(2, Start, B, grid, 5);
        r.event(1, Move, (A.0, y), grid, 10);
        r.event(2, Move, (B.0, y), grid, 10);
        r.frame(30);
        r.event(1, End, (A.0, y), grid, 40);
        r.event(2, End, (B.0, y), grid, 41);
        r.expect(&[]);
    }
    r.event(1, Start, A, grid, 0);
    r.event(2, Start, B, grid, 5);
    r.event(2, Move, A, grid, 10);
    r.event(1, Cancel, A, grid, 11);
    r.event(2, End, A, grid, 12);
    r.expect(&[Abort]);
    r.event(1, Start, A, grid, 15);
    r.event(2, Start, B, grid, 16);
    r.event(2, Move, A, grid, 17);
    r.input.cancel_sidebar();
    r.frame(60);
    r.event(2, End, A, grid, 80);
    r.event(1, End, A, grid, 90);
    r.expect(&[]);
}

#[test]
fn production_drag_tracks_every_pixel_from_touch_down_through_release() {
    let mut r = Replay::default();
    let grid = Zone::Production;
    r.event(1, Start, A, grid, 0);
    r.event(1, Move, (300, 246), grid, 10);
    r.expect(&[]);
    r.event(1, Move, (300, 245), grid, 15);
    r.event(1, Move, (300, 244), grid, 18);
    r.event(1, Move, (301, 244), grid, 20);
    r.frame(600);
    r.expect(&[ScrollCards(15), ScrollCards(1)]);
    r.event(1, Move, (302, 253), Field, 605);
    r.event(1, End, (302, 252), Field, 620);
    r.frame(640);
    r.expect(&[ScrollCards(-9), ScrollCards(1)]);
    r.event(2, Start, A, grid, 660);
    r.event(2, End, (301, 250), grid, 670);
    r.expect(&[Tap(A, None)]);
}

#[test]
fn production_drag_yields_to_pinch_without_replaying_scroll_or_tap() {
    let mut r = Replay::default();
    let grid = Zone::Production;
    r.event(1, Start, A, grid, 0);
    r.event(1, Move, (300, 229), grid, 10);
    r.event(2, Start, (500, 229), grid, 20);
    r.event(1, Move, (300, 225), grid, 25);
    r.event(2, Move, (435, 229), grid, 30);
    r.frame(40);
    r.event(2, End, (435, 229), grid, 50);
    r.event(1, End, A, grid, 60);
    r.expect(&[ScrollCards(31), ResizeCards { enlarge: false }]);
}

#[test]
fn production_card_retains_scroll_long_press_and_cancel() {
    let grid = Zone::Production;
    let mut r = Replay::default();
    r.event(1, Start, A, grid, 1);
    r.event(1, End, (A.0, A.1 - 60), grid, 2);
    r.event(2, Start, B, grid, 3);
    r.frame(550);
    r.event(2, End, B, grid, 560);
    r.event(3, Start, A, Modifier(CANCEL), 580);
    r.event(4, Start, B, grid, 590);
    r.event(4, End, B, grid, 600);
    r.event(3, End, A, Modifier(CANCEL), 610);
    r.expect(&[ScrollCards(60), Right(B), Right(B)]);
}
