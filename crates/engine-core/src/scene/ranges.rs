//! A placement ring is anchored to the pending foundation. Once a defense is
//! placed, sample its real weapon and foundation instead of the build card.
use super::*;
use rera21_match::battle::RadialIndicator;
use web_time::Instant;

#[derive(Default)]
pub(crate) struct RangeClock {
    start: Option<Instant>,
    phase: u8,
}

pub(crate) struct Frame<'a> {
    clock: &'a mut RangeClock,
    elapsed: u32,
    preview: bool,
}

impl RangeClock {
    pub(crate) fn frame(&mut self, now: Instant, preview: bool) -> Frame<'_> {
        let elapsed = now.saturating_duration_since(*self.start.get_or_insert(now));
        Frame {
            clock: self,
            elapsed: elapsed.as_millis() as u32,
            preview,
        }
    }

    fn pulse(&mut self) -> u32 {
        self.phase = (self.phase + 1) % 20;
        100 - 10 * u32::from(self.phase.abs_diff(10))
    }
}

fn tint(rgb: [u8; 3], weight: u32) -> [u8; 3] {
    rgb.map(|v| ((u32::from(v) * (256 - weight)) >> 8) as u8)
}

fn radius(cells: i32) -> i32 {
    ((f64::from(cells) + 0.5) * f64::from(HALF_W) * std::f64::consts::SQRT_2) as i32
}

// Sample the top and bottom by columns and close the steeper ends by rows.
// Only visit visible spans, even for a very large map-defined radius.
fn ring(c: &mut Canvas, (x, y): (i32, i32), radius: i32, [r, g, b]: [u8; 3]) {
    let color = [r, g, b, 255];
    for inset in 0..=1 {
        let rx = radius - inset;
        let ry = radius / 2 - inset;
        if rx <= 0
            || ry <= 0
            || x + rx < 0
            || x - rx >= c.field_width()
            || y + ry < 0
            || y - ry >= (c.h as i32)
        {
            continue;
        }
        let edge = |u: i32, a: i32, b: i32| {
            let t = f64::from(u) / f64::from(a);
            (f64::from(b) * (1.0 - t * t).sqrt()).round() as i32
        };
        for px in (x - rx).max(0)..=(x + rx).min(c.field_width() - 1) {
            let dy = edge(px - x, rx, ry);
            put_battlefield(c, px, y - dy, color);
            put_battlefield(c, px, y + dy, color);
        }
        let shoulder = (ry + 1) / 2;
        for py in (y - shoulder).max(0)..=(y + shoulder).min((c.h as i32) - 1) {
            let dx = edge(py - y, ry, rx);
            put_battlefield(c, x - dx, py, color);
            put_battlefield(c, x + dx, py, color);
        }
    }
}

fn sweep(c: &mut Canvas, (x, y): (i32, i32), rx: i32, [r, g, b]: [u8; 3], tick: u32) {
    let ry = rx / 2;
    for (offset, alpha) in [13, 51, 102, 255].into_iter().enumerate() {
        let angle = 0.005 * f64::from(tick.wrapping_add(offset as u32) as i32);
        let (sine, cosine) = angle.sin_cos();
        let mut distance = 1.0 / (cosine / f64::from(rx)).hypot(sine / f64::from(ry));
        let mut first = 0.0_f64;
        // Clip before stepping so the amount of work depends on the viewport.
        for (start, delta, limit) in [(x, cosine, c.field_width()), (y, -sine, (c.h as i32))] {
            if delta == 0.0 {
                if !(0..limit).contains(&start) {
                    distance = -1.0;
                }
            } else {
                let a = f64::from(-start) / delta;
                let b = f64::from(limit - 1 - start) / delta;
                first = first.max(a.min(b));
                distance = distance.min(a.max(b));
            }
        }
        if distance >= first {
            let at = |t: f64| (x + (cosine * t) as i32, y - (sine * t) as i32);
            let (ax, ay) = at(first);
            let (bx, by) = at(distance);
            draw_line(c, ax, ay, bx, by, [r, g, b, alpha]);
        }
    }
}

fn placed(
    c: &mut Canvas,
    center: (i32, i32),
    data: RadialIndicator,
    rgb: [u8; 3],
    tick: u32,
    elapsed: u32,
    selected: bool,
) {
    let rx = radius(data.cells);
    if data.concentric {
        let phase = (elapsed / 2) % 1024;
        if phase < 512 {
            let outer = if phase < 256 {
                tint(rgb.map(|v| 255 - v), 255 - phase).map(|v| 255 - v)
            } else {
                rgb
            };
            ring(c, center, rx, outer);
        }
        let expanding = (i64::from(rx) * i64::from(phase) / 1024) as i32;
        if expanding > 32 {
            ring(c, center, expanding, rgb);
        }
    } else {
        ring(c, center, rx, tint(rgb, 50));
        if selected {
            sweep(c, center, rx, rgb, tick);
        }
    }
}

