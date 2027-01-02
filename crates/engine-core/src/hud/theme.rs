//! Resolve touch materials from the same decoded sheets used for mouse controls.
//! Sampling is independent of the current frame, the camera and the simulation.
use super::{Hud, HudAssets, Image, ShpArt, TAB_STRUCTURES};
use crate::canvas::as_pixels;

type Color = [u8; 4];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct TouchTheme {
    pub(crate) base: Color,
    pub(crate) metal: Color,
    pub(crate) accent: Color,
    pub(crate) highlight: Color,
    pub(crate) ink: Color,
    pub(crate) bevel: u8,
    relief: [i8; 64],
}

impl TouchTheme {
    pub(crate) fn texture(&self, x: i32, y: i32) -> f32 {
        let index = ((y & 7) * 8 + (x & 7)) as usize;
        f32::from(self.relief[index]) / 1250.
    }
}

// Indices follow the key order of the sidebar. The map toggle and fold handle
// have no authored counterpart.
const BUTTONS: [&str; 11] = [
    "diplobtn.shp",
    "",
    "optbtn.shp",
    "repair.shp",
    "sell.shp",
    "tab00.shp",
    "tab01.shp",
    "tab02.shp",
    "tab03.shp",
    "r-dn.shp",
    "r-up.shp",
];

pub(super) struct TouchStyle {
    pub(super) theme: TouchTheme,
    pub(super) zh: bool,
    radar: &'static str,
    crops: [[Option<Bounds>; 5]; BUTTONS.len()],
}

impl TouchStyle {
    pub(super) fn load(hud: &Hud) -> Self {
        let radar = hud.radar_sheet();
        let plates = [
            "credits.shp",
            "top.shp",
            radar,
            "side1.shp",
            "side2.shp",
            "side2b.shp",
            "side3.shp",
            "addon.shp",
        ];
        let mut material = Material::default();
        for name in plates {
            if let Some(frame) = hud.sheet(name).and_then(|art| art.frames.first()) {
                material.panel(frame, name == radar);
            }
        }
        let crops = BUTTONS.map(|name| {
            let mut bounds = [None; 5];
            if let Some(sheet) = hud.sheet(name) {
                material.control(sheet);
                for (slot, frame) in bounds.iter_mut().zip(&sheet.frames) {
                    *slot = extract(frame);
                }
            }
            bounds
        });
        Self {
            theme: material.finish(),
            zh: hud.ui.chinese_or(
                hud.tab_title(TAB_STRUCTURES)
                    .chars()
                    .any(|ch| ('一'..='鿿').contains(&ch)),
            ),
            radar,
            crops,
        }
    }
}

/// Borrow the decoded sheet only while painting a changed key. Even a large
/// replacement does not require a second copy of the image on mobile.
pub(super) struct Artwork<'a> {
    pub style: &'a TouchStyle,
    pub assets: Option<&'a HudAssets>,
    pub cover: usize,
    pub campaign: bool,
}

impl Artwork<'_> {
    fn frames(&self, name: &str) -> Option<&[Image]> {
        Some(&self.assets?.sheets.get(name)?.frames)
    }
    pub(super) fn credits(&self) -> Option<&Image> {
        self.frames("credits.shp")?.first()
    }
    pub(super) fn radar(&self) -> Option<&Image> {
        self.frames(self.style.radar)?.get(self.cover)
    }
    /// Keep a short authored command name when it fits. Long help text and
    /// keyboard hints belong in the tooltip, not in a touch target.
    pub(super) fn caption(&self, id: usize) -> Option<&str> {
        let key = match id {
            0 if self.campaign => "tip:briefingbutton",
            0 => "tip:diplomacybutton",
            2 => "tip:optionsbutton",
            3 => "txt_repair_mode",
            4 => "txt_sell_mode",
            5 => "tip:tab1",
            6 => "tip:tab2",
            7 => "tip:tab3",
            8 => "tip:tab4",
            _ => return None,
        };
        let text = self.assets?.csf.get(key)?.trim();
        let suffixes: &[&str] = match id {
            0 | 2 => &["按鈕", "按钮", " Button"],
            3 | 4 => &["模式", " Mode"],
            _ => &[],
        };
        let text = suffixes
            .iter()
            .find_map(|suffix| text.strip_suffix(suffix))
            .unwrap_or(text)
            .trim_end();
        if text.is_empty() || text.len() > 32 || text.contains(['\n', '\r', '(', '（', '%']) {
            return None;
        }
        Some(text)
    }

    pub(super) fn button(&self, id: usize, frame: usize) -> Option<(&Image, Bounds)> {
        let frames = self.frames(BUTTONS.get(id)?)?;
        let crops = &self.style.crops[id];
        // A shortened tab sheet can still provide its normal selected frame.
        let fallback = usize::from(frame == 4);
        [frame, fallback, 0]
            .into_iter()
            .find_map(|i| Some((frames.get(i)?, (*crops.get(i)?)?)))
    }
}

