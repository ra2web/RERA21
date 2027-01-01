//! Dynamic building overlays: Idle/Active layers, Buildup progress, LightGrey neutrals.
//!
//! Timing uses battle ticks only (see `attachments`). Building-factory delivery drives
//! ProductionAnim once (replacing Idle, keeping Active). BibShape is a separate underlay
//! via `building_bib` (scene draws it before bodies). Ground factory doors use
//! `factory_door` (UnderDoor behind the vehicle / Deploying+Active in front). Occupied
//! shelters use body frame 2 and `*Garrisoned` overlay substitutes. A cut supply pauses
//! `*Powered` layers and removes `*PoweredLight` ones. Delayed tower fire plays
//! SpecialAnim for its live windup. Front and roof doors use independently authored
//! layer pairs.

mod attachments;
pub(super) mod depth;
pub(super) mod mount;
mod rubble;

pub(super) use attachments::{Attachments, SLOTS as LOOP_KEYS};
pub(crate) use attachments::{Playback, SavedAttachments};
use attachments::{Steps, Supply, TrayLayout, standby_of};

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use rera21_assets::ini::Ini;
use rera21_match::battle::{FacilityPose, PrismHead};

use super::{
    Art, BUILDING_TOP_DY, CachedSprite, KIND_BUILDING, MAX_CANVAS, ShpAnchor, TYPE_CACHE_LIMIT,
    TheaterInfo, eq_ignore, flag_no, flag_yes, normalize_id, resolve_art_section,
    resolve_image_stem, resolve_rules_image, resolve_shp,
};
use crate::canvas::{Image, SHADOW_A};
use crate::library::Library;

/// Frames/minute default: rate 900 advances one frame per tick.
const DEFAULT_RATE: u32 = 900;

/// Ready-state overlay keys (body drawn separately). Bib / Production / doors omitted.
const LAYER_KEYS: &[&str] = &[
    "IdleAnim",
    "ActiveAnim",
    "ActiveAnimTwo",
    "ActiveAnimThree",
    "ActiveAnimFour",
    "SuperAnim",
    "SuperAnimTwo",
    "SuperAnimThree",
    "SuperAnimFour",
    "LowPower",
    "SuperLowPower",
];

/// Active stack drawn with DeployingAnim on the factory-door front layer.
const ACTIVE_LAYER_KEYS: &[&str] = &[
    "ActiveAnim",
    "ActiveAnimTwo",
    "ActiveAnimThree",
    "ActiveAnimFour",
];

const DEFAULT_NEUTRAL: [u8; 3] = [240, 240, 240]; // LightGrey HSV 0,0,240
const NUM_BOUND: i32 = 1_000_000;
const META_CACHE_LIMIT: usize = TYPE_CACHE_LIMIT;

#[derive(Clone, Debug)]
struct LayerSpec {
    key: &'static str,
    name: String,
    damaged: String,
    garrisoned: String,
    x: i32,
    y: i32,
    z_adjust: i32,
    y_sort: i32,
    outage: Outage,
    /// `*PoweredSpecial`: gives way to `LowPower` during a blackout of the house.
    blackout: bool,
}

/// What a cut supply does to a layer. The first flag set in the art decides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Outage {
    /// `*Powered`, the default: keep the current cel.
    #[default]
    Hold,
    /// `*PoweredLight`: leave until the grid is back.
    Remove,
    /// `*PoweredEffect`: leave as well. An open superweapon housing shows
    /// `SuperLowPower` meanwhile.
    Replace,
    Ignore,
}

impl Outage {
    fn read(section: Option<&[(String, String)]>, key: &str) -> Self {
        let flag = |suffix: &str, fallback| {
            read_bool_flag(section_get(section, &format!("{key}{suffix}")), fallback)
        };
        if flag("Powered", true) {
            Self::Hold
        } else if flag("PoweredLight", false) {
            Self::Remove
        } else if flag("PoweredEffect", false) {
            Self::Replace
        } else {
            Self::Ignore
        }
    }
}

#[derive(Clone, Debug)]
struct AnimVariant {
    ground_sort: Option<i32>,
    shp: String,
    shadow_start: usize,
    /// Cels played once before the repeated part at `start`.
    lead: usize,
    start: usize,
    count: usize,
    rate: u32,
    reverse: bool,
    loop_count: i32,
    /// Playback is owned by the selected animation, even on a shared image.
    normalized: bool,
    /// Art `UseNormalLight` → composite marks those body pixels unlit.
    normal_light: bool,
}

impl AnimVariant {
    fn normalized_step(&self, age: u32, speed: u32) -> u32 {
        // The first visits install the slot and its timer. Quantize the
        // authored delay before scaling it to the current game speed.
        age.saturating_sub(2) / normalized_interval(self.rate, speed)
    }

    /// Whole ticks per cel. The division drops the remainder before a
    /// normalized delay is scaled. Zero never advances.
    fn interval(&self, speed: u32) -> u32 {
        match DEFAULT_RATE.checked_div(self.rate).unwrap_or(0) {
            0 => 0,
            delay if self.normalized => super::normalized_delay(delay, speed),
            delay => delay,
        }
    }

    fn step_at(&self, age: u32, speed: u32) -> u32 {
        age.checked_div(self.interval(speed)).unwrap_or(0)
    }

    /// Number of cels until a sequence that ends is over.
    fn length(&self) -> u32 {
        (self.lead + self.count.max(1) * self.loop_count.max(1) as usize) as u32
    }

    /// Position inside the sequence, with completed repetitions removed.
    fn settle(&self, step: u32) -> u32 {
        let (lead, count) = (self.lead as u32, self.count.max(1) as u32);
        match step.checked_sub(lead) {
            None => step,
            Some(rest) if self.loop_count < 0 => lead + rest % count,
            Some(rest) => lead + rest.min(count - 1),
        }
    }

    fn cel(&self, step: u32) -> usize {
        match step.checked_sub(self.lead as u32) {
            None => self.start - self.lead + step as usize,
            Some(rest) => frame_at_step(timing_of(self), rest),
        }
    }
}

#[derive(Clone, Debug)]
struct OverlayLayer {
    key: &'static str,
    x: i32,
    y: i32,
    z_adjust: i32,
    y_sort: i32,
    normal: AnimVariant,
    damaged: Option<AnimVariant>,
    garrisoned: Option<AnimVariant>,
    outage: Outage,
    blackout: bool,
}

impl OverlayLayer {
    fn cel<'a>(&'a self, variant: &'a AnimVariant, frame: usize) -> LayerCel<'a> {
        LayerCel {
            layer: self,
            variant,
            frame,
        }
    }
}

/// One picture of an attached layer, in the artwork that the state of the
/// structure selects.
#[derive(Clone, Copy)]
struct LayerCel<'a> {
    layer: &'a OverlayLayer,
    variant: &'a AnimVariant,
    frame: usize,
}

impl LayerCel<'_> {
    /// Raster the picture at its authored place on the structure.
    fn blit(self, art: &mut Art, lib: &Library, team: LayerPaint) -> Option<LayerBlit> {
        let Self {
            layer,
            variant,
            frame,
        } = self;
        cached_layer_blit(art, lib, &variant.shp, frame, variant.shadow_start, team).map(|blit| {
            LayerBlit {
                normal_light: variant.normal_light,
                ..blit.moved(layer.x, layer.y)
            }
        })
    }

    /// The same picture, sorted with the other animations of the structure.
    fn attach(self, art: &mut Art, lib: &Library, team: LayerPaint) -> Option<LayerBlit> {
        self.blit(art, lib, team)
            .map(|blit| blit.animation(self.layer, self.variant))
    }
}

/// What a structure is doing when it is drawn. The default is a finished,
/// undamaged and empty one without anything in motion.
#[derive(Clone, Copy, Default)]
pub struct StructurePose<'a> {
    /// Age and length of the construction, from `BattleSession::buildup`.
    pub buildup: Option<(u32, u32)>,
    /// A scenario may attach its looping layers before the body finishes.
    pub initial_layers: bool,
    /// Gate travel measured from the closed position.
    pub gate: Option<(u32, u32)>,
    pub damage: BuildingDamage,
    /// A garrison selects the occupied body and the `*Garrisoned` layers.
    pub occupied: bool,
    /// Ticks since a construction yard began to deliver. The delivery replaces
    /// the idle animation until it ends.
    pub delivery: Option<u32>,
    /// Unit id, heading and age of the turret.
    pub mount: Option<(u32, u16, u32)>,
    pub head: Option<PrismHead>,
    /// Work of a facility, and the offset of the vehicle that it handles.
    pub facility: Option<(FacilityPose<'a>, (i32, i32))>,
    /// Unconverted ore in units of rules Storage. Immediate sales leave none.
    pub stored: Option<u32>,
}

/// Parts of a structure that move apart from the regular layers.
#[derive(Clone, Copy, Default)]
struct MovingParts<'a> {
    turret: Option<(&'a TurretLayer, TurretPose)>,
    /// Drawn above the other layers, below the turret.
    special: Option<LayerCel<'a>>,
    berth: Option<Berth<'a>>,
}

/// A bay of a structure. The vehicle stands in front of the rear wall.
#[derive(Clone, Copy)]
struct Berth<'a> {
    vehicle: Option<&'a str>,
    offset: (i32, i32),
    pose: super::SpritePose,
    rear: Option<LayerCel<'a>>,
}

/// Delivery through the doors of a factory.
#[derive(Clone, Copy, Default)]
pub struct DoorPose {
    /// Ticks since the doors began to open.
    pub elapsed: u32,
    pub damaged: bool,
    /// The vehicle leaves through the roof.
    pub roof: bool,
}

/// Independent BibShape underlay (own canvas; never composited into `building_sprite`).
#[derive(Clone, Debug)]
struct BibLayer {
    shp: String,
    shadow_start: usize,
    /// Non-shadow body frames (1 → damaged stays on frame 0).
    body_frames: usize,
}

/// Ground factory door pair: both layers required or the plan omits doors entirely.
#[derive(Clone, Debug)]
struct FactoryDoorLayers {
    /// UnderDoorAnim — rear ground layer (behind the exiting vehicle).
    under: OverlayLayer,
    /// DeployingAnim — front door sheet; `factory_door(..., front=true)` adds Active…Four.
    deploying: OverlayLayer,
}

type TurretKit = Rc<RefCell<Option<super::VxlVehicleKit>>>;

#[derive(Debug)]
enum TurretArt {
    Voxel {
        gun: Box<mount::Gun>,
        no_hva: bool,
        kit: TurretKit,
    },
    Sheet {
        shp: String,
        frames: usize,
        shadow: usize,
        normal_light: bool,
    },
}

#[derive(Debug)]
struct TurretLayer {
    rotary: bool,
    recoil: [Stroke; 2],
    x: i32,
    y: i32,
    art: TurretArt,
}

#[derive(Clone, Copy, Debug, Default)]
struct Stroke {
    travel: u32,
    compress: u32,
    hold: u32,
    recover: u32,
}

impl Stroke {
    fn read(rules: &Ini, id: &str, name: &str) -> Self {
        let value =
            |suffix: &str| bounded_i32(rules.get(id, &format!("{name}{suffix}")), 0).max(0) as u32;
        Self {
            travel: value("Travel"),
            compress: value("CompressFrames"),
            hold: value("HoldFrames"),
            recover: value("RecoverFrames"),
        }
    }

