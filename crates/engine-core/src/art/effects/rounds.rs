//! Fire-time effects. The impact animation has its own event and lifetime.
use super::{
    Art, Canvas, Clip, Library, Terrain, flag_yes, paint, resolve_art_section, resolve_rules_image,
};
use crate::art::{Owner, Paint};
use crate::canvas::{as_pixels, as_pixels_mut};
use crate::motion::{height_pixels, project_leptons};
use crate::scene::View;
use rera21_assets::{ini::Ini, pal::Palette};
use rera21_match::battle::{MaskedLaunch, MissileSample, RoundBatch, RoundHold, ShotDto, UnitDto};
use std::{cell::OnceCell, collections::HashMap, rc::Rc};

mod discharge;
use discharge::Discharge;

type Point = (i32, i32);
type World = (f64, f64, f64);

#[derive(Default)]
pub(super) struct Rounds {
    plans: HashMap<String, Vec<Option<CachedPlan>>>,
    palette: OnceCell<Option<Palette>>,
    flashes: Vec<Flash>,
    bolts: Vec<Discharge>,
    flying: Vec<Round>,
    lines: Vec<Segment>,
    contacts: Vec<(u32, u32, u8)>,
    hulls: HashMap<String, Option<Rc<str>>>,
}

enum CachedPlan {
    Common(Rc<Plan>),
    House(Vec<Option<Rc<Plan>>>),
}

#[derive(Default)]
struct Plan {
    flashes: Vec<Option<Rc<Clip>>>,
    offset: Point,
    body: Option<Rc<Clip>>,
    voxel: Option<FlightModel>,
    bolt: Option<bool>,
    rotates: bool,
    shadows: Vec<std::cell::OnceCell<crate::canvas::Image>>,
    smoke: Option<(String, u32)>,
    line: Option<Line>,
    sparks: Option<Rc<super::particles::SparkStyle>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlightKind {
    Surface,
    Air,
    Rocket,
}

struct FlightModel {
    model: String,
    kind: FlightKind,
    shadow: bool,
    /// The same colour for every owner. A rocket has the colour of its owner.
    paint: Option<Paint>,
}

impl FlightModel {
    fn projectile(art: &Ini, image: &str, shadow: bool) -> Option<Self> {
        if !flag_yes(art.get(image, "Voxel")) {
            return None;
        }
        let kind = if flag_yes(art.get(image, "Flat")) {
            FlightKind::Surface
        } else {
            FlightKind::Air
        };
        Some(Self {
            model: image.to_owned(),
            kind,
            shadow,
            paint: None,
        })
    }

