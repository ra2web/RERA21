//! Damage emitters and projectile trails use simulation time. Once released,
//! particles stay at their world positions independently of the source unit.
use super::{Art, Canvas, Clip, Ini, Library, Terrain, flag_yes, paint};
use crate::art::{KIND_BUILDING, KIND_VEHICLE, beam_world3_to_iso, parse_fire_flh};
use crate::scene::View;
use rera21_match::battle::UnitDto;
use std::{collections::HashMap, f64::consts::FRAC_1_SQRT_2, rc::Rc, str::FromStr};

#[derive(Default)]
pub(super) struct Clouds {
    plans: HashMap<String, Option<DamagePlan>>,
    sheets: Vec<ParticleSheet>,
    sources: HashMap<String, Option<Rc<Source>>>,
    emitters: HashMap<u32, Emitter>,
    puffs: Vec<Puff>,
    surface_puffs: Vec<Puff>,
    sparks: Vec<Spark>,
    fountains: Vec<Fountain>,
    tick: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SheetKind {
    Animation,
    Directional,
}

// A given name can refer to both an animation and a raw particle image.
// Cache misses and each distinct blend without allocating on a hit.
struct ParticleSheet {
    kind: SheetKind,
    name: String,
    opacity: u8,
    clip: Option<Rc<Clip>>,
}

fn with_opacity(clip: Rc<Clip>, opacity: u8) -> Rc<Clip> {
    if clip.opacity == Some(opacity) {
        return clip;
    }
    Rc::new(Clip {
        running_frames: 0,
        full_light: clip.full_light,
        above_fog: clip.above_fog,
        name: clip.name.clone(),
        bounds: clip.bounds.clone(),
        bytes: clip.bytes.clone(),
        palette: clip.palette.clone(),
        first: clip.first,
        rate: clip.rate,
        normalized: clip.normalized,
        opacity: Some(opacity),
        frames: (0..clip.frames.len()).map(|_| Default::default()).collect(),
    })
}

fn smoke_cell((x, y): (i32, i32), [dx, dy, _]: [i32; 3]) -> (i32, i32) {
    (
        x + dx.saturating_add(128).div_euclid(256),
        y + dy.saturating_add(128).div_euclid(256),
    )
}

struct DamagePlan {
    offset: (i32, i32),
    sparks: Vec<Rc<SparkStyle>>,
}

struct Emitter {
    hp: i32,
    seen: u32,
}

struct Source {
    surface: bool,
    clip: Rc<Clip>,
    // Direct projectile trailers use the animation clock. A particle's state
    // clock replaces the animation rate and must not multiply it a second time.
    state: Option<Smoke>,
}

struct Smoke {
    damaging: bool,
    life: u32,
    radius: f64,
    advance: u32,
    states: u32,
    velocity: f64,
    deceleration: f64,
}

struct Puff {
    projected: (i32, i32),
    cell: (i32, i32),
    source: Rc<Source>,
    owner: u32,
    born: u32,
}

pub(super) struct SparkStyle {
    damaging: bool,
    colors: Vec<[u8; 3]>,
    /// Two ends of the first color, which then replaces the head of `colors`.
    first: Option<[[u8; 3]; 2]>,
    /// Size of the light redrawn on every step while sparks are in the air.
    glow: u8,
    speed: f64,
    life: u32,
    count: u16,
    duration: u16,
    chance: f64,
    vx: f64,
    vy: f64,
    vz: f64,
    range: f64,
    gravity: f64,
}

struct Spark {
    cell: (i32, i32),
    offset: (i32, i32),
    style: Rc<SparkStyle>,
    velocity: (f64, f64, f64),
    born: u32,
}

/// Sparks thrown by one shot from a fixed point in the world. All draws are
/// made at the release from its own identity, so a redraw, a skipped frame and
/// a fast-forward show the same picture and no gameplay randomness is used.
struct Fountain {
    origin: [i32; 3],
    born: u32,
    style: Rc<SparkStyle>,
    jets: Vec<Jet>,
    /// Light level of each step. The last spark ends the list.
    glow: Vec<u8>,
}

struct Jet {
    velocity: [i32; 3],
    first: [u8; 3],
    born: u32,
    life: u32,
}

impl Jet {
    /// Steps already travelled. A new spark moves in the step that throws it.
    fn steps(&self, now: u32) -> Option<u32> {
        let steps = now.checked_sub(self.born)? + 1;
        (steps < self.life).then_some(steps)
    }
}

impl Spark {
    fn height(&self, age: u32) -> f64 {
        let t = f64::from(age);
        t * (self.velocity.2 - 0.5 * self.style.gravity * t)
    }
}

fn number<T: FromStr>(rules: &Ini, section: &str, key: &str, fallback: T) -> T {
    rules
        .get(section, key)
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(fallback)
}

fn ratio(value: Option<&str>, fallback: f64) -> f64 {
    let Some(value) = value.map(str::trim) else {
        return fallback;
    };
    let (value, scale) = value.strip_suffix('%').map_or((value, 1.), |n| (n, 100.));
    value
        .trim()
        .parse::<f64>()
        .ok()
        .map(|n| n / scale)
        .filter(|n| (0.0..=1.0).contains(n))
        .unwrap_or(fallback)
}

fn project(x: f64, y: f64, z: f64) -> (i32, i32) {
    beam_world3_to_iso(x, z * FRAC_1_SQRT_2, y)
}

// Visual variation is stable across redraws and consumes no gameplay randomness.
fn variation(id: u32, tick: u32, slot: u32) -> f64 {
    let mut value = id.wrapping_mul(2654435761) ^ tick.rotate_left(13) ^ slot;
    value ^= value >> 16;
    value = value.wrapping_mul(2246822519);
    value ^= value >> 13;
    f64::from(value) / (f64::from(u32::MAX) + 1.)
}

fn rgb(text: &str) -> Option<[u8; 3]> {
    let mut parts = text.split(',').map(|v| v.trim().parse().ok());
    Some([parts.next()??, parts.next()??, parts.next()??])
}

fn mix(a: [u8; 3], b: [u8; 3], share: f64) -> [u8; 3] {
    std::array::from_fn(|i| {
        (f64::from(a[i]) * (1. - share) + f64::from(b[i]) * share).round() as u8
    })
}

impl Smoke {
    fn read(rules: &Ini, system: &str, kind: &str, frames: usize) -> Option<Self> {
        let states = number(rules, kind, "EndStateAI", frames as u32).min(frames as u32);
        let advance = number(rules, kind, "StateAIAdvance", 1u32).max(1);
        let end = states.saturating_mul(advance);
        let mut life = number(rules, kind, "MaxEC", end);
        if flag_yes(rules.get(kind, "DeleteOnStateLimit")) {
            life = life.min(end);
        }
        if life == 0 || states == 0 {
            return None;
        }
        Some(Self {
            damaging: number(rules, kind, "Damage", 0i32) != 0,
            life,
            advance,
            states,
            radius: number(rules, system, "SpawnRadius", 0.),
            velocity: number(rules, kind, "Velocity", 0.),
            deceleration: number(rules, kind, "Deacc", 0.),
        })
    }