    fn duration(self) -> u32 {
        if self.travel == 0 {
            0
        } else {
            self.compress + self.hold + self.recover
        }
    }

    fn shift(self, age: u32) -> u32 {
        let scale = |elapsed: u32, length: u32| {
            ((u64::from(self.travel) * u64::from(elapsed) + u64::from(length / 2))
                / u64::from(length)) as u32
        };
        if age >= self.duration() {
            0
        } else if age < self.compress {
            scale(age + 1, self.compress)
        } else if age < self.compress + self.hold {
            self.travel
        } else {
            scale(self.duration() - age - 1, self.recover)
        }
    }
}

#[derive(Default)]
pub(super) struct RecoilTracks(HashMap<u32, (u32, u32)>);

#[derive(Clone, Copy)]
struct TurretPose {
    hva: usize,
    frame: usize,
    pitch: i8,
    travel: [u32; 2],
}

impl BuildingPlan {
    fn body_frame(&self, pose: &StructurePose<'_>) -> usize {
        let Some((position, travel)) = pose.gate else {
            return pose.damage.frame(self.body_frames, pose.occupied);
        };
        let stages = self.gate_stages.min(self.body_frames).max(1);
        let frame = (u64::from(position) * stages as u64 / u64::from(travel.max(1))) as usize;
        let frame = frame.min(stages - 1);
        // The damage sequence starts after the spare cel of the intact run.
        let damaged = stages + 1 + frame;
        if pose.damage.body && damaged < self.body_frames {
            damaged
        } else {
            frame
        }
    }

    fn doors(&self, door: DoorPose) -> Option<&FactoryDoorLayers> {
        if door.roof { &self.roof } else { &self.door }.as_ref()
    }

    pub(super) fn turret_kit(&self) -> Option<&TurretKit> {
        match &self.turret.as_ref()?.art {
            TurretArt::Voxel { kit, .. } => Some(kit),
            TurretArt::Sheet { .. } => None,
        }
    }
}

/// The first available building palette group is shared only by types
/// requesting that group. Selection follows registry order, never draw order.
pub(super) struct Scheme {
    name: String,
    pub(super) colors: super::Palette,
}

impl Scheme {
    pub(super) fn load(
        lib: &Library,
        rules: &Ini,
        art: &Ini,
        theater: &TheaterInfo,
    ) -> Option<Box<Self>> {
        let registry = rules.section("BuildingTypes")?;
        let requests: HashMap<_, _> = art
            .sections()
            .filter_map(|(section, fields)| {
                let (_, prefix) = fields
                    .iter()
                    .rev()
                    .find(|(key, _)| key.eq_ignore_ascii_case("Palette"))?;
                let prefix = prefix.trim();
                (!prefix.is_empty()).then(|| (section.to_ascii_lowercase(), prefix))
            })
            .collect();
        if requests.is_empty() {
            return None;
        }
        let images: HashMap<_, _> = rules
            .sections()
            .filter_map(|(section, fields)| {
                let (_, image) = fields
                    .iter()
                    .rev()
                    .find(|(key, _)| key.eq_ignore_ascii_case("Image"))?;
                let image = image.trim();
                (!image.is_empty()).then(|| (section.to_ascii_lowercase(), image))
            })
            .collect();
        registry.iter().find_map(|(_, id)| {
            let id = id.trim().to_ascii_lowercase();
            let image = images
                .get(&id)
                .map(|name| name.to_ascii_lowercase())
                .unwrap_or(id);
            let prefix = *requests.get(&image)?;
            let file = super::building_palette_file(prefix, &theater.ext);
            let colors = super::Palette::parse(&lib.read(&file).ok()?).ok()?;
            Some(Box::new(Self {
                name: prefix.to_owned(),
                colors,
            }))
        })
    }

    pub(super) fn matches(&self, art: &Ini, image: &str) -> bool {
        !flag_yes(art.get(image, "TerrainPalette"))
            && art
                .get(image, "Palette")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case(&self.name))
    }
}

/// Palette selection is a property of the type, while owner colour can
/// change on capture. An unmarked custom palette uses all its own indices.
#[derive(Clone, Copy, Debug)]
pub(super) enum BodyPalette {
    Unit,
    Fixed,
    Remappable,
}

impl BodyPalette {
    pub(super) fn resolve(scheme: Option<&Scheme>, art: &Ini, image: &str) -> Self {
        if !scheme.is_some_and(|s| s.matches(art, image)) {
            Self::Unit
        } else if flag_yes(art.get(image, "Remapable")) {
            Self::Remappable
        } else {
            Self::Fixed
        }
    }

    pub(super) fn paint(self, team: super::Paint) -> LayerPaint {
        match self {
            Self::Unit => LayerPaint::Owner(team),
            Self::Fixed => LayerPaint::Custom(None),
            Self::Remappable => LayerPaint::Custom(Some(team)),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum LayerPaint {
    Owner(super::Paint),
    Custom(Option<super::Paint>),
}

impl From<super::Paint> for LayerPaint {
    fn from(team: super::Paint) -> Self {
        Self::Owner(team)
    }
}

#[derive(Debug)]
pub(super) struct BuildingPlan {
    palette: BodyPalette,
    depth: depth::Profile,
    body_shp: String,
    body_shadow: usize,
    body_frames: usize,
    gate_stages: usize,
    /// Optional BibShape apron; drawn by `building_bib`, not the body composite.
    bib: Option<BibLayer>,
    /// Buildup name from art; default Shadow=yes even without a subsection.
    buildup: Option<AnimVariant>,
    /// Construction-yard delivery crane; absent when art omits ProductionAnim.
    production: Option<OverlayLayer>,
    special: Option<OverlayLayer>,
    working: Option<OverlayLayer>,
    retract: Option<OverlayLayer>,
    retract_rear: Option<OverlayLayer>,
    /// Ground DeployingAnim + UnderDoorAnim; both must resolve or `None`.
    door: Option<FactoryDoorLayers>,
    roof: Option<FactoryDoorLayers>,
    turret: Option<TurretLayer>,
    overlays: Vec<OverlayLayer>,
    supply: Supply,
    /// `PoweredSpecial` of the type: a generator that shows a blackout.
    blackout: bool,
    /// Loaded and empty states use different Active layers.
    absorbs: bool,
    /// `Refinery=yes` tray capacity from rules `Storage`. The four ActiveAnim
    /// keys are fill stages; only the stage for the current ore is drawn.
    refinery: Option<u32>,
}

pub(super) type BuildingPlanCache = HashMap<String, Option<Rc<BuildingPlan>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AnimTiming {
    start: usize,
    count: usize,
    rate: u32,
    reverse: bool,
    loop_count: i32,
}

/// The head has its own lifetime. Other layers keep the building clock.
#[derive(Clone, Copy)]
struct OverlayClock {
    tick: u32,
    speed: u32,
    /// Position of every looping slot. Previews without a unit run from tick zero.
    steps: Option<Steps>,
    servicing: bool,
    absorber: Option<(bool, Option<u32>)>,
    /// Position of a superweapon housing without a unit clock.
    housing: Option<&'static str>,
    /// Active layer associated with the refinery's current stock.
    tray: Option<&'static str>,
    head: Option<PrismHead>,
}

impl OverlayClock {
    fn tray_layout(self) -> TrayLayout {
        self.steps.map_or(TrayLayout::Current, |s| s.tray)
    }

    // Reattaching a layer puts it last among equal-depth active layers.
    // Use this same order for the composite key and the raster.
    fn layers(self, plan: &BuildingPlan) -> impl Iterator<Item = &OverlayLayer> {
        let raised = self
            .tray
            .filter(|_| self.tray_layout() == TrayLayout::Refreshed);
        let last = raised.and_then(|key| plan.overlays.iter().find(|l| l.key == key));
        plan.overlays
            .iter()
            .filter(move |l| Some(l.key) != raised)
            .chain(last)
    }

    /// One selection of visible layers for both cache lookup and painting.
    fn construction_layers(
        self,
        plan: &BuildingPlan,
        damage: bool,
        occupied: bool,
    ) -> impl Iterator<Item = LayerCel<'_>> {
        self.layers(plan)
            .filter(move |l| match self.tray {
                Some(tray) => l.key == tray,
                None => LOOP_KEYS.contains(&l.key),
            })
            .filter_map(move |l| {
                let v = overlay_draw_variant(l, damage, occupied);
                self.frame(l, v).map(|frame| l.cel(v, frame))
            })
    }

    fn frame(self, layer: &OverlayLayer, v: &AnimVariant) -> Option<usize> {
        if let Some(tray) = self.tray
            && self.tray_layout() == TrayLayout::Current
            && ACTIVE_LAYER_KEYS.contains(&layer.key)
            && layer.key != tray
        {
            return None;
        }
        if self.steps.is_none() {
            if standby_of(layer).is_some() {
                return None;
            }
            if layer.key.starts_with("SuperAnim") {
                return (self.housing == Some(layer.key)).then(|| v.cel(0));
            }
        }
        let mut age = self.tick;
        match (layer.key, self.absorber, self.head) {
            ("IdleAnim", ..) if self.servicing => return None,
            ("ActiveAnim" | "ActiveAnimTwo", Some((loaded, elapsed)), _) => {
                if loaded != (layer.key == "ActiveAnimTwo") {
                    return None;
                }
                age = elapsed.unwrap_or(age);
            }
            ("ActiveAnim", _, Some(PrismHead::Charging(_))) => return None,
            ("ActiveAnim", _, Some(PrismHead::Rotating(elapsed))) => age = elapsed,
            _ => {}
        }
        attachment_cel(layer, v, self.steps, age, self.speed)
    }
}

/// ActiveAnim…Four index for a refinery tray: `floor(4 × ore / Storage)`, capped at 3.
fn tray_stage(ore: u32, capacity: u32) -> &'static str {
    let tier = if ore == 0 || capacity == 0 {
        0
    } else {
        ((u64::from(ore) << 2) / u64::from(capacity)).min(3) as usize
    };
    ACTIVE_LAYER_KEYS[tier]
}

/// `None` when the layer is currently removed from its structure.
fn attachment_cel(
    layer: &OverlayLayer,
    v: &AnimVariant,
    steps: Option<Steps>,
    age: u32,
    speed: u32,
) -> Option<usize> {
    let step = match steps.and_then(|steps| steps.of(layer)) {
        Some(step) => step?,
        None => v.step_at(age, speed),
    };
    Some(v.cel(step))
}

impl Art {
    /// Bind the same theater-specific body control used by the compositor
    /// before creating the simulation. No pixel payload is needed here.
    pub(crate) fn construction_frames(
        lib: &Library,
        art: &Ini,
        theater: &str,
        art_name: &str,
        gate: bool,
    ) -> Option<u16> {
        let variant = resolve_buildup_variant(
            lib,
            art,
            &super::theater_info(theater),
            art.section(art_name),
            gate,
        )?;
        u16::try_from(variant.count).ok()
    }

    pub(crate) fn expire_recoil(&mut self, now: u32) {
        self.recoil
            .0
            .retain(|_, (start, end)| *start <= now && now < *end);
    }

