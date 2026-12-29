//! World animations from the mounted SHP files. Only a visible frame is
//! decoded, and identical effects share the same cropped RGBA images.
mod debris;
pub(crate) use debris::LossArt;
mod detail;
mod falling;
pub(super) mod hidden;
mod impacts;
mod mission;
mod nuclear;
mod paradrop;
mod particles;
mod rounds;
mod running;
mod sinking;
mod smudges;
mod wakes;

use super::{
    Art, flag_yes, parse_seq, resolve_art_section, resolve_image_stem, resolve_rules_image,
    resolve_shp,
};
use crate::audio::AnimationKey;
use crate::canvas::{Canvas, Image};
use crate::library::{Library, ProfileId};
use crate::motion::Pose;
use crate::scene::View;
use crate::terrain::Terrain;
use rera21_assets::{ini::Ini, pal::Palette, shp::Shp};
use rera21_match::battle::{
    BattleSession, CombatVisual, CombatVisualKind, DamageFireClip, UnitDto,
};
use std::{cell::OnceCell, collections::HashMap, rc::Rc};

struct Cel {
    dx: i32,
    dy: i32,
    image: Image,
}

struct Clip {
    name: String,
    full_light: bool,
    running_frames: u16,
    above_fog: bool,
    bytes: Vec<u8>,
    palette: Palette,
    first: usize,
    rate: u32,
    normalized: bool,
    /// None uses a sequence fade. Fixed blends apply unchanged to every frame.
    opacity: Option<u8>,
    bounds: Vec<[i32; 4]>,
    frames: Vec<OnceCell<Option<Cel>>>,
}

fn fixed_alpha(value: Option<&str>) -> u8 {
    let translucency = value
        .and_then(|v| v.trim().trim_end_matches('%').parse::<u16>().ok())
        .unwrap_or(0)
        .min(100);
    opacity_for_percent(translucency as u8)
}

fn opacity_for_percent(translucency: u8) -> u8 {
    ((100 - u16::from(translucency.min(100))) * 256 / 100).min(255) as u8
}

// Translucent animations fade in steps over the authored sequence.
// The last two fifths share the faintest visible blend.
fn frame_alpha(frame: usize, count: usize) -> u8 {
    match frame.saturating_mul(5).saturating_sub(1) / count.max(1) {
        0 => 255,
        1 => 192,
        2 => 128,
        _ => 64,
    }
}

fn steps_per_frame(rate: u32) -> u32 {
    (900 / rate.max(1)).max(1)
}

impl Clip {
    fn playback_interval(&self, speed: u32) -> u32 {
        let delay = steps_per_frame(self.rate);
        if self.normalized {
            super::normalized_delay(delay, speed)
        } else {
            delay
        }
    }

    fn index(&self, age: u32, looping: bool) -> Option<usize> {
        // The animation clock reloads a whole-step timer for each cel.
        // No fractional remainder carries into the next timer.
        let step = u64::from(age / steps_per_frame(self.rate));
        let n = self.frames.len() as u64;
        if looping {
            Some((step % n) as usize)
        } else {
            (step < n).then_some(step as usize)
        }
    }

    /// Brightness on the ground of `cell`. Some clips always keep full light.
    fn gain(&self, view: &View<'_>, cell: (i32, i32, u8)) -> u32 {
        if self.full_light {
            4096
        } else {
            view.light.animation_gain(cell)
        }
    }

    fn decode(&self, frame: usize) -> Option<Cel> {
        let shp = Shp::parse(&self.bytes).ok()?;
        let f = shp.frame(self.first + frame).ok()?;
        let mut rgba = Vec::with_capacity(f.pixels.len() * 4);
        let alpha = self
            .opacity
            .unwrap_or_else(|| frame_alpha(frame, self.frames.len()));
        for index in f.pixels {
            let mut color = self.palette.rgba(index, None);
            if index != 0 {
                color[3] = alpha;
            }
            rgba.extend_from_slice(&color);
        }
        Some(Cel {
            dx: f.x - shp.width as i32 / 2,
            dy: f.y - shp.height as i32 / 2,
            image: Image::new(f.width, f.height, rgba),
        })
    }

    fn load(
        lib: &Library,
        ini: &Ini,
        theater: &super::TheaterInfo,
        name: &str,
        pal: Palette,
        sequence: Option<(&str, usize, usize)>,
    ) -> Option<Self> {
        let end = ini.get(name, "End").or_else(|| {
            if ini.get(name, "LoopCount").is_some_and(|v| v.trim() == "-1") {
                ini.get(name, "LoopEnd")
            } else {
                None
            }
        });
        Self::load_range(lib, ini, theater, name, pal, sequence, end)
    }

    fn load_range(
        lib: &Library,
        ini: &Ini,
        theater: &super::TheaterInfo,
        name: &str,
        pal: Palette,
        sequence: Option<(&str, usize, usize)>,
        end: Option<&str>,
    ) -> Option<Self> {
        let (file, first, length, rate) = if let Some((file, start, count)) = sequence {
            (file.to_owned(), start, Some(count), 900)
        } else {
            let stem = ini.get(name, "Image").unwrap_or(name).trim();
            let file = if flag_yes(ini.get(name, "Theater")) {
                resolve_shp(lib, stem, true, theater)?
            } else {
                format!("{}.shp", stem.to_ascii_lowercase())
            };
            let rate = ini
                .get(name, "Rate")
                .and_then(|v| v.trim().parse::<u32>().ok())
                .filter(|v| *v > 0)
                .unwrap_or(900);
            let first = ini
                .get(name, "Start")
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            let length = end
                .and_then(|v| v.trim().parse::<usize>().ok())
                .and_then(|end| end.checked_sub(first))
                .filter(|n| *n > 0);
            (file, first, length, rate)
        };
        let bytes = lib.read(&file).ok()?;
        let shp = Shp::parse(&bytes).ok()?;
        let n = shp.frame_count().checked_sub(first)?;
        let count = n.min(length.unwrap_or(n));
        if count == 0 {
            return None;
        }
        let bounds = (first..first + count)
            .map(|i| {
                let (x, y, w, h) = shp.frame_bounds(i)?;
                let left = x - (shp.width / 2) as i32;
                let top = y - (shp.height / 2) as i32;
                Some([left, top, left + w as i32, top + h as i32])
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            bounds,
            running_frames: running::bank_width(ini, name, count),
            name: name.to_owned(),
            // The alternate unit palette has a single shade. It remains at
            // native brightness even for animations that sample ground light.
            above_fog: ini
                .get(name, "Layer")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("Top")),
            full_light: sequence.is_some()
                || flag_yes(ini.get(name, "UseNormalLight"))
                || flag_yes(ini.get(name, "AltPalette")),
            bytes,
            palette: pal,
            first,
            rate,
            normalized: sequence.is_none() && flag_yes(ini.get(name, "Normalized")),
            opacity: if flag_yes(ini.get(name, "Translucent")) {
                None
            } else {
                Some(fixed_alpha(ini.get(name, "Translucency")))
            },
            frames: (0..count).map(|_| OnceCell::new()).collect(),
        })
    }
}

struct Playing {
    event: CombatVisual,
    clip: Rc<Clip>,
    origin: Option<[i32; 3]>,
    animation_id: u64,
    animation_age: u32,
    interval: u32,
    delay: u32,
}

impl Playing {
    /// Simulation-owned animation visits already run on their own clock.
    /// Local effects keep the speed selected at the moment the clip started.
    fn frame(&self, age: u32) -> Option<usize> {
        if self.animation_id != 0 {
            return self.clip.index(age, false);
        }
        let frame = (age / self.interval) as usize;
        (frame < self.clip.frames.len()).then_some(frame)
    }