    fn rocket(rules: &Ini, tid: &str, weapon: &str) -> Option<Self> {
        let model = rules.get(tid, "Spawns").and_then(stem)?;
        if !flag_yes(rules.get(weapon, "Spawner")) || !flag_yes(rules.get(model, "MissileSpawn")) {
            return None;
        }
        let family = ["V3Rocket", "DMisl", "CMisl"].into_iter().find(|family| {
            rules
                .get("General", &format!("{family}Type"))
                .is_some_and(|v| v.trim().eq_ignore_ascii_case(model))
        })?;
        let read = |key| {
            rules
                .get("General", &format!("{family}{key}"))
                .and_then(|v| v.trim().parse::<u16>().ok())
                .map(u32::from)
                .unwrap_or(0)
        };
        (read("Altitude") != 0).then(|| Self {
            model: model.to_owned(),
            shadow: !flag_yes(rules.get(model, "NoShadow")),
            kind: FlightKind::Rocket,
            paint: None,
        })
    }
}

struct Flash {
    id: u32,
    tick: u32,
    clock: u64,
    age: u32,
    at: Point,
    cell: Point,
    clip: Rc<Clip>,
}

impl Rounds {
    pub(super) fn sync_flashes(&mut self, mut age: impl FnMut(u64) -> Option<u32>) {
        self.flashes.retain_mut(|flash| {
            if flash.clock == 0 {
                return true;
            }
            let Some(current) = age(flash.clock) else {
                return false;
            };
            flash.age = current;
            true
        });
    }
}

struct Round {
    owner: Owner,
    slot: u8,
    sampled: bool,
    pending_launch: bool,
    drop_facing: Option<u8>,
    direction: Option<World>,
    id: u32,
    tracking: Option<(u32, u8)>,
    arc: Option<[i32; 4]>,
    tick: u32,
    duration: u32,
    elapsed: u32,
    held: u32,
    last_hold: u32,
    at: World,
    aim: World,
    plan: Rc<Plan>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Line {
    color: [u8; 3],
    decrement: u8,
}

struct Segment {
    a: Point,
    b: Point,
    depth_steps: i32,
    tick: u32,
    line: Line,
}

fn project(at: World) -> Point {
    project_leptons(at.0, at.2, at.1)
}

/// Analytic rounds share the physical height datum of sampled rounds.
fn flight_origin(land: &Terrain, x: i32, y: i32, deck: u8, altitude: u32) -> World {
    let levels = i32::from(land.z_at(x, y)) + i32::from(deck);
    (
        f64::from(x) * 256.0,
        f64::from(levels * 104 + land.rise(x, y, 0, 0)) + f64::from(altitude),
        f64::from(y) * 256.0,
    )
}

/// Shadow displacement is relative to the surface under the shot. A
/// descending shell may pass below that surface before it expires.
fn shadow_lift(land: &Terrain, (x, z, y): World) -> Option<i32> {
    let (x, y) = (x as i32, y as i32);
    let cx = (x + 128).div_euclid(256);
    let cy = (y + 128).div_euclid(256);
    let floor = i32::from(land.z_at(cx, cy)) * 104 + land.rise(cx, cy, x - cx * 256, y - cy * 256);
    let height = z - f64::from(floor);
    (height > 0.0).then(|| height_pixels(height))
}

fn unit(units: &[UnitDto], id: u32) -> Option<&UnitDto> {
    let index = units.binary_search_by_key(&id, |u| u.id).ok()?;
    units.get(index)
}

fn stem(raw: &str) -> Option<&str> {
    let name = raw.trim();
    (!name.is_empty()
        && !name.eq_ignore_ascii_case("none")
        && !name.eq_ignore_ascii_case("null")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
    .then_some(name)
}

#[derive(Clone, Copy)]
struct LaunchWeapon {
    occupied: bool,
    secondary: bool,
    elite: bool,
    numbered: Option<u16>,
}

impl LaunchWeapon {
    fn new(secondary: bool, rotary: Option<(u8, bool)>, gunner: Option<u8>, elite: bool) -> Self {
        let numbered = rotary
            .map(|(stage, _)| 2 * u16::from(stage) + u16::from(secondary))
            .or_else(|| gunner.map(u16::from));
        Self {
            occupied: false,
            secondary,
            elite: rotary.map_or(elite, |(_, promoted)| promoted),
            numbered,
        }
    }

    fn slot(self, rider: bool) -> usize {
        let index = self
            .numbered
            .map_or(usize::from(self.secondary), |i| 2 + usize::from(i));
        6 * index + 3 * usize::from(self.elite) + if self.occupied { 2 } else { usize::from(rider) }
    }

    fn name<'a>(self, rules: &'a Ini, tid: &str) -> Option<&'a str> {
        if self.occupied {
            let key = if self.elite {
                "EliteOccupyWeapon"
            } else {
                "OccupyWeapon"
            };
            if let Some(name) = rules.get(tid, key).and_then(stem) {
                return Some(name);
            }
        }
        if let Some(index) = self.numbered {
            let n = index + 1;
            if self.elite
                && let Some(name) = rules.get(tid, &format!("EliteWeapon{n}")).and_then(stem)
            {
                return Some(name);
            }
            return rules.get(tid, &format!("Weapon{n}")).and_then(stem);
        }
        let (base, indexed, elite, alternate) = if self.secondary {
            ("Secondary", "Weapon2", "EliteSecondary", "EliteWeapon2")
        } else {
            ("Primary", "Weapon1", "ElitePrimary", "EliteWeapon1")
        };
        if self.elite
            && let Some(name) = rules
                .get(tid, elite)
                .or_else(|| rules.get(tid, alternate))
                .and_then(stem)
        {
            return Some(name);
        }
        rules
            .get(tid, base)
            .or_else(|| rules.get(tid, indexed))
            .and_then(stem)
    }
}

fn weapon_parts<'a>(
    rules: &'a Ini,
    selected: Option<&str>,
    rider: bool,
) -> (&'a str, Option<&'a str>, bool) {
    let Some(weapon) = selected else {
        return ("", None, false);
    };
    let flashes = if flag_yes(rules.get(weapon, "LimboLaunch")) {
        ""
    } else {
        if rider {
            rules
                .get(weapon, "OpenToppedAnim")
                .or_else(|| rules.get(weapon, "Anim"))
                .unwrap_or("")
        } else {
            rules.get(weapon, "Anim").unwrap_or("")
        }
    };
    let Some(proj) = rules.get(weapon, "Projectile").and_then(stem) else {
        return (flashes, None, false);
    };
    if flag_yes(rules.get(proj, "Inviso")) {
        return (flashes, None, false);
    }
    (
        flashes,
        rules.get(proj, "Image").and_then(stem),
        !super::super::flag_no(rules.get(proj, "Shadow")),
    )
}

fn uses_firer_palette(rules: &Ini, art: &Ini, projectile: &str) -> bool {
    if !flag_yes(rules.get(projectile, "FirersPalette")) {
        return false;
    }
    let image = rules
        .get(projectile, "Image")
        .and_then(stem)
        .unwrap_or(projectile);
    !flag_yes(art.get(image, "AnimPalette"))
}

// Muzzle lists run clockwise from screen north. Map north projects northeast.
fn flash_index(yaw32: u16, count: usize) -> usize {
    rera21_match::battle::Ballistics::muzzle_index(yaw32, count)
}