    pub(crate) fn note_recoil(&mut self, lib: &Library, id: u32, tid: &str, tick: u32) {
        let Some(plan) = self.building_plan(lib, tid) else {
            return;
        };
        let Some(layer) = &plan.turret else { return };
        let duration = layer.recoil[0].duration().max(layer.recoil[1].duration());
        if duration != 0 {
            self.recoil
                .0
                .insert(id, (tick, tick.saturating_add(duration)));
        }
    }

    /// Multilayer building sprite (body + Idle/Active…, or Buildup with any initial layers).
    /// Finite ProductionAnim LoopCount completion restores Idle.
    /// `clock` names the structure whose attachments are drawn. A plain tick is a preview.
    /// Does not use the mobile walk-frame cap of 6.
    /// Cache keys use visible frame / damage / side / occupied / buildup / production — never raw tick.
    pub fn building_sprite(
        &mut self,
        lib: &Library,
        type_id: &str,
        owner: impl Into<super::Owner>,
        clock: impl Into<Playback>,
        pose: StructurePose<'_>,
    ) -> Option<(&Image, i32, i32)> {
        let tid = type_id.trim();
        if tid.is_empty() {
            return None;
        }
        let owner = owner.into();
        let team = owner.paint(self);
        let plan = self.building_plan(lib, tid)?;
        let at = clock.into();
        let tick = at.tick;
        let buildup = pose.buildup;
        let damaged = pose.damage.layers;

        let head = pose.head.filter(|phase| {
            buildup.is_none()
                && (!matches!(phase, PrismHead::Charging(_)) || plan.special.is_some())
        });
        let (facility, delta) = pose
            .facility
            .filter(|_| buildup.is_none())
            .map_or((None, (0, 0)), |(pose, delta)| (Some(pose), delta));
        let arm = match facility {
            Some(FacilityPose::Repair(active, age)) => service_layer(&plan, (active, age), damaged),
            _ => None,
        };
        let absorber = match facility {
            Some(FacilityPose::Absorber { loaded, elapsed }) => Some((loaded, elapsed)),
            _ => None,
        };
        let housing = match facility {
            Some(FacilityPose::SuperWeapon { open, .. }) => {
                Some(if open { "SuperAnimThree" } else { "SuperAnim" })
            }
            _ => None,
        };
        let steps = self.attachments.steps(at);
        let tray = plan
            .refinery
            .map(|capacity| tray_stage(pose.stored.unwrap_or(0), capacity));
        let clock = OverlayClock {
            tick,
            speed: self.animation_speed,
            steps,
            head,
            servicing: arm.is_some(),
            absorber,
            housing,
            tray,
        };
        let mut key = composite_key(tid, owner.side, clock, &pose, &plan);
        owner.tag_building(&mut key);
        if let Some(arm) = arm {
            use std::fmt::Write;
            let _ = write!(key, "|{}:{}", arm.layer.key, arm.frame);
        }
        let mut berth = None;
        let mut front = None;
        match facility {
            Some(FacilityPose::Berth {
                vehicle,
                hull,
                mount,
                elapsed,
                departing,
            }) => {
                let lowering = vehicle.is_none() || departing.is_some();
                use std::fmt::Write;
                // Two independent authored layers, one on each side of the hull.
                let choose = |layer| {
                    let variant = overlay_variant(layer, damaged);
                    let mut timing = timing_of(variant);
                    timing.loop_count = 1;
                    let frame = if lowering {
                        production_frame(timing, elapsed)?
                    } else {
                        anim_frame(timing, elapsed)
                    };
                    Some(layer.cel(variant, frame))
                };
                let (back, front_layer) = if lowering {
                    (&plan.retract_rear, &plan.retract)
                } else {
                    (&plan.working, &plan.special)
                };
                let rear = back.as_ref().and_then(choose);
                front = front_layer.as_ref().and_then(choose);
                let cels = [rear, front].map(|cel| cel.map(|cel| cel.frame));
                let _ = write!(
                    key,
                    "|berth:{lowering}:{delta:?}:{vehicle:?}:{hull}:{mount:?}:{cels:?}"
                );
                berth = Some(Berth {
                    vehicle,
                    offset: delta,
                    pose: super::SpritePose {
                        kind: super::KIND_VEHICLE,
                        owner,
                        facing: crate::motion::map_facing_from_yaw32(hull),
                        frame: 0,
                        turret_yaw32: mount.map(|p| p.0),
                        turret_model: mount.map_or(0, |p| p.1),
                        chassis_yaw32: Some(hull),
                        incline: Default::default(),
                        panicked: false,
                        stance: None,
                        idle: None,
                    },
                    rear,
                });
            }
            Some(FacilityPose::Recycle(elapsed)) => {
                if let Some(layer) = plan.special.as_ref() {
                    use std::fmt::Write;
                    let variant = overlay_variant(layer, damaged);
                    if let Some(frame) = production_frame(timing_of(variant), elapsed) {
                        let _ = write!(key, "|recycle:{frame}");
                        front = Some(layer.cel(variant, frame));
                    }
                }
            }
            _ => {}
        }
        let special = arm.or(front).or_else(|| {
            head.and_then(|phase| {
                use std::fmt::Write;
                let PrismHead::Charging(elapsed) = phase else {
                    return None;
                };
                let layer = plan.special.as_ref()?;
                let variant = overlay_variant(layer, damaged);
                let mut timing = timing_of(variant);
                timing.loop_count = 1;
                let frame = head_frame(timing, elapsed);
                let _ = write!(key, "|s{frame}");
                Some(layer.cel(variant, frame))
            })
        });
        let turret = plan
            .turret
            .as_ref()
            .filter(|_| buildup.is_none())
            .map(|layer| {
                use std::fmt::Write;
                let (id, yaw, age) = pose.mount.unwrap_or_default();
                let mut travel = [0, 0];
                if let Some(&(start, _)) = self.recoil.0.get(&id)
                    && let Some(age) = tick.checked_sub(start)
                {
                    travel = layer.recoil.map(|stroke| stroke.shift(age));
                }
                let pose = layer.pose(yaw, age, travel);
                let _ = write!(
                    key,
                    "|t{}:{}:{}:{}:{}",
                    pose.frame, pose.pitch, travel[0], travel[1], pose.hva
                );
                (layer, pose)
            });
        if !self.cache.contains_key(&key) {
            let parts = MovingParts {
                turret,
                special,
                berth,
            };
            let mut rendered = render_building(self, lib, &plan, team, clock, &pose, parts)?;
            if !rendered.image.has_relief() {
                plan.depth.bake(
                    &mut rendered,
                    self.building_relief.as_ref(),
                    buildup.is_some(),
                );
            }
            self.insert_cache(key.clone(), rendered);
        }
        let entry = self.cache.get(&key)?;
        Some((&entry.image, entry.ox, entry.oy))
    }

    /// Independent BibShape apron underlay (own canvas, Building anchor).
    /// Scene draws this before vehicles and the building body; never merged into
    /// `building_sprite` or hit tests. Missing BibShape / SHP → `None`.
    /// Frame is static: normal 0, damaged 1 when the non-shadow half has it.
    pub fn building_bib(
        &mut self,
        lib: &Library,
        type_id: &str,
        owner: impl Into<super::Owner>,
        damaged: bool,
    ) -> Option<(&Image, i32, i32)> {
        let tid = type_id.trim();
        if tid.is_empty() {
            return None;
        }
        let plan = self.building_plan(lib, tid)?;
        let bib = plan.bib.as_ref()?;
        let frame = bib_frame(damaged, bib.body_frames);
        let owner = owner.into();
        let mut key = bib_cache_key(&bib.shp, owner.side, damaged, frame, bib.shadow_start);
        match plan.palette {
            BodyPalette::Unit => {}
            BodyPalette::Fixed => key.push_str("|custom"),
            BodyPalette::Remappable => key.push_str("|remap"),
        }
        owner.tag_building(&mut key);
        if !self.cache.contains_key(&key) {
            let team = owner.paint(self);
            let rendered = self.raster_shp(
                lib,
                &bib.shp,
                frame,
                bib.shadow_start,
                plan.palette.paint(team),
                ShpAnchor::Building,
            )?;
            self.insert_cache(key.clone(), rendered);
        }
        let entry = self.cache.get(&key)?;
        Some((&entry.image, entry.ox, entry.oy))
    }

    pub(crate) fn building_damage(
        &self,
        session: Option<&rera21_match::battle::BattleSession>,
        type_id: &str,
        hp: i32,
        max_hp: i32,
    ) -> BuildingDamage {
        let bands = self.pips.damage_thresholds();
        BuildingDamage::resolve(hp, max_hp, bands, || match session {
            Some(s) => s.occupiable_level(type_id),
            None => flag_yes(self.rules.get(type_id, "CanBeOccupied"))
                .then(|| parse_optional_i32(self.rules.get(type_id, "TechLevel")).unwrap_or(0)),
        })
    }

    /// The active exit selects a single rear/front layer pair for the entire delivery.
    /// Door sheets advance with the delivery, Active overlays on the front layer
    /// keep the clock of the structure. `front == false` returns
    /// UnderDoorAnim alone; `front == true` returns DeployingAnim composited with
    /// ActiveAnim…Four. Body and Idle are not drawn here — caller sandwiches the
    /// vehicle between the two layers and keeps Bib via `building_bib`.
    /// Missing either door art, or failure to rasterize either layer → `None` for
    /// both `front` values (caller falls back to the regular building sprite).
    pub fn factory_door(
        &mut self,
        lib: &Library,
        type_id: &str,
        owner: impl Into<super::Owner>,
        clock: impl Into<Playback>,
        door: DoorPose,
        front: bool,
    ) -> Option<(&Image, i32, i32)> {
        let tid = type_id.trim();
        if tid.is_empty() {
            return None;
        }
        let at = clock.into();
        let owner = owner.into();
        let side = owner.side;
        let plan = self.building_plan(lib, tid)?;
        let team = plan.palette.paint(owner.paint(self));
        let doors = plan.doors(door)?;

        let clock = DoorClock {
            tick: at.tick,
            speed: self.animation_speed,
            steps: self.attachments.steps(at),
        };
        let mut under_key = factory_door_cache_key(tid, side, door, false, clock, &plan)?;
        let mut front_key = factory_door_cache_key(tid, side, door, true, clock, &plan)?;
        owner.tag_building(&mut under_key);
        owner.tag_building(&mut front_key);

        let need_under = !self.cache.contains_key(&under_key);
        let need_front = !self.cache.contains_key(&front_key);
        if need_under || need_front {
            let under = door_cel(&doors.under, door)
                .blit(self, lib, team)
                .map(layer_to_cached);
            let face = render_factory_door_front(self, lib, &plan, team, door, clock);
            match (under, face) {
                (Some(mut u), Some(mut f)) => {
                    if need_under {
                        plan.depth
                            .bake(&mut u, self.building_relief.as_ref(), false);
                        self.insert_cache(under_key.clone(), u);
                    }
                    if need_front {
                        if !f.image.has_relief() {
                            plan.depth
                                .bake(&mut f, self.building_relief.as_ref(), false);
                        }
                        self.insert_cache(front_key.clone(), f);
                    }
                }
                _ => {
                    // Either layer unusable → neither front nor under may be served.
                    self.cache.remove(&under_key);
                    self.cache.remove(&front_key);
                    return None;
                }
            }
        }

        let key = if front { &front_key } else { &under_key };
        let entry = self.cache.get(key)?;
        Some((&entry.image, entry.ox, entry.oy))
    }

