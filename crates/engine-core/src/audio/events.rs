//! Turn the local player's accepted commands and filtered battle events into
//! sound requests. Nothing in this module writes back to the simulation.
use super::{
    AnimationKey, Audio, Command, Origin, Play, TrackMode,
    catalog::{Catalog, Id, ini, tokens, value},
};
use crate::{
    hud::{BattleAlert, Hud, TargetPrompt},
    library::Library,
    terrain::Terrain,
};
use rera21_assets::ini::Ini;
use rera21_match::battle::{
    BattleResponse, CargoDto, CombatVisual, CombatVisualKind, DamageCue, FragmentEffect,
    InfantryFall, OrderFeedback, Request, RoundBatch, UnitDto, debris::Loss,
};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(target_arch = "wasm32")]
use web_time::{SystemTime, UNIX_EPOCH};

// Bind once per weapon. Missing clips keep their slot so a partial install
// cannot change which variation belongs to the other shooters.
type Reports = Arc<[Option<Id>]>;

/// Locomotor of planes.
const PLANE: &str = "{4A582746-9839-11d1-B709-00A024DDAFD1}";

/// Positional sounds below this level are not started.
const FAINTEST: f32 = 0.05;

/// Visible world pixels, excluding the command strip and sidebar.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Listener {
    width: i32,
    height: i32,
}

impl Default for Listener {
    fn default() -> Self {
        Self {
            width: crate::game::BATTLE_W,
            height: crate::game::BAR_Y0,
        }
    }
}

impl Listener {
    /// The stored camera uses the fixed projection origin. Animation positions,
    /// on the other hand, are already in the zoomed world buffer.
    fn world_offset((x, y): (i32, i32), cam: (i32, i32)) -> (i32, i32) {
        let (cx, cy) =
            crate::game::screen_to_world(cam, crate::game::BATTLE_W / 2, crate::game::BAR_Y0 / 2);
        (x - cx, y - cy)
    }

    fn raster_offset(self, (x, y): (i32, i32)) -> (i32, i32) {
        (x - self.width / 2, y - self.height / 2)
    }

    /// Range is in cells outside the rectangle. Vertical projection is halved.
    fn outside_view(self, dx: i32, dy: i32) -> f32 {
        (dx.abs() - self.width / 2)
            .max(2 * (dy.abs() - self.height / 2))
            .max(0) as f32
            / 60.
    }

    fn pan(self, dx: i32) -> i32 {
        dx.saturating_mul(100)
            .div_euclid(self.width)
            .clamp(-100, 100)
    }
}

#[derive(Default)]
struct UnitSounds {
    select: Option<Id>,
    offline_select: Option<Id>,
    powered_unit: bool,
    activate: Option<Id>,
    deactivate: Option<Id>,
    takeoff: Option<Id>,
    landing: Option<Id>,
    mov: Option<Id>,
    attack: Option<Id>,
    secondary: Option<Id>,
    ignition: Option<Id>,
    recovery: Option<Id>,
    enter_water: Option<Id>,
    leave_water: Option<Id>,
    cloak: Option<Id>,
    board: Option<Id>,
    unload: Option<Id>,
    damage: Option<Id>,
    feedback: Box<[Id]>,
    special: Option<Id>,
    harvest: Option<Id>,
    enter: Option<Id>,
    capture: Option<Id>,
    capture_eva: Option<[Option<Id>; 3]>,
    needs_engineer: bool,
    turret_rotate: Option<Id>,
    mind_cleared: Option<Id>,
    working: Option<Id>,
    not_working: Option<Id>,
    deploy: Option<Id>,
    packup: Option<Id>,
    die: Box<[Id]>,
    die_voice: Box<[Id]>,
    sinking_voice: Option<Id>,
    sinking: Option<Id>,
    crushed: Option<Id>,
    crash_voice: Option<Id>,
    crashing: Option<Id>,
    impact_land: Option<Id>,
    impact_water: Option<Id>,
    warp_out: Option<Id>,
    warp_in: Option<Id>,
    start: Option<Id>,
    on: Option<Id>,
    off: Option<Id>,
    ambient: Option<Id>,
    create: Option<Id>,
    create_unit: Option<Id>,
    reports: [[Option<Reports>; 2]; 2],
    occupy: Option<Box<[Option<Reports>; 2]>>,
    gunner: Box<[[Option<Reports>; 2]]>,
    rotary: Option<usize>,
    spawned: bool,
    harvester: bool,
    insignificant: bool,
    undeploys: bool,
}

impl UnitSounds {
    fn report(&self, slot: u8, elite: bool, mode: Option<u8>, variant: u16) -> Option<Id> {
        if self.rotary.is_some() {
            return None;
        }
        let pair = match mode {
            Some(i) => self.gunner.get(usize::from(i)),
            None => self.reports.get(usize::from(slot)),
        }?;
        Self::variant(pair, elite, variant)
    }

    fn occupied_report(&self, elite: bool, variant: u16) -> Option<Id> {
        Self::variant(self.occupy.as_deref()?, elite, variant)
    }

    fn variant(pair: &[Option<Reports>; 2], elite: bool, variant: u16) -> Option<Id> {
        match pair[usize::from(elite)].as_deref()? {
            [] => None,
            [only] => *only,
            sounds => sounds[usize::from(variant) % sounds.len()],
        }
    }
}

// The cue table is immutable for the match. Actors only need their own
// edge state, even when thousands of them share a type.
struct Actor {
    sounds: Arc<UnitSounds>,
    wet: Option<bool>,
    offline: Option<bool>,
    airborne: Option<bool>,
    last_motion: Option<u32>,
    operational: bool,
    housing: Option<(&'static str, bool)>,
    ambient: Option<Id>,
}

impl std::ops::Deref for Actor {
    type Target = UnitSounds;

