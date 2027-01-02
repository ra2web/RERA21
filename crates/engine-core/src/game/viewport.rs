//! Screen coordinates include the sidebar. World rendering and picking share
//! a separate pixel grid, with its own camera origin and clipping rectangle.
use super::{
    BAR_Y0, BATTLE_H, BATTLE_W, BattleViews, Canvas, Game, Terrain, clamp_cam,
    field_centered_camera,
};
use crate::canvas::{as_pixels, as_pixels_mut};
use crate::display::{DisplayChoice, MAX_ZOOM, MIN_ZOOM, WheelMode};

type Point = (i32, i32);
const SIDE: i32 = crate::present::CONTENT_WIDTH as i32 - BATTLE_W;
const FOOT: i32 = BATTLE_H - BAR_Y0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Field {
    /// Logical x coordinate of the right sidebar, including any left dock.
    pub(super) width: i32,
    pub(super) left: i32,
    pub(super) height: i32,
    reserve: i32,
    raster: Point,
}

impl Default for Field {
    fn default() -> Self {
        Self {
            width: BATTLE_W,
            reserve: SIDE,
            left: 0,
            height: BAR_Y0,
            raster: (BATTLE_W, BAR_Y0),
        }
    }
}

impl Field {
    #[cfg(test)]
    fn layout(surface: (u32, u32), choice: DisplayChoice, zoom: f64) -> Self {
        Self::with_controls(surface, choice, zoom, None)
    }
    fn with_controls(
        surface: (u32, u32),
        choice: DisplayChoice,
        zoom: f64,
        controls: Option<(
            &mut super::mobile::Controls,
            &mut rera21_client::touch::Touch,
        )>,
    ) -> Self {
        let (w, h) = choice.resolution.unwrap_or(surface);
        // Bound pathological aspect ratios during live resize to the device's
        // portable texture extent. Taller windows retain the classic safe area.
        let full = if choice.widescreen {
            (f64::from(w) * f64::from(BATTLE_H) / f64::from(h.max(1)))
                .round()
                .clamp(f64::from(BATTLE_W + SIDE), 4096.) as i32
        } else {
            BATTLE_W + SIDE
        };
        let (reserve, (left, bottom)) =
            controls.map_or((SIDE, (0, FOOT)), |(c, touch)| c.geometry(full, touch));
        let width = full - reserve;
        let height = BATTLE_H - bottom;
        let ratio = choice
            .resolution
            .map_or(1., |(_, h)| f64::from(h) / f64::from(BATTLE_H))
            / zoom;
        // Apply the same limit on both axes, including for a manually edited
        // preference file. Leave room for the sidebar in the backing store.
        let ratio = ratio.min(f64::from(8192 - SIDE) / f64::from(width));
        let pixels = |v| (f64::from(v) * ratio).round().max(1.) as i32;
        Self {
            width,
            reserve,
            left,
            height,
            raster: (pixels(width - left), pixels(height)),
        }
    }

    fn size(self) -> Point {
        (self.width - self.left, self.height)
    }

    pub(super) fn contains(self, (x, y): Point) -> bool {
        (self.left..self.width).contains(&x) && (0..self.height).contains(&y)
    }

    pub(super) fn in_raster(self, p: Point) -> bool {
        self.clip(p) == p
    }

    pub(crate) fn clip(self, (x, y): Point) -> Point {
        (x.clamp(0, self.raster.0 - 1), y.clamp(0, self.raster.1 - 1))
    }

    pub(crate) fn distance(self, a: Point, b: Point) -> (u32, u32) {
        let convert = |d: u32, span: i32, count: i32| {
            ((d as u64 * span as u64 + count as u64 / 2) / count as u64) as u32
        };
        (
            convert(a.0.abs_diff(b.0), self.size().0, self.raster.0),
            convert(a.1.abs_diff(b.1), self.height, self.raster.1),
        )
    }

    fn project((x, y): Point, from: Point, to: Point) -> Point {
        let axis = |p: i32, span: i32, count: i32| {
            ((2 * i64::from(p) + 1) * i64::from(count)).div_euclid(2 * i64::from(span)) as i32
        };
        (axis(x, from.0, to.0), axis(y, from.1, to.1))
    }