    pub(crate) fn super_layer_key(
        &mut self,
        lib: &Library,
        unit: &rera21_match::battle::UnitDto,
        session: &rera21_match::battle::BattleSession,
    ) -> Option<(&'static str, bool)> {
        if session.buildup(unit.id).is_some() {
            return None;
        }
        let key = self.attachments.housing_layer(unit.id)?;
        let plan = self.building_plan(lib, unit.type_id.as_deref()?)?;
        let damaged = self
            .building_damage(
                Some(session),
                unit.type_id.as_deref()?,
                unit.hp,
                unit.max_hp.unwrap_or(unit.hp),
            )
            .layers;
        let layer = plan.overlays.iter().find(|l| l.key == key)?;
        Some((key, damaged && layer.damaged.is_some()))
    }

    pub(crate) fn super_layer_name(&self, id: &str, key: &str, damaged: bool) -> Option<&str> {
        let name = resolve_art_section(&self.art_ini, &resolve_rules_image(&self.rules, id), id);
        if damaged {
            self.art_ini.get(&name, &format!("{key}Damaged"))
        } else {
            self.art_ini.get(&name, key)
        }
    }

    fn building_plan(&mut self, lib: &Library, type_id: &str) -> Option<Rc<BuildingPlan>> {
        let key = normalize_id(type_id);
        if let Some(hit) = self.building_plans.borrow().get(&key) {
            return hit.clone();
        }
        let plan = load_building_plan(
            lib,
            &self.rules,
            &self.art_ini,
            &self.theater,
            type_id,
            self.building_scheme.as_deref(),
        )
        .map(Rc::new);
        {
            let mut plans = self.building_plans.borrow_mut();
            if plans.len() >= META_CACHE_LIMIT {
                let victim = plans.keys().next().cloned();
                if let Some(v) = victim {
                    plans.remove(&v);
                }
            }
            plans.insert(key, plan.clone());
        }
        plan
    }
}

/// Composite cache key: side, damage, occupied, buildup/overlay/production visible frames — not absolute tick.
fn composite_key(
    type_id: &str,
    side: u8,
    clock: OverlayClock,
    pose: &StructurePose<'_>,
    plan: &BuildingPlan,
) -> String {
    let occupied = pose.occupied;
    let damaged = pose.damage.layers;
    let mut key = format!(
        "b|{}|{}|{}|{}",
        normalize_id(type_id),
        side,
        damaged as u8,
        occupied as u8
    );
    if let Some((elapsed, total)) = pose.buildup {
        let frames = plan.buildup.as_ref().map(|b| b.count.max(1)).unwrap_or(1);
        let frame = buildup_frame(frames, elapsed, total);
        use std::fmt::Write;
        let _ = write!(key, "|u{frame}");
        if pose.initial_layers {
            for cel in clock.construction_layers(plan, damaged, occupied) {
                let _ = write!(key, "|{}:{}", cel.layer.key, cel.frame);
            }
        }
    } else {
        let prod_frame = playing_production_frame(plan, damaged, pose.delivery, clock.speed);
        for layer in clock.layers(plan) {
            if layer.key == "IdleAnim" && prod_frame.is_some() {
                // Production replaces Idle for this composite — omit idle frame from key.
                continue;
            }
            let v = overlay_draw_variant(layer, damaged, occupied);
            let Some(frame) = clock.frame(layer, v) else {
                continue;
            };
            key.push_str(&format!("|{}:{frame}", layer.key));
        }
        if let Some(frame) = prod_frame {
            key.push_str(&format!("|ProductionAnim:{frame}"));
        }
        let body_frame = plan.body_frame(pose);
        key.push_str(&format!("|body:{body_frame}"));
    }
    key
}

/// Independent layer raster key (shared body across overlay frame changes).
fn layer_raster_key(shp: &str, frame: usize, shadow_start: usize, paint: usize) -> String {
    format!("L|{shp}|{frame}|{shadow_start}|{paint}")
}

fn timing_of(v: &AnimVariant) -> AnimTiming {
    AnimTiming {
        start: v.start,
        count: v.count.max(1),
        rate: v.rate,
        reverse: v.reverse,
        loop_count: v.loop_count,
    }
}

fn render_building(
    art: &mut Art,
    lib: &Library,
    plan: &BuildingPlan,
    team: super::Paint,
    clock: OverlayClock,
    pose: &StructurePose<'_>,
    moving: MovingParts<'_>,
) -> Option<CachedSprite> {
    let occupied = pose.occupied;
    let damaged = pose.damage.layers;
    let body_paint = plan.palette.paint(team);
    if let Some((elapsed, total)) = pose.buildup {
        let body = if let Some(b) = plan.buildup.as_ref() {
            let frame = buildup_frame(b.count.max(1), elapsed, total);
            let mut layer = cached_layer_blit(art, lib, &b.shp, frame, b.shadow_start, body_paint)?;
            layer.normal_light = b.normal_light;
            layer
        } else {
            cached_layer_blit(art, lib, &plan.body_shp, 0, plan.body_shadow, body_paint)?
        };
        if !pose.initial_layers {
            return Some(layer_to_cached(body));
        }
        let mut parts = vec![body];
        parts.extend(
            clock
                .construction_layers(plan, damaged, occupied)
                .filter_map(|cel| cel.attach(art, lib, body_paint)),
        );
        return Some(composite_structure(parts, art, plan, true));
    }

    // Ready: body + IdleAnim (or ProductionAnim while delivering) + ActiveAnim…Four.
    // BibShape is drawn separately via `building_bib` (not composited here).
    // Ground factory doors are drawn via `factory_door`, not this composite.
    // Roof factory doors are not drawn here.
    let mut parts: Vec<LayerBlit> = Vec::new();
    let frame = plan.body_frame(pose);
    let body = cached_layer_blit(
        art,
        lib,
        &plan.body_shp,
        frame,
        plan.body_shadow,
        body_paint,
    )?;
    parts.push(body);

    let prod_frame = playing_production_frame(plan, damaged, pose.delivery, clock.speed);
    let mut prod_pending = prod_frame.and_then(|frame| {
        let layer = plan.production.as_ref()?;
        let variant = overlay_draw_variant(layer, damaged, occupied);
        layer.cel(variant, frame).attach(art, lib, body_paint)
    });

    for layer in clock.layers(plan) {
        if layer.key == "IdleAnim"
            && let Some(blit) = prod_pending.take()
        {
            // Delivery replaces Idle; Active layers stay.
            parts.push(blit);
            continue;
        }
        let variant = overlay_draw_variant(layer, damaged, occupied);
        let Some(frame) = clock.frame(layer, variant) else {
            continue;
        };
        // Missing optional overlay: skip (keep body / other layers).
        parts.extend(layer.cel(variant, frame).attach(art, lib, body_paint));
    }
    // No IdleAnim slot: still draw production above body when delivering.
    if let Some(blit) = prod_pending {
        parts.insert(1.min(parts.len()), blit);
    }
    if let Some(berth) = moving.berth {
        parts.extend(berth.rear.and_then(|cel| cel.attach(art, lib, body_paint)));
        if let Some(vehicle) = berth.vehicle
            && let Some((image, ox, oy)) = art.sprite_pose(lib, vehicle, berth.pose)
        {
            let (dx, dy) = berth.offset;
            parts.push(LayerBlit {
                animation: None,
                image: image.clone(),
                ox: ox + dx,
                oy: oy + BUILDING_TOP_DY + dy,
                normal_light: false,
            });
        }
    }
    parts.extend(
        moving
            .special
            .and_then(|cel| cel.attach(art, lib, body_paint)),
    );
    parts.extend(
        moving
            .turret
            .and_then(|(layer, pose)| layer.blit(art, lib, team, pose)),
    );

    Some(composite_structure(parts, art, plan, false))
}

fn service_layer(
    plan: &BuildingPlan,
    (active, age): (bool, u32),
    damaged: bool,
) -> Option<LayerCel<'_>> {
    let start = if active { &plan.special } else { &plan.retract };
    let mut age = age;
    if let Some(layer) = start {
        let variant = overlay_variant(layer, damaged);
        let timing = timing_of(variant);
        let hold = DEFAULT_RATE.div_ceil(timing.rate.max(1));
        let span = hold.saturating_mul(timing.count as u32);
        if timing.rate == 0 || age < span {
            return Some(layer.cel(variant, head_frame(timing, age)));
        }
        age -= span;
    }
    if !active {
        return None;
    }
    let layer = plan.working.as_ref()?;
    let variant = overlay_variant(layer, damaged);
    Some(layer.cel(variant, head_frame(timing_of(variant), age)))
}

/// The building body, attached animations and health bar have separate
/// transitions. In particular a buildable shelter can change body before
/// its attachments enter the red band.
#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
pub struct BuildingDamage {
    pub layers: bool,
    body: bool,
    /// Civilian shelters reuse their empty damaged cel when occupied.
    civilian: bool,
}

impl BuildingDamage {
    fn resolve(
        hp: i32,
        maximum: i32,
        (yellow, red): (f64, f64),
        level: impl FnOnce() -> Option<i32>,
    ) -> Self {
        if hp <= 0 || maximum <= 0 {
            return Self::default();
        }
        let fraction = f64::from(hp) / f64::from(maximum);
        let worn = fraction <= yellow;
        let critical = fraction <= red;
        if !worn && !critical {
            return Self::default();
        }
        match level() {
            Some(tech) => Self {
                layers: critical,
                body: critical || tech > 0 && worn,
                civilian: tech == -1,
            },
            None => Self {
                body: worn,
                layers: worn,
                civilian: false,
            },
        }
    }

    fn frame(self, frames: usize, occupied: bool) -> usize {
        let garrison = occupied && !(self.body && self.civilian);
        let index = usize::from(self.body) + 2 * usize::from(garrison);
        if index < frames { index } else { 0 }
    }
}

/// Damaged art wins over garrisoned; missing art falls back to normal.
fn overlay_draw_variant(layer: &OverlayLayer, damaged: bool, occupied: bool) -> &AnimVariant {
    match layer.garrisoned.as_ref() {
        Some(garrisoned) if occupied && !damaged => garrisoned,
        _ => overlay_variant(layer, damaged),
    }
}

struct LayerBlit {
    image: Image,
    ox: i32,
    oy: i32,
    animation: Option<Attachment>,
    /// Propagate art `UseNormalLight` into the composite material plane.
    normal_light: bool,
}

#[derive(Clone, Copy)]
struct Attachment {
    z_adjust: i32,
    ground: Option<GroundOrder>,
}

#[derive(Clone, Copy)]
struct GroundOrder {
    inserted: i32,
    retained: i32,
}

impl LayerBlit {
    fn moved(mut self, x: i32, y: i32) -> Self {
        self.ox = self.ox.saturating_add(x);
        self.oy = self.oy.saturating_add(y);
        self
    }