fn luma(p: Color) -> i32 {
    (i32::from(p[0]) * 54 + i32::from(p[1]) * 183 + i32::from(p[2]) * 19) >> 8
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    let f = |i: usize| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8;
    [f(0), f(1), f(2), 255]
}

const BLACK: Color = [0, 0, 0, 255];
const WHITE: Color = [255; 4];

// Bound the lightness without replacing the hue with a faction preset.
fn value(c: Color, target: i32) -> Color {
    let y = luma(c);
    if y < target {
        mix(c, WHITE, (target - y) as f32 / (255 - y) as f32)
    } else {
        mix(BLACK, c, target as f32 / y.max(1) as f32)
    }
}

#[derive(Default, Clone, Copy)]
struct Mean {
    sum: [u64; 3],
    weight: u64,
}
impl Mean {
    fn push(&mut self, p: Color, weight: u64) {
        for (sum, v) in self.sum.iter_mut().zip(p) {
            *sum += u64::from(v) * weight;
        }
        self.weight += weight;
    }
    fn color(&self) -> Option<Color> {
        if self.weight == 0 {
            return None;
        }
        let [r, g, b] = self.sum.map(|n| (n / self.weight) as u8);
        Some([r, g, b, 255])
    }
}

/// Group chromatic pixels by hue rather than brightness. A brushed edge may
/// have a wide range of values within the same hue. Transparent pixels,
/// near-black seams and white reflections carry no reliable tint.
#[derive(Default)]
struct Tints([Mean; 12]);
impl Tints {
    fn push(&mut self, p: Color) {
        let [r, g, b, _] = p.map(i32::from);
        let max = r.max(g).max(b);
        let d = max - r.min(g).min(b);
        if d < 16 {
            return;
        }
        let hue = if max == r {
            g - b
        } else if max == g {
            2 * d + b - r
        } else {
            4 * d + r - g
        };
        let bin = (4 * hue + d).div_euclid(2 * d).rem_euclid(12);
        self.0[bin as usize].push(p, d as u64);
    }
    fn dominant(&self) -> Option<Color> {
        self.0.iter().max_by_key(|bin| bin.weight)?.color()
    }
}

#[derive(Default)]
struct Material {
    trim: Tints,
    scope: Tints,
    idle: Tints,
    lit: Tints,
    metal: Mean,
    relief: Tile,
    edges: [u32; 4],
}

#[derive(Default)]
struct Tile {
    quality: u32,
    samples: [[i8; 8]; 8],
}

impl Tile {
    // Retain a single patch with fine-grained detail. Reject high-contrast
    // transitions (logos, window edges and lettering) and transparent holes.
    fn sample(&mut self, image: &Image) {
        let px = as_pixels(&image.pixels);
        let (w, h) = (image.w, image.h);
        for y in (0..h).step_by(8).take(20) {
            if y + 8 > h {
                break;
            }
            'patch: for x in (0..w).step_by(8).take(24) {
                if x + 8 > w {
                    break;
                }
                let mut patch = [0i32; 64];
                for (i, v) in patch.iter_mut().enumerate() {
                    let p = px[(y + i / 8) * w + x + i % 8];
                    if p[3] < 192 {
                        continue 'patch;
                    }
                    *v = luma(p);
                }
                let avg = patch.iter().sum::<i32>() / 64;
                if !(36..=219).contains(&avg) {
                    continue;
                }
                if patch.iter().any(|v| avg.abs_diff(*v) > 55) {
                    continue;
                }
                // Remove row and column gradients before scoring. Otherwise
                // tiling a straight edge would add stripes to every button.
                let rows: [i32; 8] =
                    std::array::from_fn(|y| patch[y * 8..(y + 1) * 8].iter().sum::<i32>() / 8);
                let cols: [i32; 8] =
                    std::array::from_fn(|x| patch[x..].iter().step_by(8).sum::<i32>() / 8);
                let mut quality = 0;
                for (i, v) in patch.iter_mut().enumerate() {
                    *v = (*v + avg - rows[i / 8] - cols[i % 8]).clamp(-48, 48);
                    quality += v.unsigned_abs();
                }
                if quality > self.quality {
                    self.quality = quality;
                    for (s, v) in self.samples.iter_mut().flatten().zip(patch) {
                        *s = v as i8;
                    }
                }
            }
        }
    }
}

