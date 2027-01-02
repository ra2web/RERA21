//! Shared pointer lock eligibility and relative motion for macOS, iOS, and the browser.
use crate::present::fit_for;

type Point = (f64, f64);

/// A browser press provides its own position before the next paint.
#[cfg(target_arch = "wasm32")]
pub(crate) fn available(running: bool, has_cursor: bool) -> bool {
    tactum::pointer_lock_available(running, has_cursor)
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn eligible(running: bool, painted: bool, has_position: bool) -> bool {
    tactum::pointer_lock_eligible(running, painted, has_position)
}

/// NSEvent / browser / GCMouse deltas are in points, but the renderer and input
/// share a physical (possibly letterboxed) viewport. Discard overshoot so
/// reversing at a map edge moves the cursor immediately, even after a long push.
pub(crate) fn advance(
    size: (u32, u32),
    canvas: (u32, u32),
    scale: f64,
    at: Point,
    delta: Point,
) -> Option<Point> {
    let (x, y, width, height) = fit_for(size.0, size.1, canvas)?;
    tactum::clamp_advance(
        tactum::ViewportRect {
            x,
            y,
            width,
            height,
        },
        canvas,
        scale,
        at,
        delta,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::present::logical;

    #[test]
    fn eligible_is_the_conjunction_of_its_gates() {
        assert!(!eligible(false, true, true));
        assert!(!eligible(true, false, true));
        assert!(!eligible(true, true, false));
        assert!(eligible(true, true, true));
    }

    #[test]
    fn fast_push_hits_every_edge_and_corner_on_different_surfaces() {
        for (w, h, scale) in [
            (1280, 960, 1.),
            (2560, 1920, 2.),
            (800, 600, 1.),
            (3200, 1800, 2.),
            (1024, 1440, 2.),
        ] {
            let at = (f64::from(w) / 2., f64::from(h) / 2.);
            for dx in [-1, 0, 1] {
                for dy in [-1, 0, 1] {
                    let delta = (f64::from(dx) * 5000., f64::from(dy) * 5000.);
                    let (x, y) = advance((w, h), (1280, 960), scale, at, delta).unwrap();
                    let (lx, ly) = logical(w, h, x, y).unwrap();
                    assert_eq!(lx, [0, 640, 1279][(dx + 1) as usize]);
                    assert_eq!(ly, [0, 480, 959][(dy + 1) as usize]);
                }
            }
        }
    }

    #[test]
    fn retina_motion_keeps_fractional_points_and_discards_overshoot() {
        let mov = |at, delta| advance((2560, 1920), (1280, 960), 2., at, delta).unwrap();
        let near = mov((0., 0.), (0.25, 0.75));
        assert_eq!(near, (0.5, 1.5));
        let pushed = mov(near, (9000., 9000.));
        assert_eq!(pushed, (2559., 1919.));
        assert_eq!(mov(pushed, (-10., -12.)), (2539., 1895.));
    }

    #[test]
    fn confinement_reaches_the_right_edge_of_a_wide_battlefield() {
        let logical_size = (1707, 960);
        let (x, y) = advance((1920, 1080), logical_size, 2., (0., 0.), (9000., 9000.)).unwrap();
        assert_eq!(
            crate::present::logical_for(1920, 1080, x, y, logical_size),
            Some((1706, 959))
        );
    }

    #[test]
    fn fractional_viewport_reverses_immediately_after_edge_clamp() {
        // Pillarboxed 16:9 around 4:3 content → half-pixel inset makes max fractional.
        let size = (1600, 900);
        let canvas = (1280, 960);
        let scale = 1.25;
        let (ox, oy, w, h) = fit_for(size.0, size.1, canvas).unwrap();
        let max_x = f64::from(ox) + f64::from(w) * (1.0 - 0.5 / f64::from(canvas.0));
        let max_y = f64::from(oy) + f64::from(h) * (1.0 - 0.5 / f64::from(canvas.1));
        assert_ne!(max_x, max_x.trunc());
        assert_ne!(max_y, max_y.trunc());

        let pushed = advance(size, canvas, scale, (800., 450.), (9000., 9000.)).unwrap();
        assert_eq!(pushed, (max_x, max_y));
        // A reverse smaller than the discarded overshoot must still leave the edge.
        let back = advance(size, canvas, scale, pushed, (-0.4, -0.4)).unwrap();
        assert_eq!(back, (max_x - 0.5, max_y - 0.5));
    }

    #[test]
    fn invalid_inputs_are_ignored() {
        let p = (10., 10.);
        assert_eq!(advance((0, 600), (1280, 960), 2., p, p), None);
        assert_eq!(
            advance((800, 600), (1280, 960), 2., p, (f64::NAN, 0.)),
            None
        );
        assert_eq!(advance((800, 600), (1280, 960), 0., p, p), None);
    }
}