    fn deref(&self) -> &UnitSounds {
        &self.sounds
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Activity {
    Start(Id),
    Stop,
}

impl Actor {
    fn selection(&self) -> Option<Id> {
        if self.offline == Some(true) {
            self.offline_select.or(self.select)
        } else {
            self.select
        }
    }

    fn power_edge(&mut self, offline: bool) -> Option<bool> {
        self.offline
            .replace(offline)
            .filter(|&old| old != offline)
            .map(|_| offline)
    }

    fn flight_edge(&mut self, airborne: bool) -> Option<Id> {
        match self.airborne.replace(airborne) {
            Some(false) if airborne => self.takeoff,
            Some(true) if !airborne => self.landing,
            _ => None,
        }
    }

    fn working_edge(&mut self, active: bool) -> Option<Activity> {
        if self.operational == active {
            return None;
        }
        self.operational = active;
        let next = if active {
            self.working
        } else {
            self.not_working
        };
        Some(next.map_or(Activity::Stop, Activity::Start))
    }

    fn motion_edge(&mut self, moving: bool, tick: u32) -> Option<Activity> {
        let id = self.start?;
        if moving {
            return self
                .last_motion
                .replace(tick)
                .is_none()
                .then_some(Activity::Start(id));
        }
        // Three idle visits preserve a single handle across short stride gaps.
        if tick.saturating_sub(self.last_motion?) > 3 {
            self.last_motion = None;
            return Some(Activity::Stop);
        }
        None
    }
}

struct FallingSound {
    start: u32,
    cell: (i32, i32),
    flight: InfantryFall,
    playing: Option<Play>,
    land: Option<Id>,
    water: Option<Id>,
}

struct PendingSound {
    id: Id,
    animation: u64,
    start: u32,
    delay: u32,
    position: [i32; 3],
}

#[derive(Default)]
struct AnimationVoice {
    start: Option<Id>,
    stop: Option<Id>,
    playing: Option<Play>,
    seen: bool,
}

#[derive(Default)]
pub(super) struct Cues {
    pub general: HashMap<String, Id>,
    thunder: Vec<Option<Id>>,
    animation_section: &'static str,
    death_reports: [Option<Id>; 11],
    credit_ticks: [Option<Id>; 2],
    pub side: usize,
    observer: bool,
    building_drop_on_unfold: bool,
    classic_tech_capture: bool,
    /// A speaking unit finishes before its next answer. Otherwise answers
    /// start at once and can overlap, even from the same unit.
    responses_wait: bool,
    units: HashMap<String, Arc<UnitSounds>>,
    silent: Arc<UnitSounds>,
    condition_red: f64,
    explosions: HashMap<String, Box<[Option<Id>]>>,
    pending: Vec<PendingSound>,
    falling: Vec<FallingSound>,
    wrecks: BTreeMap<u32, (Play, bool)>,
    tick: u32,
    rotary: Vec<Vec<[Option<Id>; 2]>>,
    art: HashMap<String, Id>,
    art_stops: HashMap<String, Id>,
    animations: BTreeMap<AnimationKey, AnimationVoice>,
    actors: HashMap<u32, Actor>,
    loops: HashMap<u32, Play>,
    activities: BTreeMap<u32, (Id, Option<Play>)>,
    turning: BTreeMap<u32, Play>,
    charges: HashMap<u32, Option<Play>>,
    charge_tick: Option<Id>,
    last_cue: u32,
    last_motor_tick: Option<u32>,
    satellite: Option<bool>,
    catalog_revision: Option<u64>,
    listener: Listener,
    last_pan: Option<(u32, (i32, i32), Listener)>,
}
fn pickup_sound(
    kind: rera21_match::battle::PowerupKind,
    side: u8,
    observer: bool,
) -> Option<&'static str> {
    use rera21_match::battle::PowerupKind::*;
    if kind != Reveal && (observer || side != 0) {
        return None;
    }
    Some(match kind {
        Armor => "cratearmoursound",
        Firepower => "cratefiresound",
        HealBase => "healcratesound",
        Money => "cratemoneysound",
        Reveal => "craterevealsound",
        Speed => "cratespeedsound",
        Veteran => "cratepromotesound",
        Unit => "crateunitsound",
        _ => return None,
    })
}

fn get<'a, V>(m: &'a HashMap<String, V>, key: &str) -> Option<&'a V> {
    m.get(key).or_else(|| m.get(&key.to_ascii_lowercase()))
}
fn unit(units: &[UnitDto], id: u32) -> Option<&UnitDto> {
    units
        .binary_search_by_key(&id, |u| u.id)
        .ok()
        .map(|i| &units[i])
}
impl Cues {
    pub fn new(c: &Catalog, lib: &Library) -> Self {
        let mut me = Self {
            building_drop_on_unfold: lib.uses_building_drop_for_unfold(),
            classic_tech_capture: lib.profile() == crate::library::ProfileId::Ra2,
            responses_wait: lib.profile() == crate::library::ProfileId::Yuri,
            animation_section: lib.profile().animation_section(),
            ..Default::default()
        };
        let art = ini(lib, lib.art_ini_names());
        for (name, props) in art.sections() {
            if let Some(id) = value(props, "Report")
                .or_else(|| value(props, "StartSound"))
                .and_then(|v| c.sound(v))
            {
                me.art.insert(name.to_ascii_lowercase(), id);
            }
            if let Some(id) = value(props, "StopSound").and_then(|v| c.sound(v)) {
                me.art_stops.insert(name.to_ascii_lowercase(), id);
            }
        }
        me.general(c, &ini(lib, lib.rules_ini_names()));
        me
    }
    fn general(&mut self, c: &Catalog, rules: &Ini) {
        for (code, report) in self.death_reports.iter_mut().enumerate() {
            *report = crate::art::death_name(rules, self.animation_section, code as u8)
                .and_then(|name| get(&self.art, name.trim()).copied());
        }
        self.thunder = rules
            .get("AudioVisual", "LightningSounds")
            .into_iter()
            .flat_map(|v| v.split(','))
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(|name| c.sound(name))
            .collect();
        if let Some(list) = rules.get("AudioVisual", "CreditTicks") {
            let mut cues = tokens(list);
            self.credit_ticks = match (cues.next(), cues.next()) {
                (Some(up), Some(down)) => [c.sound(up), c.sound(down)],
                _ => [None, None],
            };
        }
        if let Some(name) = rules
            .get("SpecialWeapons", "NukeWarhead")
            .and_then(|id| rules.get(id, "AnimList"))
            .and_then(|v| tokens(v).next())
            && let Some(&id) = get(&self.art, name)
        {
            self.general.insert("nukedetonation".into(), id);
        }
        for (_, props) in rules.sections() {
            if !value(props, "Type").is_some_and(|t| t.eq_ignore_ascii_case("ForceShield")) {
                continue;
            }
            for (field, cue) in [
                ("StartSound", "shieldstart"),
                ("SpecialSound", "shieldfade"),
            ] {
                if let Some(id) = value(props, field).and_then(|name| c.sound(name)) {
                    self.general.insert(cue.to_owned(), id);
                }
            }
        }
        if let Some(id) = rules
            .get("CrateRules", "HealCrateSound")
            .and_then(|v| c.sound(v))
        {
            self.general.insert("healcratesound".into(), id);
        }
        for section in ["General", "AudioVisual"] {
            for (k, v) in rules.section(section).unwrap_or_default() {
                if let Some(id) = c.sound(v).or_else(|| get(&self.art, v).copied()) {
                    self.general.insert(k.to_ascii_lowercase(), id);
                } else if k.eq_ignore_ascii_case("DiskLaserChargeUp")
                    || k.as_bytes()
                        .last_chunk::<5>()
                        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b"sound"))
                {
                    // An explicit empty or unknown override cancels the base cue.
                    self.general.remove(&k.to_ascii_lowercase());
                }
            }
        }
    }
    fn bind(&mut self, c: &Catalog, rules: &Ini) {
        self.general(c, rules);
        self.units.clear();
        self.explosions.clear();
        self.condition_red = rules
            .get("AudioVisual", "ConditionRed")
            .map(str::trim)
            .and_then(|v| match v.strip_suffix('%') {
                Some(percent) => percent.trim().parse::<f64>().ok().map(|p| p / 100.0),
                None => v.parse().ok(),
            })
            .filter(|n| (0.0..=1.0).contains(n))
            .unwrap_or(0.25);
        self.rotary.clear();
        let mut reports: HashMap<String, Reports> = HashMap::new();
        for (key, props) in rules.sections() {
            if let Some(list) = value(props, "Report") {
                let ids: Reports = tokens(list).map(|name| c.sound(name)).collect();
                if ids.iter().any(Option::is_some) {
                    reports.insert(key.to_ascii_lowercase(), ids);
                }
            }
        }
        for (name, props) in rules.sections() {
            if let Some(list) = value(props, "Explosion") {
                // Indices belong to the simulation. Silent clips still own a slot.
                let ids = list
                    .split(',')
                    .map(str::trim)
                    .filter(|s| {
                        !s.is_empty()
                            && !s.eq_ignore_ascii_case("none")
                            && !s.eq_ignore_ascii_case("<none>")
                    })
                    .map(|clip| get(&self.art, clip).copied())
                    .collect();
                self.explosions.insert(name.to_ascii_lowercase(), ids);
            }
            let mut sounds = UnitSounds::default();
            for (slot, (base, alternate, elite, elite_alternate)) in [
                ("Primary", "Weapon1", "ElitePrimary", "EliteWeapon1"),
                ("Secondary", "Weapon2", "EliteSecondary", "EliteWeapon2"),
            ]
            .into_iter()
            .enumerate()
            {
                let weapon = value(props, base).or_else(|| value(props, alternate));
                let upgraded = value(props, elite).or_else(|| value(props, elite_alternate));
                let report = |key: &str| get(&reports, key).cloned();
                sounds.reports[slot] = [
                    weapon.and_then(report),
                    upgraded.or(weapon).and_then(report),
                ];
            }
            let mut found = sounds.reports.iter().flatten().any(Option::is_some);
            for (key, v) in props {
                if v.is_empty() {
                    continue;
                }
                let k = key.as_bytes();
                if !k
                    .first()
                    .is_some_and(|ch| b"VvMmDdUuCcAaPpSsEeLlIiWwNnTt".contains(ch))
                {
                    continue;
                }
                let dest = match key.to_ascii_lowercase().as_str() {
                    "voiceselect" => &mut sounds.select,
                    "voiceselectdeactivated" => &mut sounds.offline_select,
                    "activatesound" => &mut sounds.activate,
                    "deactivatesound" => &mut sounds.deactivate,
                    "auxsound1" => &mut sounds.takeoff,
                    "auxsound2" => &mut sounds.landing,
                    "voicemove" => &mut sounds.mov,
                    "voiceattack" => &mut sounds.attack,
                    "voicesecondaryweaponattack" => &mut sounds.secondary,
                    "enterwatersound" => &mut sounds.enter_water,
                    "leavewatersound" => &mut sounds.leave_water,
                    "cloaksound" => &mut sounds.cloak,
                    "voicespecialattack" => &mut sounds.special,
                    "voiceenter" => &mut sounds.enter,
                    "voicefeedback" => {
                        sounds.feedback = tokens(v).filter_map(|name| c.sound(name)).collect();
                        found |= !sounds.feedback.is_empty();
                        continue;
                    }
                    "voicecapture" => &mut sounds.capture,
                    "turretrotatesound" => &mut sounds.turret_rotate,
                    "mindclearedsound" => &mut sounds.mind_cleared,
                    "workingsound" => &mut sounds.working,
                    "notworkingsound" => &mut sounds.not_working,
                    "captureevaevent" => {
                        sounds.capture_eva = get(&c.eva, v).copied();
                        found |= sounds.capture_eva.is_some();
                        continue;
                    }
                    "voicedeploy" => &mut sounds.deploy,
                    "packupsound" => &mut sounds.packup,
                    "voiceharvest" => &mut sounds.harvest,
                    "diesound" => {
                        sounds.die = tokens(v).filter_map(|name| c.sound(name)).collect();
                        found |= !sounds.die.is_empty();
                        continue;
                    }
                    "voicedie" => {
                        sounds.die_voice = tokens(v).filter_map(|name| c.sound(name)).collect();
                        found |= !sounds.die_voice.is_empty();
                        continue;
                    }
                    "voicesinking" => &mut sounds.sinking_voice,
                    "sinkingsound" => &mut sounds.sinking,
                    "crushsound" => &mut sounds.crushed,
                    "voicecrashing" => &mut sounds.crash_voice,
                    "crashingsound" => &mut sounds.crashing,
                    "impactlandsound" => &mut sounds.impact_land,
                    "impactwatersound" => &mut sounds.impact_water,
                    "damagesound" => &mut sounds.damage,
                    "entertransportsound" => &mut sounds.board,
                    "leavetransportsound" => &mut sounds.unload,
                    "chronooutsound" => &mut sounds.warp_out,
                    "chronoinsound" => &mut sounds.warp_in,
                    "movesound" => &mut sounds.start,
                    "deploysound" => &mut sounds.on,
                    "undeploysound" => &mut sounds.off,
                    "ambientsound" => &mut sounds.ambient,
                    "createsound" => &mut sounds.create,
                    "createunitsound" => &mut sounds.create_unit,
                    _ => continue,
                };
                *dest = tokens(v).find_map(|sound| c.sound(sound));
                found |= dest.is_some();
            }
            let enabled = |key| {
                value(props, key).is_some_and(|v| {
                    v.eq_ignore_ascii_case("yes") || v.eq_ignore_ascii_case("true") || v == "1"
                })
            };
            if enabled("Occupier") {
                let occupy = value(props, "OccupyWeapon").unwrap_or("");
                let upgraded = value(props, "EliteOccupyWeapon").unwrap_or("");
                let crew = [false, true].map(|elite| {
                    let name = rera21_match::rules::crew_occupy_weapon_name(
                        occupy,
                        upgraded,
                        value(props, "Primary").unwrap_or(""),
                        value(props, "ElitePrimary").unwrap_or(""),
                        elite,
                    )?;
                    get(&reports, &name).cloned()
                });
                sounds.occupy = Some(Box::new(crew));
                found = true;
            }
            if enabled("Gunner") {
                let count = value(props, "WeaponCount")
                    .and_then(|v| v.parse::<u8>().ok())
                    .unwrap_or_default();
                sounds.gunner = (1..=count)
                    .map(|n| {
                        let base = value(props, &format!("Weapon{n}"));
                        let elite = value(props, &format!("EliteWeapon{n}")).or(base);
                        [base, elite].map(|name| name.and_then(|key| get(&reports, key)).cloned())
                    })
                    .collect();
                found |= !sounds.gunner.is_empty();
            }
            sounds.powered_unit = enabled("PoweredUnit");
            if sounds.powered_unit {
                sounds.activate = sounds
                    .activate
                    .or_else(|| self.general.get("activatesound").copied());
                sounds.deactivate = sounds
                    .deactivate
                    .or_else(|| self.general.get("deactivatesound").copied());
                found = true;
            }
            // Only planes hit the surface with a sound of their own. A craft
            // that hovers is silent apart from the explosion.
            let plane = value(props, "Locomotor").is_some_and(|v| v.eq_ignore_ascii_case(PLANE));
            for (cue, key) in [
                (&mut sounds.impact_land, "impactlandsound"),
                (&mut sounds.impact_water, "impactwatersound"),
            ] {
                *cue = plane
                    .then(|| cue.or_else(|| self.general.get(key).copied()))
                    .flatten();
                found |= cue.is_some();
            }
            sounds.harvester = enabled("Harvester");
            sounds.insignificant = enabled("Insignificant");
            sounds.undeploys = value(props, "UndeploysInto")
                .is_some_and(|v| !v.is_empty() && !v.eq_ignore_ascii_case("none"));
            found |= sounds.harvester || sounds.insignificant || sounds.undeploys;
            sounds.needs_engineer = enabled("NeedsEngineer");
            if sounds.needs_engineer && self.classic_tech_capture {
                sounds.capture_eva = get(&c.eva, "eva_techbuildingcaptured").copied();
            }
            sounds.spawned = enabled("Spawned");
            found |= sounds.needs_engineer || sounds.spawned;
            if enabled("IsGattling") {
                let count = |key| {
                    value(props, key)
                        .and_then(|v| v.parse::<u8>().ok())
                        .unwrap_or(0)
                };
                let total = count("WeaponStages").min(count("WeaponCount") / 2);
                if total > 1 {
                    let cues = (0..total)
                        .map(|stage| {
                            let index = stage * 2 + 1;
                            let cue = |key: &str| {
                                value(props, key)
                                    .and_then(|v| get(&reports, v))
                                    .and_then(|ids| ids.iter().copied().flatten().next())
                            };
                            let standard = cue(&format!("Weapon{index}"));
                            [standard, cue(&format!("EliteWeapon{index}")).or(standard)]
                        })
                        .collect();
                    sounds.rotary = Some(self.rotary.len());
                    self.rotary.push(cues);
                    found = true;
                }
            }
            if let Some(model) = value(props, "Spawns") {
                sounds.ignition = rules
                    .get(model.trim(), "AuxSound1")
                    .and_then(|key| c.sound(key));
                sounds.recovery = rules
                    .get(model.trim(), "AuxSound2")
                    .and_then(|key| c.sound(key));
                found |= sounds.ignition.is_some() || sounds.recovery.is_some();
            }
            if enabled("Naval") && enabled("Underwater") {
                sounds.cloak = sounds
                    .cloak
                    .or_else(|| self.general.get("cloaksound").copied());
                found |= sounds.cloak.is_some();
            }
            if found {
                let sounds = Arc::new(sounds);
                if name.bytes().any(|ch| ch.is_ascii_uppercase()) {
                    self.units
                        .insert(name.to_ascii_lowercase(), Arc::clone(&sounds));
                }
                self.units.insert(name.to_owned(), sounds);
            }
        }
    }
    fn sounds(&self, u: &UnitDto) -> &Arc<UnitSounds> {
        u.type_id
            .as_deref()
            .and_then(|k| get(&self.units, k))
            .unwrap_or(&self.silent)
    }

    fn damage_cues(&self, hit: DamageCue) -> [Option<Id>; 2] {
        if hit.current <= 0 || hit.current >= hit.previous {
            return [None; 2];
        }
        let Some(actor) = self.actors.get(&hit.target) else {
            return [None; 2];
        };
        let strength = hit.strength;
        let half = strength >> 1;
        let yellow = hit.previous >= half && hit.current < half;
        let critical = f64::from(strength) * self.condition_red;
        let red = f64::from(hit.previous) > critical && f64::from(hit.current) < critical;
        if !red && !yellow {
            // An ordinary hit requests the type sound twice. Concurrency is
            // owned by the sound's Limit and Control settings.
            return [actor.damage; 2];
        }
        let feedback = if !red && hit.side == 0 && !actor.feedback.is_empty() {
            super::mix::feedback_choice(hit.target, hit.tick, actor.feedback.len())
                .map(|i| actor.feedback[i])
        } else {
            None
        };
        let building = if hit.kind == 2 && actor.damage.is_none() {
            self.general.get("buildingdamagesound").copied()
        } else {
            None
        };
        [feedback, building]
    }

    fn actor(&self, u: &UnitDto) -> Actor {
        let sounds = Arc::clone(self.sounds(u));
        Actor {
            ambient: sounds.ambient,
            sounds,
            wet: None,
            offline: None,
            airborne: None,
            last_motion: None,
            operational: false,
            housing: None,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Receipt {
    actor: u32,
    voice: Option<Id>,
    eva: Option<&'static str>,
    click: bool,
    general: Option<&'static str>,
}
fn power_voice(cue: rera21_match::battle::support::PowerCue) -> Option<&'static str> {
    use rera21_match::battle::support::{PowerCue::*, PowerKind::*};
    Some(match cue {
        MissileWarning { .. } => "eva_nuclearmissilelaunched",
        Ready(MultiMissile) => "eva_nuclearmissileready",
        Ready(IronCurtain) => "eva_ironcurtainready",
        Ready(LightningStorm) => "eva_lightningstormready",
        Ready(ChronoSphere) => "eva_chronosphereready",
        Ready(ParaDrop | AmerParaDrop) => "eva_reinforcementsready",
        Ready(PsychicDominator) => "eva_psychicdominatorready",
        Ready(SpyPlane) => "eva_spyplaneready",
        Ready(GeneticConverter) => "eva_geneticmutatorready",
        Ready(ForceShield) => "eva_forceshieldready",
        Ready(PsychicReveal) => "eva_psychicrevealready",
        Ready(ChronoWarp) => return None,
        // Detection slots refer to the original rules list, including skipped entries.
        Detected { list_index } => match list_index {
            0 => "eva_nuclearsilodetected",
            1 => "eva_ironcurtaindetected",
            2 => "eva_weatherdeviceready",
            3 => "eva_chronospheredetected",
            7 => "eva_psychicdominatordetected",
            9 => "eva_geneticmutatordetected",
            _ => return None,
        },
    })
}

impl Audio {
    pub fn power_notice(
        &self,
        cue: rera21_match::battle::support::PowerCue,
        observer: bool,
        land: &Terrain,
        cam: (i32, i32),
    ) {
        if let rera21_match::battle::support::PowerCue::MissileWarning { x, y } = cue {
            // This positional warning is global, even under shroud.
            self.at(
                self.cues.general.get("digsound").copied(),
                Origin::Cell(x, y),
                x,
                y,
                land,
                cam,
            );
        } else if observer {
            return;
        }
        if let Some(key) = power_voice(cue) {
            self.eva(key);
        }
    }

    /// A map can remap interface sounds. Leave those overrides in the match.
    pub fn shell_cues(&mut self, lib: &Library) {
        self.cues.general.clear();
        self.cues
            .general(&self.catalog, &ini(lib, lib.rules_ini_names()));
    }

    pub(super) fn clear_battle_audio(&mut self) {
        self.cues.animations.clear();
        self.cues.pending.clear();
        self.cues.falling.clear();
        self.cues.wrecks.clear();
        self.cues.activities.clear();
        self.cues.turning.clear();
        self.send(Command::Clear);
    }

    pub fn battle(&mut self, lib: &Library, rules: Option<&Ini>, side: u8, state: &BattleResponse) {
        self.clear_battle_audio();
        let c = &mut self.cues;
        c.actors.clear();
        c.loops.clear();
        c.charges.clear();
        c.last_cue = 0;
        c.last_motor_tick = None;
        c.satellite = None;
        c.catalog_revision = None;
        c.last_pan = None;
        c.listener = Listener::default();
        c.side = usize::from(side.min(2));
        c.general.clear();
        let base = ini(lib, lib.rules_ini_names());
        if let Some(rules) = rules {
            c.general(&self.catalog, &base);
            c.bind(&self.catalog, rules);
        } else {
            c.bind(&self.catalog, &base);
        }
        c.charge_tick = c.general.get("bombtickingsound").copied();
        if let BattleResponse::State { units, tick, .. } = state {
            c.tick = *tick;
            for u in units.iter() {
                let s = c.actor(u);
                c.actors.insert(u.id, s);
            }
        }
        if self.music_enabled && !self.catalog.list.is_empty() {
            let n = if self.settings.shuffle {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .subsec_nanos() as usize
                    % self.catalog.list.len()
            } else {
                0
            };
            self.play_track(n);
        }
    }

    pub(crate) fn target_prompt(&self, prompt: TargetPrompt) {
        match prompt {
            TargetPrompt::Placement => self.general("guibuildsound"),
            TargetPrompt::Support => self.eva("eva_selecttarget"),
        }
    }

    fn respond(&self, unit: u32, id: Id) {
        let play = Play {
            id,
            origin: Origin::Response(unit),
            gain: 1.,
            pan: 0,
        };
        self.send(if self.cues.responses_wait {
            Command::Respond(play)
        } else {
            Command::Play(play)
        });
    }

    /// One unit answers for a click, a band or a team. `joined` lists the units
    /// this action added, in the order it reached them. The first one speaks
    /// for the group, and nobody takes over when it has no voice.
    pub fn selection(&self, joined: &[u32]) {
        self.selection_each(joined.get(..1).unwrap_or_default());
    }

    /// Every unit added by a select-all key answers. The Limit of each sound
    /// decides how many are heard together.
    pub fn selection_each(&self, joined: &[u32]) {
        for &unit in joined {
            if let Some(id) = self.cues.actors.get(&unit).and_then(Actor::selection) {
                self.respond(unit, id);
            }
        }
    }
    pub fn receipt(
        &self,
        r: &Request,
        old: Option<&BattleResponse>,
        session: &rera21_match::battle::BattleSession,
    ) -> Receipt {
        use Request::*;
        let mut result = Receipt::default();
        let Some(BattleResponse::State {
            units,
            catalog,
            queues,
            ..
        }) = old
        else {
            return result;
        };
        match r {
            Build { type_id } => {
                result.click = true;
                if !queues
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .any(|q| q.head.type_id == *type_id && !q.paused)
                {
                    result.eva = Some(
                        if catalog.iter().any(|c| c.type_id == *type_id && c.kind != 2) {
                            "eva_training"
                        } else {
                            "eva_building"
                        },
                    );
                }
            }
            Produce { .. } => {
                result.eva = Some("eva_training");
                result.click = true;
            }
            PauseBuild { type_id } => {
                result.click = true;
                result.eva = Some(
                    if queues
                        .as_deref()
                        .unwrap_or_default()
                        .iter()
                        .any(|q| q.head.type_id == *type_id && q.paused)
                    {
                        "eva_building"
                    } else {
                        "eva_onhold"
                    },
                );
            }
            Cancel {} | CancelAllBuild { .. } | CancelBuild { .. } => {
                result.click = true;
                result.eva = Some("eva_canceled");
            }
            Move { ids, .. }
                if matches!(ids.as_slice(), [id]
                if session.building_ground(*id) == Some(rera21_match::battle::BuildingGround::Rally)) =>
            {
                result.eva = Some("eva_newrallypointestablished");
            }
            Place { .. } if !session.local_is_observer() => result.general = Some("buildingslam"),
            Stop { .. } => result.general = Some("stopsound"),
            GuardArea { .. } | Escort { .. } => result.general = Some("guardsound"),
            Scatter { .. } => result.general = Some("scattersound"),
            Repair { id } => {
                if session.can_repair_structure(*id) {
                    result.general = Some("genericclick");
                    if !session.repairing_structure(*id) {
                        result.eva = Some("eva_repairing");
                    }
                }
            }
            Sell { .. } => {}
            SellWall { .. } => {
                result.eva = Some("eva_structuresold");
                result.general = Some("sellsound");
            }
            _ => {
                if matches!(r, Guard { .. }) {
                    result.general = Some("guardsound");
                }
                let actor = match r {
                    Move { ids, .. }
                    | Guard { ids, .. }
                    | Gather { ids, .. }
                    | Attack { ids, .. }
                    | ForceAttack { ids, .. }
                    | AttackMove { ids, .. }
                    | AttackGround { ids, .. }
                    | AttackTerrain { ids, .. }
                    | Board { ids, .. }
                    | Garrison { ids, .. }
                    | GroupTarget { ids, .. }
                    | EnterFacility { ids, .. }
                    | Dock { ids, .. }
                    | DeploySelected { ids, .. }
                    | RepairTarget { ids, .. }
                    | DisarmCharge { ids, .. } => ids.iter().copied().find(|id| {
                        !self
                            .cues
                            .actors
                            .get(id)
                            .is_some_and(|s| s.offline == Some(true))
                    }),
                    Deploy { id }
                    | Unload { id }
                    | Capture { id, .. }
                    | PlantCharge { id, .. }
                    | EngineerRepair { id, .. }
                    | Demolish { id, .. }
                    | Infiltrate { id, .. } => Some(*id),
                    _ => None,
                };
                let Some(actor) = actor.filter(|id| {
                    !self
                        .cues
                        .actors
                        .get(id)
                        .is_some_and(|s| s.offline == Some(true))
                }) else {
                    return result;
                };
                let Some(u) = unit(units, actor).filter(|u| u.side == 0 && u.hp > 0) else {
                    return result;
                };
                let s = self
                    .cues
                    .actors
                    .get(&actor)
                    .map(|actor| &actor.sounds)
                    .unwrap_or_else(|| self.cues.sounds(u));
                result.actor = actor;
                result.voice = match r {
                    _ if s.secondary.is_some() && session.attack_slot(actor, r) == Some(1) => {
                        s.secondary
                    }
                    Attack { .. }
                    | ForceAttack { .. }
                    | AttackGround { .. }
                    | AttackTerrain { .. } => s.attack.or(s.mov),
                    PlantCharge { .. } | Demolish { .. } => s.special.or(s.attack),
                    Gather { .. } => s.harvest.or(s.mov),
                    Capture { .. } | EngineerRepair { .. } | Infiltrate { .. } => {
                        s.capture.or(s.special).or(s.mov)
                    }
                    Deploy { .. } | DeploySelected { .. } | Unload { .. } => s.deploy,
                    Board { .. } | Garrison { .. } | EnterFacility { .. } | Dock { .. } => {
                        s.enter.or(s.mov)
                    }
                    _ => s.mov,
                };
            }
        }
        result
    }
    pub fn accepted(&self, r: Receipt, feedback: &[rera21_match::battle::FeedbackPulse]) {
        if let Some(key) = r.general {
            self.general(key);
        }
        if r.click {
            self.general("guibuildsound");
        }
        if let Some(key) = r.eva {
            self.eva(key);
        }
        let mut answer = r.voice.map(|id| (r.actor, id));
        if let Some(f) = feedback.first()
            && let Some(s) = self.cues.actors.get(&f.unit)
        {
            let voice = match f.kind {
                OrderFeedback::SpecialAttack => s.special.or(s.attack),
                OrderFeedback::Capture => s.capture,
                OrderFeedback::Enter => s.enter,
                OrderFeedback::Attack if f.unit == r.actor => r.voice.or(s.attack),
                OrderFeedback::Attack => s.attack,
                _ => None,
            };
            // The unit whose voice is used also owns the answer.
            answer = voice.map(|id| (f.unit, id)).or(answer);
        }
        if let Some((unit, id)) = answer {
            self.respond(unit, id);
        }
    }
    pub(crate) fn set_listener(&mut self, (width, height): (i32, i32)) {
        self.cues.listener = Listener {
            width: width.max(1),
            height: height.max(1),
        };
    }

    fn spatial(
        &self,
        id: Id,
        origin: Origin,
        cell: (i32, i32),
        land: &Terrain,
        cam: (i32, i32),
    ) -> Option<Play> {
        self.projected(
            id,
            origin,
            Listener::world_offset(land.world(cell.0, cell.1), cam),
        )
    }

    fn projected(&self, id: Id, origin: Origin, (dx, dy): (i32, i32)) -> Option<Play> {
        let s = &self.catalog.specs[id];
        let gain = if s.local {
            1.
        } else {
            (1. - self.cues.listener.outside_view(dx, dy) / s.range).max(if s.global {
                s.min
            } else {
                0.
            })
        };
        if gain < FAINTEST {
            return None;
        }
        let pan = if s.local {
            0
        } else {
            // Pan uses the entire tactical viewport, with signed floor for
            // left-of-centre positions.
            self.cues.listener.pan(dx)
        };
        Some(Play {
            id,
            origin,
            gain,
            pan,
        })
    }
    fn at(&self, id: Option<Id>, origin: Origin, x: i32, y: i32, land: &Terrain, cam: (i32, i32)) {
        if let Some(p) = id.and_then(|id| self.spatial(id, origin, (x, y), land, cam)) {
            self.send(Command::Play(p));
        }
    }
    pub fn deployment(
        &self,
        cue: rera21_match::battle::DeploymentCue,
        source: &str,
        land: &Terrain,
        cam: (i32, i32),
    ) {
        use rera21_match::battle::DeploymentChange;
        let id = match cue.change {
            DeploymentChange::Unfold if self.cues.building_drop_on_unfold => {
                if cue.side != 0 {
                    return;
                }
                self.cues.general.get("buildingdrop").copied()
            }
            DeploymentChange::Stance(false) => get(&self.cues.units, source).and_then(|s| s.off),
            DeploymentChange::Stance(true) | DeploymentChange::Unfold | DeploymentChange::Pack => {
                get(&self.cues.units, source).and_then(|s| s.on)
            }
        };
        self.at(id, Origin::Actor(cue.id), cue.x, cue.y, land, cam);
    }

    pub fn credit_tick(&self, rising: bool) {
        if let Some(id) = self.cues.credit_ticks[usize::from(!rising)] {
            self.send(Command::Play(Play {
                id,
                origin: Origin::Ui,
                gain: 0.5,
                pan: 0,
            }));
        }
    }
    pub fn radar_change(&self, online: bool) {
        self.general(if online { "radaron" } else { "radaroff" });
    }
    pub fn deck(
        &self,
        event: rera21_match::battle::DeckEvent,
        state: &BattleResponse,
        land: &Terrain,
        cam: (i32, i32),
    ) {
        use rera21_match::battle::DeckEvent;
        let BattleResponse::State { units, .. } = state else {
            return;
        };
        let id = match event {
            DeckEvent::Launch(id) | DeckEvent::Recovery(id) => id,
        };
        let Some(host) = unit(units, id).filter(|u| u.hp > 0) else {
            return;
        };
        let Some(actor) = self.cues.actors.get(&id) else {
            return;
        };
        let sound = match event {
            DeckEvent::Launch(_) => actor.ignition,
            DeckEvent::Recovery(_) => actor.recovery,
        };
        self.at(sound, Origin::Actor(id), host.x, host.y, land, cam);
    }

    pub fn sale(&self, cue: rera21_match::battle::SaleCue, land: &Terrain, cam: (i32, i32)) {
        use rera21_match::battle::SaleCue;
        match cue {
            SaleCue::Started { id, x, y, .. } => {
                let sold = self.cues.general.get("sellsound").copied();
                let pack = self.cues.actors.get(&id).and_then(|s| s.packup);
                self.at(sold, Origin::Actor(id), x, y, land, cam);
                self.at(pack, Origin::Actor(id), x, y, land, cam);
            }
            SaleCue::Completed { .. } => self.eva("eva_structuresold"),
        }
    }
    pub fn bridge_repaired(
        &self,
        (x, y): (i32, i32),
        announce: bool,
        land: &Terrain,
        cam: (i32, i32),
    ) {
        if announce {
            self.eva("eva_bridgerepaired");
        }
        // An independent world effect. It can be global, spatial or absent
        // according to the selected rules and sound catalog.
        let id = self.cues.general.get("repairbridgesound").copied();
        self.at(id, Origin::Cell(x, y), x, y, land, cam);
    }
    fn clip_sound(&self, id: Id, position: [i32; 3], land: &Terrain, cam: (i32, i32)) {
        let [x, y, _] = position.map(|v| v.saturating_add(128).div_euclid(256));
        self.at(Some(id), Origin::Cell(x, y), x, y, land, cam);
    }

    pub fn fragment_effect(&self, effect: &FragmentEffect, land: &Terrain, cam: (i32, i32)) {
        if let Ok(name) = std::str::from_utf8(&effect.name)
            && let Some(&id) = get(&self.cues.art, name.trim_end_matches('\0'))
        {
            self.clip_sound(id, effect.position, land, cam);
        }
    }

    pub fn sync_wrecks(
        &mut self,
        session: &rera21_match::battle::BattleSession,
        land: &Terrain,
        cam: (i32, i32),
    ) {
        if self.cues.wrecks.is_empty() {
            return;
        }
        let mut active = std::mem::take(&mut self.cues.wrecks);
        for (body, _) in session.visible_wrecks() {
            let Some((play, seen)) = active.get_mut(&body.id) else {
                continue;
            };
            let [x, y, _] = body.position;
            let cell = ((x + 128).div_euclid(256), (y + 128).div_euclid(256));
            if let Some(next) = self.spatial(play.id, play.origin, cell, land, cam) {
                if next.pan != play.pan || next.gain != play.gain {
                    self.send(Command::Position(next));
                    *play = next;
                }
                *seen = true;
            }
        }
        // A wreck can leave the map or cross the shroud before landing.
        active.retain(|_, (play, seen)| {
            if std::mem::take(seen) {
                return true;
            }
            self.send(Command::StopAt(play.origin));
            false
        });
        self.cues.wrecks = active;
    }

    fn sync_falling_sounds(&mut self, land: &Terrain, cam: (i32, i32)) {
        let mut falling = std::mem::take(&mut self.cues.falling);
        falling.retain_mut(|f| {
            let age = self.cues.tick.saturating_sub(f.start);
            let landing = f.flight.touchdown();
            let (dx, dy, _) = f.flight.advance_to(age.min(landing));
            let x = f.cell.0 + dx.saturating_add(128).div_euclid(256);
            let y = f.cell.1 + dy.saturating_add(128).div_euclid(256);
            if age >= landing {
                if let Some(p) = f.playing {
                    self.send(Command::StopAt(p.origin));
                }
                let cue = if land.surface(x, y) == crate::terrain::SURFACE_WATER {
                    f.water
                } else {
                    f.land
                };
                self.at(cue, Origin::Cell(x, y), x, y, land, cam);
                return false;
            }
            if let Some(play) = f.playing {
                let next = self.spatial(play.id, play.origin, (x, y), land, cam);
                match next {
                    Some(p) if p.pan != play.pan || p.gain != play.gain => {
                        self.send(Command::Position(p))
                    }
                    None => self.send(Command::StopAt(play.origin)),
                    _ => {}
                }
                f.playing = next;
            }
            true
        });
        self.cues.falling = falling;
    }

    pub fn sync_impact_sounds(
        &mut self,
        mut age: impl FnMut(u64) -> Option<u32>,
        land: &Terrain,
        cam: (i32, i32),
    ) {
        if !self.cues.falling.is_empty() {
            self.sync_falling_sounds(land, cam);
        }
        if self.cues.pending.is_empty() {
            return;
        }
        let mut pending = std::mem::take(&mut self.cues.pending);
        pending.retain(|p| {
            let now = if p.animation == 0 {
                self.cues.tick.saturating_sub(p.start)
            } else if let Some(now) = age(p.animation) {
                now
            } else {
                return false;
            };
            if now < p.delay {
                return true;
            }
            self.clip_sound(p.id, p.position, land, cam);
            false
        });
        self.cues.pending = pending;
    }

    pub(crate) fn damage(
        &self,
        hit: DamageCue,
        hud: &mut Hud,
        observer: bool,
        land: &Terrain,
        cam: (i32, i32),
    ) {
        for id in self.cues.damage_cues(hit).into_iter().flatten() {
            self.at(Some(id), Origin::Actor(hit.target), hit.x, hit.y, land, cam);
        }
        if observer || hit.side != 0 {
            return;
        }
        let Some(actor) = self.cues.actors.get(&hit.target) else {
            return;
        };
        if hit.kind == 2
            && hit.sourced
            && !actor.insignificant
            && !(hit.single_cell && actor.undeploys)
            && hud.battle_alert(BattleAlert::Base, hit.x, hit.y, hit.tick)
        {
            self.eva("eva_ourbaseisunderattack");
            self.general("baseunderattacksound");
        } else if hit.kind == 1
            && actor.harvester
            && hud.battle_alert(BattleAlert::Harvester, hit.x, hit.y, hit.tick)
        {
            self.eva("eva_oreminerunderattack");
        }
    }

    pub(crate) fn life_event(&self, hud: &mut Hud, event: rera21_match::battle::LifeEvent) {
        use rera21_match::battle::{ExitKind, LifeEvent};
        if let LifeEvent::Defeated { side, kind } = event
            && kind != ExitKind::Observe
        {
            hud.post_defeat(side);
            // The local player already has the dedicated loss cue.
            if side != 0 {
                self.eva("eva_playerdefeated");
            }
        }
    }

    pub fn loss(
        &mut self,
        hud: &mut Hud,
        event: CombatVisual,
        ty: Option<&str>,
        loss: Option<&Loss>,
        land: &Terrain,
        cam: (i32, i32),
    ) {
        match event.kind {
            CombatVisualKind::UnitCreated
            | CombatVisualKind::ProductFinished
            | CombatVisualKind::WallCrushed { .. }
            | CombatVisualKind::VehicleCrushed => {
                let cue = ty
                    .and_then(|name| get(&self.cues.units, name))
                    .and_then(|sounds| match event.kind {
                        CombatVisualKind::UnitCreated => sounds.create_unit,
                        CombatVisualKind::ProductFinished => sounds.create,
                        _ => sounds.crushed,
                    });
                self.at(
                    cue,
                    Origin::Cell(event.x, event.y),
                    event.x,
                    event.y,
                    land,
                    cam,
                );
                return;
            }
            CombatVisualKind::CratePickup(kind) => {
                if let Some(key) = pickup_sound(kind, event.side, self.cues.observer) {
                    self.at(
                        self.cues.general.get(key).copied(),
                        Origin::Cell(event.x, event.y),
                        event.x,
                        event.y,
                        land,
                        cam,
                    );
                }
                return;
            }
            CombatVisualKind::Promoted { elite } => {
                if event.side == 0 && !self.cues.observer {
                    let key = if elite {
                        "upgradeelitesound"
                    } else {
                        "upgradeveteransound"
                    };
                    self.at(
                        self.cues.general.get(key).copied(),
                        Origin::Actor(event.target),
                        event.x,
                        event.y,
                        land,
                        cam,
                    );
                    self.eva("eva_unitpromoted");
                }
                return;
            }
            CombatVisualKind::TurretMotion { turning } => {
                let id = event.target;
                self.stop_turret(id);
                if turning
                    && let Some(cue) = self.cues.actors.get(&id).and_then(|a| a.turret_rotate)
                    && let Some(p) =
                        self.spatial(cue, Origin::Turret(id), (event.x, event.y), land, cam)
                {
                    self.cues.turning.insert(id, p);
                    self.send(Command::Play(p));
                }
                return;
            }
            CombatVisualKind::ControlTaken { previous_side } => {
                if !self.cues.observer && (previous_side == 0 || event.side == 0) {
                    self.at(
                        self.cues.general.get("yurimindcontrolsound").copied(),
                        Origin::Actor(event.target),
                        event.x,
                        event.y,
                        land,
                        cam,
                    );
                }
                return;
            }
            CombatVisualKind::ControlReleased => {
                let cue = ty
                    .and_then(|name| get(&self.cues.units, name))
                    .and_then(|s| s.mind_cleared)
                    .or_else(|| self.cues.general.get("mindclearedsound").copied());
                self.at(
                    cue,
                    Origin::Actor(event.target),
                    event.x,
                    event.y,
                    land,
                    cam,
                );
                return;
            }
            CombatVisualKind::ControlOverload => {
                self.at(
                    self.cues
                        .general
                        .get("mastermindoverloaddeathsound")
                        .copied(),
                    Origin::Actor(event.target),
                    event.x,
                    event.y,
                    land,
                    cam,
                );
                return;
            }
            CombatVisualKind::WorkersFreed => {
                self.at(
                    self.cues.general.get("slavesfreesound").copied(),
                    Origin::Cell(event.x, event.y),
                    event.x,
                    event.y,
                    land,
                    cam,
                );
                return;
            }
            CombatVisualKind::ReactorTransfer { entering, x, y } => {
                let key = if entering {
                    "enterbioreactorsound"
                } else {
                    "leavebioreactorsound"
                };
                self.at(
                    self.cues.general.get(key).copied(),
                    Origin::Actor(event.target),
                    x,
                    y,
                    land,
                    cam,
                );
                return;
            }
            CombatVisualKind::BunkerWalls { raised, .. } => {
                let key = if raised {
                    "bunkerwallsupsound"
                } else {
                    "bunkerwallsdownsound"
                };
                self.at(
                    self.cues.general.get(key).copied(),
                    Origin::Actor(event.target),
                    event.x,
                    event.y,
                    land,
                    cam,
                );
                return;
            }
            CombatVisualKind::RotaryReport { stage, elite } => {
                let origin = Origin::Rotary(event.target);
                self.send(Command::StopAt(origin));
                let cue = self
                    .cues
                    .actors
                    .get(&event.target)
                    .and_then(|actor| self.cues.rotary.get(actor.rotary?))
                    .and_then(|set| set.get(usize::from(stage?)))
                    .and_then(|pair| pair[usize::from(elite)]);
                self.at(cue, origin, event.x, event.y, land, cam);
                return;
            }
            CombatVisualKind::Power(phase) => {
                use rera21_match::battle::PowerPhase::*;
                let announcement = match phase {
                    Curtain => Some("eva_ironcurtainactivated"),
                    Shield => Some("eva_forceshieldactivated"),
                    Mutate => Some("eva_geneticmutatoractivated"),
                    DominatorRise => Some("eva_psychicdominatoractivated"),
                    StormApproaching => Some("eva_lightningstormcreated"),
                    _ => None,
                };
                if let Some(key) = announcement {
                    self.eva(key);
                }
                let key = match phase {
                    Shield => "shieldstart",
                    ShieldFading => "shieldfade",
                    Curtain => "ironcurtaininvokeanim",
                    Reveal => "psychicrevealactivatesound",
                    Mutate => "geneticmutatoractivatesound",
                    IonBlast(_) => return,
                    DominatorRise => "psychicdominatoractivatesound",
                    DominatorStrike => "dominatorsecondanim",
                    StormBolt { sound, .. } => {
                        let cue = sound
                            .and_then(|i| self.cues.thunder.get(usize::from(i)).copied().flatten());
                        self.at(
                            cue,
                            Origin::Cell(event.x, event.y),
                            event.x,
                            event.y,
                            land,
                            cam,
                        );
                        return;
                    }
                    StormImpact { .. } => "weatherconboltexplosion",
                    MissileLaunch => "nuketakeoff",
                    StormApproaching => return,
                    StormStart => {
                        self.general("stormsound");
                        return;
                    }
                    SpyCamera => "spyplanecamera",
                    Warhead => "nukedetonation",
                    WarheadIntro => {
                        self.at(
                            self.cues.art.get("nukeball").copied(),
                            Origin::Cell(event.x, event.y),
                            event.x,
                            event.y,
                            land,
                            cam,
                        );
                        return;
                    }
                    StormCloud { .. } => return,
                };
                self.at(
                    self.cues.general.get(key).copied(),
                    Origin::Cell(event.x, event.y),
                    event.x,
                    event.y,
                    land,
                    cam,
                );
                return;
            }
            CombatVisualKind::ChargeAttached => {
                // Only the bomber's own player hears the charge being set.
                if event.side == 0 && !self.cues.observer {
                    self.at(
                        self.cues.general.get("bombattachsound").copied(),
                        Origin::Charge(event.target),
                        event.x,
                        event.y,
                        land,
                        cam,
                    );
                }
                return;
            }
            CombatVisualKind::BridgeBlast => {
                let cue = ty.and_then(|key| get(&self.cues.art, key)).copied();
                self.at(
                    cue,
                    Origin::Cell(event.x, event.y),
                    event.x,
                    event.y,
                    land,
                    cam,
                );
                return;
            }
            CombatVisualKind::ImpactDebris
            | CombatVisualKind::ChronoSparkle(_)
            | CombatVisualKind::InfantryRemains { .. }
            | CombatVisualKind::WreckSmoke(_)
            | CombatVisualKind::Restored => return,
            CombatVisualKind::WarpOut(_)
            | CombatVisualKind::WarpArrival { .. }
            | CombatVisualKind::ChronoBlast { .. }
            | CombatVisualKind::WarpAway => {
                let actor = self.cues.actors.get(&event.target);
                let (cue, key) = match event.kind {
                    CombatVisualKind::WarpOut(_) => {
                        (actor.and_then(|s| s.warp_out), "chronooutsound")
                    }
                    CombatVisualKind::WarpArrival { .. } => {
                        (actor.and_then(|s| s.warp_in), "chronoinsound")
                    }
                    CombatVisualKind::ChronoBlast { destination: true } => {
                        (None, "chronoblastdest")
                    }
                    CombatVisualKind::ChronoBlast { destination: false } => (None, "chronoblast"),
                    _ => (None, "warpaway"),
                };
                self.at(
                    cue.or_else(|| self.cues.general.get(key).copied()),
                    Origin::Actor(event.target),
                    event.x,
                    event.y,
                    land,
                    cam,
                );
                return;
            }
            _ => {}
        }
        if let Some(loss) = loss
            && let Some(ids) = ty.and_then(|name| get(&self.cues.explosions, name))
        {
            if loss.bursts.is_empty() {
                if let Some(&Some(id)) = loss.explosion.and_then(|i| ids.get(i)) {
                    self.clip_sound(id, loss.origin, land, cam);
                }
            } else {
                for burst in &loss.bursts {
                    let Some(&Some(id)) = ids.get(burst.index) else {
                        continue;
                    };
                    if burst.delay == 0 {
                        self.clip_sound(id, burst.position, land, cam);
                    } else {
                        self.cues.pending.push(PendingSound {
                            id,
                            animation: burst.animation_id,
                            start: event.tick,
                            delay: burst.delay,
                            position: burst.position,
                        });
                    }
                }
            }
        }
        let death = match event.kind {
            CombatVisualKind::InfantryDeath { code, .. }
            | CombatVisualKind::InfantryDeathClip { code, .. } => Some(code),
            CombatVisualKind::InfantryMutation { .. } => Some(9),
            _ => None,
        };
        if let Some(report) = death
            .and_then(|code| self.cues.death_reports.get(usize::from(code)))
            .copied()
            .flatten()
        {
            self.at(
                Some(report),
                Origin::Cell(event.x, event.y),
                event.x,
                event.y,
                land,
                cam,
            );
        }
        let kind = ty
            .and_then(|key| get(&self.cues.units, key))
            .or_else(|| self.cues.actors.get(&event.target).map(|a| &a.sounds));
        let cue = match event.kind {
            CombatVisualKind::ShipSinking => {
                self.at(
                    kind.and_then(|s| s.sinking_voice),
                    Origin::Actor(event.target),
                    event.x,
                    event.y,
                    land,
                    cam,
                );
                kind.and_then(|s| s.sinking)
                    .or_else(|| self.cues.general.get("sinkingsound").copied())
            }
            CombatVisualKind::CrashStarted | CombatVisualKind::AirLoss { .. } => {
                if event.side == 0 && !self.cues.observer {
                    self.at(
                        kind.and_then(|s| s.crash_voice),
                        Origin::Actor(event.target),
                        event.x,
                        event.y,
                        land,
                        cam,
                    );
                }
                if let Some(play) = kind.and_then(|s| s.crashing).and_then(|id| {
                    self.spatial(
                        id,
                        Origin::Falling(event.target),
                        (event.x, event.y),
                        land,
                        cam,
                    )
                }) {
                    self.send(Command::Play(play));
                    if matches!(event.kind, CombatVisualKind::AirLoss { .. }) {
                        self.cues.wrecks.insert(event.target, (play, false));
                    }
                }
                if event.kind == CombatVisualKind::CrashStarted {
                    return;
                }
                None
            }
            CombatVisualKind::CrashImpact | CombatVisualKind::WreckImpact { .. } => {
                self.cues.wrecks.remove(&event.target);
                self.send(Command::StopAt(Origin::Falling(event.target)));
                if event.deck == 0
                    && land.surface(event.x, event.y) == crate::terrain::SURFACE_WATER
                {
                    kind.and_then(|s| s.impact_water)
                } else {
                    kind.and_then(|s| s.impact_land)
                }
            }
            CombatVisualKind::AirborneInfantryDeath(flight) => {
                let cell = (event.x, event.y);
                self.at(
                    self.cues.general.get("infantryexplode").copied(),
                    Origin::Cell(event.x, event.y),
                    event.x,
                    event.y,
                    land,
                    cam,
                );
                let playing = kind.and_then(|s| s.crashing).and_then(|id| {
                    self.spatial(id, Origin::Falling(event.target), cell, land, cam)
                });
                if event.side == 0 {
                    self.at(
                        kind.and_then(|s| s.crash_voice),
                        Origin::Actor(event.target),
                        event.x,
                        event.y,
                        land,
                        cam,
                    );
                }
                if let Some(p) = playing {
                    self.send(Command::Play(p));
                }
                self.cues.falling.push(FallingSound {
                    start: event.tick,
                    cell,
                    flight,
                    playing,
                    land: kind.and_then(|s| s.impact_land),
                    water: kind.and_then(|s| s.impact_water),
                });
                None
            }
            CombatVisualKind::Crushed => kind.and_then(|s| s.crushed),
            CombatVisualKind::BuildingDeath => kind
                .and_then(|s| super::mix::loss_sound(&s.die, event.target, event.tick))
                .or_else(|| self.cues.general.get("buildingdiesound").copied()),
            _ => kind.and_then(|s| super::mix::loss_sound(&s.die, event.target, event.tick)),
        };
        self.at(
            cue,
            Origin::Actor(event.target),
            event.x,
            event.y,
            land,
            cam,
        );
        if event.side == 0
            && !matches!(
                event.kind,
                CombatVisualKind::BuildingDeath | CombatVisualKind::WreckImpact { .. }
            )
            && !kind.is_some_and(|s| s.spawned)
            && !self.cues.observer
            && hud.battle_alert(BattleAlert::UnitLost, event.x, event.y, event.tick)
        {
            self.eva("eva_unitlost");
        }
    }
    pub fn shots(
        &self,
        old: Option<&BattleResponse>,
        batch: &RoundBatch<'_>,
        land: &Terrain,
        cam: (i32, i32),
    ) {
        for &(plane, [x, y, h]) in batch.chute_cues() {
            let Some(&id) = self.cues.general.get("chutesound") else {
                break;
            };
            let z = h + i32::from(land.z_at((x + 128).div_euclid(256), (y + 128).div_euclid(256)))
                * 104;
            let (wx, wy) = crate::motion::project_leptons(x.into(), y.into(), z.into());
            if let Some(p) = self.projected(
                id,
                Origin::Actor(plane),
                Listener::world_offset((wx, wy), cam),
            ) {
                self.send(Command::Play(p));
            }
        }
        for &(source, [x, y, z]) in batch.disk_charge_cues() {
            let Some(&id) = self.cues.general.get("disklaserchargeup") else {
                break;
            };
            let (wx, wy) = crate::motion::project_leptons(x.into(), y.into(), z.into());
            if let Some(p) = self.projected(
                id,
                Origin::Actor(source),
                Listener::world_offset((wx, wy), cam),
            ) {
                self.send(Command::Play(p));
            }
        }
        for (shot, source) in batch.weapon_cues() {
            let sounds = if let Some(name) = source {
                self.cues.units.get(name)
            } else if let Some(actor) = self.cues.actors.get(&shot.from) {
                Some(&actor.sounds)
            } else if let Some(BattleResponse::State { units, .. }) = old {
                unit(units, shot.from).map(|u| self.cues.sounds(u))
            } else {
                None
            };
            let report = sounds.and_then(|s| {
                if shot.occupant {
                    s.occupied_report(shot.elite, shot.variant)
                } else {
                    s.report(shot.slot, shot.elite, shot.gunner_mode, shot.variant)
                }
            });
            self.at(report, Origin::Actor(shot.from), shot.x, shot.y, land, cam);
        }
    }

    /// The unit left the field. A change of type keeps its waiting answer.
    fn retire_actor(&mut self, id: u32) {
        self.remove_actor(id);
        self.send(Command::DropResponse(id));
    }

    fn remove_actor(&mut self, id: u32) {
        if self
            .cues
            .actors
            .remove(&id)
            .is_some_and(|s| s.rotary.is_some())
        {
            self.send(Command::StopAt(Origin::Rotary(id)));
        }
        self.stop_activity(id);
        self.stop_turret(id);
    }

    fn stop_turret(&mut self, id: u32) {
        if let Some(p) = self.cues.turning.remove(&id) {
            self.send(Command::StopAt(p.origin));
        }
    }

    fn stop_activity(&mut self, id: u32) {
        if let Some((_, Some(p))) = self.cues.activities.remove(&id) {
            self.send(Command::StopAt(p.origin));
        }
    }

    pub fn infiltration(
        &self,
        cue: rera21_match::battle::InfiltrationCue,
        hud: &mut Hud,
        observer: bool,
    ) {
        use rera21_match::battle::InfiltrationKind::*;
        if observer {
            return;
        }
        let owner = cue.victim_is_local();
        let accepted = hud.battle_alert(BattleAlert::Infiltration, cue.x, cue.y, cue.tick);
        if !accepted && !(owner && matches!(cue.kind, SuperWeapon(_))) {
            return;
        }
        match (cue.kind, owner) {
            (Radar, true) => self.eva("eva_radarsabotaged"),
            (Radar, false) => self.eva("eva_buildinginfradarsabotaged"),
            (Cash, true) => self.eva("eva_cashstolen"),
            (Cash, false) => self.eva("eva_buildinginfcashstolen"),
            (Technology, true) => self.eva("eva_technologystolen"),
            (Power, true) => self.eva("eva_powersabotaged"),
            (Technology | Power, false) => {
                self.eva("eva_buildinginfiltrated");
                self.eva(if cue.kind == Power {
                    "eva_enemybasepowereddown"
                } else {
                    "eva_newtechnologyacquired"
                });
            }
            (SuperWeapon(_), _) => self.eva("eva_buildinginfiltrated"),
        }
    }

    pub fn facility(
        &self,
        cue: rera21_match::battle::FacilityCue,
        source: Option<&str>,
        hud: &mut Hud,
        observer: bool,
        land: &Terrain,
        cam: (i32, i32),
    ) {
        use rera21_match::battle::FacilityCue;
        let cue = match cue {
            FacilityCue::Captured { .. } if observer => return,
            FacilityCue::Captured {
                tick,
                building,
                side,
                x,
                y,
                ..
            } => {
                let sounds = source
                    .and_then(|name| get(&self.cues.units, name))
                    .or_else(|| self.cues.actors.get(&building).map(|a| &a.sounds));
                if let Some(sounds) = sounds.filter(|s| s.needs_engineer) {
                    if side != 0 {
                        self.eva("eva_techbuildinglost");
                    } else if let Some(id) = sounds.capture_eva.and_then(|v| v[self.cues.side]) {
                        self.send(Command::Play(Play::ui(id)));
                    }
                } else if hud.battle_alert(BattleAlert::BuildingCaptured, x, y, tick) {
                    self.eva("eva_buildingcaptured");
                }
                return;
            }
            FacilityCue::Recycled {
                building,
                actor,
                side,
                x,
                y,
                tick,
                grinding,
                ..
            } => {
                let sounds = source
                    .and_then(|name| get(&self.cues.units, name))
                    .or_else(|| self.cues.actors.get(&actor).map(|a| &a.sounds));
                if let Some(sounds) = sounds {
                    if !observer && side == 0 {
                        self.at(
                            super::mix::loss_sound(&sounds.die_voice, actor, tick),
                            Origin::Actor(actor),
                            x,
                            y,
                            land,
                            cam,
                        );
                    }
                    self.at(
                        super::mix::loss_sound(&sounds.die, actor, tick),
                        Origin::Actor(actor),
                        x,
                        y,
                        land,
                        cam,
                    );
                }
                if grinding {
                    self.at(
                        self.cues.general.get("entergrindersound").copied(),
                        Origin::Actor(building),
                        x,
                        y,
                        land,
                        cam,
                    );
                }
                return;
            }
            FacilityCue::Repaired { building, x, y, .. } => {
                self.at(
                    self.cues.general.get("buildingrepairedsound").copied(),
                    Origin::Actor(building),
                    x,
                    y,
                    land,
                    cam,
                );
                return;
            }
            FacilityCue::Serviced { .. } if observer => return,
            FacilityCue::Serviced {
                finished,
                x,
                y,
                tick,
                ..
            } => {
                if !finished {
                    self.eva("eva_repairing");
                } else if hud.battle_alert(BattleAlert::UnitRepaired, x, y, tick) {
                    self.eva("eva_unitrepaired");
                }
                return;
            }
            FacilityCue::Garrison(garrison) if !observer => garrison,
            FacilityCue::Garrison(_) => return,
        };
        if cue.entering {
            self.eva("eva_structuregarrisoned");
            self.at(
                self.cues.general.get("buildinggarrisonedsound").copied(),
                Origin::Actor(cue.building),
                cue.x,
                cue.y,
                land,
                cam,
            );
        } else {
            self.general("buildingabandonedsound");
            if hud.battle_alert(BattleAlert::StructureAbandoned, cue.x, cue.y, cue.tick) {
                self.eva("eva_structureabandoned");
            }
        }
    }

    fn transport_sounds(
        &self,
        old: &[CargoDto],
        new: &[CargoDto],
        past: &[UnitDto],
        units: &[UnitDto],
        land: &Terrain,
        cam: (i32, i32),
    ) {
        // Cargo rows are sorted by carrier, passengers by boarding order.
        // A real transfer crosses the boundary of the visible world list.
        let mut prior = old.iter().peekable();
        let mut current = new.iter().peekable();
        while let Some(id) = prior
            .peek()
            .map(|r| r.carrier)
            .into_iter()
            .chain(current.peek().map(|r| r.carrier))
            .min()
        {
            let before = prior
                .next_if(|r| r.carrier == id)
                .map(|r| r.passengers.as_slice())
                .unwrap_or_default();
            let after = current
                .next_if(|r| r.carrier == id)
                .map(|r| r.passengers.as_slice())
                .unwrap_or_default();
            if before == after {
                continue;
            }
            let (Some(actor), Some(carrier)) = (self.cues.actors.get(&id), unit(units, id)) else {
                continue;
            };
            if carrier.hp <= 0 {
                continue;
            }
            if carrier.kind == 2 {
                continue;
            }
            for (cue, ids, active) in [(actor.unload, before, units), (actor.board, after, past)] {
                if cue.is_none() {
                    continue;
                }
                for &passenger in ids {
                    if unit(active, passenger).is_some_and(|u| u.hp > 0) {
                        self.at(cue, Origin::Actor(id), carrier.x, carrier.y, land, cam);
                    }
                }
            }
        }
    }

    pub fn updates(
        &mut self,
        state: &BattleResponse,
        old: Option<&BattleResponse>,
        session: &rera21_match::battle::BattleSession,
        land: &Terrain,
        cam: (i32, i32),
    ) {
        self.cues.observer = session.local_is_observer();
        let BattleResponse::State {
            units,
            tick,
            impacts,
            mission,
            catalog,
            power,
            cargo,
            queues,
            credits,
            ..
        } = state
        else {
            return;
        };
        self.cues.tick = *tick;
        if let Some(m) = mission {
            for cue in &m.cues {
                if cue.seq <= self.cues.last_cue {
                    continue;
                }
                self.cues.last_cue = cue.seq;
                let pos = cue.x.zip(cue.y);
                match cue.kind {
                    19 | 98 | 99 => {
                        if let Some(id) = self.catalog.sound(&cue.value) {
                            if let Some((x, y)) = pos {
                                if self.catalog.specs[id].shroud
                                    || crate::scene::cell_explored(state, x, y)
                                {
                                    self.at(Some(id), Origin::Cell(x, y), x, y, land, cam);
                                }
                            } else {
                                self.send(Command::Play(Play::ui(id)));
                            }
                        }
                    }
                    116 => {
                        if let Some((x, y)) = pos {
                            self.send(Command::StopAt(Origin::Cell(x, y)));
                        }
                    }
                    21 => self.eva(&cue.value.to_ascii_lowercase()),
                    113 => self.general("cheersound"),
                    20 => {
                        if let Some(&i) = self.catalog.tracks.get(&cue.value.to_ascii_lowercase()) {
                            self.send(Command::Music(TrackMode::Screen(i)));
                        }
                    }
                    _ => {}
                }
            }
        }
        let Some(BattleResponse::State {
            units: past,
            catalog: prior_catalog,
            current: prior_head,
            power: prior,
            cargo: riders,
            queues: previous,
            credits: money,
            ..
        }) = old
        else {
            return;
        };
        let revision = session.catalog_revision();
        if self.cues.catalog_revision.replace(revision) != Some(revision)
            && !self.cues.observer
            && crate::hud::new_construction_options(
                prior_catalog,
                previous.as_deref().unwrap_or_default(),
                prior_head.as_deref(),
                catalog,
            )
        {
            self.eva("eva_newconstructionoptions");
        }
        self.transport_sounds(
            riders.as_deref().unwrap_or_default(),
            cargo.as_deref().unwrap_or_default(),
            past,
            units,
            land,
            cam,
        );
        if power.output < power.drain && prior.output >= prior.drain {
            self.eva("eva_lowpower");
        }
        if *credits == 0 && *money > 0 && queues.is_some() {
            self.eva("eva_insufficientfunds");
        }
        for q in queues.as_deref().unwrap_or_default() {
            if q.head.ready
                && !previous
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .any(|old| old.tab == q.tab && old.head.ready)
            {
                self.eva("eva_constructioncomplete");
            }
        }
        let satellite = session.satellite_online();
        if self
            .cues
            .satellite
            .replace(satellite)
            .is_some_and(|old| old != satellite)
            && !self.cues.observer
        {
            self.general(if satellite {
                "spysatactivationsound"
            } else {
                "spysatdeactivationsound"
            });
        }
        let mut power_lost = false;
        let mut power_restored = false;
        let mut prev = past.iter().peekable();
        for u in units.iter() {
            while let Some(p) = prev.next_if(|p| p.id < u.id) {
                self.retire_actor(p.id);
            }
            let old = prev.next_if(|p| p.id == u.id);
            let changed = old.is_none_or(|p| p.type_id != u.type_id);
            if changed {
                if old.is_some() {
                    self.remove_actor(u.id);
                }
                let actor = self.cues.actor(u);
                self.cues.actors.insert(u.id, actor);
                if old.is_none()
                    && u.side == 0
                    && u.kind != 2
                    && previous
                        .as_deref()
                        .unwrap_or_default()
                        .iter()
                        .any(|q| Some(&q.head.type_id) == u.type_id.as_ref())
                {
                    self.eva("eva_unitready");
                }
            }
            // Use the same layer as the sprite. A new sighting has no prior
            // edge and must not play a spurious water-entry sound.
            if let Some(s) = self.cues.actors.get_mut(&u.id) {
                let power = if s.powered_unit && u.hp > 0 {
                    s.power_edge(session.unit_offline(u.id))
                        .and_then(|offline| {
                            if u.side == 0 && !self.cues.observer {
                                power_lost |= offline;
                                power_restored |= !offline;
                            }
                            if offline { s.deactivate } else { s.activate }
                        })
                } else {
                    None
                };
                let flight =
                    if u.hp > 0 && !s.spawned && (s.takeoff.is_some() || s.landing.is_some()) {
                        s.flight_edge(session.aircraft_airborne(u.id))
                    } else {
                        None
                    };
                let water =
                    if s.cloak.is_some() || s.enter_water.is_some() || s.leave_water.is_some() {
                        let wet = if s.cloak.is_some() {
                            session.diving(u.id)
                        } else {
                            session.swimming(u.id)
                        };
                        let changed = s.wet.replace(wet).is_some_and(|before| before != wet);
                        changed
                            .then_some(s.cloak.or(if wet { s.enter_water } else { s.leave_water }))
                            .flatten()
                    } else {
                        None
                    };
                let activity = if u.kind == 2 {
                    if s.working.is_some() || s.not_working.is_some() {
                        let active = session
                            .building_operational(u.id, s.needs_engineer)
                            .unwrap_or(false);
                        s.working_edge(active)
                    } else {
                        None
                    }
                } else if s.start.is_some() {
                    s.motion_edge(
                        s.offline != Some(true) && session.locomotion_active(u.id),
                        *tick,
                    )
                } else {
                    None
                };
                for cue in [power, flight, water].into_iter().flatten() {
                    self.at(Some(cue), Origin::Actor(u.id), u.x, u.y, land, cam);
                }
                if let Some(edge) = activity {
                    self.stop_activity(u.id);
                    if let Activity::Start(cue) = edge {
                        let origin = Origin::Activity(u.id);
                        let pos = old.unwrap_or(u);
                        let play = self.spatial(cue, origin, (pos.x, pos.y), land, cam);
                        if self.catalog.specs[cue].repeat {
                            self.cues.activities.insert(u.id, (cue, play));
                        }
                        if let Some(p) = play {
                            self.send(Command::Play(p));
                        }
                    }
                }
            }
        }
        if power_lost && session.lost_player_control_center() {
            self.eva("eva_robottanksoffline");
        }
        if power_restored {
            self.eva("eva_robottanksbackonline");
        }
        for p in prev {
            self.retire_actor(p.id);
        }
        // Commands can produce a fresh snapshot of the same step. Consume
        // each motor edge once, retaining simultaneous launches in the batch.
        let last = self.cues.last_motor_tick;
        for sample in session.visible_missiles() {
            if sample.motor_age != Some(0) || last.is_some_and(|t| sample.tick <= t) {
                continue;
            }
            self.cues.last_motor_tick =
                Some(self.cues.last_motor_tick.unwrap_or(0).max(sample.tick));
            let cue = self.cues.actors.get(&sample.from).and_then(|s| s.ignition);
            let [x, y, _] = sample
                .position
                .map(|p| p.saturating_add(128).div_euclid(256));
            self.at(cue, Origin::Cell(x, y), x, y, land, cam);
        }
        if let Some(impacts) = impacts {
            for hit in impacts.iter() {
                let id = get(&self.cues.art, &hit.anim).copied();
                self.at(id, Origin::Cell(hit.tx, hit.ty), hit.tx, hit.ty, land, cam);
            }
        }
    }
    /// Reconcile only authored animation sources, in render order. A camera
    /// move updates an existing voice without restarting its attack sample.
    pub fn animation_sounds<'a>(
        &mut self,
        sources: impl IntoIterator<Item = (AnimationKey, &'a str, (i32, i32))>,
    ) {
        use std::collections::btree_map::Entry;
        let mut active = std::mem::take(&mut self.cues.animations);
        for (key, name, (x, y)) in sources {
            let origin = Origin::Animation(key);
            let (voice, new) = match active.entry(key) {
                Entry::Vacant(entry) => (
                    entry.insert(AnimationVoice {
                        start: get(&self.cues.art, name).copied(),
                        stop: get(&self.cues.art_stops, name).copied(),
                        ..Default::default()
                    }),
                    true,
                ),
                Entry::Occupied(entry) => (entry.into_mut(), false),
            };
            voice.seen = true;
            let Some(id) = voice.start else { continue };
            let looping = self.catalog.specs[id].repeat;
            if !new && !looping {
                continue;
            }
            let play = self.projected(id, origin, self.cues.listener.raster_offset((x, y)));
            match (voice.playing, play) {
                (None, Some(p)) => self.send(Command::Play(p)),
                (Some(_), None) => self.send(Command::StopAt(origin)),
                (Some(a), Some(b)) if a.pan != b.pan || a.gain != b.gain => {
                    self.send(Command::Position(b));
                }
                _ => {}
            }
            voice.playing = play;
        }
        active.retain(|_, voice| {
            if std::mem::take(&mut voice.seen) {
                return true;
            }
            if let Some(p) = voice.playing {
                if self.catalog.specs[p.id].repeat {
                    self.send(Command::StopAt(p.origin));
                }
                if let Some(id) = voice.stop {
                    self.send(Command::Play(Play { id, ..p }));
                }
            }
            false
        });
        self.cues.animations = active;
    }

    pub fn charges(
        &mut self,
        session: &rera21_match::battle::BattleSession,
        land: &Terrain,
        cam: (i32, i32),
    ) {
        let Some(sound) = self.cues.charge_tick else {
            return;
        };
        let mut charges = std::mem::take(&mut self.cues.charges);
        charges.retain(|&id, active| {
            if session.charge_ticks(id).is_some() {
                return true;
            }
            if active.is_some() {
                self.send(Command::StopAt(Origin::Charge(id)));
            }
            false
        });
        for (id, x, y) in session.visible_charges() {
            let origin = Origin::Charge(id);
            let play = self.spatial(sound, origin, (x, y), land, cam);
            let prev = charges.insert(id, play);
            if prev.is_none()
                && let Some(attach) = self.cues.general.get("bombattachsound")
            {
                self.at(Some(*attach), origin, x, y, land, cam);
            }
            match (prev.flatten(), play) {
                (None, Some(p)) => self.send(Command::Play(p)),
                (Some(_), None) => self.send(Command::StopAt(origin)),
                (Some(a), Some(b)) if a.pan != b.pan || a.gain != b.gain => {
                    self.send(Command::Position(b))
                }
                _ => {}
            }
        }
        self.cues.charges = charges;
    }

    pub fn super_layers(
        &mut self,
        state: &BattleResponse,
        session: &rera21_match::battle::BattleSession,
        art: &mut crate::art::Art,
        lib: &Library,
        land: &Terrain,
        cam: (i32, i32),
    ) {
        let BattleResponse::State { units, tick, .. } = state else {
            return;
        };
        if self.cues.last_pan.is_some_and(|(last, ..)| last == *tick) {
            return;
        }
        for id in session.visible_super_structures() {
            let Some(u) = unit(units, id) else { continue };
            let Some(actor) = self.cues.actors.get_mut(&id) else {
                continue;
            };
            let phase = art.super_layer_key(lib, u, session);
            if actor.housing == phase {
                continue;
            }
            actor.housing = phase;
            let cue = phase.and_then(|(key, damaged)| {
                let name = art.super_layer_name(u.type_id.as_deref()?, key, damaged)?;
                get(&self.cues.art, name).copied()
            });
            // A loop follows the same spatial channel as other building
            // ambience. A non-repeating cue plays once even if the camera
            // leaves the source and later returns to it.
            actor.ambient = cue.filter(|&sound| self.catalog.specs[sound].repeat);
            if actor.ambient.is_none() {
                self.at(cue, Origin::Actor(id), u.x, u.y, land, cam);
            }
        }
    }

    pub fn ambient(&mut self, state: &BattleResponse, land: &Terrain, cam: (i32, i32)) {
        let BattleResponse::State { tick, units, .. } = state else {
            return;
        };
        let placement = (*tick, cam, self.cues.listener);
        if self.cues.last_pan == Some(placement) {
            return;
        }
        self.cues.last_pan = Some(placement);
        let mut activities = std::mem::take(&mut self.cues.activities);
        activities.retain(|&id, (cue, previous)| {
            let Some(u) = unit(units, id).filter(|u| u.hp > 0) else {
                if let Some(p) = previous {
                    self.send(Command::StopAt(p.origin));
                }
                return false;
            };
            let current = self.spatial(*cue, Origin::Activity(id), (u.x, u.y), land, cam);
            match (*previous, current) {
                (Some(p), None) => self.send(Command::StopAt(p.origin)),
                (None, Some(p)) => self.send(Command::Play(p)),
                (Some(a), Some(b)) if a.pan != b.pan || a.gain != b.gain => {
                    self.send(Command::Position(b))
                }
                _ => {}
            }
            *previous = current;
            true
        });
        self.cues.activities = activities;
        // Only an actual start edge may open a motor. A camera pan or a mixer
        // rejection cannot start another attack in the middle of a turn.
        let mut turning = std::mem::take(&mut self.cues.turning);
        turning.retain(|&id, previous| {
            let next = unit(units, id)
                .filter(|u| u.hp > 0)
                .and_then(|u| self.spatial(previous.id, previous.origin, (u.x, u.y), land, cam));
            let Some(p) = next else {
                self.send(Command::StopAt(previous.origin));
                return false;
            };
            if p.pan != previous.pan || p.gain != previous.gain {
                self.send(Command::Position(p));
                *previous = p;
            }
            true
        });
        self.cues.turning = turning;
        let mut loops = std::mem::take(&mut self.cues.loops);
        loops.retain(|&id, p| {
            if !unit(units, id).is_some_and(|u| {
                u.hp > 0
                    && self
                        .cues
                        .actors
                        .get(&id)
                        .is_some_and(|s| s.ambient == Some(p.id))
            }) {
                self.send(Command::StopAt(p.origin));
                return false;
            }
            true
        });
        for u in units.iter().filter(|u| u.hp > 0) {
            let Some(id) = self.cues.actors.get(&u.id).and_then(|s| s.ambient) else {
                continue;
            };
            let origin = Origin::Ambient(u.id);
            match self.spatial(id, origin, (u.x, u.y), land, cam) {
                None => {
                    if loops.remove(&u.id).is_some() {
                        self.send(Command::StopAt(origin));
                    }
                }
                Some(p) => match loops.insert(u.id, p) {
                    None => self.send(Command::Play(p)),
                    Some(last) if p.pan != last.pan || p.gain != last.gain => {
                        self.send(Command::Position(p))
                    }
                    _ => {}
                },
            }
        }
        self.cues.loops = loops;
    }
}

#[test]
fn pan_uses_source_cell_and_full_field_width() {
    let view = Listener::default();
    assert_eq!(
        [-60, -30, 0, 30, 60].map(|dx| view.pan(dx)),
        [-6, -3, 0, 2, 5]
    );
}

#[cfg(test)]
mod tests;