impl Material {
    fn panel(&mut self, image: &Image, radar: bool) {
        if image.w == 0 || image.h == 0 {
            return;
        }
        // Keep work bounded even for high-resolution replacement sheets.
        let pixels = as_pixels(&image.pixels);
        for (i, &c) in pixels
            .iter()
            .enumerate()
            .step_by(pixels.len().div_ceil(16384).max(1))
        {
            if c[3] < 128 {
                continue;
            }
            let x = i % image.w;
            let y = i / image.w;
            let edge =
                x.min(image.w - 1 - x) * 10 < image.w || y.min(image.h - 1 - y) * 14 < image.h;
            if radar && !edge {
                self.scope.push(c);
            } else {
                self.trim.push(c);
                if (76..=220).contains(&luma(c)) {
                    self.metal.push(c, if edge { 3 } else { 1 });
                }
            }
        }
        if !radar {
            self.relief.sample(image);
        }
    }
    fn control(&mut self, sheet: &ShpArt) {
        for (index, image) in sheet.frames.iter().take(2).enumerate() {
            let pixels = as_pixels(&image.pixels);
            for &p in pixels.iter().step_by(pixels.len().div_ceil(4096).max(1)) {
                if p[3] < 128 {
                    continue;
                }
                if index == 0 {
                    self.idle.push(p);
                } else {
                    self.lit.push(p);
                }
            }
            // Measure edge thickness on opaque horizontal runs near the
            // middle of the key. The strongest step separates bevel and face.
            if index == 0 && image.w >= 10 {
                for y in (image.h / 4..image.h - image.h / 4).take(48) {
                    let row = &pixels[y * image.w..(y + 1) * image.w];
                    let Some(start) = row.iter().position(|p| p[3] > 127) else {
                        continue;
                    };
                    let Some(edge) = row.get(start..start + 5) else {
                        continue;
                    };
                    let (n, contrast) = edge
                        .windows(2)
                        .enumerate()
                        .map(|(n, p)| (n, luma(p[0]).abs_diff(luma(p[1]))))
                        .max_by_key(|&(_, v)| v)
                        .unwrap();
                    self.edges[n] += contrast;
                }
            }
        }
    }
    fn finish(self) -> TouchTheme {
        let neutral = self.metal.color().unwrap_or([138, 149, 160, 255]);
        let primary = self
            .scope
            .dominant()
            .or_else(|| self.idle.dominant())
            .or_else(|| self.trim.dominant())
            .unwrap_or(neutral);
        let trim = self.trim.dominant().unwrap_or(neutral);
        let key = self
            .lit
            .dominant()
            .or_else(|| self.idle.dominant())
            .unwrap_or(primary);
        let polished = value(primary, 146);
        let metal = value(mix(mix(neutral, trim, 0.4), polished, 0.48), 148);
        let accent = value(key, 155);
        let base = value(mix(primary, metal, 0.13), 38);
        let highlight = value(mix(metal, key, 0.40), 245);
        let ink = value(mix(polished, key, 0.25), 224);
        let bevel = if self.edges == [0; 4] {
            2
        } else {
            self.edges
                .iter()
                .enumerate()
                .max_by_key(|&(_, v)| v)
                .unwrap()
                .0 as u8
                + 1
        };
        let relief = std::array::from_fn(|i| self.relief.samples[i / 8][i % 8]);
        TouchTheme {
            base,
            metal,
            accent,
            highlight,
            ink,
            bevel,
            relief,
        }
    }
}

// Crop transparent padding only. Authored bevels, lettering, and highlights
// are part of the button and must stay in their original proportions.
pub(super) type Bounds = (usize, usize, usize, usize);
fn extract(image: &Image) -> Option<Bounds> {
    let (w, h) = (image.w, image.h);
    if w == 0 || h == 0 {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    let pixels = as_pixels(&image.pixels);
    for (i, c) in pixels.iter().enumerate() {
        if c[3] == 0 {
            continue;
        }
        let (x, y) = (i % w, i / w);
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x + 1);
        y1 = y1.max(y + 1);
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some((x0, y0, x1 - x0, y1 - y0))
}