    pub(super) fn point(self, at: Point) -> Point {
        Self::project((at.0 - self.left, at.1), self.size(), self.raster)
    }

    pub(super) fn hover(self, at: Option<Point>) -> Point {
        at.filter(|&p| self.contains(p))
            .map_or((-1, -1), |p| self.point(p))
    }

    /// Script coordinates use the same space as pointer events, including
    /// when the camera raster and the HUD have different scales.
    pub(super) fn screen(self, at: Point) -> Point {
        let (x, y) = Self::project(at, self.raster, self.size());
        (x + self.left, y)
    }

    pub(super) fn camera(self, cam: Point) -> Point {
        (
            cam.0 + BATTLE_W / 2 - self.raster.0 / 2,
            cam.1 + BAR_Y0 / 2 - self.raster.1 / 2,
        )
    }

    pub(super) fn limits(self, land: &Terrain) -> (Point, Point) {
        // Rendering, picking and the radar all use exactly this same rectangle.
        let (lo, hi) = land.camera_limits(self.raster);
        (field_centered_camera(lo), field_centered_camera(hi))
    }

    fn anchor_to(
        self,
        next: Self,
        pointer: Point,
        camera: Point,
        previous: Option<Anchor>,
        limits: (Point, Point),
    ) -> Anchor {
        let world = previous
            .filter(|a| a.pointer == pointer && a.camera == camera)
            .map_or_else(
                || {
                    let offset = self.offset(pointer);
                    (camera.0 + offset.0, camera.1 + offset.1)
                },
                |a| a.world,
            );
        let to = next.offset(pointer);
        let camera = clamp_cam(limits, (world.0 - to.0, world.1 - to.1));
        Anchor {
            pointer,
            world,
            camera,
        }
    }

    fn offset(self, at: Point) -> Point {
        let p = self.point(at);
        (p.0 - self.raster.0 / 2, p.1 - self.raster.1 / 2)
    }
}

/// Clamping during a zoom-out can temporarily shift the world point under
/// the mouse. Preserve the requested origin until the cursor or camera moves.
#[derive(Clone, Copy)]
struct Anchor {
    pointer: Point,
    world: Point,
    camera: Point,
}

#[derive(Default)]
pub(super) struct Viewport {
    anchor: Option<Anchor>,
    pub(super) field: Field,
    zoom: Option<f64>,
    surface: (u32, u32),
    scratch: Option<Canvas>,
    columns: Vec<Tap>,
}

// Filter only pixels that straddle a texel boundary on magnification.
// Weights on each axis sum to 256. Integer magnifications remain exact.
#[derive(Clone, Copy)]
struct Tap {
    a: usize,
    b: usize,
    t: u32,
}

fn tap(i: usize, n: usize, out: usize) -> Tap {
    let p = ((2 * i + 1) * n) as i64;
    let edge = (p + out as i64) / (2 * out as i64);
    let offset = p - 2 * out as i64 * edge;
    let t = (128 + 128 * offset / (n.min(out) as i64)).clamp(0, 256) as u32;
    let a = (edge - 1).max(0) as usize;
    let b = (edge as usize).min(n - 1);
    match t {
        0 => Tap { a, b: a, t: 0 },
        256 => Tap { a: b, b, t: 0 },
        _ => Tap { a, b, t },
    }
}

impl Viewport {
    pub(super) fn report(&self) -> serde_json::Value {
        serde_json::json!({"zoom": self.zoom.unwrap_or(1.), "field":self.field.raster,"screen":self.field.size()})
    }
    pub(super) fn buffer(&mut self) -> Option<Canvas> {
        let (w, h) = self.field.raster;
        if self.field.reserve == SIDE
            && self.field.left == 0
            && self.field.height == BAR_Y0
            && (w, h) == self.field.size()
        {
            return None;
        }
        let mut c = self.scratch.take().unwrap_or_default();
        c.resize((w + SIDE) as usize, (h + FOOT) as usize);
        Some(c)
    }
    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(super) fn restore(&mut self, c: Option<Canvas>) {
        self.scratch = c;
    }
    pub(super) fn finish(&mut self, src: Option<Canvas>, out: &mut Canvas) {
        let Some(c) = src else { return };
        let (w, h) = self.field.raster;
        scale_field(
            &c,
            out,
            (w as usize, h as usize),
            (self.field.size().0 as usize, self.field.height as usize),
            self.field.left as usize,
            &mut self.columns,
        );
        self.scratch = Some(c);
    }
}