    fn animation(mut self, layer: &OverlayLayer, variant: &AnimVariant) -> Self {
        let ground = variant.ground_sort.map(|initial| {
            // Inverse ground projection. Each axis is truncated separately.
            let (x, y) = (layer.x, layer.y * 2);
            let diagonal = (y + x) * 256 / 60 + (y - x) * 256 / 60;
            GroundOrder {
                inserted: diagonal + initial,
                retained: diagonal + layer.y_sort,
            }
        });
        self.animation = Some(Attachment {
            z_adjust: layer.z_adjust,
            ground,
        });
        self
    }

    fn ground_order(&self) -> Option<GroundOrder> {
        self.animation?.ground
    }
}

/// A ground animation enters the display list with its type adjustment.
/// The slot then supplies the retained sort value. Equal retained keys keep
/// their insertion order. Detached units and mounts are separate passes.
fn order_attachments(parts: &mut [LayerBlit]) {
    for i in 1..parts.len() {
        let Some(key) = parts[i].ground_order() else {
            continue;
        };
        let mut j = i;
        while j != 0
            && parts[j - 1].ground_order().is_some_and(|old| {
                old.retained > key.retained
                    || (old.retained == key.retained && old.retained > key.inserted)
            })
        {
            j -= 1;
        }
        if j < i {
            parts[j..=i].rotate_right(1);
        }
    }
}

/// Raster one SHP sheet frame; reuse Art sprite cache so static bodies are not re-parsed.
fn cached_layer_blit(
    art: &mut Art,
    lib: &Library,
    shp_name: &str,
    body: usize,
    shadow_start: usize,
    paint: impl Into<LayerPaint>,
) -> Option<LayerBlit> {
    let paint = paint.into();
    let key = match paint {
        LayerPaint::Owner(team) => layer_raster_key(shp_name, body, shadow_start, team.0),
        LayerPaint::Custom(None) => format!("L|{shp_name}|{body}|{shadow_start}|custom"),
        LayerPaint::Custom(Some(team)) => {
            format!("L|{shp_name}|{body}|{shadow_start}|custom|{}", team.0)
        }
    };
    let blit = |sprite: &CachedSprite| LayerBlit {
        animation: None,
        image: sprite.image.clone(),
        ox: sprite.ox,
        oy: sprite.oy,
        normal_light: false,
    };
    if let Some(hit) = art.cache.get(&key) {
        return Some(blit(hit));
    }
    let sprite = art.raster_shp(
        lib,
        shp_name,
        body,
        shadow_start,
        paint,
        ShpAnchor::Building,
    )?;
    let layer = blit(&sprite);
    // The sheet is stored without the place of a layer, so every layer that
    // shows it shares one entry.
    art.insert_cache(key, sprite);
    Some(layer)
}

fn layer_to_cached(mut layer: LayerBlit) -> CachedSprite {
    if layer.normal_light {
        mark_body_unlit(&mut layer.image, true);
    }
    let bytes = layer.image.storage_bytes();
    CachedSprite {
        image: layer.image,
        ox: layer.ox,
        oy: layer.oy,
        bytes,
    }
}

/// During the final deployment cel, the unit underneath is already visible.
pub(super) fn overlay_unit((image, ox, oy): (&Image, i32, i32), top: CachedSprite) -> CachedSprite {
    composite_layers(vec![
        LayerBlit {
            animation: None,
            image: image.clone(),
            ox,
            oy,
            normal_light: false,
        },
        LayerBlit {
            animation: None,
            image: top.image,
            ox: top.ox,
            oy: top.oy,
            normal_light: false,
        },
    ])
}

fn composite_layers(parts: Vec<LayerBlit>) -> CachedSprite {
    if parts.is_empty() {
        let image = Image::new(1, 1, vec![0, 0, 0, 0]);
        let bytes = image.storage_bytes();
        return CachedSprite {
            image,
            ox: 0,
            oy: -BUILDING_TOP_DY,
            bytes,
        };
    }
    if parts.len() == 1 {
        return layer_to_cached(parts.into_iter().next().unwrap());
    }

    merge_layers(&parts)
}

fn composite_structure(
    mut parts: Vec<LayerBlit>,
    art: &Art,
    plan: &BuildingPlan,
    building_up: bool,
) -> CachedSprite {
    if parts.len() < 2 {
        return composite_layers(parts);
    }
    order_attachments(&mut parts[1..]);
    let (ox, oy) = (parts[0].ox, parts[0].oy);
    let mut body = parts[0].image.clone();
    plan.depth.bake_image(
        &mut body,
        (ox, oy),
        art.building_relief.as_ref(),
        building_up,
    );
    for layer in &mut parts[1..] {
        if let Some(place) = layer.animation {
            let offset = (layer.ox - ox, layer.oy - oy);
            layer.image.hide_behind(&body, offset, place.z_adjust);
        }
    }
    let mut sprite = merge_layers(&parts);
    plan.depth
        .bake(&mut sprite, art.building_relief.as_ref(), building_up);
    let offset = |p: &LayerBlit| (p.ox - sprite.ox, p.oy - sprite.oy);
    for layer in &parts[1..] {
        sprite.image.cache_layer_depth(
            &layer.image,
            offset(layer),
            layer.animation.map(|a| a.z_adjust),
            layer.ground_order().is_some(),
        );
    }
    sprite
        .image
        .restrict_wall(&parts[0].image, offset(&parts[0]));
    sprite
        .image
        .cache_casts(Some((&parts[0].image, offset(&parts[0]))));
    sprite.bytes = sprite.image.storage_bytes();
    sprite
}

fn merge_layers(parts: &[LayerBlit]) -> CachedSprite {
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;
    for p in parts {
        min_x = min_x.min(p.ox);
        min_y = min_y.min(p.oy);
        max_x = max_x.max(p.ox.saturating_add(p.image.w as i32));
        max_y = max_y.max(p.oy.saturating_add(p.image.h as i32));
    }
    let width = (max_x.saturating_sub(min_x)).max(1) as usize;
    let height = (max_y.saturating_sub(min_y)).max(1) as usize;
    // Cap runaway composites.
    let width = width.min(MAX_CANVAS);
    let height = height.min(MAX_CANVAS);
    let mut image = Image::new(
        width,
        height,
        vec![0u8; width.saturating_mul(height).saturating_mul(4)],
    );

    // The first part is the body. An animation can grow the canvas without
    // moving the bottom of the crop used for depth.
    image.shp_bottom = parts[0].image.shp_bottom.map(|b| b + parts[0].oy - min_y);
    for p in parts {
        blit_image(
            &mut image,
            &p.image,
            p.ox.saturating_sub(min_x),
            p.oy.saturating_sub(min_y),
            p.normal_light,
        );
    }

    let bytes = image.storage_bytes();
    CachedSprite {
        image,
        ox: min_x,
        oy: min_y,
        bytes,
    }
}

/// Mark every opaque body pixel (skip soft shadows) as lit or unlit.
fn mark_body_unlit(image: &mut Image, unlit: bool) {
    for y in 0..image.h {
        for x in 0..image.w {
            let i = (y * image.w + x) * 4;
            let px = &image.pixels[i..i + 4];
            if px[3] == 0 || is_soft_shadow(px) {
                continue;
            }
            image.mark_unlit(x, y, unlit);
        }
    }
}

fn is_soft_shadow(px: &[u8]) -> bool {
    px.len() >= 4 && px[0] == 0 && px[1] == 0 && px[2] == 0 && px[3] > 0 && px[3] <= SHADOW_A
}

fn blit_image(out: &mut Image, src: &Image, dx: i32, dy: i32, normal_light: bool) {
    for y in 0..src.h {
        let oy = dy.saturating_add(y as i32);
        if oy < 0 || oy as usize >= out.h {
            continue;
        }
        for x in 0..src.w {
            let ox = dx.saturating_add(x as i32);
            if ox < 0 || ox as usize >= out.w {
                continue;
            }
            let si = (y * src.w + x) * 4;
            let a = src.pixels[si + 3];
            if a == 0 {
                continue;
            }
            let di = (oy as usize * out.w + ox as usize) * 4;
            // Later layers overwrite; soft shadows only fill empty.
            if a <= SHADOW_A && out.pixels[di + 3] != 0 {
                continue;
            }
            out.pixels[di] = src.pixels[si];
            out.pixels[di + 1] = src.pixels[si + 1];
            out.pixels[di + 2] = src.pixels[si + 2];
            out.pixels[di + 3] = a;
            // Covering lit body restores; unlit body opts out of ambient gain.
            if !is_soft_shadow(&src.pixels[si..si + 4]) {
                out.copy_material(di / 4, src, si / 4, normal_light);
            }
        }
    }
}

fn load_building_plan(
    lib: &Library,
    rules: &Ini,
    art_ini: &Ini,
    theater: &TheaterInfo,
    type_id: &str,
    scheme: Option<&Scheme>,
) -> Option<BuildingPlan> {
    let raw = type_id.trim();
    if raw.is_empty() {
        return None;
    }
    let rules_name = resolve_rules_image(rules, raw);
    let art_name = resolve_art_section(art_ini, &rules_name, raw);
    let image_stem = resolve_image_stem(art_ini, rules, &art_name, raw, theater);
    if image_stem.is_empty() || eq_ignore(&image_stem, "none") || eq_ignore(&image_stem, "null") {
        return None;
    }
    let use_theater =
        flag_yes(art_ini.get(&art_name, "Theater")) || flag_yes(art_ini.get(&art_name, "theater"));
    let body_shp = resolve_shp(lib, &image_stem, use_theater, theater)?;
    let body_bytes = lib.read(&body_shp).ok()?;
    let body_parsed = rera21_assets::shp::Shp::parse(&body_bytes).ok()?;
    let frame_count = body_parsed.frame_count();
    let has_shadow =
        !flag_no(art_ini.get(&art_name, "Shadow")) && !flag_no(art_ini.get(&art_name, "HasShadow"));
    let body_shadow = if has_shadow && frame_count >= 2 && frame_count % 2 == 0 {
        frame_count / 2
    } else {
        0
    };
    let body_frames = if body_shadow > 0 {
        body_shadow
    } else {
        frame_count.max(1)
    };

    let section = art_ini.section(&art_name);
    let bib = resolve_bib_layer(lib, art_ini, theater, section, use_theater, has_shadow);
    let gate = flag_yes(rules.get(raw, "Gate"));
    let buildup = resolve_buildup_variant(lib, art_ini, theater, section, gate);
    let production = load_named_overlay_layer(lib, art_ini, theater, section, "ProductionAnim");
    let door = load_factory_door_layers(lib, art_ini, theater, section);
    let roof = load_factory_layers(
        lib,
        art_ini,
        theater,
        section,
        "UnderRoofDoorAnim",
        "RoofDeployingAnim",
    );

    let specs = layer_specs(section);
    let mut overlays = Vec::new();
    for spec in specs {
        let Some(normal) = load_anim_variant(lib, art_ini, theater, &spec.name, false) else {
            continue;
        };
        let damaged = if spec.damaged.is_empty() {
            None
        } else {
            load_anim_variant(lib, art_ini, theater, &spec.damaged, false)
        };
        let garrisoned = if spec.garrisoned.is_empty() {
            None
        } else {
            load_anim_variant(lib, art_ini, theater, &spec.garrisoned, false)
        };
        overlays.push(OverlayLayer {
            key: spec.key,
            x: spec.x,
            y: spec.y,
            z_adjust: spec.z_adjust,
            y_sort: spec.y_sort,
            normal,
            damaged,
            garrisoned,
            outage: spec.outage,
            blackout: spec.blackout,
        });
    }

    let (w, h, _) = super::resolve_building_shape(rules, art_ini, raw);
    Some(BuildingPlan {
        palette: BodyPalette::resolve(scheme, art_ini, &rules_name),
        depth: depth::Profile::read(section, (w, h)),
        body_shp,
        body_shadow,
        body_frames,
        gate_stages: gate_stages(section),
        bib,
        buildup,
        production,
        special: load_named_overlay_layer(lib, art_ini, theater, section, "SpecialAnim"),
        working: load_named_overlay_layer(lib, art_ini, theater, section, "SpecialAnimTwo"),
        retract: load_named_overlay_layer(lib, art_ini, theater, section, "SpecialAnimThree"),
        retract_rear: load_named_overlay_layer(lib, art_ini, theater, section, "SpecialAnimFour"),
        door,
        roof,
        turret: load_turret(lib, rules, art_ini, theater, raw, &art_name),
        overlays,
        supply: power_supply(rules, raw),
        blackout: flag_yes(rules.get(raw, "PoweredSpecial")),
        absorbs: flag_yes(rules.get(raw, "InfantryAbsorb")),
        refinery: refinery_capacity(rules, raw),
    })
}