// Projectile SHP faces run counterclockwise. A moving missile can turn after launch.
fn shell_index(at: World, aim: World) -> usize {
    let angle = (at.0 - aim.0).atan2(at.2 - aim.2);
    ((angle * 32.0 / std::f64::consts::TAU).round() as i32 - 4).rem_euclid(32) as usize
}

fn line_spec(art: &Ini, image: &str) -> Option<Line> {
    if !flag_yes(art.get(image, "UseLineTrail")) {
        return None;
    }
    let mut values = art
        .get(image, "LineTrailColor")?
        .split(',')
        .map(|n| n.trim().parse::<u8>().ok());
    let color = [values.next()??, values.next()??, values.next()??];
    let decrement = art
        .get(image, "LineTrailColorDecrement")
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(16u8)
        .max(1);
    Some(Line { color, decrement })
}

fn smoke_spec(art: &Ini, image: &str) -> Option<(String, u32)> {
    let name = art.get(image, "Trailer").and_then(stem)?;
    let delay = art
        .get(image, "SpawnDelay")
        .or_else(|| art.get(image, "TrailerSeperation"))
        .or_else(|| art.get(image, "TrailerSeparation"))
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(3u32)
        .max(1);
    Some((name.to_owned(), delay))
}

fn pixel_offset(art: &Ini, section: &str, secondary: bool) -> Option<Point> {
    let key = if secondary {
        "SecondaryFirePixelOffset"
    } else {
        "PrimaryFirePixelOffset"
    };
    let (x, y) = art.get(section, key)?.split_once(',')?;
    Some((
        i32::from(x.trim().parse::<i16>().ok()?),
        -i32::from(y.trim().parse::<i16>().ok()?) / 2,
    ))
}

impl Art {
    fn house_round_body(&mut self, lib: &Library, name: &str, paint: usize) -> Option<Rc<Clip>> {
        if flag_yes(self.art_ini.get(name, "Voxel")) {
            return None;
        }
        let key = format!("round:{name}:{paint}");
        if let Some(clip) = self.effects.clips.get(&key) {
            return clip.clone();
        }
        let palette = self.house_palettes.get(paint)?.clone();
        let clip = Clip::load(lib, &self.art_ini, &self.theater, name, palette, None).map(Rc::new);
        self.effects.clips.insert(key, clip.clone());
        clip
    }

    fn round_body(&mut self, lib: &Library, name: &str) -> Option<Rc<Clip>> {
        if flag_yes(self.art_ini.get(name, "Voxel")) {
            return None;
        }
        if flag_yes(self.art_ini.get(name, "AnimPalette"))
            || flag_yes(self.art_ini.get(name, "AltPalette"))
        {
            return self.clip(lib, name);
        }
        // The same SHP can also be used as an animation with a different palette.
        let key = format!("round:{name}");
        if let Some(clip) = self.effects.clips.get(&key) {
            return clip.clone();
        }
        let palette = self
            .effects
            .rounds
            .palette
            .get_or_init(|| Palette::parse(&lib.read("palette.pal").ok()?).ok());
        let clip = palette
            .as_ref()
            .and_then(|pal| Clip::load(lib, &self.art_ini, &self.theater, name, pal.clone(), None))
            .map(Rc::new);
        self.effects.clips.insert(key, clip.clone());
        clip
    }