fn scale_field(
    c: &Canvas,
    out: &mut Canvas,
    (w, h): (usize, usize),
    (width, height): (usize, usize),
    left: usize,
    columns: &mut Vec<Tap>,
) {
    if (w, h) == (width, height) {
        for (source, dest) in c
            .pixels
            .chunks_exact(c.w * 4)
            .zip(out.pixels.chunks_exact_mut(out.w * 4))
            .take(h)
        {
            dest[left * 4..][..w * 4].copy_from_slice(&source[..w * 4]);
        }
        return;
    }
    // When both axes shrink exactly by two, tap() always gives 128 on
    // each axis. Sum all four samples before rounding, including RGB
    // under transparent pixels. Row strides still include the sidebar.
    if (w, h) == (width * 2, height * 2) {
        let rows = as_pixels(&c.pixels).chunks_exact(c.w * 2);
        for (src, dst) in rows
            .zip(as_pixels_mut(&mut out.pixels).chunks_exact_mut(out.w))
            .take(height)
        {
            let (a, b) = src.split_at(c.w);
            let pairs = a[..w]
                .as_chunks::<2>()
                .0
                .iter()
                .zip(b[..w].as_chunks::<2>().0);
            for (pixel, ([nw, ne], [sw, se])) in dst[left..].iter_mut().zip(pairs) {
                // Four eight-bit channels need ten bits per sum. Red and
                // blue are sixteen bits apart, so they can share one add
                // without carrying into one another. Green is independent.
                let [nw, ne, sw, se] = [*nw, *ne, *sw, *se].map(u32::from_le_bytes);
                let mean = |mask: u32, rounding: u32| {
                    let sum = (nw & mask) + (ne & mask) + (sw & mask) + (se & mask);
                    ((sum + rounding) >> 2) & mask
                };
                let rb = mean(0x00ff_00ff, 0x0002_0002);
                let g = mean(0x0000_ff00, 0x0000_0200);
                *pixel = (rb | g | 0xff00_0000).to_le_bytes();
            }
        }
        return;
    }
    if columns.is_empty() {
        columns.extend((0..width).map(|x| tap(x, w, width)));
    }
    let base = as_pixels(&c.pixels);
    for (y, line) in as_pixels_mut(&mut out.pixels)
        .chunks_exact_mut(out.w)
        .take(height)
        .enumerate()
    {
        let sy = tap(y, h, height);
        let a = &base[sy.a * c.w..][..w];
        let b = &base[sy.b * c.w..][..w];
        for (dst, sx) in line[left..].iter_mut().zip(columns.as_slice()) {
            if sx.a == sx.b && sy.a == sy.b {
                *dst = a[sx.a];
                continue;
            }
            let mix = |v: u8, w: u8| u32::from(v) * (256 - sx.t) + u32::from(w) * sx.t;
            for k in 0..3 {
                let u = mix(a[sx.a][k], a[sx.b][k]);
                let v = mix(b[sx.a][k], b[sx.b][k]);
                dst[k] = ((u * (256 - sy.t) + v * sy.t + 32768) >> 16) as u8;
            }
            dst[3] = 255;
        }
    }
}

impl Game {
    pub(super) fn battle_surface(&self) -> bool {
        self.session.is_some()
            && !self.is_loading()
            && !self.hud.menu
            && self.results.is_none()
            && self.debrief.is_none()
    }

    pub(crate) fn set_surface(&mut self, width: u32, height: u32, c: &mut Canvas) {
        if width != 0 && height != 0 {
            self.viewport.surface = (width, height);
        }
        if !self.battle_surface() {
            c.resize((BATTLE_W + SIDE) as usize, BATTLE_H as usize);
            return;
        }
        self.sync_field(c);
    }

    pub(super) fn begin_view(&mut self) {
        self.reset_controls();
        let surface = self.viewport.surface;
        let choice = self.display.applied();
        let zoom = f64::from(choice.zoom_percent) / 100.;
        self.viewport = Viewport {
            surface,
            field: Field::with_controls(
                surface,
                choice,
                zoom,
                self.mobile
                    .as_deref_mut()
                    .map(|c| (c, &mut self.contacts.touch)),
            ),
            zoom: Some(zoom),
            ..Default::default()
        };
    }