/// `Refinery=yes` buildings map ActiveAnim…Four to tray fill stages via `Storage`.
fn refinery_capacity(rules: &Ini, id: &str) -> Option<u32> {
    if !flag_yes(rules.get(id, "Refinery")) {
        return None;
    }
    let capacity = parse_optional_i32(rules.get(id, "Storage"))
        .filter(|&n| n > 0)
        .map(|n| n as u32)
        .unwrap_or(0);
    Some(capacity)
}

/// Only a type that depends on power and draws some follows the grid.
fn power_supply(rules: &Ini, id: &str) -> Supply {
    let powered = flag_yes(rules.get(id, "Powered"));
    let draws = bounded_i32(rules.get(id, "Power"), 0) < 0;
    if powered && draws {
        Supply::Grid
    } else if flag_yes(rules.get(id, "NeedsEngineer")) {
        Supply::Commissioned
    } else if powered || draws {
        Supply::Switched
    } else {
        Supply::Constant
    }
}

fn load_turret(
    lib: &Library,
    rules: &Ini,
    art: &Ini,
    theater: &TheaterInfo,
    type_id: &str,
    art_id: &str,
) -> Option<TurretLayer> {
    if !flag_yes(rules.get(type_id, "Turret")) {
        return None;
    }
    let name = strip_shape_ext(&clean_name(rules.get(type_id, "TurretAnim"))?);
    let source = if flag_yes(rules.get(type_id, "TurretAnimIsVoxel")) {
        TurretArt::Voxel {
            gun: Box::new(mount::Gun::load(lib, rules, art, type_id, art_id, &name)?),
            no_hva: flag_yes(art.get(art_id, "NoHVA")),
            kit: Rc::default(),
        }
    } else {
        let config = resolve_anim_art_config(art, &name, false);
        let use_theater = config.use_theater || flag_yes(art.get(art_id, "Theater"));
        let shp = resolve_shp(lib, &config.image_stem, use_theater, theater)?;
        let bytes = lib.read(&shp).ok()?;
        let count = rera21_assets::shp::Shp::parse(&bytes).ok()?.frame_count();
        if count == 0 {
            return None;
        }
        let shadow = if config.has_shadow && count % 2 == 0 {
            count / 2
        } else {
            0
        };
        TurretArt::Sheet {
            shp,
            frames: count - shadow,
            shadow,
            normal_light: config.use_normal_light,
        }
    };
    let recoil = if flag_yes(rules.get(type_id, "TurretRecoil")) {
        [
            Stroke::read(rules, type_id, "Turret"),
            Stroke::read(rules, type_id, "Barrel"),
        ]
    } else {
        [Stroke::default(); 2]
    };
    Some(TurretLayer {
        rotary: flag_yes(rules.get(type_id, "IsGattling")),
        recoil,
        x: bounded_i32(rules.get(type_id, "TurretAnimX"), 0),
        y: bounded_i32(rules.get(type_id, "TurretAnimY"), 0),
        art: source,
    })
}

fn load_turret_kit(lib: &Library, gun: &mount::Gun, no_hva: bool) -> Option<super::VxlVehicleKit> {
    let part = |name: &str| {
        let hva = if no_hva {
            String::new()
        } else {
            format!("{name}.hva")
        };
        super::load_vxl_part(lib, &format!("{name}.vxl"), &hva)
    };
    let parts = gun
        .turret
        .iter()
        .chain(&gun.barrel)
        .map(|stem| part(stem))
        .collect::<Option<Vec<_>>>()?;
    let bytes = super::vxl_storage_bytes(&parts);
    Some(super::VxlVehicleKit { parts, bytes })
}

impl TurretLayer {
    fn pose(&self, yaw: u16, age: u32, travel: [u32; 2]) -> TurretPose {
        let frame = match &self.art {
            TurretArt::Voxel { .. } => usize::from(super::voxel_display_yaw(yaw)),
            TurretArt::Sheet { frames, .. } => {
                let turn = usize::from(super::YAW32_CIRCLE);
                ((usize::from(yaw) % turn * frames + turn / 2) / turn) % frames
            }
        };
        let pitch = match &self.art {
            TurretArt::Voxel { gun, .. } => gun.sample(frame, age, travel != [0, 0]),
            TurretArt::Sheet { .. } => 0,
        };
        let hva = match &self.art {
            TurretArt::Voxel { kit, .. } if self.rotary => kit
                .borrow()
                .as_ref()
                .map_or(age as usize, |kit| kit.animation_frame(age as usize)),
            _ => 0,
        };
        TurretPose {
            frame,
            pitch,
            travel,
            hva,
        }
    }

    fn blit(
        &self,
        art: &mut Art,
        lib: &Library,
        team: super::Paint,
        pose: TurretPose,
    ) -> Option<LayerBlit> {
        let TurretPose {
            frame,
            pitch,
            travel,
            hva,
        } = pose;
        match &self.art {
            TurretArt::Sheet {
                shp,
                shadow,
                normal_light,
                ..
            } => cached_layer_blit(art, lib, shp, frame, *shadow, team).map(|blit| LayerBlit {
                normal_light: *normal_light,
                ..blit.moved(self.x, self.y)
            }),
            TurretArt::Voxel { gun, no_hva, kit } => {
                let transform = gun.transform(pitch, travel);
                let key = format!(
                    "bt|{:?}|{:?}|{no_hva}|{}|{frame}|{hva}|{transform:?}",
                    gun.turret, gun.barrel, team.0,
                );
                if !art.cache.contains_key(&key) {
                    let temporary = if kit.borrow().is_none() {
                        let loaded = load_turret_kit(lib, gun, *no_hva)?;
                        art.install_vxl_kit(kit, loaded)
                    } else {
                        None
                    };
                    let resident = kit.borrow();
                    let model = temporary.as_ref().or(resident.as_ref())?;
                    // Both parts share one pivot and depth buffer. The building
                    // sheet already contains the shadow on the ground.
                    let plane = super::rasterize_voxel_parts(
                        &model.parts,
                        super::VoxelPalette {
                            colors: art.house_palettes.get(team.0)?,
                            pages: art.voxel_pages.as_ref(),
                        },
                        super::yaw32_to_rad(frame as u16),
                        Default::default(),
                        hva,
                        super::VoxelPass::Mount(transform),
                    )?;
                    art.insert_cache(key.clone(), plane.sprite());
                }
                let sprite = art.cache.get(&key)?;
                Some(LayerBlit {
                    animation: None,
                    image: sprite.image.clone(),
                    ox: sprite.ox.saturating_add(self.x),
                    // A voxel has its own pivot, unlike the centered SHP canvas.
                    // Both mounts are relative to the top vertex of the first tile.
                    oy: sprite
                        .oy
                        .saturating_add(self.y)
                        .saturating_sub(BUILDING_TOP_DY),
                    normal_light: false,
                })
            }
        }
    }
}

/// BibShape underlay metadata: parent Theater / Shadow, optional Image redirect stem.
fn resolve_bib_layer(
    lib: &Library,
    art_ini: &Ini,
    theater: &TheaterInfo,
    section: Option<&[(String, String)]>,
    parent_use_theater: bool,
    parent_has_shadow: bool,
) -> Option<BibLayer> {
    let raw = clean_name(section_get(section, "BibShape"))?;
    let authored = strip_shape_ext(&raw);
    if authored.is_empty() || eq_ignore(&authored, "none") || eq_ignore(&authored, "null") {
        return None;
    }
    let image_stem = resolve_bib_image_stem(art_ini, &authored);
    let shp = resolve_shp(lib, &image_stem, parent_use_theater, theater)?;
    let bytes = lib.read(&shp).ok()?;
    let parsed = rera21_assets::shp::Shp::parse(&bytes).ok()?;
    let frame_count = parsed.frame_count();
    let shadow_start = if parent_has_shadow && frame_count >= 2 && frame_count % 2 == 0 {
        frame_count / 2
    } else {
        0
    };
    let body_frames = if shadow_start > 0 {
        shadow_start
    } else {
        frame_count.max(1)
    };
    Some(BibLayer {
        shp,
        shadow_start,
        body_frames,
    })
}

/// Follow BibShape art subsection `Image=` redirects; missing subsection keeps the stem.
fn resolve_bib_image_stem(art_ini: &Ini, authored: &str) -> String {
    let mut stem = strip_shape_ext(authored);
    if stem.is_empty() {
        return stem;
    }
    let mut visited = HashSet::new();

    loop {
        let key = stem.to_ascii_lowercase();
        if !visited.insert(key) {
            break;
        }

        let Some(section) = art_ini.section(&stem) else {
            break;
        };

        // section_get already matches Image keys case-insensitively.
        let image = section_get(Some(section), "Image")
            .map(str::trim)
            .unwrap_or("");
        if image.is_empty() || eq_ignore(image, "none") || eq_ignore(image, "null") {
            break;
        }
        let next = strip_shape_ext(image);
        if next.is_empty() || next.eq_ignore_ascii_case(&stem) {
            if !next.is_empty() {
                stem = next;
            }
            break;
        }
        stem = next;
    }
    stem
}

fn strip_shape_ext(name: &str) -> String {
    let name = name.trim();
    if let Some((stem, ext)) = name.rsplit_once('.')
        && (ext.eq_ignore_ascii_case("shp") || ext.eq_ignore_ascii_case("vxl"))
    {
        return stem.to_string();
    }
    name.to_string()
}

/// Static bib body frame: damaged uses 1 only when the non-shadow half has it.
fn bib_frame(damaged: bool, body_frames: usize) -> usize {
    if damaged && body_frames > 1 { 1 } else { 0 }
}

/// Cache key: side + damage + asset + frame (+ shadow half for raster identity).
fn bib_cache_key(shp: &str, side: u8, damaged: bool, frame: usize, shadow_start: usize) -> String {
    format!(
        "bib|{}|{}|{}|{}|{}",
        shp, side, damaged as u8, frame, shadow_start
    )
}