pub(super) fn draw(
    c: &mut Canvas,
    art: &mut Art,
    scene: &Scene<'_>,
    snap: &Snapshot<'_>,
    session: &BattleSession,
    frame: Frame<'_>,
) {
    let &Scene {
        land,
        state,
        input,
        cam,
        ..
    } = scene;
    let own = |u: &UnitDto| u.kind == KIND_BASE && u.side == SIDE_PLAYER && u.hp > 0;
    let draw_existing = |c: &mut Canvas, unit: &UnitDto, rgb: [u8; 3], selected: bool| {
        let Some(ty) = unit.type_id.as_deref() else {
            return;
        };
        let Some(data) = session.radial_indicator(ty, Some(unit.id)) else {
            return;
        };
        if selected && !data.show_selected {
            return;
        }
        let (w, h) = unit_foundation(unit, catalog_slice(state), Some(session));
        let (x, y) = world_to_screen(cam, land.world(unit.x, unit.y));
        let center = (x + (w - h) * HALF_W / 2, y + (w + h - 2) * HALF_H / 2);
        placed(c, center, data, rgb, snap.tick, frame.elapsed, selected);
    };
    let Mode::Place(ty) = &input.mode else {
        for &id in &input.selected {
            if let Some(unit) = unit_by_id(snap.units, id).filter(|u| own(u)) {
                draw_existing(c, unit, art.owner_light(SIDE_PLAYER, None), true);
            }
        }
        return;
    };
    let (hx, hy) = input.hover;
    if !frame.preview || !(0..c.field_width()).contains(&hx) || !(0..(c.h as i32)).contains(&hy) {
        return;
    }
    let Some(cell) = land.pick(hx + cam.0 - ORIGIN_X, hy + cam.1 - ORIGIN_Y) else {
        return;
    };
    let Some(data) = session.radial_indicator(ty, None) else {
        return;
    };
    let spec = place_spec(state, ty);
    let origin = spec.origin(cell);
    let (cx, cy) = (origin.0 + spec.w / 2, origin.1 + spec.h / 2);
    let center = world_to_screen(cam, land.world(cx, cy));
    let rgb = art.owner_light(SIDE_PLAYER, None);
    ring(
        c,
        center,
        radius(data.cells),
        tint(tint(rgb, frame.clock.pulse()), 50),
    );

    // Keep every tie at the nearest whole-cell distance. This reads the
    // already sorted snapshot twice and allocates no per-frame scratch list.
    let neighbors = snap
        .units
        .iter()
        .filter(|unit| {
            own(unit)
                && unit
                    .type_id
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case(ty))
        })
        .filter_map(|unit| {
            let dx = i64::from(unit.x + spec.w / 2 - cx);
            let dy = i64::from(unit.y + spec.h / 2 - cy);
            let distance = (dx * dx + dy * dy).isqrt();
            (distance <= 2 * i64::from(data.cells)).then_some((distance, unit))
        });
    if let Some(nearest) = neighbors.clone().map(|(d, _)| d).min() {
        for (distance, unit) in neighbors {
            if distance == nearest {
                draw_existing(c, unit, rgb, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ellipse_tracks_cell_radius_and_never_writes_into_sidebar() {
        let mut c = Canvas::new();
        c.clear([0; 4]);
        let r = radius(5);
        assert_eq!(r, 233);
        ring(&mut c, (400, 300), r, [64, 192, 0]);
        let sample = |x: usize, y: usize| c.pixels[(y * c.w + x) * 4 + 1];
        assert_eq!(sample(633, 300), 192);
        assert_eq!(sample(400, 416), 192);
        assert_eq!(sample(400, 300), 0);
        ring(&mut c, (VIEW_W - 1, 300), r, [64, 192, 0]);
        assert_eq!(c.pixels[(300 * c.w + (VIEW_W - 1 + r) as usize) * 4 + 1], 0);
    }

    #[test]
    fn placement_pulse_reverses_after_ten_composites() {
        let mut clock = RangeClock::default();
        let phases: Vec<_> = (0..21).map(|_| clock.pulse()).collect();
        assert_eq!(
            (phases[0], phases[9], phases[19], phases[20]),
            (10, 100, 0, 10)
        );
    }
}