    fn age(&self, now: u32) -> Option<u32> {
        let mut elapsed = now.checked_sub(self.event.tick)?;
        if matches!(
            self.event.kind,
            CombatVisualKind::WarpArrival {
                defer_ring: true,
                ..
            }
        ) {
            elapsed = elapsed.checked_sub(1)?;
        }
        let visits = if self.animation_id == 0 {
            elapsed
        } else {
            self.animation_age
        };
        let age = visits.checked_sub(self.delay)?;
        Some(match self.event.kind {
            CombatVisualKind::InfantryDeathClip { sequence, .. } => sequence.image_age(age),
            _ => age,
        })
    }

    fn paint(&self, c: &mut Canvas, drawn: &mut Option<Vec<Drawn>>, view: &View<'_>) -> bool {
        let Some(age) = self.age(view.tick) else {
            return true;
        };
        let Some(frame) = self.frame(age) else {
            return false;
        };
        let e = self.event;
        let (wx, wy) = match self.origin {
            Some([x, y, z]) => {
                crate::motion::project_leptons(f64::from(x), f64::from(y), f64::from(z))
            }
            None => view.land.world_lifted(e.x, e.y, e.deck),
        };
        use rera21_match::battle::PowerPhase;
        let (dx, dy) = if let CombatVisualKind::Power(phase) = e.kind {
            let lift = match phase {
                PowerPhase::DominatorRise => crate::motion::height_pixels(750.0),
                PowerPhase::StormCloud { lift, .. } => i32::from(lift),
                PowerPhase::Curtain | PowerPhase::Shield | PowerPhase::IonBlast(_) => {
                    crate::motion::height_pixels(5.0)
                }
                _ => 0,
            };
            (0, -lift)
        } else if matches!(e.kind, CombatVisualKind::CratePickup(_)) {
            (0, -crate::motion::height_pixels(200.0))
        } else if e.kind == CombatVisualKind::BuildingDeath && self.origin.is_some() {
            // Each blast has its own simulated world position.
            (0, 0)
        } else {
            center(e.footprint.0, e.footprint.1)
        };
        let at = view.on_canvas((wx + dx, wy + dy));
        let lit = Some((view, view.ground(e.x, e.y)));
        paint_at(c, drawn, &self.clip, e.target, frame, at, lit);
        true
    }

    /// Smoke in the air passes behind the structures in front of it.
    fn paint_smoke(
        &self,
        c: &mut Canvas,
        drawn: &mut Option<Vec<Drawn>>,
        [x, y, z]: [i32; 3],
        view: &View<'_>,
        walls: &crate::canvas::depth::Walls,
    ) -> bool {
        let Some(age) = self.age(view.tick) else {
            return true;
        };
        let Some(frame) = self.frame(age) else {
            return false;
        };
        let world = crate::motion::project_leptons(f64::from(x), f64::from(y), f64::from(z));
        let at = view.on_canvas(world);
        let e = self.event;
        paint_frame(
            drawn,
            &self.clip,
            e.target,
            frame,
            at,
            c.field_size(),
            |image, left, top| {
                let mut shown = std::borrow::Cow::Borrowed(image);
                walls.clip_from(&mut shown, (left, top), at.1, || {
                    crate::motion::height_pixels(f64::from(z))
                });
                let gain = self.clip.gain(view, view.ground(e.x, e.y));
                c.blit_animation(&shown, left, top, gain);
            },
        );
        true
    }
}

struct Drawn {
    id: u32,
    clip: Rc<Clip>,
    frame: usize,
    x: i32,
    y: i32,
}

fn paint(
    canvas: &mut Canvas,
    drawn: &mut Option<Vec<Drawn>>,
    clip: &Rc<Clip>,
    id: u32,
    frame: usize,
    x: i32,
    y: i32,
) {
    paint_at(canvas, drawn, clip, id, frame, (x, y), None);
}