/// Optional named overlay (+ Damaged / X / Y) from the building art section.
fn load_named_overlay_layer(
    lib: &Library,
    art_ini: &Ini,
    theater: &TheaterInfo,
    section: Option<&[(String, String)]>,
    key: &'static str,
) -> Option<OverlayLayer> {
    let name = clean_name(section_get(section, key))?;
    let intro = matches!(key, "SpecialAnim" | "SpecialAnimTwo");
    let normal = load_anim_variant(lib, art_ini, theater, &name, intro)?;
    let damaged_name =
        clean_name(section_get(section, &format!("{key}Damaged"))).unwrap_or_default();
    let damaged = if damaged_name.is_empty() {
        None
    } else {
        load_anim_variant(lib, art_ini, theater, &damaged_name, intro)
    };
    Some(OverlayLayer {
        key,
        x: bounded_i32(section_get(section, &format!("{key}X")), 0),
        y: bounded_i32(section_get(section, &format!("{key}Y")), 0),
        z_adjust: bounded_i32(section_get(section, &format!("{key}ZAdjust")), 0),
        y_sort: bounded_i32(section_get(section, &format!("{key}YSort")), 0),
        normal,
        damaged,
        garrisoned: None,
        outage: Outage::Hold,
        blackout: false,
    })
}

/// Ground factory doors require both DeployingAnim and UnderDoorAnim with resolvable SHP.
fn load_factory_door_layers(
    lib: &Library,
    art_ini: &Ini,
    theater: &TheaterInfo,
    section: Option<&[(String, String)]>,
) -> Option<FactoryDoorLayers> {
    load_factory_layers(
        lib,
        art_ini,
        theater,
        section,
        "UnderDoorAnim",
        "DeployingAnim",
    )
}

fn load_factory_layers(
    lib: &Library,
    art_ini: &Ini,
    theater: &TheaterInfo,
    section: Option<&[(String, String)]>,
    rear: &'static str,
    front: &'static str,
) -> Option<FactoryDoorLayers> {
    let under = load_named_overlay_layer(lib, art_ini, theater, section, rear)?;
    let deploying = load_named_overlay_layer(lib, art_ini, theater, section, front)?;
    Some(FactoryDoorLayers { under, deploying })
}

/// Visible door-sheet frame of a delivery (holds last on finite LoopCount).
fn door_cel(layer: &OverlayLayer, door: DoorPose) -> LayerCel<'_> {
    let variant = overlay_variant(layer, door.damaged);
    layer.cel(variant, anim_frame(timing_of(variant), door.elapsed))
}

fn overlay_variant(layer: &OverlayLayer, damaged: bool) -> &AnimVariant {
    if damaged {
        layer.damaged.as_ref().unwrap_or(&layer.normal)
    } else {
        &layer.normal
    }
}

/// Active attachments keep their regular clock when drawn over the door.
#[derive(Clone, Copy)]
struct DoorClock {
    tick: u32,
    speed: u32,
    steps: Option<Steps>,
}

impl DoorClock {
    fn cel(self, layer: &OverlayLayer, damaged: bool) -> Option<LayerCel<'_>> {
        let variant = overlay_variant(layer, damaged);
        let frame = attachment_cel(layer, variant, self.steps, self.tick, self.speed)?;
        Some(layer.cel(variant, frame))
    }
}

/// Cache key for one factory-door canvas: visible frames only — never raw tick/elapsed.
fn factory_door_cache_key(
    type_id: &str,
    side: u8,
    door: DoorPose,
    front: bool,
    clock: DoorClock,
    plan: &BuildingPlan,
) -> Option<String> {
    let doors = plan.doors(door)?;
    let mut key = format!(
        "fd|{}|{}|{}|{}",
        normalize_id(type_id),
        side,
        door.damaged as u8,
        front as u8
    );
    if front {
        let deploy = door_cel(&doors.deploying, door).frame;
        key.push_str(&format!("|{}:{deploy}", doors.deploying.key));
        for layer in &plan.overlays {
            if !ACTIVE_LAYER_KEYS.contains(&layer.key) {
                continue;
            }
            if let Some(cel) = clock.cel(layer, door.damaged) {
                key.push_str(&format!("|{}:{}", layer.key, cel.frame));
            }
        }
    } else {
        let under = door_cel(&doors.under, door).frame;
        key.push_str(&format!("|{}:{under}", doors.under.key));
    }
    Some(key)
}

fn render_factory_door_front(
    art: &mut Art,
    lib: &Library,
    plan: &BuildingPlan,
    team: LayerPaint,
    door: DoorPose,
    clock: DoorClock,
) -> Option<CachedSprite> {
    let doors = plan.doors(door)?;
    let mut parts = vec![door_cel(&doors.deploying, door).blit(art, lib, team)?];
    for layer in &plan.overlays {
        if !ACTIVE_LAYER_KEYS.contains(&layer.key) {
            continue;
        }
        let cel = clock.cel(layer, door.damaged);
        parts.extend(cel.and_then(|cel| cel.attach(art, lib, team)));
    }

    Some(composite_structure(parts, art, plan, false))
}

/// Visible production frame while delivering, or `None` when idle / finished / missing art.
fn playing_production_frame(
    plan: &BuildingPlan,
    damaged: bool,
    delivery: Option<u32>,
    speed: u32,
) -> Option<usize> {
    let elapsed = delivery?;
    let layer = plan.production.as_ref()?;
    let v = overlay_variant(layer, damaged);
    if v.normalized {
        production_step(timing_of(v), v.normalized_step(elapsed, speed))
    } else {
        production_frame(timing_of(v), elapsed)
    }
}

fn normalized_interval(rate: u32, speed: u32) -> u32 {
    super::normalized_delay(900u32.checked_div(rate).unwrap_or(0), speed)
}

fn gate_stages(section: Option<&[(String, String)]>) -> usize {
    section_get(section, "GateStages")
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(9)
        .max(1)
}

fn resolve_buildup_variant(
    lib: &Library,
    art_ini: &Ini,
    theater: &TheaterInfo,
    section: Option<&[(String, String)]>,
    gate: bool,
) -> Option<AnimVariant> {
    let name = clean_name(section_get(section, "Buildup"))?;
    let cfg = resolve_anim_art_config(art_ini, &name, true);
    let shp = resolve_shp(lib, &cfg.image_stem, cfg.use_theater, theater)?;
    let (header, len) = lib.sprite_header(&shp)?;
    let (_, _, frames) = rera21_assets::shp::Shp::sheet_info(&header, len).ok()?;
    // A gate's opening stages occupy only the first part of its body.
    // The shadow half still starts after the entire body sheet.
    let shadow_start = if cfg.has_shadow && frames >= 2 && frames % 2 == 0 {
        frames / 2
    } else {
        0
    };
    let body = if shadow_start == 0 {
        frames
    } else {
        shadow_start
    };
    let count = if gate {
        gate_stages(section).saturating_add(1).min(body)
    } else {
        body
    };
    Some(AnimVariant {
        ground_sort: None,
        shp,
        shadow_start,
        lead: 0,
        start: 0,
        count,
        rate: cfg.rate,
        reverse: false,
        loop_count: 1,
        normalized: flag_yes(art_ini.get(&name, "Normalized")),
        normal_light: cfg.use_normal_light,
    })
}

fn load_anim_variant(
    lib: &Library,
    art_ini: &Ini,
    theater: &TheaterInfo,
    active_name: &str,
    include_intro: bool,
) -> Option<AnimVariant> {
    let cfg = resolve_anim_art_config(art_ini, active_name, false);
    let shp = resolve_shp(lib, &cfg.image_stem, cfg.use_theater, theater)?;
    let bytes = lib.read(&shp).ok()?;
    let parsed = rera21_assets::shp::Shp::parse(&bytes).ok()?;
    let frame_count = parsed.frame_count();
    let shadow_start = if cfg.has_shadow && frame_count >= 2 && frame_count % 2 == 0 {
        frame_count / 2
    } else {
        0
    };
    let body_count = if shadow_start > 0 {
        shadow_start
    } else {
        frame_count
    };
    let mut range = resolve_anim_frame_range(&cfg, body_count.max(1));
    // A deployment with a single-frame hold enters at Start, not LoopStart.
    if include_intro
        && range.count == 1
        && let Some(first) = cfg.start
    {
        let start = (first.max(0) as usize).min(range.start);
        range.count += range.start - start;
        range.start = start;
    }
    Some(AnimVariant {
        ground_sort: art_ini
            .get(active_name, "Layer")
            .filter(|v| v.trim().eq_ignore_ascii_case("ground"))
            .map(|_| bounded_i32(art_ini.get(active_name, "YSortAdjust"), 0)),
        shp,
        shadow_start,
        // The unset first cel is zero, also for a sheet repeated from a later one.
        lead: if cfg.reverse || include_intro || cfg.loop_start.is_none() {
            0
        } else {
            range
                .start
                .saturating_sub(cfg.start.unwrap_or(0).max(0) as usize)
        },
        start: range.start,
        count: range.count,
        rate: cfg.rate,
        reverse: cfg.reverse,
        loop_count: cfg.loop_count,
        normalized: flag_yes(art_ini.get(active_name, "Normalized")),
        normal_light: cfg.use_normal_light,
    })
}

#[derive(Clone, Debug)]
struct AnimArtConfig {
    image_stem: String,
    use_theater: bool,
    has_shadow: bool,
    start: Option<i32>,
    end: Option<i32>,
    loop_start: Option<i32>,
    loop_end: Option<i32>,
    rate: u32,
    reverse: bool,
    loop_count: i32,
    /// UseNormalLight=yes → layer body pixels skip building ambient gain.
    use_normal_light: bool,
}