    pub(super) fn sync_field(&mut self, c: &mut Canvas) {
        let zoom = self.viewport.zoom.unwrap_or(1.);
        if let Some(m) = &mut self.mobile {
            m.set_transmission(self.hud.transmitting(), &mut self.contacts.touch);
        }
        self.reframe(zoom, None);
        self.hud
            .set_touch_panel(self.mobile.as_ref().map(|m| m.panel));
        c.resize(
            (self.viewport.field.width + self.viewport.field.reserve) as usize,
            BATTLE_H as usize,
        );
    }

    pub(super) fn bind_field(&mut self) {
        let field = self.viewport.field;
        self.input.field = field;
        self.mouse_scroll.width = field.width + SIDE;
        self.hud.set_viewport(field.left, field.width, field.raster);
        self.audio.set_listener(field.raster);
        if let Some(bar) = self.bar.as_mut() {
            bar.set_width(field.width);
        }
    }

    fn reframe(&mut self, zoom: f64, pointer: Option<Point>) {
        let old = self.viewport.field;
        self.viewport.zoom = Some(zoom);
        let field = Field::with_controls(
            self.viewport.surface,
            self.display.applied(),
            zoom,
            self.mobile
                .as_deref_mut()
                .map(|c| (c, &mut self.contacts.touch)),
        );
        if old == field {
            return;
        }
        self.abort_field_gesture();
        self.views = BattleViews::default();
        self.body_hit = None;
        self.viewport.columns.clear();
        self.viewport.field = field;
        self.bind_field();
        if let Some(land) = self.land.as_ref() {
            self.cam_lim = field.limits(land);
            let anchor = self.viewport.anchor.take();
            if let Some(point) = pointer {
                self.nav.follow = None;
                let next = old.anchor_to(field, point, self.cam, anchor, self.cam_lim);
                self.cam = next.camera;
                self.viewport.anchor = Some(next);
            } else {
                self.cam = clamp_cam(self.cam_lim, self.cam);
            }
        }
    }
    pub(super) fn can_zoom(&self) -> bool {
        self.battle_surface()
            && !self.hud.paused
            && self.press_origin.is_none()
            && self
                .battle_hover()
                .is_some_and(|pt| self.viewport.field.contains(pt))
    }
    pub(crate) fn wheel_lines(&mut self, lines: f32) {
        if self.display.applied().wheel == WheelMode::Always && self.can_zoom() {
            self.zoom_wheel(lines);
        } else if lines.is_finite() && lines != 0. {
            self.wheel(lines);
        }
    }
    pub(crate) fn zoom_wheel(&mut self, lines: f32) {
        if !lines.is_finite() || lines == 0. {
            return;
        }
        if self.display.applied().wheel == WheelMode::Off || !self.can_zoom() {
            self.wheel(lines);
            return;
        }
        let previous = self.viewport.zoom.unwrap_or(1.);
        let next = (previous * (f64::from(lines) / 4.).exp2())
            .clamp(f64::from(MIN_ZOOM) / 100., f64::from(MAX_ZOOM) / 100.);
        self.reframe(next, self.hover);
    }
    pub(crate) fn reset_zoom(&mut self) {
        if self.battle_surface()
            && !self.hud.paused
            && !self.mission_locked()
            && self.press_origin.is_none()
        {
            let zoom = f64::from(DisplayChoice::default().zoom_percent) / 100.;
            self.reframe(
                zoom,
                self.hover.filter(|&p| self.viewport.field.contains(p)),
            );
        }
    }
    pub(super) fn touch_zoom(&mut self, ratio: f64, anchor: (i32, i32)) {
        if !ratio.is_finite()
            || ratio <= 0.
            || !self.battle_surface()
            || self.hud.paused
            || self.mission_locked()
        {
            return;
        }
        let previous = self.viewport.zoom.unwrap_or(1.);
        let next = (previous * ratio).clamp(f64::from(MIN_ZOOM) / 100., f64::from(MAX_ZOOM) / 100.);
        self.reframe(next, Some(anchor));
    }