    fn round_plan(
        &mut self,
        lib: &Library,
        tid: &str,
        rider: bool,
        weapon: LaunchWeapon,
        side: u8,
        house: impl FnOnce() -> Option<u32>,
    ) -> Rc<Plan> {
        let mut paint = None;
        let slot = weapon.slot(rider);
        let secondary = weapon.secondary;
        if let Some(plan) = self
            .effects
            .rounds
            .plans
            .get(tid)
            .and_then(|p| p.get(slot)?.as_ref())
        {
            match plan {
                CachedPlan::Common(plan) => return Rc::clone(plan),
                CachedPlan::House(colors) => {
                    let team = self.owner_for_slot(side, house()).paint(self).0;
                    if let Some(Some(plan)) = colors.get(team) {
                        return Rc::clone(plan);
                    }
                    paint = Some(team);
                }
            }
        } else if let Some(projectile) = weapon
            .name(&self.rules, tid)
            .and_then(|gun| self.rules.get(gun, "Projectile"))
            .and_then(stem)
            && uses_firer_palette(&self.rules, &self.art_ini, projectile)
        {
            paint = Some(self.owner_for_slot(side, house()).paint(self).0);
        }
        let name = weapon.name(&self.rules, tid);
        let (anim, image, casts_shadow) = weapon_parts(&self.rules, name, rider);
        let image = image.map(str::to_owned);
        let color = name
            .and_then(|gun| self.rules.get(gun, "Projectile"))
            .and_then(stem)
            .and_then(|projectile| self.rules.get(projectile, "Color"))
            .map(str::to_owned);
        let names = if weapon.occupied {
            name.and_then(|w| self.rules.get(w, "OccupantAnim"))
                .and_then(rera21_match::rules::occupant_anim)
                .unwrap_or("")
        } else {
            anim
        }
        .to_owned();
        let mut plan = Plan {
            voxel: name.and_then(|w| FlightModel::rocket(&self.rules, tid, w)),
            bolt: name
                .filter(|w| flag_yes(self.rules.get(w, "IsElectricBolt")))
                .map(|w| flag_yes(self.rules.get(w, "IsAlternateColor"))),
            sparks: name.and_then(|w| super::particles::SparkStyle::attached(&self.rules, w)),
            ..Plan::default()
        };
        if !names.is_empty() {
            plan.flashes = names
                .split(',')
                .map(|name| stem(name).and_then(|n| self.clip(lib, n)))
                .collect();
            if !weapon.occupied {
                let art =
                    resolve_art_section(&self.art_ini, &resolve_rules_image(&self.rules, tid), tid);
                plan.offset = pixel_offset(&self.art_ini, &art, secondary).unwrap_or_default();
            }
        }
        if let Some(name) = image {
            if plan.voxel.is_none() {
                plan.voxel = FlightModel::projectile(&self.art_ini, &name, casts_shadow);
                if let Some(model) = &mut plan.voxel {
                    model.paint = self.named_paint(color.as_deref());
                }
            }
            if plan.voxel.is_none() {
                plan.body = match paint {
                    Some(team) => self.house_round_body(lib, &name, team),
                    None => self.round_body(lib, &name),
                };
            }
            plan.rotates = flag_yes(self.art_ini.get(&name, "Rotates"));
            plan.smoke = smoke_spec(&self.art_ini, &name);
            plan.line = line_spec(&self.art_ini, &name);
            if casts_shadow && let Some(clip) = &plan.body {
                plan.shadows
                    .resize_with(clip.frames.len(), Default::default);
            }
        }
        let plan = Rc::new(plan);
        let slots = self.effects.rounds.plans.entry(tid.to_owned()).or_default();
        if slots.len() <= slot {
            slots.resize_with(slot + 1, || None);
        }
        if let Some(team) = paint {
            let cached = slots[slot].get_or_insert_with(|| CachedPlan::House(Vec::new()));
            if let CachedPlan::House(colors) = cached {
                if colors.len() <= team {
                    colors.resize_with(team + 1, || None);
                }
                colors[team] = Some(Rc::clone(&plan));
            }
        } else {
            slots[slot] = Some(CachedPlan::Common(Rc::clone(&plan)));
        }
        plan
    }