fn resolve_anim_art_config(
    art_ini: &Ini,
    active_name: &str,
    default_shadow: bool,
) -> AnimArtConfig {
    let original = active_name.trim();
    let mut visited = HashSet::new();
    let mut name = original.to_string();
    let mut image_stem = original.to_string();
    let mut use_theater = false;
    let mut has_shadow = default_shadow;
    let mut start = None;
    let mut end = None;
    let mut loop_start = None;
    let mut loop_end = None;
    let mut rate = DEFAULT_RATE;
    let mut reverse = false;
    let mut loop_count: i32 = -1; // building overlays typically loop; art may override
    // Image redirects select artwork. The animation owns the lighting flag.
    let use_normal_light = flag_yes(art_ini.get(original, "UseNormalLight"));
    let mut sections = Vec::new();

    while !name.is_empty() && visited.insert(name.to_ascii_lowercase()) {
        let Some(section) = art_ini.section(&name) else {
            break;
        };
        sections.push(section);
        let image = section_get(Some(section), "Image")
            .or_else(|| section_get(Some(section), "image"))
            .map(str::trim)
            .unwrap_or("");
        if image.is_empty() || eq_ignore(image, "none") || eq_ignore(image, "null") {
            break;
        }
        image_stem = image
            .trim_end_matches(".shp")
            .trim_end_matches(".SHP")
            .to_string();
        if image_stem.eq_ignore_ascii_case(&name) {
            break;
        }
        if art_ini.section(&image_stem).is_none() {
            break;
        }
        name = image_stem.clone();
    }

    // Shared sheets supply defaults. The selected overlay owns its frame
    // range and can override the animation that names the underlying image.
    for section in sections.into_iter().rev() {
        if flag_yes(section_get(Some(section), "Theater"))
            || flag_yes(section_get(Some(section), "theater"))
        {
            use_theater = true;
        } else if flag_no(section_get(Some(section), "Theater"))
            || flag_no(section_get(Some(section), "theater"))
        {
            use_theater = false;
        }

        if flag_yes(section_get(Some(section), "Shadow"))
            || flag_yes(section_get(Some(section), "HasShadow"))
            || flag_yes(section_get(Some(section), "shadow"))
        {
            has_shadow = true;
        } else if flag_no(section_get(Some(section), "Shadow"))
            || flag_no(section_get(Some(section), "HasShadow"))
            || flag_no(section_get(Some(section), "shadow"))
        {
            has_shadow = false;
        }

        if flag_yes(section_get(Some(section), "Reverse"))
            || flag_yes(section_get(Some(section), "reverse"))
        {
            reverse = true;
        } else if flag_no(section_get(Some(section), "Reverse"))
            || flag_no(section_get(Some(section), "reverse"))
        {
            reverse = false;
        }

        if let Some(v) = parse_optional_i32(section_get(Some(section), "Start")) {
            start = Some(v);
        }
        if let Some(v) = parse_optional_i32(section_get(Some(section), "End")) {
            end = Some(v);
        }
        if let Some(v) = parse_optional_i32(section_get(Some(section), "LoopStart")) {
            loop_start = Some(v);
        }
        if let Some(v) = parse_optional_i32(section_get(Some(section), "LoopEnd")) {
            loop_end = Some(v);
        }
        if let Some(v) = parse_optional_i32(section_get(Some(section), "LoopCount")) {
            loop_count = v;
        }
        if let Some(r) = parse_optional_i32(section_get(Some(section), "Rate")) {
            rate = r.max(0) as u32;
        }
    }

    AnimArtConfig {
        image_stem,
        use_theater,
        has_shadow,
        start,
        end,
        loop_start,
        loop_end,
        rate,
        reverse,
        loop_count,
        use_normal_light,
    }
}

fn resolve_anim_frame_range(cfg: &AnimArtConfig, body_count: usize) -> AnimTiming {
    let limit = body_count.max(1);
    let mut start = 0usize;
    let mut last = limit - 1;

    if cfg.reverse
        && let (Some(first), Some(end)) = (cfg.start, cfg.loop_end)
    {
        // A reversed sequence counts back from a relative final frame. The
        // shared sheet's forward hold frame is not a new loop start.
        start = first.max(0) as usize;
        last = start.saturating_add(end.max(0) as usize);
    } else if cfg.loop_start.is_some() || cfg.loop_end.is_some() {
        start = cfg.loop_start.or(cfg.start).unwrap_or(0).max(0) as usize;
        if let Some(le) = cfg.loop_end {
            last = (le - 1).max(0) as usize;
        } else if let Some(e) = cfg.end {
            last = e.max(0) as usize;
        }
    } else if cfg.start.is_some() || cfg.end.is_some() {
        start = cfg.start.unwrap_or(0).max(0) as usize;
        if let Some(cels) = cfg.end {
            // `End` counts the cels played from `Start`. The damaged half of
            // a sheet often names a larger number and stops with the sheet.
            last = start.saturating_add(cels.max(1) as usize - 1);
        }
    }

    start = start.min(limit - 1);
    last = last.clamp(start, limit - 1);
    AnimTiming {
        start,
        count: (last - start + 1).max(1),
        rate: cfg.rate,
        reverse: cfg.reverse,
        loop_count: cfg.loop_count,
    }
}

/// Collect Idle/Active overlay specs from a building art section.
fn layer_specs(section: Option<&[(String, String)]>) -> Vec<LayerSpec> {
    let mut out = Vec::new();
    for key in LAYER_KEYS {
        let name = match clean_name(section_get(section, key)) {
            Some(n) => n,
            None => continue,
        };
        let damaged =
            clean_name(section_get(section, &format!("{key}Damaged"))).unwrap_or_default();
        let garrisoned =
            clean_name(section_get(section, &format!("{key}Garrisoned"))).unwrap_or_default();
        let x = bounded_i32(section_get(section, &format!("{key}X")), 0);
        let y = bounded_i32(section_get(section, &format!("{key}Y")), 0);
        out.push(LayerSpec {
            key,
            name,
            damaged,
            garrisoned,
            x,
            y,
            z_adjust: bounded_i32(section_get(section, &format!("{key}ZAdjust")), 0),
            y_sort: bounded_i32(section_get(section, &format!("{key}YSort")), 0),
            outage: Outage::read(section, key),
            blackout: read_bool_flag(section_get(section, &format!("{key}PoweredSpecial")), false),
        });
    }
    out
}

fn read_bool_flag(raw: Option<&str>, fallback: bool) -> bool {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return fallback;
    };
    if eq_ignore(s, "yes") || eq_ignore(s, "true") || s == "1" || eq_ignore(s, "on") {
        true
    } else if eq_ignore(s, "no") || eq_ignore(s, "false") || s == "0" || eq_ignore(s, "off") {
        false
    } else {
        fallback
    }
}

/// Each head frame holds for a whole number of simulation visits. Fractional
/// visits do not carry over into the next frame or a replacement animation.
fn head_frame(timing: AnimTiming, age: u32) -> usize {
    let steps = if timing.rate == 0 {
        0
    } else {
        age / DEFAULT_RATE.div_ceil(timing.rate)
    };
    frame_at_step(timing, steps)
}

/// Absolute SHP frame for a looping / finite layer from battle `tick` (not wall clock).
fn anim_frame(timing: AnimTiming, tick: u32) -> usize {
    let steps = (u64::from(tick) * u64::from(timing.rate) / u64::from(DEFAULT_RATE)) as u32;
    frame_at_step(timing, steps)
}

fn frame_at_step(timing: AnimTiming, steps: u32) -> usize {
    let start = timing.start;
    let count = timing.count.max(1);
    let reverse = timing.reverse;
    let loop_count = timing.loop_count;
    let rel = if loop_count < 0 {
        (steps as usize) % count
    } else if loop_count == 0 {
        0
    } else {
        let total = (loop_count as u32).saturating_mul(count as u32);
        if total == 0 {
            0
        } else if steps >= total {
            count - 1
        } else {
            (steps as usize) % count
        }
    };

    let frame = if reverse {
        start + count - 1 - rel
    } else {
        start + rel
    };
    frame.clamp(start, start + count - 1)
}

/// Production delivery frame from sim `elapsed` ticks (`Rate*elapsed/900`).
/// Finite `LoopCount` completion returns `None` so Idle resumes (no last-frame hold).
fn production_frame(timing: AnimTiming, elapsed: u32) -> Option<usize> {
    let steps = (u64::from(elapsed) * u64::from(timing.rate) / 900).min(u64::from(u32::MAX));
    production_step(timing, steps as u32)
}

fn production_step(timing: AnimTiming, steps: u32) -> Option<usize> {
    let start = timing.start;
    let count = timing.count.max(1);
    let reverse = timing.reverse;
    let loop_count = timing.loop_count;
    let rel = if loop_count < 0 {
        (steps as usize) % count
    } else if loop_count == 0 {
        0
    } else {
        let total = (loop_count as u32).saturating_mul(count as u32);
        if total == 0 || steps >= total {
            return None;
        }
        (steps as usize) % count
    };

    let frame = if reverse {
        start + count - 1 - rel
    } else {
        start + rel
    };
    Some(frame.clamp(start, start + count - 1))
}

/// The match supplies the body clock after its first mission visit. Clamp
/// for rules-only sessions that supply a nominal duration without a sheet.
fn buildup_frame(frame_count: usize, elapsed: u32, total: u32) -> usize {
    let frames = frame_count.max(1);
    if elapsed >= total {
        return frames - 1;
    }
    let ticks_per_frame = (total as usize / frames).max(1);
    (elapsed as usize / ticks_per_frame).min(frames - 1)
}

/// Neutral side-3 tint from rules `[Colors] LightGrey` HSV (0..255). Falls back to 0,0,240.
pub(super) fn light_grey_rgb(rules: &Ini) -> [u8; 3] {
    let raw = rules
        .get("Colors", "LightGrey")
        .or_else(|| rules.get("Colors", "LightGray"))
        .unwrap_or("0,0,240");
    hsv_to_rgb(raw).unwrap_or(DEFAULT_NEUTRAL)
}

pub(super) fn hsv_to_rgb(text: &str) -> Option<[u8; 3]> {
    let mut parts = text.split(',').map(|s| s.trim());
    let h = parts.next()?.parse::<f64>().ok()?;
    let s = parts.next()?.parse::<f64>().ok()?;
    let v = parts.next()?.parse::<f64>().ok()?;
    Some(hsv255_to_rgb(h, s, v))
}

fn hsv255_to_rgb(hue: f64, saturation: f64, value: f64) -> [u8; 3] {
    let mut hue = ((hue / 255.0) * 360.0) % 360.0;
    if hue < 0.0 {
        hue += 360.0;
    }
    let value = value / 255.0;
    let saturation = saturation / 255.0;
    let (r, g, b) = if saturation == 0.0 {
        (value, value, value)
    } else {
        let sector = hue / 60.0;
        let sector_index = sector.floor() as i32;
        let sector_fraction = sector - sector_index as f64;
        let p = value * (1.0 - saturation);
        let q = value * (1.0 - saturation * sector_fraction);
        let t = value * (1.0 - saturation * (1.0 - sector_fraction));
        match sector_index {
            0 => (value, t, p),
            1 => (q, value, p),
            2 => (p, value, t),
            3 => (p, q, value),
            4 => (t, p, value),
            _ => (value, p, q),
        }
    };
    [
        (255.0 * r).floor().clamp(0.0, 255.0) as u8,
        (255.0 * g).floor().clamp(0.0, 255.0) as u8,
        (255.0 * b).floor().clamp(0.0, 255.0) as u8,
    ]
}

fn section_get<'a>(section: Option<&'a [(String, String)]>, key: &str) -> Option<&'a str> {
    let entries = section?;
    entries
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

fn clean_name(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty() || eq_ignore(s, "none") || eq_ignore(s, "null") || eq_ignore(s, "<none>") {
        return None;
    }
    Some(s.to_string())
}

pub(super) fn bounded_i32(raw: Option<&str>, fallback: i32) -> i32 {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return fallback;
    };
    let Ok(n) = s.parse::<f64>() else {
        return fallback;
    };
    if !n.is_finite() {
        return fallback;
    }
    let n = n.trunc() as i64;
    n.clamp(-NUM_BOUND as i64, NUM_BOUND as i64) as i32
}

fn parse_optional_i32(raw: Option<&str>) -> Option<i32> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    s.parse::<f64>().ok().map(|n| n.trunc() as i32)
}

/// Expose timing constructor for tests.
#[cfg(test)]
fn timing(start: usize, count: usize, rate: u32, reverse: bool, loop_count: i32) -> AnimTiming {
    AnimTiming {
        start,
        count,
        rate,
        reverse,
        loop_count,
    }
}

#[cfg(test)]
pub(super) mod tests;
