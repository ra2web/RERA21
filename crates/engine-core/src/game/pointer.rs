//! Mouse capture and viewport scrolling use canvas pixels. Neither advances simulation time.
use super::BATTLE_H;
#[cfg(test)]
use super::BATTLE_W;
use crate::present::CONTENT_WIDTH;
use rera21_assets::ini::Ini;

type Point = (i32, i32);

pub(super) enum Capture {
    #[cfg(not(target_arch = "wasm32"))]
    Lan(super::lan_panel::Hit),
    Field,
    Waypoint(usize),
    Hud(crate::hud::PressedControl),
    /// Press on the small map that gives an order when it is released there.
    Radar,
    /// Losing the armed power during the press must not turn it into a unit order.
    RadarPower(String),
    Bar(Point),
    Right(RightDrag),
}

const WIDTH: i32 = CONTENT_WIDTH as i32;

// Leave a comfortable target on iPadOS pointers and scaled macOS windows.
const EDGE_WIDTH: i32 = if cfg!(target_os = "ios") {
    14
} else if cfg!(target_os = "macos") {
    6
} else {
    1
};

/// The corners start further in along the edges, so a push close to a
/// corner moves diagonally. The sidebar seam is not a window edge.
#[cfg(test)]
fn edge(p: Point) -> Option<Point> {
    edge_at(p, WIDTH)
}
fn edge_at((x, y): Point, width: i32) -> Option<Point> {
    if !(0..width).contains(&x) || !(0..BATTLE_H).contains(&y) {
        return None;
    }
    if (EDGE_WIDTH..width - EDGE_WIDTH).contains(&x)
        && (EDGE_WIDTH..BATTLE_H - EDGE_WIDTH).contains(&y)
    {
        return None;
    }
    fn zone(at: i32, length: i32, percent: i32) -> i32 {
        if 100 * at < length * percent {
            -1
        } else if 100 * at > length * (100 - percent) {
            1
        } else {
            0
        }
    }
    Some((zone(x, width, 16), zone(y, BATTLE_H, 21)))
}

pub(super) struct Scroll {
    pub(super) width: i32,
    rate: usize,
    automatic: bool,
    distances: [i32; 9],
    direction: Point,
    coast: usize,
    elapsed_ms: f64,
}

impl Scroll {
    pub(super) fn edge(&self, p: Point) -> Option<Point> {
        edge_at(p, self.width)
    }
    pub(super) fn new(options: Option<&Ini>, rules: Option<&Ini>) -> Self {
        let option = |key| {
            options
                .and_then(|ini| ini.get("Options", key))
                .map(str::trim)
        };
        let rate = option("ScrollRate")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(3)
            .min(6);
        let automatic = option("AutoScroll").is_none_or(|s| {
            !(s == "0" || s.eq_ignore_ascii_case("no") || s.eq_ignore_ascii_case("false"))
        });
        let multiplier = rules
            .and_then(|ini| ini.get("AudioVisual", "ScrollMultiplier"))
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|m| m.is_finite() && *m >= 0.0)
            .unwrap_or(0.07);
        let distances = [16, 32, 64, 128, 192, 256, 320, 384, 448]
            .map(|raw| (f64::from(raw) * multiplier) as i32);
        Self {
            width: WIDTH,
            rate,
            automatic,
            distances,
            direction: (0, 0),
            coast: 0,
            elapsed_ms: 0.0,
        }
    }

    pub(super) fn set_rate(&mut self, rate: usize) {
        self.rate = rate.min(6);
        self.stop();
    }

    pub(super) fn stop(&mut self) {
        self.direction = (0, 0);
        self.coast = 0;
        self.elapsed_ms = 0.0;
    }

    /// Distance changes at most once per camera visit, after that visit's
    /// displacement. A blocked edge has no run-up and cannot store a jump.
    pub(super) fn step(
        &mut self,
        pos: Point,
        dt_ms: f64,
        can_move: impl FnOnce(Point) -> bool,
    ) -> Point {
        let active = self.edge(pos);
        if let Some(dir) = active {
            self.direction = dir;
        } else if self.coast == 0 {
            return (0, 0);
        }
        let dir = self.direction;
        let allowed = can_move(dir);
        if !self.automatic || (!allowed && active.is_some()) {
            self.stop();
            return (0, 0);
        }
        let step = self.distances[self.coast];
        self.elapsed_ms += dt_ms;
        if self.elapsed_ms >= 16.0 {
            self.elapsed_ms %= 16.0;
            self.coast = if active.is_some() {
                (self.coast + 1).min(7 - self.rate)
            } else {
                self.coast.saturating_sub(1)
            };
        }
        if allowed {
            (dir.0 * step, dir.1 * step)
        } else {
            (0, 0)
        }
    }
}

pub(super) struct RightDrag {
    anchor: Point,
    pub(super) engaged: bool,
}

impl RightDrag {
    pub(super) fn new(anchor: Point) -> Self {
        Self {
            anchor,
            engaged: false,
        }
    }