    #[cfg(target_os = "ios")]
    pub(crate) fn pointer_zoom(&mut self, ratio: f64, anchor: (i32, i32)) {
        self.touch_zoom(ratio, anchor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn touch_pan_limits_reach_exactly_the_visible_map_edges() {
        use super::super::{mobile::Controls, screen_to_world};
        let land = crate::terrain::test_terrain_with_map(112, 126, [8, 10, 93, 99], vec![]);
        let ((xmin, ymin), (xmax, ymax)) = land.camera_limits((1, 1));
        for dock in 0..=2 {
            for hidden in [true, false] {
                let mut controls = Controls::for_test(dock, hidden);
                for zoom in [0.5, 0.75, 1., 1.25, 2., 4.] {
                    let f = Field::with_controls(
                        (2081, 960),
                        DisplayChoice::default(),
                        zoom,
                        Some((&mut controls, &mut Default::default())),
                    );
                    assert_eq!(f.width == 2081, hidden);
                    assert_eq!(f.left > 0, dock == 1);
                    assert_eq!(f.height == BATTLE_H, dock != 0);
                    let (w, h) = f.raster;
                    let limits = f.limits(&land);
                    let low = clamp_cam(limits, (i32::MIN, i32::MIN));
                    let high = clamp_cam(limits, (i32::MAX, i32::MAX));
                    assert_eq!(screen_to_world(f.camera(low), 0, 0), (xmin, ymin));
                    assert_eq!(screen_to_world(f.camera(high), w - 1, h - 1), (xmax, ymax));
                    for p in [(f.left, 0), (f.width - 1, f.height - 1)] {
                        assert!(f.contains(p));
                        assert_eq!(f.zone(p.0, p.1, false), super::super::PressOrigin::Field);
                        let raster = f.point(p);
                        assert!(f.in_raster(raster));
                        assert_eq!(f.point(f.screen(raster)), raster);
                    }
                    assert!(!f.contains((f.left - 1, 0)));
                    assert!(!f.contains((f.left, f.height)));
                    assert!(!f.contains((f.width, 0)));
                }
            }
        }
    }

    #[test]
    fn field_copy_respects_the_left_dock_at_every_scale() {
        let mut src = Canvas::new();
        let mut dst = Canvas::new();
        dst.resize(16, 10);
        for (w, h) in [(8, 10), (16, 20), (7, 6)] {
            src.resize(w + 1, h + 1);
            src.clear([25, 61, 129, 255]);
            dst.clear([0; 4]);
            scale_field(&src, &mut dst, (w, h), (8, 10), 3, &mut Vec::new());
            for row in as_pixels(&dst.pixels).chunks_exact(dst.w) {
                assert_eq!(&row[..3], &[[0; 4]; 3]);
                assert_eq!(&row[3..11], &[[25, 61, 129, 255]; 8]);
                assert_eq!(&row[11..], &[[0; 4]; 5]);
            }
        }
    }

    #[test]
    fn widescreen_and_zoom_keep_pointer_inside_visible_field() {
        for zoom in [0.5, 0.75, 1., 1.25, 2., 4.] {
            let f = Field::layout((1920, 1080), DisplayChoice::default(), zoom);
            assert_eq!(f.width, 1539);
            for p in [(0, 0), (1538, 927), (1112, 460), (980, 78)] {
                assert!(f.in_raster(f.point(p)));
            }
            for p in [(-1, 0), (1539, 0), (0, 928)] {
                assert!(!f.in_raster(f.point(p)));
            }
            let p = (1136, 654);
            let a = Field::default();
            let origin = a.offset(p);
            let next = f.offset(p);
            let camera = f.camera((origin.0 - next.0, origin.1 - next.1));
            assert_eq!((camera.0 + f.point(p).0, camera.1 + f.point(p).1), p);
        }
    }
    #[test]
    fn reported_footpoints_and_clicks_use_the_same_projection() {
        for zoom in [0.5, 1., 1.5, 2., 4.] {
            let f = Field::layout((1920, 1080), DisplayChoice::default(), zoom);
            assert_eq!(f.hover(Some((1112, 928))), (-1, -1));
            for point in [(27, 112), (1123, 711), (1512, 352)] {
                let raster = f.point(point);
                let (x, y) = f.point(f.screen(raster));
                assert_eq!((x, y), raster);
            }
        }
    }

    #[test]
    fn clipping_at_map_edges_does_not_accumulate_zoom_drift() {
        let from = Field::default();
        let to = Field::layout((1280, 960), DisplayChoice::default(), 0.5);
        let p = (320, 180);
        let camera = (10, 20);
        let clamped = from.anchor_to(to, p, camera, None, ((900, 900), (1100, 1100)));
        assert_eq!(clamped.camera, (900, 900));
        let restored = to.anchor_to(
            from,
            p,
            clamped.camera,
            Some(clamped),
            ((0, 0), (2000, 2000)),
        );
        assert_eq!(restored.camera, camera);
        let moved = to.anchor_to(from, p, (950, 910), Some(clamped), ((0, 0), (2000, 2000)));
        assert_ne!(moved.camera, camera);
    }

    #[test]
    fn half_scale_matches_filter_on_moving_pixels_and_uneven_row_strides() {
        for (width, height) in [(1, 1), (3, 5), (14, 7), (37, 19), (64, 33)] {
            for (dw, dh) in [(0, 0), (-1, 0), (0, 1), (1, -1)] {
                let w = (width as i32 * 2 + dw) as usize;
                let h = (height as i32 * 2 + dh) as usize;
                let mut src = Canvas::new();
                let mut dst = Canvas::new();
                src.resize(w + 3, h + 2);
                dst.resize(width + 5, height + 1);
                let mut columns = Vec::new();
                for shift in [0, 1, 2, 31, 255] {
                    for (i, pixel) in as_pixels_mut(&mut src.pixels).iter_mut().enumerate() {
                        let x = i % src.w;
                        let y = i / src.w;
                        let level = (x + shift + 17 * y) as u8;
                        *pixel = if x >= w || y >= h {
                            [17, 201, 239, 0]
                        } else {
                            [level, 255, if level & 3 == 0 { 0 } else { 255 }, level]
                        };
                    }
                    let sentinel = [7, 9, 19, 33];
                    dst.clear(sentinel);
                    scale_field(&src, &mut dst, (w, h), (width, height), 0, &mut columns);
                    assert_eq!(columns.is_empty(), (dw, dh) == (0, 0));
                    let source = as_pixels(&src.pixels);
                    for (i, pixel) in as_pixels(&dst.pixels).iter().enumerate() {
                        let (x, y) = (i % dst.w, i / dst.w);
                        if x >= width || y >= height {
                            assert_eq!(*pixel, sentinel);
                            continue;
                        }
                        let tx = tap(x, w, width);
                        let ty = tap(y, h, height);
                        let mut expected = source[ty.a * src.w + tx.a];
                        if tx.a != tx.b || ty.a != ty.b {
                            expected[3] = 255;
                            for (k, channel) in expected[..3].iter_mut().enumerate() {
                                let mut sum = 32768;
                                for (u, wx) in [(tx.a, 256 - tx.t), (tx.b, tx.t)] {
                                    for (v, wy) in [(ty.a, 256 - ty.t), (ty.b, ty.t)] {
                                        sum += u32::from(source[v * src.w + u][k]) * wx * wy;
                                    }
                                }
                                *channel = (sum >> 16) as u8;
                            }
                        }
                        assert_eq!(*pixel, expected, "at ({x}, {y}) in {w}×{h}");
                    }
                }
            }
        }
    }

    #[test]
    fn integer_zoom_does_not_blur_or_touch_the_sidebar() {
        let mut v = Viewport {
            field: Field::layout((1280, 960), DisplayChoice::default(), 2.),
            ..Default::default()
        };
        let mut c = Canvas::new();
        let mut src = v.buffer().unwrap();
        src.clear([255, 122, 48, 255]);
        src.pixels[4..8].copy_from_slice(&[0, 0, 0, 255]);
        v.finish(Some(src), &mut c);
        assert_eq!(
            &c.pixels[..12],
            &[255, 122, 48, 255, 255, 122, 48, 255, 0, 0, 0, 255]
        );
        assert_eq!(c.pixels[4 * 1112], 0);
        assert_eq!(c.pixels[4 * 928 * c.w], 0);
    }
}