fn paint_at(
    canvas: &mut Canvas,
    drawn: &mut Option<Vec<Drawn>>,
    clip: &Rc<Clip>,
    id: u32,
    frame: usize,
    at: (i32, i32),
    surface: Option<(&View<'_>, (i32, i32, u8))>,
) {
    paint_frame(
        drawn,
        clip,
        id,
        frame,
        at,
        canvas.field_size(),
        |image, left, top| {
            let gain = surface.map_or(4096, |(view, cell)| clip.gain(view, cell));
            canvas.blit_animation(image, left, top, gain);
        },
    );
}

fn paint_frame(
    drawn: &mut Option<Vec<Drawn>>,
    clip: &Rc<Clip>,
    id: u32,
    frame: usize,
    (x, y): (i32, i32),
    (width, height): (i32, i32),
    draw: impl FnOnce(&Image, i32, i32),
) {
    let Some(slot) = clip.frames.get(frame) else {
        return;
    };
    // Skip cold offscreen frames before allocating palettes or decoding pixels.
    if slot.get().is_none()
        && let Some(&[l, t, r, b]) = clip.bounds.get(frame)
        && (x + l >= width || y + t >= height || x + r <= 0 || y + b <= 0)
    {
        return;
    }
    let Some(cel) = slot.get_or_init(|| clip.decode(frame)) else {
        return;
    };
    let left = x + cel.dx;
    let top = y + cel.dy;
    if left >= width
        || top >= height
        || left + cel.image.w as i32 <= 0
        || top + cel.image.h as i32 <= 0
    {
        return;
    }
    draw(&cel.image, left, top);
    let Some(drawn) = drawn else { return };
    drawn.push(Drawn {
        id,
        clip: Rc::clone(clip),
        frame: clip.first + frame,
        x,
        y,
    });
}

// All opening twinkles share the same start tick and source animation.
struct OreTwinkles {
    clip: Rc<Clip>,
    cells: Vec<(i32, i32)>,
}

#[derive(Clone, Copy)]
pub(crate) enum Attachment {
    Controlled,
    Drain,
    Permanent,
}

/// Separate holds can overlap while an earlier instance plays its exit frames.
#[derive(Clone, Copy)]
struct Placement {
    key: AnimationKey,
    cell: [i32; 2],
    began: u32,
    released: Option<u32>,
}

#[derive(Default)]
struct Placements {
    serial: u32,
    instances: Vec<Placement>,
}

impl Placements {
    fn begin(&mut self, cell: [i32; 2], now: u32) {
        self.release(now);
        self.serial = self.serial.wrapping_add(1);
        self.instances.push(Placement {
            key: AnimationKey::Placement(self.serial),
            cell,
            began: now,
            released: None,
        });
    }

    fn release(&mut self, now: u32) {
        if let Some(last) = self.instances.last_mut() {
            last.released.get_or_insert(now);
        }
    }

    /// Input can leave targeting via cancel, loss of charge, or a new tool.
    fn sync(&mut self, held: Option<([i32; 2], u32)>, now: u32) {
        let current = self
            .instances
            .last()
            .filter(|p| p.released.is_none())
            .map(|p| (p.cell, p.began));
        if current != held {
            self.release(now);
            if let Some((cell, began)) = held {
                self.begin(cell, began);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Effects {
    hidden: hidden::Hidden,
    ore_twinkles: Option<OreTwinkles>,
    debris: debris::Debris,
    airborne: paradrop::Airborne,
    falling: Vec<falling::Loss>,
    fall_shadow: OnceCell<super::CachedSprite>,
    berserk: OnceCell<Option<[u8; 3]>>,
    curtain: [OnceCell<Option<[u8; 3]>>; 2],
    markers: mission::Markers,
    bursts: impacts::Bursts,
    detail: detail::ParticleDetail,
    particles: particles::Clouds,
    rounds: rounds::Rounds,
    smudges: HashMap<u16, Option<Cel>>,
    pub(super) rubble: HashMap<u16, Option<super::CachedSprite>>,
    wakes: wakes::Wakes,
    waterlines: sinking::Waterlines,
    clips: HashMap<String, Option<Rc<Clip>>>,
    grips: HashMap<usize, Option<Rc<Clip>>>,
    nuclear: nuclear::Missiles,
    /// Death animations that the contact animations are drawn over.
    victims: Vec<Playing>,
    /// Drawn before the falling wrecks, which stay visible in front.
    behind_wrecks: Vec<Playing>,
    ground: Vec<Playing>,
    infantry_bodies: Vec<Playing>,
    runners: Vec<running::Runner>,
    active: Vec<Playing>,
    top: Vec<Playing>,
    drawn: Option<Vec<Drawn>>,
    fires: Option<Vec<Option<Rc<Clip>>>>,
    bomb: Option<Option<Rc<Clip>>>,
    attached: [Option<Option<Rc<Clip>>>; 3],
    link_frames: Option<u32>,
    control_offsets: Box<[(String, ControlOffsets)]>,
    flicker: u32,
    chrono_source: Option<Option<(Rc<Clip>, usize, usize)>>,
    placements: Placements,
    sounds: Vec<(AnimationKey, Rc<Clip>, (i32, i32))>,
    audible_attachments: [bool; 3],
}

// Once confirmed, finish the current pass through the authored loop and
// play the remaining frames. Retain any partially elapsed frame.
fn source_frame(step: usize, release: Option<usize>, start: usize, end: usize) -> usize {
    let held = release.map_or(step, |s| s.min(step));
    let current = if held < end {
        held
    } else {
        start + (held - start) % (end - start)
    };
    current + (step - held)
}

/// Time until a planted charge goes off, and the time it had at first.
#[derive(Clone, Copy)]
pub(crate) struct Fuse {
    pub left: u32,
    pub duration: u32,
}

impl Fuse {
    /// Six pictures count down, and each has a second one to flicker with.
    fn frame(self, tick: u32, rate: u32) -> usize {
        let stage = self.duration.saturating_sub(self.left) / (self.duration / 6).max(1);
        let phase = (tick / rate.max(1)) & 1;
        (stage.min(5) * 2 + phase) as usize
    }
}

pub(crate) fn death_name<'a>(rules: &'a Ini, section: &str, code: u8) -> Option<&'a str> {
    let key = match code {
        3 => "InfantryExplode",
        4 => "FlamingInfantry",
        5 => {
            return rules
                .section("Animations")?
                .get(1)
                .map(|row| row.1.as_str());
        }
        6 => "InfantryHeadPop",
        7 => "InfantryNuked",
        8 => "InfantryVirus",
        9 => "InfantryMutate",
        10 => "InfantryBrute",
        _ => return None,
    };
    rules.get(section, key)
}

fn fire_offsets(ini: &Ini, name: &str) -> Vec<(i32, i32)> {
    let mut points = Vec::new();
    for n in 0..8 {
        let Some(raw) = ini.get(name, &format!("DamageFireOffset{n}")) else {
            break;
        };
        let mut fields = raw
            .split([',', '.'])
            .filter_map(|v| v.trim().parse::<i16>().ok());
        let (Some(x), Some(y)) = (fields.next(), fields.next()) else {
            break;
        };
        if (x, y) == (0, 0) {
            break;
        }
        points.push((i32::from(x), i32::from(y)));
    }
    points
}

fn fire_clip(ini: &Ini, name: &str, count: u32) -> DamageFireClip {
    let number = |key| {
        ini.get(name, key)
            .and_then(|s| s.trim().parse::<u32>().ok())
    };
    let visible = if flag_yes(ini.get(name, "Shadow")) {
        count / 2
    } else {
        count
    };
    let end = number("End").unwrap_or(visible).min(visible);
    let start = number("Start").unwrap_or(0);
    let frames = end.saturating_sub(start);
    DamageFireClip {
        frames,
        ticks_per_frame: steps_per_frame(number("Rate").filter(|&n| n > 0).unwrap_or(900)),
        loop_start: number("LoopStart").unwrap_or(start).saturating_sub(start),
        loop_end: number("LoopEnd")
            .unwrap_or(end)
            .saturating_sub(start)
            .min(frames),
        loops: ini
            .get(name, "LoopCount")
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(1),
    }
}

/// The screen offset is converted to a world displacement before projection.
/// Truncating the absolute position preserves the cell seam on either side.
fn fire_position((x, y): (i32, i32), (dx, dy): (i32, i32)) -> (i32, i32) {
    let u = (2 * dy + dx) * 256 / 60;
    let v = (2 * dy - dx) * 256 / 60;
    let sx = (x - y) * 30;
    let sy = (x + y) * 15;
    (
        (sx * 256 + (u - v) * 30) / 256 - sx,
        ((sy - 15) * 256 + (u + v) * 15) / 256 - sy,
    )
}

fn center(w: i32, h: i32) -> (i32, i32) {
    ((w - h) * 15, (w + h - 2) * 15 / 2)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ControlOffsets {
    ring: i32,
    link: i32,
}

impl Default for ControlOffsets {
    fn default() -> Self {
        Self {
            ring: 140,
            link: 70,
        }
    }
}

impl ControlOffsets {
    /// Round absolute heights independently. These attachments are separate
    /// from the selection bracket and from one another.
    pub(crate) fn lifts(self, z: i32) -> (i32, i32) {
        use crate::motion::height_pixels;
        let base = height_pixels(f64::from(z));
        let lift = |h: i32| height_pixels(f64::from(z) + f64::from(h)) - base;
        (lift(self.ring), lift(self.link))
    }
}

impl Effects {
    pub(super) fn with_controls(rules: &Ini, profile: &str) -> Self {
        let mut offsets: Vec<_> = rules
            .sections()
            .filter_map(|(name, fields)| {
                let mut values = ControlOffsets::default();
                for (key, raw) in fields {
                    let field = if key.eq_ignore_ascii_case("MindControlRingOffset") {
                        &mut values.ring
                    } else if key.eq_ignore_ascii_case("LeptonMindControlOffset") {
                        &mut values.link
                    } else {
                        continue;
                    };
                    if let Ok(n) = raw.trim().parse() {
                        *field = n;
                    }
                }
                (values != ControlOffsets::default()).then(|| (name.to_ascii_uppercase(), values))
            })
            .collect();
        offsets.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        Self {
            // The base game displays links only for a selected controller.
            // In the expansion a fresh capture or a selected captive also
            // exposes the link, even with a zero-length capture flash.
            link_frames: (!profile.eq_ignore_ascii_case(rera21_profiles::classic::RA2.id)).then(
                || {
                    rules
                        .get("CombatDamage", "MindControlAttackLineFrames")
                        .and_then(|s| s.trim().parse().ok())
                        .unwrap_or(20)
                },
            ),
            control_offsets: offsets.into_boxed_slice(),
            ..Self::default()
        }
    }
}

impl Art {
    pub(crate) fn control_offsets(&self, kind: &str) -> ControlOffsets {
        let offsets = &self.effects.control_offsets;
        offsets
            .binary_search_by(|(id, _)| {
                id.bytes().cmp(kind.bytes().map(|b| b.to_ascii_uppercase()))
            })
            .map(|i| offsets[i].1)
            .unwrap_or_default()
    }

    pub(crate) fn enable_effect_report(&mut self) {
        self.effects.drawn.get_or_insert_with(Vec::new);
    }

    pub(crate) fn animation_sources(
        &self,
    ) -> impl Iterator<Item = (AnimationKey, &str, (i32, i32))> {
        self.effects
            .sounds
            .iter()
            .map(|(key, clip, pos)| (*key, clip.name.as_str(), *pos))
    }

    pub(crate) fn reset_effect_report(&mut self) {
        self.effects.sounds.clear();
        if let Some(drawn) = &mut self.effects.drawn {
            drawn.clear();
        }
    }

    pub(crate) fn expire_combat_effects(&mut self, now: u32) {
        let keep = |p: &Playing| p.age(now).is_none_or(|age| p.frame(age).is_some());
        self.effects.victims.retain(keep);
        self.effects.behind_wrecks.retain(keep);
        self.effects.ground.retain(keep);
        self.effects.infantry_bodies.retain(keep);
        self.effects.runners.retain(|r| r.alive(now));
        self.effects.active.retain(keep);
        self.effects.top.retain(keep);
        self.effects.wakes.expire(now);
        self.effects.airborne.expire(now);
        self.expire_strikes(now);
    }

    pub(crate) fn infantry_bodies(&self) -> impl Iterator<Item = (usize, bool, (i32, i32))> + '_ {
        self.effects
            .infantry_bodies
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let [x, y, z] = p.origin?;
                let world = crate::motion::project_leptons(x.into(), y.into(), z.into());
                Some((i, p.event.deck != 0, world))
            })
    }

    pub(crate) fn paint_infantry_body(
        &mut self,
        c: &mut Canvas,
        index: usize,
        at: (i32, i32),
        view: &View<'_>,
    ) {
        let fx = &mut self.effects;
        let p = &fx.infantry_bodies[index];
        let Some(frame) = p.age(view.tick).and_then(|age| p.frame(age)) else {
            return;
        };
        let e = p.event;
        let lit = Some((view, view.ground(e.x, e.y)));
        paint_at(c, &mut fx.drawn, &p.clip, e.target, frame, at, lit);
    }

    pub(crate) fn drew_effect(&self, name: &str, first: usize) -> bool {
        self.effects
            .drawn
            .iter()
            .flatten()
            .any(|d| d.frame >= first && d.clip.name.eq_ignore_ascii_case(name))
    }

    pub(crate) fn effect_report(&self) -> Vec<(u32, &str, usize, i32, i32)> {
        self.effects
            .drawn
            .iter()
            .flatten()
            .map(|d| (d.id, d.clip.name.as_str(), d.frame, d.x, d.y))
            .collect()
    }

    /// The grapple sheet contains both the attacker and its arms. It has
    /// three banks of eight hull directions and ten poses per direction.
    pub(crate) fn paint_grapple(
        &mut self,
        c: &mut Canvas,
        lib: &Library,
        view: &View<'_>,
        host: &UnitDto,
        pose: &Pose,
        grip: rera21_match::battle::GrapplePose,
    ) {
        let house = view
            .session
            .and_then(|s| s.campaign_unit_house(grip.attacker));
        let team = self.owner_for_slot(grip.side, house).paint(self).0;
        let clip = self.effects.grips.entry(team).or_insert_with(|| {
            let palette = self.house_palettes.get(team)?.clone();
            let mut clip = Clip::load(lib, &self.art_ini, &self.theater, "SQDG", palette, None)?;
            if clip.frames.len() < 3 * 8 * 10 {
                return None;
            }
            clip.full_light = flag_yes(self.art_ini.get("SQDG", "UseNormalLight"));
            Some(Rc::new(clip))
        });
        let Some(clip) = clip else { return };
        let facing = view
            .session
            .and_then(|s| s.render_body_yaw32(host.id))
            .map_or(pose.facing, crate::motion::map_facing_from_yaw32);
        let frame =
            (usize::from(grip.bank) * 8 + usize::from(facing % 8)) * 10 + usize::from(grip.stage);
        paint_at(
            c,
            &mut self.effects.drawn,
            clip,
            host.id,
            frame,
            (pose.x, pose.y),
            Some((view, view.ground(host.x, host.y))),
        );
    }

    /// ColorAdd entries are packed RGB565 channels in declaration order.
    fn color_add(&self, field: &str) -> Option<[u8; 3]> {
        let index = self
            .rules
            .get("AudioVisual", field)?
            .trim()
            .parse::<usize>()
            .ok()?;
        let (_, value) = self.rules.section("ColorAdd")?.get(index)?;
        let mut channels = value.split(',').map(|v| v.trim().parse::<u8>().ok());
        Some([
            channels.next()??.min(31) << 3,
            channels.next()??.min(63) << 2,
            channels.next()??.min(31) << 3,
        ])
    }

    pub(crate) fn berserk_color(&self) -> Option<[u8; 3]> {
        *self
            .effects
            .berserk
            .get_or_init(|| self.color_add("BerserkColor"))
    }

    pub(crate) fn curtain_color(&self, force: bool) -> Option<[u8; 3]> {
        *self.effects.curtain[usize::from(force)].get_or_init(|| {
            self.color_add(if force {
                "ForceShieldColor"
            } else {
                "IronCurtainColor"
            })
        })
    }

    fn power_clip(
        &mut self,
        lib: &Library,
        phase: rera21_match::battle::PowerPhase,
    ) -> Option<Rc<Clip>> {
        use rera21_match::battle::PowerPhase::*;
        let (field, variant) = match phase {
            Curtain => ("IronCurtainInvokeAnim", 0),
            Shield => ("ForceShieldInvokeAnim", 0),
            DominatorRise => ("DominatorFirstAnim", 0),
            DominatorStrike => ("DominatorSecondAnim", 0),
            StormCloud { variant, .. } => ("WeatherConClouds", variant),
            StormBolt { variant, .. } => ("WeatherConBolts", variant?),
            StormImpact { .. } => ("WeatherConBoltExplosion", 0),
            MissileLaunch => ("NukeTakeOff", 0),
            WarheadIntro => return self.clip(lib, "NUKEBALL"),
            Warhead => {
                let wh = self.rules.get("SpecialWeapons", "NukeWarhead")?.trim();
                let list = self.rules.get(wh, "AnimList")?;
                let name = list.split(',').next()?.trim().to_owned();
                return self.clip(lib, &name);
            }
            IonBlast(_) => ("IonBlast", 0),
            Mutate => return None,
            Reveal | ShieldFading | StormApproaching | StormStart | SpyCamera => {
                return None;
            }
        };
        let name = rera21_match::rules::general_animations(
            field,
            self.effect_animation(lib.profile(), field)?,
        )
        .nth(usize::from(variant))?;
        if let Some(clip) = self.effects.clips.get(name) {
            return clip.clone();
        }
        let name = name.to_owned();
        self.clip(lib, &name)
    }

    fn clip_palette(&self, lib: &Library, key: &str) -> Option<Palette> {
        if flag_yes(self.art_ini.get(key, "AltPalette")) {
            self.palette.clone()
        } else {
            let name = if key.eq_ignore_ascii_case("BOMBCURS") {
                "mousepal.pal"
            } else {
                "anim.pal"
            };
            lib.read(name).ok().and_then(|p| Palette::parse(&p).ok())
        }
    }

    fn clip(&mut self, lib: &Library, name: &str) -> Option<Rc<Clip>> {
        let key = name.trim();
        if let Some(cached) = self.effects.clips.get(key) {
            return cached.clone();
        }
        let clip = self
            .clip_palette(lib, key)
            .and_then(|p| Clip::load(lib, &self.art_ini, &self.theater, key, p, None))
            .map(Rc::new);
        self.effects.clips.insert(key.to_owned(), clip.clone());
        clip
    }

    fn mutation_clip(&mut self, lib: &Library, owner: super::Owner) -> Option<Rc<Clip>> {
        let name = death_name(&self.rules, lib.profile().animation_section(), 9)?.trim();
        let paint = owner.paint(self);
        let key = format!("{name}:MakeInfantry:{}", paint.0);
        if let Some(cached) = self.effects.clips.get(&key) {
            return cached.clone();
        }
        // The final cels contain the new infantry, so the entire sequence
        // uses the owning house's unit palette, including the initial flash.
        let palette = self.house_palettes.get(paint.0)?.clone();
        let clip = Clip::load(lib, &self.art_ini, &self.theater, name, palette, None).map(Rc::new);
        self.effects.clips.insert(key, clip.clone());
        clip
    }

    fn infantry_end(
        &mut self,
        lib: &Library,
        tid: &str,
        owner: super::Owner,
        code: u8,
        wet: bool,
    ) -> Option<Rc<Clip>> {
        let team = owner.paint(self);
        let key = format!("{tid}:Die{code}:{wet}:{}", team.0);
        if let Some(cached) = self.effects.clips.get(&key) {
            return cached.clone();
        }
        let art_name =
            resolve_art_section(&self.art_ini, &resolve_rules_image(&self.rules, tid), tid);
        let seq_section = self.art_ini.get(&art_name, "Sequence")?;
        let (dry, water) = if code == 1 {
            ("Die1", "WetDie1")
        } else {
            ("Die2", "WetDie2")
        };
        let seq = parse_seq(
            wet.then(|| self.art_ini.get(seq_section, water))
                .flatten()
                .or_else(|| self.art_ini.get(seq_section, dry))?,
        );
        let stem = resolve_image_stem(&self.art_ini, &self.rules, &art_name, tid, &self.theater);
        let file = resolve_shp(lib, &stem, false, &self.theater)?;
        let clip = Clip::load(
            lib,
            &self.art_ini,
            &self.theater,
            &key,
            self.house_palettes.get(team.0)?.clone(),
            Some((&file, seq.start, seq.frames)),
        )
        .map(Rc::new);
        self.effects.clips.insert(key, clip.clone());
        clip
    }

    /// Resolve names in the active ruleset after applying map overrides.
    fn effect_animation(&self, profile: ProfileId, key: &str) -> Option<&str> {
        let name = self.rules.get(profile.animation_section(), key)?.trim();
        (!name.is_empty() && !name.eq_ignore_ascii_case("none")).then_some(name)
    }

    fn chrono_clip(&mut self, lib: &Library, key: &str) -> Option<Rc<Clip>> {
        let name = self.effect_animation(lib.profile(), key)?;
        if let Some(cached) = self.effects.clips.get(name) {
            return cached.clone();
        }
        let name = name.to_owned();
        self.clip(lib, &name)
    }

    /// Releasing a held animation plays the frames following LoopEnd.
    /// Only End or the SHP frame count bounds the full sequence.
    fn held_clip(&self, lib: &Library, field: &str) -> Option<(Rc<Clip>, usize, usize)> {
        let name = self.effect_animation(lib.profile(), field)?;
        let palette = self.clip_palette(lib, name)?;
        let clip = Clip::load_range(
            lib,
            &self.art_ini,
            &self.theater,
            name,
            palette,
            None,
            self.art_ini.get(name, "End"),
        )?;
        let index = |key| {
            self.art_ini
                .get(name, key)
                .and_then(|v| v.trim().parse::<usize>().ok())
        };
        let n = clip.frames.len();
        let start = index("LoopStart")
            .unwrap_or(0)
            .saturating_sub(clip.first)
            .min(n - 1);
        let end = index("LoopEnd")
            .map_or(n, |v| v.saturating_sub(clip.first))
            .clamp(start + 1, n);
        Some((Rc::new(clip), start, end))
    }

    pub(crate) fn begin_chrono_source(&mut self, cell: [i32; 2], now: u32) {
        self.effects.placements.begin(cell, now);
    }

    pub(crate) fn release_chrono_source(&mut self, now: u32) {
        self.effects.placements.release(now);
    }

    /// An active placement loops until confirmation. Its exit sequence
    /// overlaps the first frames of the transfer fields.
    pub(crate) fn paint_chrono_source(
        &mut self,
        c: &mut Canvas,
        lib: &Library,
        land: &Terrain,
        cam: (i32, i32),
        placement: Option<([i32; 2], u32)>,
        now: u32,
    ) {
        self.effects.placements.sync(placement, now);
        if self.effects.placements.instances.is_empty() {
            return;
        }
        if self.effects.chrono_source.is_none() {
            self.effects.chrono_source = Some(self.held_clip(lib, "ChronoPlacement"));
        }
        let fx = &mut self.effects;
        let Some(Some((clip, start, end))) = &fx.chrono_source else {
            fx.placements.instances.clear();
            return;
        };
        let span = steps_per_frame(clip.rate);
        fx.placements.instances.retain(|p| {
            let step = (now.saturating_sub(p.began) / span) as usize;
            let stop = p
                .released
                .map(|t| (t.saturating_sub(p.began) / span) as usize);
            let frame = source_frame(step, stop, *start, *end);
            if frame >= clip.frames.len() {
                return false;
            }
            let (wx, wy) = land.world(p.cell[0], p.cell[1]);
            let pos = (556 + wx - cam.0, 480 + wy - cam.1);
            fx.sounds.push((p.key, Rc::clone(clip), pos));
            paint(c, &mut fx.drawn, clip, 0, frame, pos.0, pos.1);
            true
        });
    }

    pub(crate) fn note_combat_effect(
        &mut self,
        lib: &Library,
        event: CombatVisual,
        tid: Option<&str>,
        loss: Option<&rera21_match::battle::debris::Loss>,
        land: Option<&Terrain>,
    ) {
        let clip = match event.kind {
            CombatVisualKind::Power(phase) => self.power_clip(lib, phase),
            // Self-warp and sphere relocation use the same configured ring
            // at both endpoints. Audio distinguishes arrival from departure.
            CombatVisualKind::WarpOut(_) | CombatVisualKind::WarpArrival { .. } => {
                self.chrono_clip(lib, "WarpOut")
            }
            CombatVisualKind::WarpAway => self.chrono_clip(lib, "WarpAway"),
            // These events have no animation here. The water pass draws the hull
            // of a sinking ship.
            CombatVisualKind::ReactorTransfer { .. }
            | CombatVisualKind::TurretMotion { .. }
            | CombatVisualKind::ControlTaken { .. }
            | CombatVisualKind::ControlReleased
            | CombatVisualKind::ControlOverload
            | CombatVisualKind::RotaryReport { .. }
            | CombatVisualKind::Crushed
            | CombatVisualKind::WallCrushed { .. }
            | CombatVisualKind::VehicleCrushed
            | CombatVisualKind::UnitCreated
            | CombatVisualKind::ChargeAttached
            | CombatVisualKind::Restored
            | CombatVisualKind::ShipSinking
            | CombatVisualKind::CrashStarted
            | CombatVisualKind::CrashImpact
            | CombatVisualKind::Promoted { .. }
            | CombatVisualKind::BunkerWalls { .. } => return,
            CombatVisualKind::ChronoSparkle(_) => self.chrono_clip(lib, "ChronoSparkle1"),
            CombatVisualKind::InfantryRemains { .. } => tid.and_then(|name| self.clip(lib, name)),
            CombatVisualKind::WreckSmoke(_) => self.clip(lib, "SGRYSMK1"),
            CombatVisualKind::ChronoBlast { destination } => self.chrono_clip(
                lib,
                if destination {
                    "ChronoBlastDest"
                } else {
                    "ChronoBlast"
                },
            ),
            CombatVisualKind::AirborneInfantryDeath(fall) => {
                if let Some(land) = land {
                    self.note_air_loss_blast(lib, event, land, fall);
                }
                if let Some(tid) = tid {
                    self.note_fall(lib, event, tid, fall);
                }
                return;
            }
            CombatVisualKind::BridgeBlast | CombatVisualKind::CratePickup(_) => {
                tid.and_then(|name| self.clip(lib, name))
            }
            CombatVisualKind::ImpactDebris if tid.is_none() => {
                if let Some(loss) = loss {
                    self.note_metallic(lib, event, loss);
                }
                return;
            }
            CombatVisualKind::AirLoss { .. }
            | CombatVisualKind::WreckImpact { .. }
            | CombatVisualKind::ImpactDebris
            | CombatVisualKind::VehicleDeath
            | CombatVisualKind::BuildingDeath => tid
                .zip(loss)
                .and_then(|(id, plan)| self.combat_loss_prepared(lib, event, id, plan)),
            CombatVisualKind::InfantryMutation { owner, house, .. } => {
                self.mutation_clip(lib, self.owner_for_slot(owner, house))
            }
            CombatVisualKind::InfantryDeath {
                house,
                code: code @ (1 | 2),
                ..
            } => {
                let wet = event.deck == 0
                    && land.is_some_and(|l| {
                        l.surface(event.x, event.y) == crate::terrain::SURFACE_WATER
                    });
                let owner = self.owner_for_slot(event.side, house);
                tid.and_then(|id| self.infantry_end(lib, id, owner, code, wet))
            }
            CombatVisualKind::InfantryDeath { code, .. }
            | CombatVisualKind::InfantryDeathClip { code, .. } => {
                let Some(name) = death_name(&self.rules, lib.profile().animation_section(), code)
                    .map(str::to_owned)
                else {
                    return;
                };
                self.clip(lib, &name)
            }
        };
        if let Some(clip) = clip {
            let playing = Playing {
                event,
                interval: clip.playback_interval(self.animation_speed),
                clip,
                origin: match event.kind {
                    CombatVisualKind::WarpOut(position)
                    | CombatVisualKind::ChronoSparkle(position)
                    | CombatVisualKind::WreckSmoke(position)
                    | CombatVisualKind::InfantryRemains { position, .. }
                    | CombatVisualKind::InfantryDeath { position, .. }
                    | CombatVisualKind::InfantryDeathClip { position, .. }
                    | CombatVisualKind::InfantryMutation { position, .. }
                    | CombatVisualKind::WarpArrival { position, .. } => Some(position),
                    _ => loss.map(|l| l.origin),
                },
                animation_id: match event.kind {
                    CombatVisualKind::InfantryDeathClip { animation, .. }
                    | CombatVisualKind::InfantryRemains { animation, .. }
                    | CombatVisualKind::InfantryMutation { animation, .. }
                    | CombatVisualKind::Power(rera21_match::battle::PowerPhase::StormCloud {
                        animation,
                        ..
                    })
                    | CombatVisualKind::Power(rera21_match::battle::PowerPhase::StormBolt {
                        animation,
                        ..
                    })
                    | CombatVisualKind::Power(rera21_match::battle::PowerPhase::StormImpact {
                        animation,
                    })
                    | CombatVisualKind::Power(rera21_match::battle::PowerPhase::IonBlast(
                        animation,
                    )) => animation,
                    _ => loss.map_or(0, |l| l.explosion_id),
                },
                animation_age: 0,
                delay: 0,
            };
            if playing.clip.running_frames > 0
                && let (Some(land), Some(position)) = (land, playing.origin)
                && matches!(
                    event.kind,
                    CombatVisualKind::InfantryDeath { .. }
                        | CombatVisualKind::InfantryDeathClip { .. }
                )
            {
                self.effects.runners.push(running::Runner::new(
                    playing.clip,
                    event.tick,
                    event.target,
                    position,
                    land,
                ));
                return;
            }
            match event.kind {
                CombatVisualKind::WreckSmoke(_) | CombatVisualKind::AirLoss { .. } => {
                    self.effects.behind_wrecks.push(playing)
                }
                CombatVisualKind::WreckImpact { .. }
                | CombatVisualKind::VehicleDeath
                | CombatVisualKind::BuildingDeath => {
                    self.effects.victims.push(playing);
                }
                CombatVisualKind::WarpOut(_)
                | CombatVisualKind::WarpArrival { .. }
                | CombatVisualKind::InfantryRemains { .. }
                | CombatVisualKind::WarpAway => self.effects.ground.push(playing),
                CombatVisualKind::InfantryDeath { code: 1 | 2, .. } => {
                    self.effects.infantry_bodies.push(playing)
                }
                CombatVisualKind::InfantryDeath { .. }
                | CombatVisualKind::InfantryDeathClip { .. }
                    if !playing.clip.above_fog =>
                {
                    self.effects.victims.push(playing)
                }
                _ if playing.clip.above_fog => self.effects.top.push(playing),
                _ => self.effects.active.push(playing),
            }
        }
    }

    pub(crate) fn start_ore_twinkles(
        &mut self,
        lib: &Library,
        session: &mut rera21_match::battle::BattleSession,
    ) {
        let mut cells = Vec::new();
        session.drain_ore_twinkles(|x, y| cells.push((x, y)));
        if cells.is_empty() {
            return;
        }
        let Some(name) = session.ore_twinkle_animation() else {
            return;
        };
        if let Some(clip) = self.clip(lib, name) {
            self.effects.ore_twinkles = Some(OreTwinkles { clip, cells });
        }
    }

    pub(crate) fn paint_ground_effects(&mut self, c: &mut Canvas, view: &View<'_>) {
        let fx = &mut self.effects;
        fx.ground.retain(|p| p.paint(c, &mut fx.drawn, view));
        fx.paint_markers(c, view, mission::Layer::Ground);
        if let Some(twinkles) = &fx.ore_twinkles {
            let Some(frame) = twinkles.clip.index(view.tick, false) else {
                fx.ore_twinkles = None;
                return;
            };
            for &(x, y) in &twinkles.cells {
                let at = view.on_canvas(view.land.world_lifted(x, y, 0));
                let lit = Some((view, view.ground(x, y)));
                paint_at(c, &mut fx.drawn, &twinkles.clip, 0, frame, at, lit);
            }
        }
    }

    pub(crate) fn paint_combat(&mut self, c: &mut Canvas, view: &View<'_>) {
        self.paint_ground_contacts(c, view);
        let fx = &mut self.effects;
        fx.falling
            .retain_mut(|loss| loss.paint(c, &mut fx.drawn, view));
        fx.runners.retain(|r| r.paint(c, &mut fx.drawn, view));
        fx.active.retain(|p| p.paint(c, &mut fx.drawn, view));
        fx.paint_markers(c, view, mission::Layer::Objects);
    }

    /// The body of a hovering unit falls level unless its type allows it to tilt.
    pub(crate) fn tilts_in_fall(&self, id: &str) -> bool {
        super::flag_yes(self.rules.get(id, "TiltCrashJumpjet"))
    }

    pub(crate) fn paint_behind_wrecks(
        &mut self,
        c: &mut Canvas,
        view: &View<'_>,
        walls: &crate::canvas::depth::Walls,
    ) {
        let fx = &mut self.effects;
        fx.behind_wrecks.retain(|p| {
            if let CombatVisualKind::WreckSmoke(position) = p.event.kind {
                p.paint_smoke(c, &mut fx.drawn, position, view, walls)
            } else {
                p.paint(c, &mut fx.drawn, view)
            }
        });
    }

    pub(crate) fn paint_top_effects(&mut self, c: &mut Canvas, view: &View<'_>) {
        let fx = &mut self.effects;
        fx.top.retain(|p| p.paint(c, &mut fx.drawn, view));
        fx.paint_markers(c, view, mission::Layer::Top);
    }

    pub(crate) fn control_link_frames(&self) -> Option<u32> {
        self.effects.link_frames
    }

    pub(crate) fn paint_attached(
        &mut self,
        c: &mut Canvas,
        lib: &Library,
        id: u32,
        tick: u32,
        pos: (i32, i32),
        kind: Attachment,
    ) {
        let index = kind as usize;
        if self.effects.attached[index].is_none() {
            let key = match kind {
                Attachment::Controlled => "ControlledAnimationType",
                Attachment::Drain => "DrainAnimationType",
                Attachment::Permanent => "PermaControlledAnimationType",
            };
            let name = self
                .rules
                .get("CombatDamage", key)
                .map(|s| s.trim().to_owned());
            self.effects.audible_attachments[index] = name.as_ref().is_some_and(|name| {
                ["StartSound", "Report", "StopSound"]
                    .iter()
                    .any(|key| self.art_ini.get(name, key).is_some())
            });
            self.effects.attached[index] = Some(name.and_then(|n| self.clip(lib, &n)));
        }
        if let Some(Some(clip)) = &self.effects.attached[index]
            && let Some(frame) = clip.index(tick, true)
        {
            if self.effects.audible_attachments[index] {
                self.effects.sounds.push((
                    AnimationKey::Attachment(id, index as u8),
                    Rc::clone(clip),
                    pos,
                ));
            }
            paint(c, &mut self.effects.drawn, clip, id, frame, pos.0, pos.1);
        }
    }

    pub(crate) fn paint_charge(
        &mut self,
        c: &mut Canvas,
        lib: &Library,
        id: u32,
        tick: u32,
        fuse: Fuse,
        pos: (i32, i32),
    ) {
        if self.effects.bomb.is_none() {
            self.effects.flicker = self
                .rules
                .get("CombatDamage", "IvanIconFlickerRate")
                .and_then(|v| v.parse().ok())
                .unwrap_or(8);
            self.effects.bomb = Some(self.clip(lib, "BOMBCURS"));
        }
        let fx = &mut self.effects;
        if let Some(Some(clip)) = &fx.bomb {
            let frame = fuse.frame(tick, fx.flicker).min(clip.frames.len() - 1);
            paint(c, &mut fx.drawn, clip, id, frame, pos.0, pos.1);
        }
    }

    pub(crate) fn bind_damage_fires(
        session: &mut BattleSession,
        lib: &Library,
        rules: &Ini,
        art: &Ini,
    ) {
        session.configure_damage_fires(
            |section, key| rules.get(section, key),
            |name| {
                let image = art
                    .get(name, "Image")
                    .unwrap_or(name)
                    .trim()
                    .to_ascii_lowercase();
                let frames = lib
                    .read(&format!("{image}.shp"))
                    .ok()
                    .and_then(|bytes| Shp::parse(&bytes).ok().map(|shp| shp.frame_count() as u32))
                    .unwrap_or(0);
                fire_clip(art, name, frames)
            },
            |tid| {
                let name = resolve_art_section(art, &resolve_rules_image(rules, tid), tid);
                fire_offsets(art, &name)
            },
        );
        session.configure_structure_loops(|tid| {
            let name = resolve_art_section(art, &resolve_rules_image(rules, tid), tid);
            super::building::LOOP_KEYS
                .iter()
                .filter(|key| {
                    art.get(&name, key).is_some_and(|v| {
                        !v.trim().is_empty()
                            && !v.eq_ignore_ascii_case("none")
                            && !v.eq_ignore_ascii_case("<none>")
                    })
                })
                .count()
        });
    }

    pub(crate) fn paint_damage_fires(
        &mut self,
        c: &mut Canvas,
        lib: &Library,
        unit: &UnitDto,
        session: &BattleSession,
        pos: (i32, i32),
    ) {
        let mut flames = session.damage_fires(unit.id).peekable();
        if flames.peek().is_none() {
            return;
        }
        if self.effects.fires.is_none() {
            let sprites = session
                .damage_fire_types()
                .map(|name| self.clip(lib, name))
                .collect();
            self.effects.fires = Some(sprites);
        }
        let fx = &mut self.effects;
        let Some(fires) = fx.fires.as_ref().filter(|v| !v.is_empty()) else {
            return;
        };
        for flame in flames {
            let Some(Some(clip)) = fires.get(flame.style) else {
                continue;
            };
            let (dx, dy) = fire_position((unit.x, unit.y), flame.offset);
            let at = (pos.0 + dx, pos.1 + dy);
            fx.sounds
                .push((AnimationKey::Fire(flame.animation), Rc::clone(clip), at));
            paint(
                c,
                &mut fx.drawn,
                clip,
                unit.id,
                flame.frame as usize,
                at.0,
                at.1,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrono_effects_follow_the_active_rules_section_and_map() {
        let mut art = Art::bare_beams_host();
        art.rules = Ini::parse(
            b"[AudioVisual]\nWarpOut=EXIT\nChronoPlacement=SITE\n[General]\nWarpOut=RING\nChronoPlacement=AREA\n",
        )
        .unwrap();
        assert_eq!(
            art.effect_animation(ProfileId::Ra2, "WarpOut"),
            Some("EXIT")
        );
        assert_eq!(
            art.effect_animation(ProfileId::Yuri, "WarpOut"),
            Some("RING")
        );
        assert_eq!(
            art.effect_animation(ProfileId::Ra2, "ChronoPlacement"),
            Some("SITE")
        );
        assert_eq!(
            art.effect_animation(ProfileId::Yuri, "ChronoPlacement"),
            Some("AREA")
        );
        art.rules
            .merge(&Ini::parse(b"[audiovisual]\nwarpout=None\n[general]\nWarpOut=ALT\n").unwrap());
        assert_eq!(art.effect_animation(ProfileId::Ra2, "WarpOut"), None);
        assert_eq!(
            art.effect_animation(ProfileId::Yuri, "WarpOut"),
            Some("ALT")
        );
    }

    #[test]
    fn named_effects_and_death_clocks_resolve_the_same_map_sections() {
        let mut art = Art::bare_beams_host();
        let mut text = String::new();
        let keys = [
            "InfantryExplode",
            "FlamingInfantry",
            "InfantryHeadPop",
            "InfantryNuked",
            "WeatherConClouds",
            "WeatherConBolts",
            "WeatherConBoltExplosion",
            "NukeTakeOff",
            "IronCurtainInvokeAnim",
            "IonBlast",
            "Wake",
            "Behind",
            "MoveFlash",
        ];
        for (section, name) in [("AudioVisual", "First"), ("General", "Second")] {
            text.push_str(&format!("[{section}]\n"));
            for key in keys {
                text.push_str(&format!("{key}={name}\n"));
            }
        }
        art.rules = Ini::parse(text.as_bytes()).unwrap();
        for (profile, name) in [(ProfileId::Ra2, "First"), (ProfileId::Yuri, "Second")] {
            for key in keys {
                assert_eq!(art.effect_animation(profile, key), Some(name));
            }
            for code in [3, 4, 6, 7] {
                assert_eq!(
                    death_name(&art.rules, profile.animation_section(), code),
                    Some(name)
                );
            }
        }
        art.rules
            .merge(&Ini::parse(b"[AudioVisual]\nWake=None\n[General]\nWake=Trail\n").unwrap());
        assert_eq!(art.effect_animation(ProfileId::Ra2, "Wake"), None);
        assert_eq!(art.effect_animation(ProfileId::Yuri, "Wake"), Some("Trail"));
    }

    #[test]
    #[ignore = "requires both local game profiles in RERA21_ASSETS"]
    fn mounted_lightning_and_death_effects_bind_in_both_games() {
        use rera21_match::battle::PowerPhase::*;
        let root = std::path::PathBuf::from(std::env::var_os("RERA21_ASSETS").unwrap());
        for id in ["ra2", "yuri"] {
            let mut lib = Library::open(std::slice::from_ref(&root), id).unwrap();
            lib.select_theater("temperate").unwrap();
            let rules = crate::art::load_ini_chain(&lib, lib.rules_ini_names());
            let mut art = Art::new(&lib, id, "temperate", rules);
            let map = Ini::parse(
                b"[Houses]\n0=West\n1=East\n[West]\nColor=Gold\n[East]\nColor=DarkBlue\n",
            )
            .unwrap();
            art.bind_house_palettes(&map, |name| Some(if name == "West" { 3 } else { 5 }));
            for slot in [3, 5] {
                let event = CombatVisual {
                    target: slot,
                    tick: 1,
                    side: 1,
                    x: 2,
                    y: 2,
                    deck: 0,
                    footprint: (1, 1),
                    kind: CombatVisualKind::InfantryDeath {
                        house: Some(slot),
                        code: 1,
                        position: [512, 512, 0],
                    },
                };
                art.note_combat_effect(&lib, event, Some("E1"), None, None);
                let paint = art.owner_for_slot(1, Some(slot)).paint(&art);
                let clip = &art.effects.infantry_bodies.last().unwrap().clip;
                assert_eq!(clip.palette, art.house_palettes[paint.0]);
            }
            let [west, east] = art.effects.infantry_bodies.as_slice() else {
                panic!("missing death clips")
            };
            assert!((0..west.clip.frames.len()).any(|frame| {
                west.clip.decode(frame).unwrap().image.pixels
                    != east.clip.decode(frame).unwrap().image.pixels
            }));
            for phase in [
                StormCloud {
                    variant: 0,
                    lift: 0,
                    animation: 1,
                },
                StormBolt {
                    variant: Some(0),
                    sound: None,
                    animation: 2,
                },
                StormImpact { animation: 3 },
                Curtain,
                MissileLaunch,
                IonBlast(4),
            ] {
                let clip = art
                    .power_clip(&lib, phase)
                    .unwrap_or_else(|| panic!("{id} {phase:?}"));
                assert!(clip.decode(clip.frames.len() / 2).is_some());
            }
            for key in [
                "InfantryExplode",
                "FlamingInfantry",
                "InfantryHeadPop",
                "InfantryNuked",
                "Wake",
                "Behind",
                "MoveFlash",
            ] {
                let name = art.effect_animation(lib.profile(), key).unwrap().to_owned();
                let clip = art
                    .clip(&lib, &name)
                    .unwrap_or_else(|| panic!("{id} {key}"));
                assert!(clip.decode(clip.frames.len() / 2).is_some());
            }
        }
    }

    #[test]
    fn control_link_frames_follow_the_profile() {
        use rera21_profiles::classic::{RA2, YURI};
        let mut art = Art::bare_beams_host();
        let ini = Ini::parse(b"[CombatDamage]\nMindControlAttackLineFrames=3\n").unwrap();
        for (profile, expanded) in [(RA2.id, false), (YURI.id, true)] {
            art.effects = Effects::with_controls(&ini, profile);
            assert_eq!(art.control_link_frames(), expanded.then_some(3));
        }
    }

    #[test]
    fn control_ring_uses_world_height_and_ignores_health_strip_adjustments() {
        let mut ini = Ini::parse(b"[Tank]\nMindControlRingOffset=30\nLeptonMindControlOffset=120\n[Other]\nPixelSelectionBracketDelta=9\n[Zero]\nMindControlRingOffset=0\n").unwrap();
        ini.merge(
            &Ini::parse(b"[TANK]\nmindcontrolringoffset=348\nleptonmindcontroloffset=0\nPixelSelectionBracketDelta=12\n")
                .unwrap(),
        );
        let mut art = Art::bare_beams_host();
        art.effects = Effects::with_controls(&ini, rera21_profiles::classic::YURI.id);
        assert_eq!(art.control_offsets("tank").lifts(208), (50, 0));
        assert_eq!(art.control_offsets("Other").lifts(208), (20, 10));
        assert_eq!(art.control_offsets("ZERO").lifts(208), (0, 10));
        assert_eq!(
            art.control_offsets("Other").lifts(624).0,
            crate::motion::height_pixels(764.) - crate::motion::height_pixels(624.)
        );
    }

    #[test]
    fn damage_fire_art_excludes_shadow_bank_and_projects_each_socket_in_world_space() {
        let ini = Ini::parse(b"[F]\nRate=450\nShadow=yes\nLoopCount=-1\n").unwrap();
        let clip = fire_clip(&ini, "F", 60);
        assert_eq!((clip.frames, clip.ticks_per_frame, clip.loops), (30, 2, -1));
        assert_eq!(fire_position((53, 68), (-20, 32)), (-20, 16));
        assert_eq!(fire_position((53, 68), (3, 12)), (4, -4));
    }

    #[test]
    #[ignore = "requires a local game data directory in RERA21_ASSETS"]
    fn mounted_animation_uses_the_declared_palette_and_shading() {
        let root = std::path::PathBuf::from(std::env::var_os("RERA21_ASSETS").unwrap());
        let lib = Library::open(&[root], "yuri").unwrap();
        let rules = crate::art::load_ini_chain(&lib, lib.rules_ini_names());
        let mut art = Art::new(&lib, "yuri", "urban", rules);
        let (placement, start, end) = art.held_clip(&lib, "ChronoPlacement").unwrap();
        assert_eq!((start, end), (11, 17));
        let bytes = lib.read("chronoar.shp").unwrap();
        assert_eq!(
            placement.frames.len(),
            Shp::parse(&bytes).unwrap().frame_count()
        );
        assert!(placement.frames.len() > end);
        let reward = art.clip(&lib, "MONEY").unwrap();
        assert_eq!(reward.playback_interval(4), 3);
        assert_eq!(reward.playback_interval(3), 2);
        assert_eq!(reward.playback_interval(6), reward.playback_interval(9));
        let cloud = art.clip(&lib, "WCCLOUD1").unwrap();
        assert_eq!(&cloud.palette, art.palette.as_ref().unwrap());
        assert!(cloud.full_light);
        let explosion = art.clip(&lib, "TWLT070").unwrap();
        assert!(explosion.full_light);
        let wake = art.clip(&lib, "WAKE1").unwrap();
        assert!(!wake.full_light);
        assert_eq!(
            wake.palette,
            Palette::parse(&lib.read("anim.pal").unwrap()).unwrap()
        );
    }

    #[test]
    fn placement_cancel_reselect_and_confirm_preserve_independent_tails() {
        let mut active = Placements::default();
        active.begin([8, 4], 30);
        let first = active.instances[0].key;
        active.sync(Some(([8, 4], 30)), 62);
        assert_eq!(active.instances.len(), 1);
        assert_eq!(active.instances[0].released, None);
        active.sync(None, 64);
        active.sync(None, 65);
        assert_eq!(active.instances[0].released, Some(64));
        active.begin([8, 4], 65);
        active.begin([9, 7], 65);
        assert_eq!(active.instances.len(), 3);
        assert_ne!(first, active.instances[1].key);
        assert_ne!(active.instances[1].key, active.instances[2].key);
        assert_eq!(active.instances[1].released, Some(65));
        assert_eq!(active.instances[2].released, None);
        active.release(72);
        active.sync(None, 73);
        assert_eq!(active.instances[2].released, Some(72));
    }

    #[test]
    fn targeting_animation_releases_without_restarting_or_cutting_the_tail() {
        assert_eq!(source_frame(16, None, 11, 17), 16);
        assert_eq!(source_frame(17, None, 11, 17), 11);
        assert_eq!(source_frame(21, Some(15), 11, 17), 21);
        assert_eq!(source_frame(27, Some(21), 11, 17), 21);
        assert_eq!(source_frame(30, Some(21), 11, 17), 24);
    }

    #[test]
    fn translucent_sequences_keep_the_initial_flash_then_fade_in_quarters() {
        assert_eq!(
            [None, Some("25"), Some("50%"), Some("75")].map(fixed_alpha),
            [255, 192, 128, 64]
        );
        assert_eq!([0, 1, 2, 3].map(|f| frame_alpha(f, 4)), [255, 192, 128, 64]);
        for (count, changes) in [(15, [4, 7, 10]), (21, [5, 9, 13]), (26, [6, 11, 16])] {
            let steps: Vec<_> = (1..count)
                .filter(|&i| frame_alpha(i - 1, count) != frame_alpha(i, count))
                .collect();
            assert_eq!(steps, changes);
        }
    }

    #[test]
    fn clock_uses_six_pairs_and_global_flicker() {
        let frame = |tick, duration, left, rate| Fuse { left, duration }.frame(tick, rate);
        assert_eq!(frame(0, 450, 450, 8), 0);
        assert_eq!(frame(8, 450, 376, 8), 1);
        assert_eq!(frame(16, 450, 375, 8), 2);
        assert_eq!(frame(440, 450, 1, 8), 11);
        assert_eq!(frame(0, 1, 1, 0), 0);
    }

    #[test]
    fn radiation_resolves_through_rules_and_does_not_fall_back_to_gunfire() {
        let ini=Ini::parse(b"[General]\nInfantryNuked=Custom\nInfantryHeadPop=Head\n[Plant]\nDamageFireOffset0=-12,30\nDamageFireOffset1=0,0\nDamageFireOffset2=4,9").unwrap();
        assert_eq!(death_name(&ini, "General", 7), Some("Custom"));
        assert_eq!(death_name(&ini, "General", 6), Some("Head"));
        assert_eq!(death_name(&ini, "General", 0), None);
        assert_eq!(fire_offsets(&ini, "Plant"), [(-12, 30)]);
        assert_eq!(center(3, 2), (15, 22));
    }
}