    fn frame(&self, age: u32) -> Option<usize> {
        (age < self.life).then(|| (age / self.advance).min(self.states - 1) as usize)
    }

    fn rise(&self, age: u32) -> i32 {
        let mut t = f64::from(age);
        if self.deceleration > 0. {
            t = t.min(self.velocity.max(0.) / self.deceleration);
        }
        project(0., 0., t * (self.velocity - 0.5 * self.deceleration * t)).1
    }
}

impl SparkStyle {
    fn read(rules: &Ini, system: &str, kind: &str) -> Option<Self> {
        let colors: Vec<[u8; 3]> = rules
            .get(kind, "ColorList")?
            .split('(')
            .skip(1)
            .filter_map(|s| rgb(s.split_once(')')?.0))
            .collect();
        let count = number(rules, system, "ParticleCap", 0u16);
        let life = number(rules, kind, "MaxEC", 0u32);
        if colors.len() < 2 || count == 0 || life == 0 {
            return None;
        }
        let start = |key| rules.get(kind, key).and_then(rgb).unwrap_or_default();
        let first = [start("StartColor1"), start("StartColor2")];
        let glow = if flag_yes(rules.get(system, "OneFrameLight")) {
            number(rules, system, "LightSize", 0u8).min(63)
        } else {
            0
        };
        Some(Self {
            damaging: number(rules, kind, "Damage", 0i32) != 0,
            colors,
            first: (first != [[0; 3]; 2]).then_some(first),
            glow,
            count,
            life,
            speed: number(rules, kind, "ColorSpeed", 0.),
            duration: number(rules, system, "SparkSpawnFrames", 1u16).max(1),
            chance: ratio(rules.get(system, "SpawnSparkPercentage"), 1.),
            vx: number(rules, kind, "XVelocity", 0.),
            vy: number(rules, kind, "YVelocity", 0.),
            vz: number(rules, kind, "MinZVelocity", 0.),
            range: number(rules, kind, "ZVelocityRange", 0.),
            gravity: number(rules, "AudioVisual", "Gravity", 0.),
        })
    }

    fn color(&self, age: u32) -> Option<[u8; 4]> {
        let step = f64::from(age) * self.speed;
        if age >= self.life || !(0.0..(self.colors.len() - 1) as f64).contains(&step) {
            return None;
        }
        let a = self.colors[step as usize];
        let b = self.colors[step as usize + 1];
        let mix = |i: usize| {
            (f64::from(a[i]) * (1. - step.fract()) + f64::from(b[i]) * step.fract()).round() as u8
        };
        Some([mix(0), mix(1), mix(2), 255])
    }