    pub(crate) fn note_round(
        &mut self,
        lib: &Library,
        land: &Terrain,
        units: &[UnitDto],
        (shot, masked): (&ShotDto, Option<MaskedLaunch<'_>>),
        delta: (i32, i32, i32),
        batch: &RoundBatch<'_>,
    ) {
        if shot.beam.is_some() || shot.from == 0 {
            return;
        }
        // Port assignments can rotate during a batch. A covered round
        // carries the same firing type and rank captured at release.
        let (side, kind, port) = if let Some(r) = masked {
            let port = (r.rider || r.occupant.is_some()).then_some((r.type_id, r.occupant));
            (r.side, Some(r.type_id), port)
        } else {
            let firer = unit(units, shot.from);
            (
                firer.map_or(0, |u| u.side),
                firer.and_then(|u| u.type_id.as_deref()),
                batch.port_shooter(shot),
            )
        };
        let (tid, rider, weapon) = match port {
            Some((tid, Some(elite))) => (
                tid,
                false,
                LaunchWeapon {
                    secondary: false,
                    occupied: true,
                    numbered: None,
                    elite,
                },
            ),
            _ => {
                let Some(tid) = port.map(|p| p.0).or(kind) else {
                    return;
                };
                (
                    tid,
                    port.is_some(),
                    LaunchWeapon::new(
                        shot.slot != 0,
                        shot.rotary_pair,
                        shot.gunner_mode,
                        shot.elite,
                    ),
                )
            }
        };
        let house = || batch.source_house(shot.from);
        let plan = self.round_plan(lib, tid.trim(), rider, weapon, side, house);
        let owner = match &plan.voxel {
            Some(model) => match model.paint {
                Some(paint) => Owner::fixed(side, paint),
                None => self.owner_for_slot(side, house()),
            },
            None => side.into(),
        };
        let at = Self::release_point(land, shot, delta);
        if masked.is_some_and(|r| !r.muzzle) {
            self.start_flight(land, shot, owner, at, plan);
            return;
        }
        let index = flash_index(shot.yaw32, plan.flashes.len());
        if let Some(Some(clip)) = plan.flashes.get(index) {
            let (x, y) = project(at);
            self.effects.rounds.flashes.push(Flash {
                cell: (
                    (at.0 as i32 + 128).div_euclid(256),
                    (at.2 as i32 + 128).div_euclid(256),
                ),
                id: shot.from,
                tick: shot.tick,
                clock: shot.animation_id,
                age: 0,
                clip: Rc::clone(clip),
                at: (x + plan.offset.0, y + plan.offset.1),
            });
        }
        if let Some(style) = &plan.sparks {
            let floor = flight_origin(land, shot.x, shot.y, shot.source_lift, 0).1;
            let origin = [at.0, at.2, at.1].map(|v| v as i32);
            self.throw_sparks(style, shot.from, shot.tick, origin, floor as i32);
        }
        if masked.is_none()
            && let Some(alternate) = plan.bolt
        {
            let target = flight_origin(
                land,
                shot.tx,
                shot.ty,
                shot.target_lift,
                shot.target_air_height,
            );
            self.effects
                .rounds
                .bolts
                .push(Discharge::new(shot.tick, shot.from, at, target, alternate));
        }
        self.start_flight(land, shot, owner, at, plan);
    }

    fn release_point(land: &Terrain, shot: &ShotDto, delta: (i32, i32, i32)) -> World {
        if let Some([x, y, z]) = shot.projectile_position {
            (f64::from(x), f64::from(z), f64::from(y))
        } else {
            let (x, z, y) = flight_origin(
                land,
                shot.x,
                shot.y,
                shot.source_lift,
                shot.source_air_height,
            );
            (
                x + f64::from(delta.0),
                z + f64::from(delta.1),
                y + f64::from(delta.2),
            )
        }
    }

    fn start_flight(
        &mut self,
        land: &Terrain,
        shot: &ShotDto,
        owner: Owner,
        at: World,
        plan: Rc<Plan>,
    ) {
        if shot.flight == 0
            || (plan.voxel.is_none()
                && plan.body.is_none()
                && plan.smoke.is_none()
                && plan.line.is_none())
        {
            return;
        }
        let aim = flight_origin(
            land,
            shot.tx,
            shot.ty,
            shot.target_lift,
            shot.target_air_height,
        );
        let launched = plan
            .voxel
            .as_ref()
            .is_some_and(|v| matches!(v.kind, FlightKind::Rocket));
        let guided = (shot.style == 2 || launched) && shot.projectile_position.is_some();
        self.effects.rounds.flying.push(Round {
            owner,
            slot: shot.slot,
            sampled: guided,
            pending_launch: !guided,
            drop_facing: None,
            direction: None,
            id: shot.from,
            arc: shot.arc,
            tracking: (shot.style == 2 && shot.to != 0).then_some((shot.to, shot.target_lift)),
            tick: shot.tick,
            duration: u32::from(shot.flight),
            elapsed: 0,
            held: 0,
            last_hold: 0,
            at,
            aim,
            plan,
        });
    }

    /// Consume elapsed simulation ticks exactly once, including those between draws.
    pub(crate) fn advance_rounds(
        &mut self,
        lib: &Library,
        land: &Terrain,
        units: &[UnitDto],
        now: u32,
        batch: RoundBatch<'_>,
        impacts: &[ShotDto],
    ) {
        let rounds = &mut self.effects.rounds;
        rounds.flashes.retain(|f| {
            f.clock != 0
                || now
                    .checked_sub(f.tick)
                    .and_then(|age| f.clip.index(age, false))
                    .is_some()
        });
        rounds.lines.retain(|s| s.alpha(now) >= 8);
        rounds.bolts.retain(|s| s.live(now));
        // A deck can intercept a shell early. Process all such contacts
        // during the existing flight pass, including simultaneous volleys.
        let mut contacts = std::mem::take(&mut rounds.contacts);
        contacts.clear();
        let intercepted = impacts
            .iter()
            .chain(batch.masked_contacts())
            .filter(|hit| hit.style == 1 && hit.projectile_position.is_some());
        contacts.extend(intercepted.map(|hit| {
            let launched = hit.tick.saturating_sub(u32::from(hit.flight));
            (launched, hit.from, hit.slot)
        }));
        contacts.sort_unstable();
        // Reuse capacity while allowing the particle system to access Art.
        let mut flying = std::mem::take(&mut rounds.flying);
        flying.retain_mut(|round| {
            let key = (round.tick, round.id, round.slot);
            let hidden = batch.obscured(key);
            if let Some(alive) = round.progress_samples(
                now,
                batch.artwork_samples(),
                hidden,
                |sample| match sample {
                    Trail::Line(segment) => self.effects.rounds.lines.push(segment),
                    Trail::Smoke(kind, at, tick, id) => {
                        self.trail_particle(lib, kind, at, tick, id)
                    }
                },
            ) {
                return alive && contacts.binary_search(&key).is_err();
            }
            if contacts.binary_search(&key).is_ok() {
                return false;
            }
            if let Some((id, lift)) = round.tracking
                && let Some(u) = unit(units, id).filter(|u| u.hp > 0)
            {
                round.aim = flight_origin(land, u.x, u.y, lift, u.air_height);
            }
            round.progress_with_holds(now, batch.artwork_holds(), |sample| match sample {
                Trail::Line(segment) => self.effects.rounds.lines.push(segment),
                Trail::Smoke(kind, at, tick, id) => self.trail_particle(lib, kind, at, tick, id),
            })
        });
        self.effects.rounds.flying = flying;
        self.effects.rounds.contacts = contacts;
    }

    pub(crate) fn empty_hull(&mut self, lib: &Library, tid: &str) -> Option<Rc<str>> {
        let hulls = &mut self.effects.rounds.hulls;
        if let Some(cached) = hulls.get(tid) {
            return cached.clone();
        }
        let base = resolve_rules_image(&self.rules, tid);
        let name = format!("{base}WO");
        let model = lib
            .has(&format!("{}.vxl", name.to_ascii_lowercase()))
            .then(|| Rc::<str>::from(name));
        hulls.insert(tid.to_owned(), model.clone());
        model
    }

    pub(crate) fn paint_voxel_rounds(
        &mut self,
        c: &mut Canvas,
        lib: &Library,
        view: &View<'_>,
        rows: &[(u16, u16)],
        surface: bool,
    ) {
        let (land, now) = (view.land, view.tick);
        let size = c.field_size();
        let pad = crate::scene::UNIT_VIEW_PAD;
        let uncovered = |x: i32, y: i32| {
            crate::scene::unit_near_view(x, y, size)
                && !crate::decor::shrouded(rows, x - pad, y - pad, 2 * pad, 2 * pad, size.0)
        };
        let flying = std::mem::take(&mut self.effects.rounds.flying);
        for round in &flying {
            let Some(model) = round.plan.voxel.as_ref() else {
                continue;
            };
            if surface != (model.kind == FlightKind::Surface)
                || now < round.tick
                || (round.sampled && !round.has_position_at(now))
            {
                continue;
            }
            // Cull before trigonometry, model lookup and voxel rasterization.
            // An elevated round can leave its shadow on explored ground.
            let (x, y) = view.on_canvas(project(round.at));
            if !(-pad..=size.0 + pad).contains(&x) {
                continue;
            }
            let body = uncovered(x, y);
            let shadow_lift = if model.shadow {
                shadow_lift(land, round.at).filter(|lift| uncovered(x, y + lift))
            } else {
                None
            };
            if !body && shadow_lift.is_none() {
                continue;
            }
            let next = round.direction.unwrap_or(round.aim);
            let dx = next.0 - round.at.0;
            let dy = next.2 - round.at.2;
            let dz = next.1 - round.at.1;
            let yaw = round.drop_facing.map_or_else(
                || (-dx.atan2(-dy).to_degrees() * 32.0).round() as i32,
                |facing| i32::from(facing) * 360,
            );
            let pitch = (-dz.atan2(dx.hypot(dy)) * 1000.0).round() as i16;
            let pose = super::super::SpritePose {
                kind: super::super::KIND_VEHICLE,
                owner: round.owner,
                facing: 0,
                frame: 0,
                turret_yaw32: None,
                turret_model: 0,
                chassis_yaw32: Some(yaw.rem_euclid(360 * 32) as u16),
                incline: super::super::Incline::default().with_pitch(pitch),
                panicked: false,
                stance: None,
                idle: None,
            };
            for (shadow, lift) in [(true, shadow_lift), (false, body.then_some(0))] {
                let Some(lift) = lift else { continue };
                let clock = crate::art::Playback::of(now, round.id);
                if let Some((img, ox, oy)) =
                    self.flight_sprite(lib, &model.model, clock, pose, None, shadow)
                {
                    c.blit(img, x + ox, y + oy + lift);
                }
            }
        }
        self.effects.rounds.flying = flying;
    }

    pub(crate) fn paint_trails(&self, c: &mut Canvas, cam: Point, now: u32) {
        let offset = (556 - cam.0, 480 - cam.1);
        for bolt in self.effects.rounds.bolts.iter().rev() {
            bolt.paint(c, offset, now);
        }
        for segment in self.effects.rounds.lines.iter().rev() {
            segment.paint(c, offset, now);
        }
    }

    pub(crate) fn paint_rounds(&mut self, c: &mut Canvas, view: &View<'_>) {
        let (land, cam, now) = (view.land, view.cam, view.tick);
        let fx = &mut self.effects;
        let offset = (556 - cam.0, 480 - cam.1);
        for flash in &fx.rounds.flashes {
            let age = if flash.clock != 0 {
                flash.age
            } else {
                now.saturating_sub(flash.tick)
            };
            let Some(frame) = flash.clip.index(age, false) else {
                continue;
            };
            super::paint_at(
                c,
                &mut fx.drawn,
                &flash.clip,
                flash.id,
                frame,
                view.on_canvas(flash.at),
                Some((view, view.ground(flash.cell.0, flash.cell.1))),
            );
        }
        for round in &fx.rounds.flying {
            if now < round.tick || (round.sampled && !round.has_position_at(now)) {
                continue;
            }
            let Some(clip) = &round.plan.body else {
                continue;
            };
            let frame = if round.plan.rotates && clip.frames.len() >= 32 {
                shell_index(round.at, round.direction.unwrap_or(round.aim))
            } else {
                0
            };
            let (x, y) = project(round.at);
            if let Some(shadow) = round.plan.shadows.get(frame)
                && let Some(lift) = shadow_lift(land, round.at)
                && let Some(cel) = clip.frames[frame].get_or_init(|| clip.decode(frame))
            {
                let mask = shadow.get_or_init(|| {
                    let mut pixels = vec![0; cel.image.pixels.len()];
                    for (dest, src) in as_pixels_mut(&mut pixels)
                        .iter_mut()
                        .zip(as_pixels(&cel.image.pixels))
                    {
                        dest[3] = src[3] / 2;
                    }
                    crate::canvas::Image::new(cel.image.w, cel.image.h, pixels)
                });
                c.blit(mask, x + offset.0 + cel.dx, y + lift + offset.1 + cel.dy);
            }
            paint(
                c,
                &mut fx.drawn,
                clip,
                round.id,
                frame,
                x + offset.0,
                y + offset.1,
            );
        }
    }
}

enum Trail<'a> {
    Line(Segment),
    Smoke(&'a str, Point, u32, u32),
}

impl Round {
    fn has_position_at(&self, now: u32) -> bool {
        self.direction.is_some() && self.tick.saturating_add(self.elapsed) == now
    }