    /// The press stays fixed. A stationary pointer held away from it keeps
    /// scrolling until release. Returning to the anchor does not restore click.
    pub(super) fn step(&mut self, pos: Point, scroll: &Scroll) -> Point {
        let (x, y) = self.anchor;
        if !self.engaged && x.abs_diff(pos.0) <= 4 && y.abs_diff(pos.1) <= 4 {
            return (0, 0);
        }
        self.engaged = true;
        let delta = |from: i32, to: i32, limit: i32| {
            let distance = to - from;
            let scaled = if from < 10 && distance <= 0 {
                distance.min(-5) * 4
            } else if from > limit - 10 && distance >= 0 {
                distance.max(5) * 4
            } else {
                distance
            };
            let divisor = scroll.rate as i32 + 1;
            // Truncating both the reciprocal and the product puts exact
            // non-binary multiples one pixel short, equally in both directions.
            if matches!(divisor, 3 | 5 | 6 | 7) && scaled % divisor == 0 {
                scaled / divisor - scaled.signum()
            } else {
                scaled / divisor
            }
        };
        (delta(x, pos.0, WIDTH - 1), delta(y, pos.1, BATTLE_H))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_perimeter_excludes_field_seam_and_interior_rows() {
        assert_eq!(edge((BATTLE_W - 1, 520)), None);
        assert_eq!(edge((WIDTH - EDGE_WIDTH - 1, 520)), None);
        assert_eq!(edge((WIDTH - EDGE_WIDTH, 520)), Some((1, 0)));
        assert_eq!(edge((EDGE_WIDTH - 1, 540)), Some((-1, 0)));
        assert_eq!(edge((EDGE_WIDTH, 540)), None);
        assert_eq!(edge((600, EDGE_WIDTH - 1)), Some((0, -1)));
        assert_eq!(edge((600, EDGE_WIDTH)), None);
        assert_eq!(edge((WIDTH - 1, 520)), Some((1, 0)));
        assert_eq!(edge((WIDTH - 1, 200)), Some((1, -1)));
        assert_eq!(edge((WIDTH - 1, 202)), Some((1, 0)));
        assert_eq!(edge((WIDTH - 1, BATTLE_H - 1)), Some((1, 1)));
        assert_eq!(edge((40, BATTLE_H - EDGE_WIDTH - 1)), None);
        assert_eq!(edge((40, BATTLE_H - EDGE_WIDTH)), Some((-1, 1)));
        assert_eq!(edge((40, BATTLE_H - 1)), Some((-1, 1)));
        assert_eq!(edge((0, 320)), Some((-1, 0)));
        assert_eq!(edge((-1, -1)), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn scaled_window_scrolls_near_the_edge_but_not_past_the_inset() {
        let step = |p| Scroll::new(None, None).step(p, 16.0, |_| true);
        assert_eq!(step((3, 480)), (-1, 0));
        assert_eq!(step((WIDTH - 4, 3)), (1, -1));
        assert_eq!(step((6, 480)), (0, 0));
        assert_eq!(step((-1, 480)), (0, 0));
    }

    #[test]
    fn edge_rate_and_coast_are_independent_of_match_speed() {
        let mut scroll = Scroll::new(None, None);
        for expected in [1, 2, 4, 8, 13, 13] {
            assert_eq!(scroll.step((WIDTH - 1, 470), 32.0, |_| true), (expected, 0));
        }
        for expected in [13, 8, 4, 2, 0] {
            assert_eq!(scroll.step((735, 470), 32.0, |_| true), (expected, 0));
        }
        scroll.step((WIDTH - 1, 470), 16.0, |_| true);
        assert_eq!(scroll.step((WIDTH - 1, 470), 16.0, |_| false), (0, 0));
        assert_eq!(scroll.step((735, 470), 16.0, |_| true), (0, 0));
    }

    #[test]
    fn settings_control_speed_and_automatic_scrolling() {
        let ini =
            Ini::parse(b"[Options]\nScrollRate=6\n[AudioVisual]\nScrollMultiplier=.125\n").unwrap();
        let mut scroll = Scroll::new(Some(&ini), Some(&ini));
        for expected in [2, 4, 4] {
            assert_eq!(scroll.step((0, 460), 17.0, |_| true), (-expected, 0));
        }
        let ini = Ini::parse(b"[Options]\nAutoScroll=no\n").unwrap();
        assert_eq!(
            Scroll::new(Some(&ini), None).step((0, 0), 18.0, |_| true),
            (0, 0)
        );
    }

    #[test]
    fn right_button_drag_uses_anchor_and_does_not_turn_back_into_cancel() {
        let scroll = Scroll::new(None, None);
        let mut pan = RightDrag::new((420, 360));
        assert_eq!(pan.step((424, 364), &scroll), (0, 0));
        assert!(!pan.engaged);
        for _ in 0..3 {
            assert_eq!(pan.step((469, 360), &scroll), (12, 0));
        }
        assert_eq!(pan.step((371, 360), &scroll), (-12, 0));
        assert_eq!(pan.step((420, 360), &scroll), (0, 0));
        assert!(pan.engaged);
    }
}