    /// A weapon's system named by `AttachedParticleSystem`.
    pub(super) fn attached(rules: &Ini, weapon: &str) -> Option<Rc<Self>> {
        if !flag_yes(rules.get(weapon, "UseSparkParticles")) {
            return None;
        }
        let system = rules.get(weapon, "AttachedParticleSystem")?.trim();
        Self::system(rules, system)
    }

    pub(super) fn system(rules: &Ini, system: &str) -> Option<Rc<Self>> {
        if !rules
            .get(system, "BehavesLike")?
            .trim()
            .eq_ignore_ascii_case("Spark")
        {
            return None;
        }
        Self::read(rules, system, rules.get(system, "HoldsWhat")?.trim()).map(Rc::new)
    }

    /// Lift above the origin. Gravity is applied before each move and again
    /// to the distance moved.
    fn lift(&self, speed: i32, steps: u32) -> i32 {
        let n = f64::from(steps);
        (n * (f64::from(speed) - self.gravity * (n + 3.) / 2.)) as i32
    }

    fn fountain(self: &Rc<Self>, owner: u32, born: u32, origin: [i32; 3], floor: i32) -> Fountain {
        // Neighbouring draws set neighbouring sparks apart, so the sequence
        // needs better mixing than one lookup per effect.
        let mut state = (u64::from(owner) << 32) | u64::from(born);
        let mut draw = || {
            state = state.wrapping_add(11_400_714_819_323_198_485);
            let mut z = (state ^ (state >> 30)).wrapping_mul(13_787_848_793_156_543_929);
            z = (z ^ (z >> 27)).wrapping_mul(10_723_151_780_598_845_931);
            ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
        };
        let half = u32::from(self.count / 2);
        let mut jets = Vec::new();
        for frame in 0..u32::from(self.duration) {
            // The last frame always throws, whatever the odds were before it.
            if draw() > self.chance && frame + 1 != u32::from(self.duration) {
                continue;
            }
            for _ in 0..half + (draw() * f64::from(half)) as u32 {
                let mut spread = |limit: f64| ((draw() * 2. - 1.) * limit) as i32;
                let (vx, vy) = (spread(self.vx), spread(self.vy));
                let vz = (self.vz + draw() * self.range) as i32;
                let blend = draw();
                let first = self.first.map_or(self.colors[0], |[a, b]| mix(a, b, blend));
                let life = (1..self.life)
                    .find(|&n| origin[2] + self.lift(vz, n) <= floor)
                    .unwrap_or(self.life);
                jets.push(Jet {
                    velocity: [vx, vy, vz],
                    first,
                    born: born + frame,
                    life,
                });
            }
        }
        let end = jets
            .iter()
            .map(|j| j.born + j.life - 1)
            .max()
            .unwrap_or(born);
        // The light wanders between two sizes for as long as sparks are thrown.
        let mut phase = 29;
        let glow = (born..end)
            .map(|now| {
                let step = if now - born < u32::from(self.duration) {
                    draw()
                } else {
                    1.
                };
                if step < 0.3 {
                    phase = (phase - 3).max(17);
                } else if step < 0.6 {
                    phase = (phase + 3).min(41);
                }
                let live = jets.iter().filter(|j| j.steps(now).is_some()).count();
                if live == 0 {
                    return 0;
                }
                let share = (live as f64 / f64::from(self.count)).clamp(0.4, 1.);
                ((share * f64::from(self.glow)) as i32 * (79 - phase) / 64) as u8
            })
            .collect();
        Fountain {
            origin,
            born,
            style: self.clone(),
            jets,
            glow,
        }
    }

    /// A spark cools through the listed colors and keeps the last one until it
    /// lands. Each color starts afresh once the previous step count is spent.
    fn cooled(&self, first: [u8; 3], steps: u32) -> [u8; 3] {
        let rate = self.speed + 0.025;
        let span = (1. / rate) as u32 + 1;
        let last = self.colors.len() - 2;
        let index = (steps / span) as usize;
        let (index, share) = if index > last {
            (last, 1.)
        } else {
            (index, f64::from(steps % span) * rate)
        };
        let from = if index == 0 {
            first
        } else {
            self.colors[index]
        };
        mix(from, self.colors[index + 1], share)
    }

    fn burst(self: &Rc<Self>, into: &mut Vec<Spark>, unit: &UnitDto, offset: (i32, i32), now: u32) {
        for index in 0..self.count {
            let draw = |slot: u32| variation(unit.id, now, u32::from(index) * 4 + slot);
            if draw(0) >= self.chance {
                continue;
            }
            into.push(Spark {
                cell: (unit.x, unit.y),
                offset,
                style: self.clone(),
                velocity: (
                    (draw(1) * 2. - 1.) * self.vx,
                    (draw(2) * 2. - 1.) * self.vy,
                    self.vz + draw(3) * self.range,
                ),
                born: now.saturating_add(u32::from(index % self.duration)),
            });
        }
    }
}

impl Puff {
    fn new(source: &Rc<Source>, owner: u32, born: u32, (x, z, y): (f64, f64, f64)) -> Self {
        let mut projected = crate::motion::project_leptons(x, y, z);
        // Projected height and animation rise must not move the light sample.
        let cell = |v: f64| (v as i32 + 128).div_euclid(256);
        if let Some(smoke) = &source.state {
            let shift = |slot| (variation(owner, born, slot) * 2. - 1.) * smoke.radius;
            let (dx, dy) = project(shift(0), shift(1), 0.);
            projected.0 += dx;
            projected.1 += dy;
        }
        Self {
            projected,
            cell: (cell(x), cell(y)),
            owner,
            born,
            source: source.clone(),
        }
    }