    /// Guided missiles and shells aimed at moving vehicles share the
    /// simulation's physical samples. Once a round adopts that clock it
    /// must never also spend the analytic arc's launch or hold steps.
    fn progress_samples(
        &mut self,
        now: u32,
        samples: &[MissileSample],
        hidden: bool,
        mut emit: impl FnMut(Trail<'_>),
    ) -> Option<bool> {
        if hidden {
            self.sampled = true;
            self.pending_launch = false;
        }
        if !self.sampled && (self.arc.is_none() || samples.is_empty()) {
            return None;
        }
        let key = (self.tick, self.id, self.slot);
        let i = samples.partition_point(|s| s.key() < key);
        for s in samples[i..]
            .iter()
            .take_while(|s| s.key() == key && s.tick <= now)
        {
            let age = s.tick.saturating_sub(self.tick);
            if self.sampled && self.direction.is_some() && age <= self.elapsed {
                continue;
            }
            self.sampled = true;
            self.pending_launch = false;
            let continuous = self.direction.is_some() && age == self.elapsed.saturating_add(1);
            self.elapsed = age;
            let previous = self.at;
            let [x, y, z] = s.position.map(f64::from);
            self.at = (x, z, y);
            self.drop_facing = s.drop_facing;
            let [dx, dy, dz] = s.velocity.map(|v| f64::from(v) / 4096.0);
            self.direction = Some((x + dx, z + dz, y + dy));
            if continuous && let Some(line) = self.plan.line {
                line.connect(previous, self.at, s.tick, now, &mut emit);
            }
            if let Some(FlightKind::Rocket) = self.plan.voxel.as_ref().map(|v| v.kind) {
                let outlet = if continuous { previous } else { self.at };
                for _ in 0..s.takeoff_puffs {
                    emit(Trail::Smoke(
                        MissileSample::TAKEOFF,
                        project(outlet),
                        s.tick,
                        self.id,
                    ));
                }
                if s.trail {
                    emit(Trail::Smoke(
                        MissileSample::MOTOR_TRAIL,
                        project(outlet),
                        s.tick,
                        self.id,
                    ));
                }
            }
            if let Some((kind, delay)) = &self.plan.smoke
                && age % *delay == 0
            {
                emit(Trail::Smoke(kind, project(self.at), s.tick, self.id));
            }
        }
        self.sampled.then_some(hidden || self.has_position_at(now))
    }

    fn progress_with_holds(
        &mut self,
        now: u32,
        holds: &[RoundHold],
        mut emit: impl FnMut(Trail<'_>),
    ) -> bool {
        if !holds.is_empty() {
            let key = (self.tick, self.id, self.slot);
            let i = holds.partition_point(|h| h.key() < key);
            for h in holds[i..].iter().take_while(|h| h.key() == key) {
                // Consecutive holds can begin on the launch visit, before
                // there is any elapsed movement to disambiguate a repaint.
                if h.tick > now || (self.held != 0 && h.tick <= self.last_hold) {
                    continue;
                }
                if h.tick > self.tick && !self.progress(h.tick - 1, &mut emit) {
                    return false;
                }
                self.held = self.held.saturating_add(1);
                self.last_hold = h.tick;
            }
        }
        self.progress(now, emit)
    }

    fn progress(&mut self, now: u32, mut emit: impl FnMut(Trail<'_>)) -> bool {
        let Some(age) = now.checked_sub(self.tick.saturating_add(self.held)) else {
            return now >= self.tick;
        };
        // A projectile exists at its socket as soon as it is fired. Only
        // the first actual visit advances it and emits the initial trail.
        if self.pending_launch {
            self.pending_launch = false;
            if let Some([vx, vy, vz, g]) = self.arc {
                self.at.0 += f64::from(vx);
                self.at.2 += f64::from(vy);
                self.at.1 += f64::from(vz - g);
            }
            if let Some((kind, _)) = &self.plan.smoke {
                emit(Trail::Smoke(
                    kind,
                    project(self.at),
                    self.tick + self.held,
                    self.id,
                ));
            }
        }
        let end = age.min(self.duration);
        if end <= self.elapsed {
            return end < self.duration;
        }
        if self.plan.line.is_none() && self.plan.smoke.is_none() {
            self.advance_to(end);
        } else {
            while self.elapsed < end {
                let previous = self.at;
                self.advance_to(self.elapsed + 1);
                let tick = self.tick + self.held + self.elapsed;
                if let Some(line) = self.plan.line {
                    line.connect(previous, self.at, tick, now, &mut emit);
                }
                if let Some((kind, delay)) = &self.plan.smoke
                    && self.elapsed < self.duration
                    && self.elapsed.is_multiple_of(*delay)
                {
                    emit(Trail::Smoke(kind, project(self.at), tick, self.id));
                }
            }
        }
        end < self.duration
    }

    /// Solve the remaining arc in leptons using the time supplied by the simulation.
    /// With zero gravity this steers toward the latest visible target without
    /// retroactively moving the missile when the target changes course.
    fn advance_to(&mut self, end: u32) {
        let dt = f64::from(end - self.elapsed);
        if let Some([vx, vy, vz, g]) = self.arc {
            let sum = dt * (f64::from(self.elapsed) + f64::from(end) + 3.0) * 0.5;
            self.at.0 += f64::from(vx) * dt;
            self.at.2 += f64::from(vy) * dt;
            self.at.1 += f64::from(vz) * dt - f64::from(g) * sum;
            self.elapsed = end;
            return;
        }
        let left = f64::from(self.duration - self.elapsed);
        let t = dt / left;
        self.at.0 += (self.aim.0 - self.at.0) * t;
        self.at.1 += (self.aim.1 - self.at.1) * t;
        self.at.2 += (self.aim.2 - self.at.2) * t;
        self.elapsed = end;
    }
}

impl Line {
    fn connect<'a>(
        self,
        previous: World,
        current: World,
        tick: u32,
        now: u32,
        emit: &mut impl FnMut(Trail<'a>),
    ) {
        if previous == current {
            return;
        }
        // The leading endpoint belongs to this segment. Vertical segments
        // keep their new endpoint first, even while the missile descends.
        let (mut a, mut b) = (project(current), project(previous));
        if a.0 > b.0 {
            std::mem::swap(&mut a, &mut b);
        }
        let depth_steps = (height_pixels(current.1) - height_pixels(previous.1)).abs();
        let segment = Segment {
            a,
            b,
            depth_steps,
            tick,
            line: self,
        };
        if segment.alpha(now) >= 8 {
            emit(Trail::Line(segment));
        }
    }
}

impl Segment {
    fn alpha(&self, now: u32) -> u8 {
        // The first decrement occurs on the update that records the point.
        let age = now.wrapping_sub(self.tick).saturating_add(1);
        255u32.saturating_sub(age.saturating_mul(u32::from(self.line.decrement))) as u8
    }

    fn paint(&self, c: &mut Canvas, offset: Point, now: u32) {
        let strength = u32::from(self.alpha(now));
        if strength < 8 {
            return;
        }
        let (x, y) = (self.a.0 + offset.0, self.a.1 + offset.1);
        let (tx, ty) = (self.b.0 + offset.0, self.b.1 + offset.1);
        let (width, height) = c.field_size();
        if x.max(tx) < 0 || x.min(tx) >= width || y.max(ty) < 0 || y.min(ty) >= height {
            return;
        }
        // Step in three dimensions. During a steep climb several consecutive
        // depth samples can cover the same pixel, each contributing light.
        let (dx, dy) = (i64::from(tx - x), i64::from(ty - y));
        let count = dx.abs().max(dy.abs()).max(i64::from(self.depth_steps));
        let add = self.line.color.map(|v| (u32::from(v) * strength) >> 8);
        let (mut px, mut py) = (x, y);
        let (mut ex, mut ey) = (-count, -count);
        for _ in 0..count {
            if (0..width).contains(&px) && (0..height).contains(&py) {
                let pos = (py as usize * c.w + px as usize) * 4;
                for ((v, src), mask) in c.pixels[pos..pos + 3]
                    .iter_mut()
                    .zip(add)
                    .zip([248, 252, 248])
                {
                    let base = (u32::from(*v & mask) * (256 - strength)) >> 8;
                    *v = (((base + src) * 127) >> 7) as u8 & mask;
                }
            }
            ex += dx.abs() * 2;
            ey += dy.abs() * 2;
            if ex > 0 {
                px += dx.signum() as i32;
                ex -= count * 2;
            }
            if ey > 0 {
                py += dy.signum() as i32;
                ey -= count * 2;
            }
        }
    }
}

#[cfg(test)]
mod tests;