    fn sample(&self, age: u32) -> Option<(usize, i32)> {
        match &self.source.state {
            Some(smoke) => Some((smoke.frame(age)?, smoke.rise(age))),
            None => Some((self.source.clip.index(age, false)?, 0)),
        }
    }
}

impl Clouds {
    // Keep the queues bounded by the authored lifetimes even when a replay
    // advances many steps with drawing disabled.
    fn begin_step(&mut self, now: u32) -> bool {
        if self.tick == Some(now) {
            return false;
        }
        if self.tick.is_some_and(|last| now < last) {
            self.emitters.clear();
            self.sparks.clear();
            self.fountains.clear();
            self.puffs.clear();
            self.surface_puffs.clear();
        }
        self.tick = Some(now);
        let alive = |p: &Puff| {
            let age = now.saturating_sub(p.born);
            match &p.source.state {
                Some(smoke) => age < smoke.life,
                None => p.source.clip.index(age, false).is_some(),
            }
        };
        self.puffs.retain(alive);
        self.surface_puffs.retain(alive);
        self.fountains
            .retain(|f| (now.saturating_sub(f.born) as usize) < f.glow.len());
        self.sparks.retain(|s| {
            let age = now.saturating_sub(s.born);
            age < s.style.life
                && s.height(age) >= 0.0
                && f64::from(age) * s.style.speed < (s.style.colors.len() - 1) as f64
        });
        true
    }

    fn observe(&mut self, unit: &UnitDto, tid: &str, now: u32) {
        let Some(Some(plan)) = self.plans.get(tid) else {
            return;
        };
        // The battle owns damage smoke, including the hit that starts it.
        // Only transient sparks depend on the last observed health here.
        let state = self.emitters.entry(unit.id).or_insert(Emitter {
            hp: unit.hp,
            seen: now,
        });
        let mut offset = plan.offset;
        if unit.kind == KIND_BUILDING {
            offset.1 -= 15;
        }
        if unit.hp < state.hp {
            for style in &plan.sparks {
                style.burst(&mut self.sparks, unit, offset, now);
            }
        }
        state.hp = unit.hp;
        state.seen = now;
    }
}

impl Art {
    fn load_source(&mut self, lib: &Library, name: &str) -> Option<Rc<Source>> {
        let holds = self.rules.get(name, "HoldsWhat");
        let particle = holds.unwrap_or(name).trim();
        let behavior = self
            .rules
            .get(particle, "BehavesLike")
            .or_else(|| self.rules.get(name, "BehavesLike"));
        if behavior.is_some_and(|b| !b.trim().eq_ignore_ascii_case("Smoke"))
            || (holds.is_some() && behavior.is_none())
        {
            return None;
        }
        let Some(_) = behavior else {
            return Some(Rc::new(Source {
                surface: self
                    .art_ini
                    .get(name, "Layer")
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case("surface")),
                clip: self.clip(lib, name)?,
                state: None,
            }));
        };
        let particle = particle.to_owned();
        let image = self.rules.get(&particle, "Image")?.trim().to_owned();
        let mut clip = self.clip(lib, &image)?;
        let state = Smoke::read(&self.rules, name, &particle, clip.frames.len())?;
        // Some sheets have no animation entry. Give the particle its own
        // cached translucent frames without changing other uses of the sheet.
        let blend = self.rules.get(&particle, "Translucency");
        if blend.is_some() {
            clip = with_opacity(clip, super::fixed_alpha(blend));
        }
        Some(Rc::new(Source {
            surface: false,
            clip,
            state: Some(state),
        }))
    }

    fn particle_source(&mut self, lib: &Library, name: &str) -> Option<Rc<Source>> {
        if let Some(cached) = self.effects.particles.sources.get(name) {
            return cached.clone();
        }
        let source = self.load_source(lib, name);
        self.effects
            .particles
            .sources
            .insert(name.to_owned(), source.clone());
        source
    }

    fn damage_plan(&self, tid: &str) -> Option<DamagePlan> {
        let systems = self.rules.get(tid, "DamageParticleSystems")?;
        let (x, y, z) =
            parse_fire_flh(self.rules.get(tid, "DamageSmokeOffset")).unwrap_or_default();
        let mut plan = DamagePlan {
            offset: project(f64::from(x), f64::from(y), f64::from(z)),
            sparks: Vec::new(),
        };
        for system in systems.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let Some(kind) = self.rules.get(system, "HoldsWhat").map(str::trim) else {
                continue;
            };
            let behavior = self.rules.get(system, "BehavesLike").unwrap_or("").trim();
            if behavior.eq_ignore_ascii_case("Spark")
                && let Some(style) = SparkStyle::read(&self.rules, system, kind)
            {
                plan.sparks.push(Rc::new(style));
            }
        }
        (!plan.sparks.is_empty()).then_some(plan)
    }

    pub(crate) fn update_damage_sparks(&mut self, units: &[UnitDto], now: u32) {
        let clouds = &mut self.effects.particles;
        if !clouds.begin_step(now) {
            return;
        }
        for unit in units {
            if unit.hp <= 0 || !matches!(unit.kind, KIND_VEHICLE | KIND_BUILDING) {
                continue;
            }
            let Some(tid) = unit.type_id.as_deref() else {
                continue;
            };
            if !self.effects.particles.plans.contains_key(tid) {
                let plan = self.damage_plan(tid);
                self.effects.particles.plans.insert(tid.to_owned(), plan);
            }
            self.effects.particles.observe(unit, tid, now);
        }
        self.effects
            .particles
            .emitters
            .retain(|_, state| state.seen == now);
    }

    pub(super) fn stop_cell_sparks(&mut self, x: i32, y: i32, tick: u32) {
        for f in &mut self.effects.particles.fountains {
            let [ox, oy, _] = f.origin;
            if f.born > tick
                || ox.saturating_add(128).div_euclid(256) != x
                || oy.saturating_add(128).div_euclid(256) != y
            {
                continue;
            }
            // Fountains precompute their flight paths. Remove only emissions
            // which have yet to be born, letting airborne sparks cool normally.
            f.jets.retain(|j| j.born < tick);
            let end = f
                .jets
                .iter()
                .map(|j| j.born + j.life - 1)
                .max()
                .unwrap_or(f.born);
            f.glow.truncate((end - f.born) as usize);
        }
    }

    /// The muzzle is fixed in the world: a turn or a move leaves it behind.
    pub(super) fn throw_sparks(
        &mut self,
        style: &Rc<SparkStyle>,
        owner: u32,
        tick: u32,
        origin: [i32; 3],
        floor: i32,
    ) {
        self.effects
            .particles
            .fountains
            .push(style.fountain(owner, tick, origin, floor));
    }

    pub(crate) fn trail_particle(
        &mut self,
        lib: &Library,
        kind: &str,
        at: (f64, f64, f64),
        tick: u32,
        id: u32,
    ) {
        let kind = kind.trim();
        if kind.is_empty() {
            return;
        }
        if let Some(source) = self.particle_source(lib, kind) {
            let fx = &mut self.effects.particles;
            let queue = if source.surface {
                &mut fx.surface_puffs
            } else {
                &mut fx.puffs
            };
            queue.push(Puff::new(&source, id, tick, at));
        }
    }

    // A particle selects a physical SHP cel, including the direction bank.
    // It never runs the animation of the same name or inherits its palette.
    fn fire_sheet(&self, lib: &Library, name: &str, opacity: u8) -> Option<Rc<Clip>> {
        let palette = super::Palette::parse(&lib.read("anim.pal").ok()?).ok()?;
        let file = format!("{}.shp", name.to_ascii_lowercase());
        let mut clip = Clip::load(
            lib,
            &self.art_ini,
            &self.theater,
            name,
            palette,
            Some((&file, 0, usize::MAX)),
        )?;
        clip.opacity = Some(opacity);
        Some(Rc::new(clip))
    }

    /// Unloading emits particles in the simulation. The image cache has no
    /// lifetime clock of its own, and selling the source does not erase smoke.
    pub(crate) fn paint_gas(
        &mut self,
        c: &mut Canvas,
        lib: &Library,
        cam: (i32, i32),
        session: &rera21_match::battle::BattleSession,
    ) {
        for sample in session.visible_gas() {
            let Ok(name) = std::str::from_utf8(&sample.image) else {
                continue;
            };
            let name = name.trim_end_matches(char::from(0));
            if name.is_empty() {
                continue;
            }
            let Some(clip) = self.clip(lib, name) else {
                continue;
            };
            let [x, y, z] = sample.position;
            let (wx, wy) = crate::motion::project_leptons(f64::from(x), f64::from(y), f64::from(z));
            paint(
                c,
                &mut self.effects.drawn,
                &clip,
                0,
                sample.frame,
                556 + wx - cam.0,
                480 + wy - cam.1,
            );
        }
    }

    pub(crate) fn paint_world_particles(
        &mut self,
        c: &mut Canvas,
        lib: &Library,
        land: &Terrain,
        cam: (i32, i32),
        session: &rera21_match::battle::BattleSession,
    ) {
        let refinery = session.refinery_smoke().filter_map(|particle| {
            let (cx, cy) = smoke_cell(particle.cell, particle.offset);
            if !session.explored_cell(cx, cy) {
                return None;
            }
            let (x, y) = particle.cell;
            let [dx, dy, dz] = particle.offset;
            let floor = i32::from(land.z_at(x, y)) * 104 + land.rise(x, y, 0, 0);
            let position = [
                (x * 256).saturating_add(dx),
                (y * 256).saturating_add(dy),
                floor.saturating_add(dz),
            ];
            Some((
                SheetKind::Animation,
                particle.owner,
                particle.image,
                particle.damaging,
                position,
                usize::from(particle.frame),
                particle.translucency,
            ))
        });
        let damage = session.damage_smoke().map(|p| {
            (
                SheetKind::Animation,
                p.owner,
                p.image,
                p.damaging,
                p.position,
                usize::from(p.frame),
                p.translucency,
            )
        });
        let fire = session.visible_fire_particles().map(|p| {
            (
                SheetKind::Directional,
                0,
                p.image,
                true,
                p.position,
                p.frame,
                p.translucency,
            )
        });
        for (kind, owner, name, damaging, [x, y, z], frame, translucency) in
            refinery.chain(damage).chain(fire)
        {
            if !self.effects.detail.admits(damaging) {
                continue;
            }
            let (wx, wy) = crate::motion::project_leptons(f64::from(x), f64::from(y), f64::from(z));
            let opacity = super::opacity_for_percent(translucency);
            let index = self
                .effects
                .particles
                .sheets
                .iter()
                .position(|s| s.kind == kind && s.opacity == opacity && s.name == name)
                .unwrap_or_else(|| {
                    let clip = match kind {
                        SheetKind::Animation => {
                            self.clip(lib, name).map(|clip| with_opacity(clip, opacity))
                        }
                        SheetKind::Directional => self.fire_sheet(lib, name, opacity),
                    };
                    let cache = &mut self.effects.particles.sheets;
                    cache.push(ParticleSheet {
                        kind,
                        name: name.to_owned(),
                        opacity,
                        clip,
                    });
                    cache.len() - 1
                });
            let fx = &mut self.effects;
            if let Some(clip) = &fx.particles.sheets[index].clip {
                paint(
                    c,
                    &mut fx.drawn,
                    clip,
                    owner,
                    frame,
                    556 + wx - cam.0,
                    480 + wy - cam.1,
                );
            }
        }
        for spark in session.visible_overload_sparks() {
            if !self.effects.detail.admits(spark.damaging) {
                continue;
            }
            let [x, y, z] = spark.position;
            let (dx, dy) = crate::motion::project_leptons(f64::from(x), f64::from(y), f64::from(z));
            let (x, y) = (556 + dx - cam.0, 480 + dy - cam.1);
            if spark.light != 0 {
                self.effects.bursts.paint_light(c, spark.light, (x, y));
            } else {
                let [r, g, b] = spark.color;
                c.rect(x, y, 1, 1, [r, g, b, 255]);
            }
        }
    }

    fn paint_puffs(&mut self, c: &mut Canvas, view: &View<'_>, surface: bool) {
        let now = view.tick;
        let fx = &mut self.effects;
        let queue = if surface {
            &fx.particles.surface_puffs
        } else {
            &fx.particles.puffs
        };
        for p in queue {
            // A direct animation trailer has no particle type or particle gate.
            if p.source
                .state
                .as_ref()
                .is_some_and(|s| !fx.detail.admits(s.damaging))
            {
                continue;
            }
            let Some(age) = now.checked_sub(p.born) else {
                continue;
            };
            let Some((frame, rise)) = p.sample(age) else {
                continue;
            };
            let (x, y) = view.on_canvas(p.projected);
            // Direct trailers are animations. Particle types use their own
            // image and blend settings independently of animation lighting.
            let surface = p
                .source
                .state
                .is_none()
                .then(|| (view, view.ground(p.cell.0, p.cell.1)));
            super::paint_at(
                c,
                &mut fx.drawn,
                &p.source.clip,
                p.owner,
                frame,
                (x, y + rise),
                surface,
            );
        }
    }

    pub(crate) fn paint_surface_trails(&mut self, c: &mut Canvas, view: &View<'_>) {
        self.paint_puffs(c, view, true);
    }

    pub(crate) fn paint_particles(&mut self, c: &mut Canvas, view: &View<'_>) {
        self.paint_puffs(c, view, false);
        let (land, cam, now) = (view.land, view.cam, view.tick);
        let fx = &mut self.effects;
        for s in &fx.particles.sparks {
            if !fx.detail.admits(s.style.damaging) {
                continue;
            }
            let Some(age) = now.checked_sub(s.born) else {
                continue;
            };
            let Some(color) = s.style.color(age) else {
                continue;
            };
            let t = f64::from(age);
            let height = s.height(age);
            if height < 0. {
                continue;
            }
            let (dx, dy) = project(s.velocity.0 * t, s.velocity.1 * t, height);
            let (x, y) = view.on_canvas(land.world(s.cell.0, s.cell.1));
            let (x, y) = (x + s.offset.0, y + s.offset.1);
            c.rect(x + dx, y + dy, 1, 1, color);
        }
        for f in &fx.particles.fountains {
            if !fx.detail.admits(f.style.damaging) {
                continue;
            }
            let Some(&level) = now
                .checked_sub(f.born)
                .and_then(|age| f.glow.get(age as usize))
            else {
                continue;
            };
            let screen = |[x, y, z]: [i32; 3]| {
                let (wx, wy) =
                    crate::motion::project_leptons(f64::from(x), f64::from(y), f64::from(z));
                (556 + wx - cam.0, 480 + wy - cam.1)
            };
            if level != 0 {
                fx.bursts.paint_light(c, level, screen(f.origin));
            }
            for jet in &f.jets {
                let Some(steps) = jet.steps(now) else {
                    continue;
                };
                let [vx, vy, vz] = jet.velocity;
                let n = steps as i32;
                let [x, y, z] = f.origin;
                let (x, y) = screen([x + vx * n, y + vy * n, z + f.style.lift(vz, steps)]);
                let [r, g, b] = f.style.cooled(jet.first, steps);
                c.rect(x, y, 1, 1, [r, g, b, 255]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drifting_smoke_uses_its_own_visibility_cell() {
        assert_eq!(smoke_cell((49, 63), [-92, -208, 322]), (49, 62));
        assert_eq!(smoke_cell((49, 63), [-92, 208, 322]), (49, 64));
        assert_eq!(smoke_cell((8, 8), [-128, 127, 0]), (8, 8));
        assert_eq!(smoke_cell((8, 8), [-129, 128, 0]), (7, 9));
    }

    fn damage_smoke() -> Smoke {
        let rules = Ini::parse(b"[Emitter]\nSpawnFrames=10\nParticleCap=7\n[Smoke]\nMaxEC=80\nStateAIAdvance=4\nEndStateAI=20\nVelocity=9\nDeacc=.05\nDeleteOnStateLimit=yes\n").unwrap();
        Smoke::read(&rules, "Emitter", "Smoke", 20).unwrap()
    }

    fn power_plant() -> UnitDto {
        UnitDto {
            id: 7,
            side: 0,
            kind: KIND_BUILDING,
            x: 8,
            y: 8,
            type_id: Some("NAPOWR".into()),
            hp: 750,
            max_hp: Some(750),
            sight: None,
            sortie: false,
            stride: 0,
            stride_age: 0,
            air_height: 0,
            shared_control: false,
            flash_until: 0,
        }
    }

    #[test]
    fn smoke_uses_state_cadence_and_expires_at_end() {
        let smoke = damage_smoke();
        assert!(!smoke.damaging);
        assert_eq!(smoke.frame(3), Some(0));
        assert_eq!(smoke.frame(4), Some(1));
        assert_eq!(smoke.frame(79), Some(19));
        assert_eq!(smoke.frame(80), None);
        assert!(smoke.rise(40) < smoke.rise(20));
        assert_eq!(smoke.rise(0), 0);
    }

    #[test]
    fn damage_sparks_require_a_health_drop_and_age_without_paint() {
        let rules = Ini::parse(b"[AudioVisual]\nGravity=6\n[System]\nParticleCap=6\nSpawnSparkPercentage=1\n[Spark]\nColorList=(200,50,0),(0,0,0)\nMaxEC=500\nMinZVelocity=40\nColorSpeed=.25\n").unwrap();
        let style = SparkStyle::read(&rules, "System", "Spark").unwrap();
        assert_eq!(style.color(2), Some([100, 25, 0, 255]));
        assert_eq!(style.color(4), None);
        let mut clouds = Clouds::default();
        clouds.plans.insert(
            "NAPOWR".into(),
            Some(DamagePlan {
                offset: (0, 0),
                sparks: vec![Rc::new(style)],
            }),
        );
        let mut unit = power_plant();
        assert!(clouds.begin_step(3));
        clouds.observe(&unit, "NAPOWR", 3);
        assert!(clouds.sparks.is_empty());
        unit.hp = 300;
        assert!(clouds.begin_step(4));
        clouds.observe(&unit, "NAPOWR", 4);
        assert_eq!(clouds.sparks.len(), 6);
        assert!(!clouds.begin_step(4));
        unit.hp = 600;
        assert!(clouds.begin_step(8));
        clouds.observe(&unit, "NAPOWR", 8);
        assert!(clouds.sparks.is_empty());
        assert!(clouds.begin_step(0));
        assert!(clouds.emitters.is_empty());
    }

    #[test]
    fn thrown_sparks_fill_the_window_and_go_out_on_the_ground() {
        let rules = Ini::parse(
            b"[AudioVisual]\nGravity=6\n\
            [Tool]\nUseSparkParticles=yes\nAttachedParticleSystem=Weld\n\
            [Gun]\nAttachedParticleSystem=Weld\n\
            [Weld]\nHoldsWhat=Bead\nBehavesLike=Spark\nParticleCap=15\nSparkSpawnFrames=20\n\
            LightSize=25\nOneFrameLight=true\nSpawnSparkPercentage=.4\n\
            [Bead]\nMaxEC=500\nXVelocity=16\nYVelocity=16\nMinZVelocity=40\nZVelocityRange=15\n\
            ColorList=(0,128,255),(255,255,255),(200,200,150),(80,80,80),(0,0,0)\n\
            StartColor1=80,255,255\nStartColor2=255,255,100\nColorSpeed=.13\n",
        )
        .unwrap();
        assert!(SparkStyle::attached(&rules, "Gun").is_none());
        let style = SparkStyle::attached(&rules, "Tool").unwrap();
        for owner in 0..200 {
            let f = style.fountain(owner, 100, [1000, 2000, 592], 416);
            let again = style.fountain(owner, 100, [1000, 2000, 592], 416);
            assert_eq!((f.jets.len(), &f.glow), (again.jets.len(), &again.glow));
            let thrown = |step| f.jets.iter().filter(|j| j.born == step).count();
            assert!((100..119).all(|step| matches!(thrown(step), 0 | 7..=13)));
            assert!(
                (7..=13).contains(&thrown(119)),
                "the last step always throws"
            );
            for jet in &f.jets {
                let [x, y, z] = jet.velocity;
                assert!(x.abs() < 16 && y.abs() < 16 && (40..55).contains(&z));
                assert!(592 + style.lift(z, jet.life - 1) > 416);
                assert!(592 + style.lift(z, jet.life) <= 416);
                assert!((80..=255).contains(&jet.first[0]) && jet.first[1] == 255);
                assert_eq!(style.cooled(jet.first, 0), jet.first);
                assert_eq!(style.cooled(jet.first, 7), [255; 3]);
                assert_eq!(style.cooled(jet.first, 90), [0; 3]);
            }
            assert!((34..=40).contains(&f.glow.len()), "{}", f.glow.len());
            assert!(f.glow.iter().all(|&level| level <= 24));
            assert_ne!(f.glow[f.glow.len() - 1], 0);
        }
    }

    #[test]
    #[ignore = "requires RERA21_GAME_ROOT with the player's mounted game data"]
    fn mounted_damage_and_trails_use_real_sheets_and_survive_redraw() {
        check_damage_particles("yuri");
    }

    #[test]
    #[ignore = "requires RERA21_GAME_ROOT with the player's mounted RA2 data"]
    fn mounted_ra2_damage_particles() {
        check_damage_particles("ra2");
    }

    fn check_damage_particles(profile: &str) {
        let root = std::env::var_os("RERA21_GAME_ROOT").expect("set RERA21_GAME_ROOT");
        let lib = Library::open(&[root.into()], profile).unwrap();
        let mut art = Art::bare_beams_host();
        art.enable_effect_report();
        art.rules = crate::art::load_ini_chain(&lib, lib.rules_ini_names());
        art.art_ini = crate::art::load_ini_chain(&lib, lib.art_ini_names());
        let land =
            crate::terrain::test_terrain_with_map(16, 16, [0, 0, 16, 16], vec![(8, 8, 0, 13)]);
        let mut canvas = Canvas::new();
        for name in ["SGRYSMK1", "LGRYSMK1"] {
            assert!(art.clip(&lib, name).is_some());
        }
        let mut unit = power_plant();
        unit.hp = 350;
        art.update_damage_sparks(std::slice::from_ref(&unit), 0);
        assert!(art.effects.particles.puffs.is_empty());
        assert!(art.effects.particles.sparks.is_empty());
        unit.hp = 300;
        for _ in 0..2 {
            art.update_damage_sparks(std::slice::from_ref(&unit), 1);
        }
        assert!(art.effects.particles.puffs.is_empty());
        for x in [0, 120] {
            art.trail_particle(&lib, "SMOKEY2", (f64::from(x), 0., 0.), 1, unit.id);
        }
        assert_eq!(art.effects.particles.puffs.len(), 2);
        for _ in 0..2 {
            art.reset_effect_report();
            art.paint_particles(&mut canvas, &View::unlit(&land, (0, 0), 9));
            assert!(!art.drew_effect("SGRYSMK1", 2));
            assert_eq!(
                art.effect_report()
                    .iter()
                    .filter(|e| e.1 == "SMOKEY2")
                    .count(),
                2
            );
        }
        unit.hp = 100;
        art.update_damage_sparks(std::slice::from_ref(&unit), 10);
        art.reset_effect_report();
        art.paint_particles(&mut canvas, &View::unlit(&land, (0, 0), 18));
        assert!(!art.drew_effect("LGRYSMK1", 2));
        unit.hp = 750;
        art.update_damage_sparks(std::slice::from_ref(&unit), 19);
        art.update_damage_sparks(std::slice::from_ref(&unit), 120);
        assert!(art.effects.particles.puffs.is_empty());
    }
}
