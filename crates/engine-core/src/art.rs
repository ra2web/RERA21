//! Unit/building artwork: SHP frames and VXL+HVA isometric soft-raster.

mod building;
pub(crate) use building::depth::{Profile as StructureDepth, load_relief};
pub(crate) use building::{DoorPose, Playback, SavedAttachments, StructurePose};
mod effects;
pub(crate) use effects::hidden::Cover;
pub(crate) use effects::{Anchor, Attachment, AttachmentLayer, Fuse, LossArt, death_name};
mod flight;
mod house_ramp;
mod hull_shadow;
mod infantry_fire;
mod vehicle_sheet;
use house_ramp::{HousePaint, Paint};
pub(crate) use house_ramp::{Owner, SeatPalette, civilian_dot, message_rgb};
use hull_shadow::HullShadow;
pub(crate) use hull_shadow::considered_aircraft;
mod incline;
mod mining;
mod turret;
pub(crate) use incline::Incline;
mod voxel_layers;
mod voxel_light;
use voxel_light::{VoxelPages, VoxelPalette};

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::f32::consts::PI;
use std::fmt::Write as _;
use std::rc::Rc;

use rera21_assets::ini::Ini;
use rera21_assets::pal::Palette;
use rera21_assets::shp::Shp;
use rera21_assets::voxel::{Hva, Section, Vxl};
use rera21_match::battle::InfantryStance;

use crate::canvas::{Image, SHADOW_A};
use crate::library::Library;

const KIND_INFANTRY: u8 = 0;
const KIND_VEHICLE: u8 = 1;
const KIND_BUILDING: u8 = 2;

const FACINGS: u8 = 8;
const VXL_FACINGS: i32 = 32;
/// Absolute turret yaw full circle in 1/32° (`0` north … `11520`).
const YAW32_CIRCLE: u16 = 360 * 32;
/// Sim ticks per second for infantry anim rates (`AnimProps.defaultRate` base).
const TICKS_PER_SECOND: u32 = 15;
/// Idle fidget frame pace: `defaultRate / 2` → two sim ticks per SHP frame.
const IDLE_TICKS_PER_FRAME: u32 = 2;
/// `[AudioVisual] IdleActionFrequency` default (minutes) as thousandths.
const IDLE_ACTION_FREQ_MILLI_DEFAULT: u32 = 150;
/// Source DirectionalLight position in world (X, Y-up, Z).
const LIGHT_WORLD: [f32; 3] = [-87.012, 204.338, 195.409];
/// Missing-rule defaults. The persisted seat order starts with blue.
pub(crate) const PLAYER_COLORS: [[u8; 3]; rera21_profiles::seats::CLASSIC_COLORS] = [
    [40, 100, 255],
    [220, 40, 40],
    [40, 200, 60],
    [240, 220, 40],
    [255, 140, 30],
    [160, 60, 220],
    [40, 220, 220],
    [255, 110, 180],
];
pub(crate) const HOUSE_COLORS: [&str; rera21_profiles::seats::CLASSIC_COLORS] = [
    "DarkBlue",
    "DarkRed",
    "DarkGreen",
    "Gold",
    "Orange",
    "Purple",
    "DarkSky",
    "Magenta",
];

const HALF_W: f32 = 30.0;
const HALF_H: f32 = 15.0;
const UNIT_SCALE: f32 = 0.707_106_77 / HALF_W; // cos(45°)/30
const HEIGHT: f32 = HALF_W * 1.224_744_9; // 30 * sqrt(1.5)
/// First-cell diamond top vertex relative to the tile-center pose.
pub(crate) const BUILDING_TOP_DY: i32 = 15;
/// Depth bias of an opaque SHP body, measured in projected rows.
pub(crate) const SHP_BODY_BIAS: i32 = 2;
/// Ground / amplitude space for pulsed combat beams (one map tile).
pub(crate) const BEAM_LEPTONS_PER_TILE: f64 = 256.0;
/// Beam lifetime in simulation ticks (1s at base 15 Hz).
pub(crate) const BEAM_LIFE_TICKS: u32 = 15;
const HEIGHT_MAX: i32 = 64;
const PAD: i32 = 2;
pub(super) const MAX_CANVAS: usize = 512;
const COVER_CAP: f32 = 4.0;
const CACHE_BYTE_LIMIT: usize = 48 * 1024 * 1024;
/// Every visible cel of an attached animation is one composite and one layer.
const CACHE_ENTRY_LIMIT: usize = 1024;
const TYPE_CACHE_LIMIT: usize = 128;
const SHAPE_CACHE_LIMIT: usize = 128;
/// Soft cap on total resident parsed VXL+HVA geometry for one [`Art`].
/// Entry count still follows `TYPE_CACHE_LIMIT`; over-budget loads still raster once.
const VXL_KIT_BYTE_LIMIT: usize = 16 * 1024 * 1024;
const PRIORITY_TYPES: &[&str] = &[
    "MCV", "AMCV", "SMCV", "PCV", "MTNK", "GTNK", "E1", "GI", "GACNST", "NACNST", "YACNST",
];

static NORMALS_M1: &[i8] = &[
    70, 0, -106, 0, 70, -106, -70, 0, -106, 0, -70, -106, 121, 0, -40, 0, 121, -40, -121, 0, -40,
    0, -121, -40, 121, 0, 39, 0, 121, 39, -121, 0, 39, 0, -121, 39, 70, 0, 106, 0, 70, 106, -70, 0,
    106, 0, -70, 106,
];

static NORMALS_M2: &[i8] = &[
    85, 25, -91, 34, 74, -97, -5, 12, -126, -73, -12, -103, -22, -73, -102, 46, -38, -112, 103,
    -44, -60, 13, 119, -42, -41, 75, -94, -102, 43, -63, -85, -75, -58, 40, -102, -64, 124, 19,
    -22, 86, 87, -33, -66, 105, -27, -122, -23, -26, -33, -119, -29, 28, -123, 12, 117, -29, 39,
    -10, 123, 29, -75, 88, 51, -118, 47, 12, -90, -87, 22, 93, -86, -3, 109, 48, 46, 60, 106, 35,
    -12, 83, 95, -115, -20, 51, -27, -109, 59, 64, -86, 69, 74, -14, 102, 56, 58, 99, -5, 11, 126,
    -76, 28, 98, -64, -50, 97, 9, -61, 111,
];

static NORMALS_M3: &[i8] = &[
    58, -9, -113, 64, 49, -98, 12, 29, -123, -46, 69, -96, -46, 17, -117, -61, -41, -103, -2, -25,
    -124, 41, -64, -102, 102, 9, -76, 50, 98, -64, 10, 78, -100, -93, 52, -69, -93, 1, -86, -102,
    -50, -57, -17, -75, -101, 91, -48, -74, 123, 22, -24, 97, 66, -49, -15, 111, -60, -68, 98, -45,
    -122, 3, -34, -59, -92, -65, 7, -108, -66, 63, -94, -57, 119, -34, -27, 74, 103, -8, 23, 124,
    -18, -112, 57, -15, -120, -42, 2, -89, -90, -14, -29, -121, -24, 93, -86, -11, 123, 6, 31, 109,
    64, 15, -32, 123, 0, -82, 96, 11, -123, 18, 25, -53, -113, 25, 32, -122, -15, 61, -107, 31,
    113, -50, 29, 67, 97, 48, 15, 120, 38, -97, 62, 54, -110, -26, 57, -90, -77, 46, 2, -122, 36,
    80, -72, 68, 98, -16, 79, 97, 45, 69, 0, 94, 85, -47, 104, 56, -91, 16, 87, -37, -94, 77, 24,
    -94, 82, 49, -46, 108, 61, 16, 110, 50, 69, 94, 0, 46, 118, -53, 62, 97, -45, 2, 119, -70, -46,
    96, -14, -57, 113, 11, -8, 126,
];

static NORMALS_M4: &[i8] = &[
    67, -46, -98, 19, 55, 113, 53, 94, -68, 10, 116, -50, -40, 118, -23, -98, 79, -14, -114, 54,
    -9, -127, -1, 6, -124, -20, -16, -116, -46, -25, -79, -92, -38, -39, -103, -63, 19, -104, -71,
    -91, -88, -8, 64, -15, -109, 58, 111, -22, -1, -15, -126, -13, -42, -119, 71, 96, -44, -8, 104,
    -72, -38, 101, -66, -85, 85, -40, -99, -16, 78, -117, 35, -33, -89, -70, -58, -72, -66, -81, 7,
    -118, -45, 96, 73, -39, 0, 39, -121, -8, -125, -19, 81, 6, -98, 66, 31, -104, 34, 81, -92, 6,
    85, -94, -23, 86, -91, -50, 81, -84, -70, 60, -87, -98, 11, -80, -85, -15, -93, -69, -40, -99,
    -49, -66, -97, -33, -87, -86, -2, -88, -91, 39, -61, -104, 87, -25, -90, -31, -15, -122, 102,
    -3, -76, -47, 12, -117, -42, -41, -112, -21, -67, -106, 16, -40, -120, 44, -35, -114, 30, -11,
    -123, 50, 10, -116, 32, 34, -118, 19, 61, -110, -41, 61, -104, -60, -14, -111, 104, -33, -65,
    -60, 37, -105, 99, 50, -62, 79, 50, -86, 94, 26, -81, 61, 72, -85, 48, 54, -104, -12, 64, -109,
    -30, 38, -118, -17, 12, -125, -105, 38, -61, 78, -79, -62, 9, -66, -108, 29, -84, -90, 60, -72,
    -86, 49, -94, -69, 100, -61, -50, 122, 17, -30, 111, 22, -57, 80, 75, -64, 23, 102, -72, 22,
    97, 79, -69, 86, -63, -86, 36, -86, -75, 12, -102, -105, -17, -70, -91, -42, -78, 22, -113, 53,
    -10, -106, -69, 36, -112, -48, 86, -54, -76, 107, -65, -20, 124, -13, -24, 107, 66, -13, 86,
    92, -18, 41, 111, -47, -23, 116, -47, -57, 105, -43, -89, 63, -65, -124, 8, -26, -112, -52, 31,
    -106, -46, -53, -63, -88, -66, -24, -117, -42, 24, -123, -19, 66, -100, -44, 115, -38, -38,
    126, -16, 5, 126, 12, -1, 97, 82, 9, 26, 122, -24, -5, 124, -25, -56, 114, 1, -104, 61, -39,
    -114, 10, -54, -118, -18, -44, -101, -71, -31, -55, -108, -39, -1, -123, 33, 75, -102, -11, 89,
    -85, -32, 113, 46, -36, 99, 25, 75, 66, 64, 87, 51, 88, 76, -20, 114, 52, -83, 68, 67, -95, 42,
    73, -79, -6, 99, 40, -32, 116, -71, 51, 92, -101, 13, 76, -81, -88, 43, -16, -93, 85, 13, -99,
    78, 52, -61, 99, 88, -69, 60, 124, -1, 29, 120, 40, -6, 72, 105, 3, 41, 120, 1, -22, 125, -1,
    -85, 94, 7, -105, 70, 15, -123, 15, 29, -121, -37, 7, -110, -64, -1, -67, -107, -12, -21, -125,
    9, 10, -126, 5, 95, -85, 0, 120, -42, -8, 119, -36, 25, 98, 70, 41, 81, 93, 30, 10, 127, 1, -6,
    124, 27, -67, 104, 27, -88, 83, 37, -124, 28, -2, -122, -18, 30, -98, -78, 21, -57, -106, 40,
    -50, -116, 12, 50, -117, 6, 74, -101, 19, 110, -62, 12, 115, 14, 52, 121, 30, 24, 63, 98, 51,
    25, 121, 28, 54, 112, 26, -47, 108, 47, -68, 91, 57, -112, 30, 52, -115, -2, 54, -95, -65, 53,
    -64, -89, 65, -30, -118, 38, 29, -121, 25, 93, -81, 31, 116, -8, -51, 115, -21, 50, 109, 43,
    48, 79, 77, 62, 37, 109, 54, 9, 115, 54, -36, 119, 23, -73, 102, -19, 14, 13, -126, -39, -120,
    -16, -76, -100, 16, -37, -103, 64, -8, -111, 60, 52, -110, 38, 72, -92, 50, 107, -54, 43, 104,
    -5, 73, 91, 53, 71, 112, 57, 18, 51, -114, -23, -7, 101, 77, -37, 97, 73, -57, 78, 83, -81, 24,
    95, -111, -33, 53, -75, -66, 79, -45, -82, 86, 5, -78, 100, 44, -99, 66, 63, -79, 77, 100, -39,
    68, 84, 8, 95, 77, 37, 94, 49, 48, 107, 30, 26, 120, 2, 33, 123, -13, 58, 112, 6, 80, 99, -55,
    -57, 100, -55, -25, 112, -33, -43, 115, -17, -20, 124, 13, -27, 124, 25, -57, 111, 80, -54, 83,
    87, -22, 90, 35, -3, 122, 58, 20, 111, 36, 74, 97, -103, 58, 46, -24, 81, 94, -43, 61, 103,
    -117, 44, 22, 5, 3, 127, -94, -45, 73, -77, -36, 94, -24, -69, 104, -3, -51, 116, 34, -82, 90,
    66, -36, 102, 63, -8, 110, -42, 18, 119, 42, 18, 119, -42, 18, 119, -42, 18, 119,
];

/// Resolved theater hints for ImageFinder-style SHP lookup.
#[derive(Clone, Debug)]
pub(super) struct TheaterInfo {
    ext: String,
    new_theater: char,
    unit_pal: String,
}

/// Cached raster: RGBA image plus top-left offset from the footpoint.
pub(super) struct CachedSprite {
    pub(super) image: Image,
    pub(super) ox: i32,
    pub(super) oy: i32,
    pub(super) bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seq {
    start: usize,
    frames: usize,
    /// Direction block stride (sequence field 3). `0` = no facing split.
    facing_mult: usize,
}

#[derive(Clone, Debug)]
enum TypeKind {
    Infantry {
        shp: String,
        shadow_start: usize,
        fire: Rc<infantry_fire::Sheet>,
        ready: Seq,
        walk: Seq,
        /// Authored Panic frames; `frames == 0` means missing / clamped out → Walk fallback.
        panic: Seq,
        /// Deploy / Deployed / Undeploy from Art Sequence; empty = missing (no forge).
        deploy: Seq,
        deployed: Seq,
        undeploy: Seq,
        /// Standing fidget slots; `frames == 0` → Ready fallback. Optional SHP facing lock.
        idle1: Seq,
        idle2: Seq,
        idle1_facing: Option<u8>,
        idle2_facing: Option<u8>,
    },
    VehicleVxl {
        stem: String,
        rig: Rc<turret::Rig>,
        shadow: Option<HullShadow>,
        /// Parsed geometry for this type; `Rc` shares across pose clones, `RefCell`
        /// lets the Art-wide byte budget drop a resident kit without replacing the type.
        kit: Rc<RefCell<Option<VxlVehicleKit>>>,
    },
    VehicleShp {
        shp: String,
        shadow_start: usize,
        sheet: vehicle_sheet::Sheet,
    },
    Building {
        palette: building::BodyPalette,
        shp: String,
        shadow_start: usize,
    },
}

#[derive(Clone, Debug)]
struct TypeArt {
    kind: TypeKind,
}

/// Normalized pose for [`Art::sprite_pose`], cache key, and render.
///
/// `facing` is 8-way for SHP remap and unscripted VXL. `chassis_yaw32` is absolute
/// hull aim in 1/32° when a scripted vehicle overlay is active; `None` keeps travel
/// facing. `turret_yaw32` is absolute barrel aim; `None` shares body yaw.
/// `stance` ages Deploy / Deployed / Undeploy from the last successful brace swap;
/// vehicles and buildings ignore it. `idle` is `(unit_id, ticks standing still)` for
/// Idle1/Idle2 fidget while `frame == 0`; missing art falls back to Ready. Cache keys
/// use resolved sequence slots and finite anim indices — never raw still ticks, render
/// frames, or unit id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpritePose {
    pub kind: u8,
    pub(crate) owner: Owner,
    pub facing: u8,
    pub frame: u32,
    pub turret_yaw32: Option<u16>,
    pub turret_model: u16,
    pub chassis_yaw32: Option<u16>,
    pub(crate) incline: Incline,
    pub panicked: bool,
    pub stance: Option<InfantryStance>,
    /// Infantry standing fidget: `(unit_id, sim ticks since last motion)`.
    pub idle: Option<(u32, u32)>,
}

/// What one unit on the ground does besides standing and moving.
#[derive(Clone, Copy, Default)]
pub(crate) struct UnitAction {
    pub id: u32,
    pub tick: u32,
    /// Sheet frame that outranks every other action of a soldier.
    pub frame: Option<usize>,
    /// Sentry action and time at rest of a soldier in water.
    pub swimming: Option<(Option<(u8, u32)>, u32)>,
    /// Whether a soldier is prone, and the time since that changed.
    pub posture: Option<(bool, u32)>,
    pub vehicle: rera21_match::battle::VehicleAnimation,
}

/// VXL chassis yaw and turret pose for [`Art::raster_vehicle`].
#[derive(Clone, Copy, Debug, PartialEq)]
struct VehicleYaw {
    incline: Incline,
    shadow: Option<HullShadow>,
    /// `None` for a type without a turret.
    turret_model: Option<u16>,
    facing8: u8,
    chassis_yaw32: Option<u16>,
    mount: turret::Pose,
}

/// Pose of the voxel model of a vehicle: the heading of its hull in radians,
/// the parts mounted on it, the animation frame, the slope it stands on and
/// the shadow it casts there.
#[derive(Clone, Copy)]
struct ModelPose {
    hull: f32,
    mount: turret::Pose,
    frame: usize,
    incline: Incline,
    shadow: Option<HullShadow>,
}

/// One retained pulsed beam (slots grow with active events on [`BeamBag`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BeamEntry {
    pub laser: Option<rera21_match::battle::LaserDto>,
    pub source_air_height: u32,
    pub target_air_height: u32,
    pub from: u32,
    pub to: u32,
    pub fire_tick: u32,
    pub x: i32,
    pub y: i32,
    pub tx: i32,
    pub ty: i32,
    pub source_lift: u8,
    pub target_lift: u8,
    /// World lepton offsets from fire-cell centre (FLH×facing), fixed at ingest.
    pub ox: i32,
    pub oy: i32,
    pub oz: i32,
    pub color: [u8; 3],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct BeamMount {
    pub control_ports: [[i16; 3]; 5],
    pub sockets: [[Option<(i32, i32, i32)>; 2]; 2],
    pub fixed_pixels: [Option<[i16; 2]>; 2],
    pub turret: i32,
    pub turret_xy: [i16; 2],
}

/// Per-battle pulsed-beam retain bag — owned by [`Art`], no process globals.
#[derive(Clone, Debug, Default)]
pub(crate) struct BeamBag {
    mounts: HashMap<String, BeamMount>,
    pub control_indices: HashMap<u32, usize>,
    light_by_color: [Option<[u8; 3]>; HOUSE_COLORS.len()],
    /// Active beams; capacity reused across frames (no per-frame alloc on steady load).
    pub entries: Vec<BeamEntry>,
    /// Snapshot tick whose shots were already ingested — redraw skips re-admit.
    pub synced_tick: Option<u32>,
}

/// Emitted light uses the house hue, independent of the brightness of the
/// unit's shaded paint. Approximate the measured full-strength pulse with
/// one exposure curve across the palette, including custom color entries.
fn house_light(hsv: &str) -> Option<[u8; 3]> {
    let mut fields = hsv
        .split(';')
        .next()?
        .split(',')
        .map(|s| s.trim().parse::<u8>().ok());
    let h = f64::from(fields.next()??) * 6.0 / 256.0;
    let s = f64::from(fields.next()??) / 255.0;
    if fields.next()?? == 0 {
        return Some([0; 3]);
    }
    // Retain the white component of pastels. Strong colors reach full
    // saturation, with a smooth transition in between.
    let saturation = s.max((4.0 * (s - 0.30)).min(1.0));
    let linear = [5.0, 3.0, 1.0].map(|shift| {
        let k = (h + shift) % 6.0;
        let component = 1.0 - saturation * k.min(4.0 - k).clamp(0.0, 1.0);
        component.powf(0.6)
    });
    let norm = linear.iter().map(|x| x * x).sum::<f64>().sqrt();
    Some(linear.map(|v| (235.0 * v / norm).round() as u8))
}

impl BeamBag {
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.synced_tick = None;
    }
}

/// Loads rules/art mapping and rasters unit sprites on demand.
pub struct Art {
    effects: effects::Effects,
    infantry_fire: infantry_fire::Tracks,
    vehicle_fire: HashMap<u32, vehicle_sheet::Release>,
    recoil: building::RecoilTracks,
    pub(crate) attachments: building::Attachments,
    vehicle_layers: voxel_layers::Layers,
    deployments: HashMap<String, Rc<flight::Deployment>>,
    voxel_pages: Option<VoxelPages>,
    house_palettes: Vec<Palette>,
    campaign_paints: Vec<Option<HousePaint>>,
    /// Mission paint and emitted light for previews without a unit id.
    local_house: Option<house_ramp::LocalHouse>,
    /// Pulsed combat beams for the active battle (isolated per `Art`).
    pub(crate) beams: BeamBag,
    theater: TheaterInfo,
    rules: Ini,
    art_ini: Ini,
    palette: Option<Palette>,
    /// Human seat color index 0..7 (`menu/setup.rs`); remaps side-0 SHP/VXL only.
    player_color: u8,
    /// Skirmish ownership colors by raw side `0..9`; `None` = empty / unset.
    /// Campaign never sets this — falls back to `team_rgb` defaults.
    seat_colors: [Option<u8>; rera21_profiles::seats::SIDE_SLOTS],
    /// Health/selection pip chrome; drawn by scene via `building_shape`.
    pub(crate) pips: crate::pips::Pips,
    /// Side-3 neutral tint from rules `[Colors] LightGrey` (HSV→RGB).
    neutral_rgb: [u8; 3],
    types: HashMap<String, Option<TypeArt>>,
    /// Cached `(Foundation w, h, art Height)` by normalized type id.
    shapes: RefCell<HashMap<String, (i32, i32, i32)>>,
    /// Building overlay / buildup metadata (independent of sprite RGBA cache).
    building_plans: RefCell<building::BuildingPlanCache>,
    building_scheme: Option<Box<building::Scheme>>,
    pub(crate) animation_speed: u32,
    building_relief: Option<rera21_assets::shp::Frame>,
    pub(super) cache: HashMap<String, CachedSprite>,
    pub(crate) mobile_raster: crate::canvas::MobileRaster,
    order: VecDeque<String>,
    cache_bytes: usize,
    /// Scratch for ordinary sprite keys; hit path reuses capacity (no fresh String).
    key_buf: String,
    idle_action_ticks: u32,
    shovel: mining::Shovel,
}

impl Art {
    /// Empty host for combat-FX tests — only [`Self::beams`] is meaningful.
    #[cfg(test)]
    pub(crate) fn bare_beams_host() -> Self {
        Self {
            effects: Default::default(),
            infantry_fire: Default::default(),
            vehicle_fire: Default::default(),
            recoil: Default::default(),
            attachments: Default::default(),
            vehicle_layers: Default::default(),
            deployments: HashMap::new(),
            campaign_paints: Vec::new(),
            local_house: None,
            house_palettes: Vec::new(),
            voxel_pages: None,
            beams: BeamBag::default(),
            idle_action_ticks: 0,
            shovel: mining::Shovel::default(),
            theater: theater_info("temperate"),
            rules: Ini::default(),
            art_ini: Ini::default(),
            palette: None,
            player_color: 0,
            seat_colors: [None; rera21_profiles::seats::SIDE_SLOTS],
            pips: crate::pips::Pips::default(),
            neutral_rgb: [240, 240, 240],
            types: HashMap::new(),
            shapes: RefCell::new(HashMap::new()),
            building_plans: RefCell::new(HashMap::new()),
            building_scheme: None,
            animation_speed: 3,
            building_relief: None,
            cache: HashMap::new(),
            mobile_raster: Default::default(),
            order: VecDeque::new(),
            cache_bytes: 0,
            key_buf: String::new(),
        }
    }

    /// Test host with authored `art.ini` text for FLH lookup (no kind guess).
    #[cfg(test)]
    pub(crate) fn bare_beams_with_art_ini(art_ini: Ini) -> Self {
        let mut art = Self::bare_beams_host();
        art.art_ini = art_ini;
        art
    }

    /// Prime type caches from the exact rules used to create the match.
    pub fn new(lib: &Library, profile: &str, theater: &str, rules: Ini) -> Self {
        use rera21_profiles::classic::{RA2, YURI};
        let (module, fallback_art) = if profile.eq_ignore_ascii_case(RA2.id) {
            (RA2.module, YURI.module.art)
        } else {
            (YURI.module, RA2.module.art)
        };
        let theater = theater_info(theater);
        let art_ini = load_ini_chain(lib, &[module.art, fallback_art]);
        let palette = load_unit_palette(lib, &theater);
        let neutral_rgb = building::light_grey_rgb(&rules);
        let mut art = Self {
            effects: effects::Effects::with_controls(&rules, profile),
            infantry_fire: Default::default(),
            vehicle_fire: Default::default(),
            recoil: Default::default(),
            attachments: Default::default(),
            vehicle_layers: Default::default(),
            deployments: HashMap::new(),
            campaign_paints: Vec::new(),
            local_house: None,
            house_palettes: house_ramp::palettes(palette.as_ref(), &rules, neutral_rgb),
            voxel_pages: lib
                .read("voxels.vpl")
                .ok()
                .and_then(|data| VoxelPages::read(&data)),
            beams: BeamBag::default(),
            idle_action_ticks: idle_action_period_ticks(&rules),
            building_scheme: building::Scheme::load(lib, &rules, &art_ini, &theater),
            shovel: mining::Shovel::load(lib).unwrap_or_default(),
            pips: crate::pips::Pips::load(lib, &rules),
            theater,
            rules,
            art_ini,
            palette,
            player_color: 0,
            seat_colors: [None; rera21_profiles::seats::SIDE_SLOTS],

            neutral_rgb,
            types: HashMap::new(),
            shapes: RefCell::new(HashMap::new()),
            building_plans: RefCell::new(HashMap::new()),
            animation_speed: 3,
            building_relief: load_relief(lib),
            cache: HashMap::new(),
            mobile_raster: Default::default(),
            order: VecDeque::new(),
            cache_bytes: 0,
            key_buf: String::new(),
        };
        art.bind_loss_art(profile);
        art.bind_parachute(module.parachute_section);
        art.set_player_color(0);
        for id in PRIORITY_TYPES {
            let _ = art.resolve_type(lib, id, kind_hint_for_priority(id));
        }
        art
    }

    fn side_light(&mut self, side: u8) -> [u8; 3] {
        if side == 0
            && self.seat_colors[0].is_none()
            && let Some(house) = self.local_house
        {
            return house.light;
        }
        let index = self
            .seat_colors
            .get(side as usize)
            .copied()
            .flatten()
            .or(match side {
                0 => Some(self.player_color),
                1 => Some(1),
                _ => None,
            });
        if let Some(i) = index.map(usize::from).filter(|&i| i < HOUSE_COLORS.len()) {
            return *self.beams.light_by_color[i].get_or_insert_with(|| {
                self.rules
                    .get("Colors", HOUSE_COLORS[i])
                    .and_then(house_light)
                    .unwrap_or(PLAYER_COLORS[i])
            });
        }
        team_rgb(side, self.player_color, &self.seat_colors, self.neutral_rgb)
    }

    /// Remap side-0 team tint to skirmish seat color `0..7`. Clears sprite cache on change.
    /// Non-player sides keep their fixed faction colors unless `set_seat_colors` is used.
    pub fn set_player_color(&mut self, color: u8) {
        let color = color % (PLAYER_COLORS.len() as u8);
        if self.player_color == color {
            return;
        }
        self.player_color = color;
        self.clear_sprite_cache();
    }

    /// Bind SHP/VXL ownership tints by raw side for skirmish.
    /// Index by raw owner side. Reserved and closed slots remain empty.
    /// Sprite cache already keys by side — cleared only when the color table changes.
    pub fn set_seat_colors(&mut self, colors: [Option<u8>; rera21_profiles::seats::SIDE_SLOTS]) {
        if self.seat_colors == colors {
            return;
        }
        if let Some(&id) = colors.iter().flatten().max() {
            self.ensure_seat_palette(id);
        }
        self.seat_colors = colors;
        self.clear_sprite_cache();
    }

    fn clear_sprite_cache(&mut self) {
        self.cache.clear();
        self.mobile_raster = Default::default();
        self.vehicle_layers = Default::default();
        self.order.clear();
        self.cache_bytes = 0;
    }

    pub(crate) fn designation_color(&self) -> Option<[u8; 3]> {
        let mut values = self
            .rules
            .get("ColorAdd", "StrongRed")?
            .split(',')
            .map(|v| v.trim().parse::<u16>().ok());
        Some([
            (values.next()??.min(31) * 255 / 31) as u8,
            (values.next()??.min(63) * 255 / 63) as u8,
            (values.next()??.min(31) * 255 / 31) as u8,
        ])
    }

    /// Building selection footprint: `(Foundation w, Foundation h, art Height)`.
    /// Resolves `rules` `Image=` then reads matching `art_ini` Foundation/Height.
    /// Unbound placeholders are flat. Authored shapes preserve explicit zero height.
    pub fn building_shape(&self, type_id: &str) -> (i32, i32, i32) {
        let raw = type_id.trim();
        if raw.is_empty() || is_synthetic(raw) {
            return (1, 1, 0);
        }
        let key = type_cache_key(raw);
        if let Some(hit) = self.shapes.borrow().get(key.as_ref()).copied() {
            return hit;
        }
        let shape = resolve_building_shape(&self.rules, &self.art_ini, raw);
        {
            let mut shapes = self.shapes.borrow_mut();
            if shapes.len() >= SHAPE_CACHE_LIMIT {
                let victim = shapes
                    .keys()
                    .find(|k| !PRIORITY_TYPES.contains(&k.as_str()))
                    .cloned()
                    .or_else(|| shapes.keys().next().cloned());
                if let Some(v) = victim {
                    shapes.remove(&v);
                }
            }
            shapes.insert(key.into_owned(), shape);
        }
        shape
    }

    /// Returns a cached sprite and top-left offset relative to the footpoint.
    /// `facing` is 8-way clockwise (0=north, 2=east). `frame` 0=stand, positive values select one-based walk frames.
    /// `turret_yaw32` is absolute aim in 1/32° (0 north, 90 west); `None` keeps body yaw.
    /// Factory / door callers keep this multi-arg surface; prefer [`Art::sprite_pose`].
    #[allow(clippy::too_many_arguments)] // door/factory keep kind/side/facing/frame/turret args
    pub fn sprite(
        &mut self,
        lib: &Library,
        type_id: &str,
        kind: u8,
        owner: Owner,
        facing: u8,
        frame: u32,
        turret_yaw32: Option<u16>,
    ) -> Option<(&Image, i32, i32)> {
        self.sprite_pose(
            lib,
            type_id,
            SpritePose {
                kind,
                owner,
                facing,
                frame,
                turret_yaw32,
                turret_model: 0,
                chassis_yaw32: None,
                incline: Default::default(),
                panicked: false,
                stance: None,
                idle: None,
            },
        )
    }

    /// A ground sentry's simulation action has priority over the generic
    /// standing animation. A missing or finished sequence returns to Ready.
    pub(crate) fn sentry_idle_frame(
        &mut self,
        lib: &Library,
        type_id: &str,
        facing: u8,
        (slot, age): (u8, u32),
    ) -> Option<usize> {
        if slot == 0 {
            return None;
        }
        let seqs = infantry_idle_sequences(self, lib, type_id)?;
        sentry_frame(seqs, slot, age, facing)
    }

    /// Same as [`Art::sprite`], with infantry Panic and optional scripted VXL chassis yaw.
    ///
    /// Still frames (`frame == 0`) keep Ready even when panicked. Missing / empty Panic
    /// falls back to Walk then Ready — never invents frames. Cache keys isolate Panic
    /// from Walk so a panic blit cannot reuse a Walk raster. Scripted vehicle chassis
    /// yaw stays in 1/32° for VXL; SHP paths still remaps `facing` to eight directions.
    ///
    /// Infantry `stance` plays Deploy / Undeploy at one SHP frame per sim tick
    /// (`AnimProps.defaultRate` = 15 with base 15 ticks/s), then Deployed at two ticks
    /// per frame when looping. Missing transitions jump to the target pose; missing
    /// Deployed falls back to Ready. Standing `idle` plays Idle1/Idle2 at two ticks per
    /// frame after the AudioVisual idle-action period when still (`frame == 0`); missing
    /// slots stay Ready. Brace / move / panic outrank idle. Vehicles / buildings ignore
    /// `stance` and `idle`.
    pub fn sprite_pose(
        &mut self,
        lib: &Library,
        type_id: &str,
        pose: SpritePose,
    ) -> Option<(&Image, i32, i32)> {
        self.sprite_pose_at(lib, type_id, pose, None)
    }

    fn sprite_pose_at(
        &mut self,
        lib: &Library,
        type_id: &str,
        pose: SpritePose,
        clock: Option<(u32, u32, rera21_match::battle::VehicleAnimation)>,
    ) -> Option<(&Image, i32, i32)> {
        let tid = type_id.trim();
        if tid.is_empty() {
            return None;
        }
        let mut pose = SpritePose {
            kind: pose.kind,
            owner: pose.owner,
            facing: pose.facing % FACINGS,
            frame: pose.frame,
            turret_yaw32: pose.turret_yaw32.map(|y| y % YAW32_CIRCLE),
            turret_model: pose.turret_model,
            chassis_yaw32: pose.chassis_yaw32.map(|y| y % YAW32_CIRCLE),
            incline: pose.incline,
            panicked: pose.panicked,
            stance: pose.stance,
            idle: pose.idle,
        };
        // Walking frames and eight-way facings may map to the exact same VXL
        // pose. Reuse the parsed kit to avoid rasterizing those duplicates.
        let mut lowered = None;
        if pose.kind == KIND_VEHICLE {
            self.key_buf.clear();
            self.key_buf.push_str(tid);
            self.key_buf.make_ascii_uppercase();
            append_mount_key(&mut self.key_buf, pose.turret_model);
            if let Some((id, tick, animation)) = clock {
                if !self.types.contains_key(&self.key_buf) {
                    self.resolve_mounted_type(lib, tid, pose.kind, pose.turret_model)?;
                }
                if let Some(Some(TypeArt {
                    kind: TypeKind::VehicleShp { sheet, .. },
                })) = self.types.get(&self.key_buf)
                {
                    let face = pose
                        .chassis_yaw32
                        .map(crate::motion::map_facing_from_yaw32)
                        .unwrap_or(pose.facing);
                    let resumed = animation
                        .reentry_age
                        .and_then(|age| sheet.reentry(tick, age));
                    let release = self.vehicle_fire.get(&id).copied().or(resumed);
                    let body = sheet.sample(face, pose.frame != 0, tick, release, animation.frame);
                    let _ = write!(self.key_buf, "|sheet|{}|{body}", pose.owner.sprite_key());
                    return self.cached_pose(lib, tid, pose, Some(body));
                }
                if let Some(frame) = animation.rotary_frame {
                    pose.frame = frame.saturating_add(1);
                }
            }
            let resident = match self.types.get(&self.key_buf) {
                Some(Some(TypeArt {
                    kind: TypeKind::VehicleVxl { kit, rig, .. },
                })) => {
                    if let Some(age) = clock.and_then(|(_, _, animation)| animation.placement_age) {
                        rig.open(pose.chassis_yaw32, pose.turret_yaw32, pose.incline, age);
                    }
                    let steps = rig.elevation(pose.chassis_yaw32, pose.turret_yaw32, pose.incline);
                    lowered = (steps != rig.settled()).then_some(steps);
                    Some(kit.borrow())
                }
                _ => None,
            };
            pose = vehicle_display_pose(pose, resident.as_deref().and_then(Option::as_ref));
        }
        let stance_tag = infantry_stance_cache_tag(self, lib, tid, pose);
        // Deployed sheet missing: static Ready only — clear move/panic so keys match Ready.
        if pose.stance.is_some_and(|s| s.deployed) || stance_tag.is_some() {
            pose.frame = 0;
            pose.panicked = false;
        } else if pose.kind == KIND_INFANTRY && pose.frame != 0 {
            // Collapse the action clock to the actual strip before looking up
            // a raster. Long marches reuse exactly one cycle of cache entries.
            self.key_buf.clear();
            self.key_buf.push_str(tid);
            self.key_buf.make_ascii_uppercase();
            let kind = match self.types.get(&self.key_buf) {
                Some(cached) => &cached.as_ref()?.kind,
                None => &self.resolve_type(lib, tid, KIND_INFANTRY)?.kind,
            };
            if let TypeKind::Infantry { walk, panic, .. } = kind {
                pose.panicked &= panic.frames != 0;
                let frames = if pose.panicked {
                    panic.frames
                } else {
                    walk.frames
                };
                let delay = if clock.is_none() {
                    1
                } else if pose.panicked {
                    PANIC_TICKS
                } else {
                    WALK_TICKS
                };
                pose.frame = movement_frame(pose.frame, delay, frames);
            }
        }
        let idle_tag = if stance_tag.is_none() {
            infantry_idle_cache_tag(self, lib, tid, pose)
        } else {
            None
        };
        // Sequence field-4 facing lock remaps the draw facing for cache + raster.
        if let Some((_, _, Some(shp_face))) = idle_tag {
            pose.facing = shp_facing_to_map(shp_face);
        }
        let idle_key = idle_tag.map(|(slot, anim, _)| (slot, anim));
        write_sprite_cache_key(&mut self.key_buf, tid, pose, stance_tag, idle_key);
        if let Some(steps) = lowered {
            let _ = write!(self.key_buf, "|e{steps}");
        }
        self.cached_pose(lib, tid, pose, None)
    }

    fn cached_pose(
        &mut self,
        lib: &Library,
        tid: &str,
        pose: SpritePose,
        firing_frame: Option<usize>,
    ) -> Option<(&Image, i32, i32)> {
        if !self.cache.contains_key(&self.key_buf) {
            // Miss: own a key for the map; hit path never clones.
            let key = self.key_buf.clone();
            let Some(rendered) = self.render_sprite(lib, tid, pose, firing_frame) else {
                return if firing_frame.is_some() {
                    self.sprite_pose(lib, tid, pose)
                } else {
                    None
                };
            };
            self.insert_cache(key, rendered);
        }
        let entry = self.cache.get(&self.key_buf)?;
        Some((&entry.image, entry.ox, entry.oy))
    }

    fn render_sprite(
        &mut self,
        lib: &Library,
        type_id: &str,
        pose: SpritePose,
        firing_frame: Option<usize>,
    ) -> Option<CachedSprite> {
        let art = self
            .resolve_mounted_type(lib, type_id, pose.kind, pose.turret_model)?
            .clone();
        let team = pose.owner.paint(self);
        match art.kind {
            TypeKind::Infantry {
                shp,
                shadow_start,
                fire: _,
                ready,
                walk,
                panic,
                deploy,
                deployed,
                undeploy,
                idle1,
                idle2,
                idle1_facing,
                idle2_facing,
            } => {
                if let Some(body) = firing_frame {
                    return self.raster_shp(
                        lib,
                        &shp,
                        body,
                        shadow_start,
                        team,
                        ShpAnchor::Infantry,
                    );
                }
                let (seq, anim, _, face_lock) = pick_infantry_draw(
                    InfantrySeqs {
                        ready,
                        walk,
                        panic,
                        deploy,
                        deployed,
                        undeploy,
                        idle1,
                        idle2,
                        idle1_facing,
                        idle2_facing,
                    },
                    pose.frame,
                    pose.panicked,
                    pose.stance,
                    pose.idle,
                    self.idle_action_ticks,
                );
                let facing = face_lock.map(shp_facing_to_map).unwrap_or(pose.facing);
                // shadow_start mirrors body frame count when shadows are present.
                let body_count = if shadow_start > 0 { shadow_start } else { 0 };
                let body = sequence_frame(
                    seq.start,
                    seq.frames,
                    seq.facing_mult,
                    facing,
                    anim,
                    body_count,
                );
                self.raster_shp(lib, &shp, body, shadow_start, team, ShpAnchor::Infantry)
            }
            TypeKind::VehicleVxl {
                stem,
                kit,
                rig,
                shadow,
            } => {
                let steps = rig.elevation(pose.chassis_yaw32, pose.turret_yaw32, pose.incline);
                let hva_frame = if pose.frame == 0 {
                    0
                } else {
                    (pose.frame - 1) as usize
                };
                self.raster_vehicle(
                    lib,
                    &stem,
                    &kit,
                    VehicleYaw {
                        turret_model: rig.turreted.then_some(pose.turret_model),
                        facing8: pose.facing,
                        chassis_yaw32: pose.chassis_yaw32,
                        incline: pose.incline,
                        shadow,
                        mount: rig.mount(pose.turret_yaw32.map(yaw32_to_rad), steps),
                    },
                    hva_frame,
                    team,
                )
            }
            TypeKind::VehicleShp {
                shp,
                shadow_start,
                sheet,
            } => {
                let body = firing_frame.unwrap_or_else(|| {
                    sheet.frame(
                        pose.facing,
                        pose.frame != 0,
                        pose.frame.saturating_sub(1),
                        None,
                    )
                });
                self.raster_shp(lib, &shp, body, shadow_start, team, ShpAnchor::Vehicle)
            }
            TypeKind::Building {
                shp,
                shadow_start,
                palette,
            } => {
                let body = 0usize;
                self.raster_shp(
                    lib,
                    &shp,
                    body,
                    shadow_start,
                    palette.paint(team),
                    ShpAnchor::Building,
                )
            }
        }
    }

    fn resolve_type(&mut self, lib: &Library, type_id: &str, kind_hint: u8) -> Option<&TypeArt> {
        self.resolve_mounted_type(lib, type_id, kind_hint, 0)
    }

    fn resolve_mounted_type(
        &mut self,
        lib: &Library,
        type_id: &str,
        kind_hint: u8,
        model: u16,
    ) -> Option<&TypeArt> {
        let mut key = type_cache_key(type_id);
        if model != 0 {
            append_mount_key(key.to_mut(), model);
        }
        if self.types.contains_key(key.as_ref()) {
            return self.types.get(key.as_ref()).and_then(|v| v.as_ref());
        }
        if self.types.len() >= TYPE_CACHE_LIMIT {
            // Drop a non-priority entry first.
            let victim = self
                .types
                .keys()
                .find(|k| !PRIORITY_TYPES.contains(&k.as_str()))
                .cloned()
                .or_else(|| self.types.keys().next().cloned());
            if let Some(v) = victim {
                self.types.remove(&v);
            }
        }
        let resolved = self.load_type(lib, type_id, kind_hint);
        self.types
            .entry(key.into_owned())
            .insert_entry(resolved)
            .into_mut()
            .as_ref()
    }

    fn load_type(&mut self, lib: &Library, type_id: &str, kind_hint: u8) -> Option<TypeArt> {
        let raw = type_id.trim();
        if raw.is_empty() || is_synthetic(raw) {
            return None;
        }
        let rules_name = resolve_rules_image(&self.rules, raw);
        let art_name = resolve_art_section(&self.art_ini, &rules_name, raw);
        let image_stem =
            resolve_image_stem(&self.art_ini, &self.rules, &art_name, raw, &self.theater);
        if image_stem.is_empty() || eq_ignore(&image_stem, "none") || eq_ignore(&image_stem, "null")
        {
            return None;
        }
        let kind = classify_kind(
            &self.rules,
            &self.art_ini,
            raw,
            &rules_name,
            &art_name,
            kind_hint,
        );

        if kind == KIND_VEHICLE {
            let voxel_no = flag_no(self.art_ini.get(&art_name, "Voxel"))
                || flag_no(self.art_ini.get(&art_name, "voxel"));
            if voxel_no {
                let use_theater = flag_yes(self.art_ini.get(&art_name, "Theater"))
                    || flag_yes(self.art_ini.get(&art_name, "theater"));
                let shp = resolve_shp(lib, &image_stem, use_theater, &self.theater)?;
                let bytes = lib.read(&shp).ok()?;
                let parsed = Shp::parse(&bytes).ok()?;
                let frame_count = parsed.frame_count();
                let has_shadow = !flag_no(self.art_ini.get(&art_name, "Shadow"))
                    && !flag_no(self.art_ini.get(&art_name, "HasShadow"))
                    && !flag_yes(self.rules.get(raw, "NoShadow"));
                let count = if has_shadow && frame_count % 2 == 0 {
                    frame_count / 2
                } else {
                    frame_count
                };
                let sheet =
                    vehicle_sheet::Sheet::read(&self.art_ini, &self.rules, &art_name, raw, count)?;
                let shadow_start = if count < frame_count { count } else { 0 };
                return Some(TypeArt {
                    kind: TypeKind::VehicleShp {
                        shp,
                        shadow_start,
                        sheet,
                    },
                });
            }
            let stem = image_stem.to_ascii_lowercase();
            if !lib.has(&format!("{stem}.vxl")) {
                return None;
            }
            return Some(TypeArt {
                kind: TypeKind::VehicleVxl {
                    stem,
                    rig: Rc::new(turret::Rig::read(
                        &self.rules,
                        &self.art_ini,
                        raw,
                        &art_name,
                    )),
                    shadow: HullShadow::read(&self.rules, &self.art_ini, raw, &art_name),
                    kit: Rc::new(RefCell::new(None)),
                },
            });
        }

        let use_theater = flag_yes(self.art_ini.get(&art_name, "Theater"))
            || flag_yes(self.art_ini.get(&art_name, "theater"));
        let shp = resolve_shp(lib, &image_stem, use_theater, &self.theater)?;
        let bytes = lib.read(&shp).ok()?;
        let parsed = Shp::parse(&bytes).ok()?;
        let frame_count = parsed.frame_count();
        let shadow_start = if frame_count >= 2 && frame_count % 2 == 0 {
            frame_count / 2
        } else {
            0
        };
        let body_count = if shadow_start > 0 {
            shadow_start
        } else {
            frame_count
        };

        if kind == KIND_BUILDING {
            let has_shadow = !flag_no(self.art_ini.get(&art_name, "Shadow"))
                && !flag_no(self.art_ini.get(&art_name, "HasShadow"));
            let shadow_start = if has_shadow && shadow_start > 0 {
                shadow_start
            } else {
                0
            };
            return Some(TypeArt {
                kind: TypeKind::Building {
                    shp,
                    shadow_start,
                    palette: building::BodyPalette::resolve(
                        self.building_scheme.as_deref(),
                        &self.art_ini,
                        &rules_name,
                    ),
                },
            });
        }

        // Infantry
        let seqs = infantry_sequence(&self.art_ini, &art_name, body_count);
        Some(TypeArt {
            kind: TypeKind::Infantry {
                shp,
                shadow_start,
                fire: Rc::new(infantry_fire::Sheet::read(
                    &self.rules,
                    &self.art_ini,
                    raw,
                    &art_name,
                    body_count,
                    seqs,
                )),
                ready: seqs.ready,
                walk: seqs.walk,
                panic: seqs.panic,
                deploy: seqs.deploy,
                deployed: seqs.deployed,
                undeploy: seqs.undeploy,
                idle1: seqs.idle1,
                idle2: seqs.idle2,
                idle1_facing: seqs.idle1_facing,
                idle2_facing: seqs.idle2_facing,
            },
        })
    }

    fn raster_shp(
        &self,
        lib: &Library,
        shp_name: &str,
        body: usize,
        shadow_start: usize,
        paint: impl Into<building::LayerPaint>,
        anchor: ShpAnchor,
    ) -> Option<CachedSprite> {
        let mut remapped;
        let pal = match paint.into() {
            building::LayerPaint::Owner(team) => self.house_palettes.get(team.0)?,
            building::LayerPaint::Custom(None) => &self.building_scheme.as_ref()?.colors,
            building::LayerPaint::Custom(Some(team)) => {
                // Only construct the combined table on a raster cache miss.
                let house = self.house_palettes.get(team.0)?;
                remapped = self.building_scheme.as_ref()?.colors.clone();
                remapped.colors[16..32].copy_from_slice(&house.colors[16..32]);
                &remapped
            }
        };
        Self::raster_indexed(
            lib,
            shp_name,
            body,
            shadow_start,
            pal,
            anchor,
            FrameKind::Unit,
        )
    }

    fn raster_indexed(
        lib: &Library,
        shp_name: &str,
        body: usize,
        shadow_start: usize,
        pal: &Palette,
        anchor: ShpAnchor,
        kind: FrameKind,
    ) -> Option<CachedSprite> {
        let bytes = lib.read(shp_name).ok()?;
        let shp = Shp::parse(&bytes).ok()?;
        let sheet_w = shp.width.max(1);
        let sheet_h = shp.height.max(1);
        // Fixed sheet-size anchor (not per-frame opaque bounds) so walk frames stay steady.
        let (mut ox, mut oy) = shp_sprite_offset(anchor, sheet_w, sheet_h);
        let mut fr = shp.frame(body).ok()?;
        let mut shadow = (shadow_start > 0)
            .then(|| shp.frame(shadow_start + body).ok())
            .flatten();
        let mut size = (sheet_w, sheet_h);
        if matches!(anchor, ShpAnchor::Building) {
            // A looping layer keeps every cel. Store only the covered part of the sheet.
            let (left, top, w, h) = covered_area([Some(&fr), shadow.as_ref()], size);
            for cel in [Some(&mut fr), shadow.as_mut()].into_iter().flatten() {
                cel.x -= left;
                cel.y -= top;
            }
            (ox, oy, size) = (ox + left, oy + top, (w, h));
        }
        let mut image = Image::new(size.0, size.1, Vec::new());

        if let Some(shadow) = &shadow {
            blit_frame_indices(&mut image, shadow, pal, FrameKind::Shadow);
        }
        image.shp_bottom = Some(fr.y + fr.height as i32);
        blit_frame_indices(&mut image, &fr, pal, kind);

        let bytes = image.storage_bytes();
        Some(CachedSprite {
            image,
            ox,
            oy,
            bytes,
        })
    }

    fn raster_vehicle(
        &mut self,
        lib: &Library,
        stem: &str,
        kit_cell: &Rc<RefCell<Option<VxlVehicleKit>>>,
        yaw: VehicleYaw,
        hva_frame: usize,
        team: Paint,
    ) -> Option<CachedSprite> {
        let pal = VoxelPalette {
            colors: self.house_palettes.get(team.0)?,
            pages: self.voxel_pages.as_ref(),
        };
        // Independently cached mount planes also need the variant. The
        // chassis and muzzle yaw continue through the existing depth pass.
        let variant;
        let key = match yaw.turret_model {
            None | Some(0) => stem,
            Some(model) => {
                variant = turret_stem(stem, model);
                variant.as_str()
            }
        };
        // Hit: borrow retained geometry only — no type-table walk.
        {
            let guard = kit_cell.borrow();
            if let Some(kit) = guard.as_ref() {
                return raster_vehicle_kit(
                    kit,
                    pal,
                    yaw,
                    hva_frame,
                    team,
                    key,
                    &mut self.vehicle_layers,
                );
            }
        }
        let loaded = load_mounted_vehicle_kit(lib, stem, yaw.turret_model)?;
        match self.install_vxl_kit(kit_cell, loaded) {
            None => {
                let guard = kit_cell.borrow();
                raster_vehicle_kit(
                    guard.as_ref()?,
                    pal,
                    yaw,
                    hva_frame,
                    team,
                    key,
                    &mut self.vehicle_layers,
                )
            }
            Some(ephemeral) => raster_vehicle_kit(
                &ephemeral,
                pal,
                yaw,
                hva_frame,
                team,
                key,
                &mut self.vehicle_layers,
            ),
        }
    }

    /// Sum of parsed VXL kit bytes currently retained on type entries.
    fn resident_vxl_kit_bytes(&self) -> usize {
        self.types
            .values()
            .filter_map(|entry| entry.as_ref())
            .filter_map(|type_art| match &type_art.kind {
                TypeKind::VehicleVxl { kit, .. } => {
                    kit.borrow().as_ref().map(|parsed| parsed.bytes)
                }
                _ => None,
            })
            .chain(self.building_plans.borrow().values().filter_map(|plan| {
                let kit = plan.as_ref()?.turret_kit()?;
                kit.borrow().as_ref().map(|parsed| parsed.bytes)
            }))
            .fold(0usize, usize::saturating_add)
    }

    /// Drop one non-priority resident kit (not `skip`). Returns whether anything was freed.
    fn evict_one_resident_vxl_kit(&self, skip: &Rc<RefCell<Option<VxlVehicleKit>>>) -> bool {
        let victim = self.types.iter().find_map(|(key, entry)| {
            let type_art = entry.as_ref()?;
            match &type_art.kind {
                TypeKind::VehicleVxl { kit, .. } => {
                    if Rc::ptr_eq(kit, skip) || kit.borrow().is_none() {
                        return None;
                    }
                    if PRIORITY_TYPES.contains(&key.as_str()) {
                        return None;
                    }
                    Some(key.clone())
                }
                _ => None,
            }
        });
        let Some(key) = victim else {
            return self
                .building_plans
                .borrow()
                .values()
                .filter_map(|plan| plan.as_ref()?.turret_kit())
                .any(|kit| !Rc::ptr_eq(kit, skip) && kit.borrow_mut().take().is_some());
        };
        match self.types.get(&key) {
            Some(Some(TypeArt {
                kind: TypeKind::VehicleVxl { kit, .. },
            })) => kit.borrow_mut().take().is_some(),
            _ => false,
        }
    }

    fn make_room_for_vxl_kit(&self, skip: &Rc<RefCell<Option<VxlVehicleKit>>>, need: usize) {
        while self.resident_vxl_kit_bytes().saturating_add(need) > VXL_KIT_BYTE_LIMIT {
            if !self.evict_one_resident_vxl_kit(skip) {
                break;
            }
        }
    }

    /// Retain `loaded` under the Art-wide byte budget when possible.
    ///
    /// Returns `None` when the kit was stored in `kit_cell`, or `Some(loaded)` when the
    /// budget still cannot hold it after eviction — caller must raster the ephemeral kit.
    fn install_vxl_kit(
        &self,
        kit_cell: &Rc<RefCell<Option<VxlVehicleKit>>>,
        loaded: VxlVehicleKit,
    ) -> Option<VxlVehicleKit> {
        if kit_cell.borrow().is_some() {
            return None;
        }
        // An uncacheable vehicle must not evict every other vehicle on each turn.
        if loaded.bytes > VXL_KIT_BYTE_LIMIT {
            return Some(loaded);
        }
        self.make_room_for_vxl_kit(kit_cell, loaded.bytes);
        if self.resident_vxl_kit_bytes().saturating_add(loaded.bytes) <= VXL_KIT_BYTE_LIMIT {
            *kit_cell.borrow_mut() = Some(loaded);
            None
        } else {
            Some(loaded)
        }
    }

    pub(super) fn insert_cache(&mut self, key: String, mut entry: CachedSprite) {
        // SHP sheets keep transparent padding around their anchor. Index the
        // finished alpha plane, including shadows, before charging cache bytes.
        if entry.image.has_relief() || entry.image.shp_bottom.is_some() {
            entry.image.index_coverage();
            entry.bytes = entry.image.storage_bytes();
        }
        if let Some(old) = self.cache.remove(&key) {
            self.cache_bytes = self.cache_bytes.saturating_sub(old.bytes);
            self.order.retain(|k| k != &key);
        }
        while !self.order.is_empty()
            && (self.cache_bytes + self.vehicle_layers.bytes + entry.bytes > CACHE_BYTE_LIMIT
                || self.cache.len() >= CACHE_ENTRY_LIMIT)
        {
            if let Some(old_key) = self.order.pop_front()
                && let Some(old) = self.cache.remove(&old_key)
            {
                self.cache_bytes = self.cache_bytes.saturating_sub(old.bytes);
            }
        }
        self.cache_bytes = self.cache_bytes.saturating_add(entry.bytes);
        self.cache.insert(key.clone(), entry);
        self.order.push_back(key);
    }
}

/// Which controller turns a model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Role {
    #[default]
    Hull,
    Turret,
    Barrel,
}

#[derive(Debug, Default)]
struct VxlPart {
    role: Role,
    sections: Vec<Section>,
    hva: Option<Hva>,
}

/// One vehicle stem's body (+ optional turret / barrel) after a single parse pass.
#[derive(Debug)]
struct VxlVehicleKit {
    parts: Vec<VxlPart>,
    bytes: usize,
}

fn voxel_display_yaw(yaw: u16) -> u16 {
    ((yaw % YAW32_CIRCLE + 180) / 360 * 360) % YAW32_CIRCLE
}

impl VxlVehicleKit {
    fn animation_frame(&self, frame: usize) -> usize {
        let period = self
            .parts
            .iter()
            .filter_map(|part| part.hva.as_ref().map(|h| h.frames.len()))
            .max()
            .unwrap_or(1)
            .max(1);
        frame % period
    }
}

/// A cold or evicted voxel kit must project the same angles as a cached one.
/// The simulation retains full precision. SHP vehicles only use the original
/// facing and frame, so these can be canonicalized only with a known VXL kit.
fn vehicle_display_pose(mut pose: SpritePose, kit: Option<&VxlVehicleKit>) -> SpritePose {
    if pose.chassis_yaw32.is_some() {
        pose.chassis_yaw32 = pose.chassis_yaw32.map(voxel_display_yaw);
        pose.turret_yaw32 = pose.turret_yaw32.map(turret::display_yaw);
    }
    if let Some(kit) = kit {
        let frame = kit.animation_frame(pose.frame.saturating_sub(1) as usize);
        // Both the idle pose and the first movement frame use HVA frame zero.
        pose.frame = if frame == 0 { 0 } else { frame as u32 + 1 };
        if pose.chassis_yaw32.is_some() {
            pose.facing = 0;
        }
        if kit.parts.len() == 1 {
            pose.turret_yaw32 = None;
        }
    }
    pose
}

fn raster_vehicle_kit(
    kit: &VxlVehicleKit,
    pal: VoxelPalette<'_>,
    yaw: VehicleYaw,
    hva_frame: usize,
    team: Paint,
    stem: &str,
    layers: &mut voxel_layers::Layers,
) -> Option<CachedSprite> {
    if kit.parts.is_empty() {
        return None;
    }
    // Driving and scripted turns use the same absolute angles as the turret.
    // TODO(compat): no between-tick spinVelocity interpolation clock; discrete sim
    // yaw32 only until a shared render interp source exists.
    let pose = ModelPose {
        hull: match yaw.chassis_yaw32 {
            Some(chassis) => yaw32_to_rad(chassis),
            None => facing8_to_rad(yaw.facing8),
        },
        mount: yaw.mount,
        frame: kit.animation_frame(hva_frame),
        incline: yaw.incline,
        shadow: yaw.shadow,
    };
    // The hull and the rotating assembly can reuse projections independently.
    // Single-part and clipped models are drawn in one pass. A rocking mount
    // depends on hull yaw and dimensions. Only the complete sprite cache has
    // both angles, so draw these parts together as well.
    if kit.parts.len() > 1
        && !yaw.incline.rocking()
        && let Some(sprite) = layers.composite(stem, &kit.parts, pal, team, pose)
    {
        return Some(sprite);
    }
    rasterize_vxl(&kit.parts, pal, pose).map(voxel_layers::Plane::sprite)
}

fn load_vxl_vehicle_kit(lib: &Library, stem: &str, rig: &turret::Rig) -> Option<VxlVehicleKit> {
    load_mounted_vehicle_kit(lib, stem, rig.turreted.then_some(0))
}

fn turret_stem(stem: &str, model: u16) -> String {
    if model == 0 {
        format!("{stem}tur")
    } else {
        format!("{stem}tur{model}")
    }
}

fn append_mount_key(key: &mut String, model: u16) {
    if model != 0 {
        let _ = write!(key, "|mount{model}");
    }
}

fn load_mounted_vehicle_kit(
    lib: &Library,
    stem: &str,
    model: Option<u16>,
) -> Option<VxlVehicleKit> {
    let mut parts = Vec::with_capacity(3);
    parts.push(load_vxl_part(
        lib,
        &format!("{stem}.vxl"),
        &format!("{stem}.hva"),
    )?);
    if let Some(model) = model {
        // First part keeps body facing; tur + barl share absolute turret yaw when present.
        let turret = turret_stem(stem, model);
        if let Some(p) = load_vxl_part(lib, &format!("{turret}.vxl"), &format!("{turret}.hva")) {
            parts.push(VxlPart {
                role: Role::Turret,
                ..p
            });
        }
        let barrel = format!("{stem}barl");
        if let Some(p) = load_vxl_part(lib, &format!("{barrel}.vxl"), &format!("{barrel}.hva")) {
            parts.push(VxlPart {
                role: Role::Barrel,
                ..p
            });
        }
    }
    let bytes = vxl_storage_bytes(&parts);
    Some(VxlVehicleKit { parts, bytes })
}

fn load_vxl_part(lib: &Library, vxl_name: &str, hva_name: &str) -> Option<VxlPart> {
    if !lib.has(vxl_name) {
        return None;
    }
    let bytes = lib.read(vxl_name).ok()?;
    let vxl = Vxl::parse(&bytes).ok()?;
    if vxl.sections.is_empty() {
        return None;
    }
    let hva = if !hva_name.is_empty() && lib.has(hva_name) {
        lib.read(hva_name)
            .ok()
            .and_then(|b| Hva::parse(&b).ok())
            .filter(|h| !h.frames.is_empty())
    } else {
        None
    };
    Some(VxlPart {
        role: Role::Hull,
        sections: vxl.sections,
        hva,
    })
}

/// Count backing allocations once on decode, including unused voxel capacity
/// and the outer arrays of names and animation frames.
fn vxl_storage_bytes(parts: &Vec<VxlPart>) -> usize {
    fn allocated<T>(v: &Vec<T>) -> usize {
        v.capacity().saturating_mul(std::mem::size_of::<T>())
    }
    let mut n = allocated(parts);
    for part in parts {
        n = n.saturating_add(allocated(&part.sections));
        for section in &part.sections {
            n = n
                .saturating_add(section.name.capacity())
                .saturating_add(allocated(&section.voxels));
        }
        if let Some(hva) = &part.hva {
            n = n
                .saturating_add(allocated(&hva.names))
                .saturating_add(allocated(&hva.frames));
            for name in &hva.names {
                n = n.saturating_add(name.capacity());
            }
            for frame in &hva.frames {
                n = n.saturating_add(allocated(frame));
            }
        }
    }
    n
}

#[derive(Clone, Copy)]
struct Frag {
    normal: u8,
    sx: f32,
    sy: f32,
    z: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
    hx: f32,
    hy: f32,
}

fn rasterize_vxl(
    parts: &[VxlPart],
    pal: VoxelPalette<'_>,
    pose: ModelPose,
) -> Option<voxel_layers::Plane> {
    let pass = VoxelPass::Vehicle(pose.incline, pose.shadow);
    rasterize_voxel_parts(parts, pal, pose.hull, pose.mount, pose.frame, pass)
}

#[derive(Clone, Copy)]
enum VoxelPass {
    Vehicle(Incline, Option<HullShadow>),
    Mount(building::mount::Transform),
    Airframe(Incline),
    GroundProjection(HullShadow),
}

impl VoxelPass {
    fn shadow(self) -> Option<HullShadow> {
        match self {
            Self::Vehicle(_, shadow) => shadow,
            Self::GroundProjection(shadow) => Some(shadow),
            Self::Mount(_) | Self::Airframe(_) => None,
        }
    }
}

fn rasterize_voxel_parts(
    parts: &[VxlPart],
    pal: VoxelPalette<'_>,
    body_rad: f32,
    mount: turret::Pose,
    frame: usize,
    pass: VoxelPass,
) -> Option<voxel_layers::Plane> {
    let light = light_dir_map();
    let transform = match pass {
        VoxelPass::Airframe(incline) | VoxelPass::Vehicle(incline, _) => {
            let [length, width, _] = parts.first()?.sections.first()?.size;
            // Airborne aircraft pitch around the origin. A floating hull
            // with a detached shadow uses the same beam as a surface vessel.
            let length = if matches!(pass, VoxelPass::Vehicle(..)) {
                length
            } else {
                0
            };
            incline.transform(body_rad, length, width)
        }
        _ => None,
    };
    let scaled = transform.map(|mut t| {
        t.offset = t.offset.map(|x| x * UNIT_SCALE);
        t
    });
    // One list for each role, painted in turn.
    let mut body = [const { Vec::new() }; 3];
    let mut shadows = Vec::new();
    let mut min_sx = f32::INFINITY;
    let mut min_sy = f32::INFINITY;
    let mut max_sx = f32::NEG_INFINITY;
    let mut max_sy = f32::NEG_INFINITY;
    let mut model_bottom = None;
    let mut model_top = i32::MAX;
    let socket = mount.socket(body_rad);

    let expand = |min_sx: &mut f32,
                  min_sy: &mut f32,
                  max_sx: &mut f32,
                  max_sy: &mut f32,
                  px: f32,
                  py: f32,
                  hx: f32,
                  hy: f32| {
        *min_sx = min_sx.min(px - hx);
        *min_sy = min_sy.min(py - hy);
        *max_sx = max_sx.max(px + hx);
        *max_sy = max_sy.max(py + hy);
    };

    for (part_index, part) in parts.iter().enumerate() {
        let angle = part_yaw_rad(part.role, body_rad, mount.yaw);
        let [ox, oy, _] = if part.role == Role::Hull {
            [0.; 3]
        } else {
            socket
        };
        let cos = angle.cos();
        let sin = angle.sin();
        let pitch = match pass {
            VoxelPass::Mount(transform) => transform.pitch_rad(part_index),
            _ if part.role == Role::Barrel => mount.pitch(),
            _ => 0.0,
        };
        let mut lit_normals = None;
        let mut extent = (f32::INFINITY, f32::NEG_INFINITY);
        for (si, section) in part.sections.iter().enumerate() {
            let shadow = pass
                .shadow()
                .filter(|s| part.role == Role::Hull && s.section == si);
            if matches!(pass, VoxelPass::GroundProjection(_)) && shadow.is_none() {
                continue;
            }
            let mut mat = section_matrix(part, section, si, frame);
            if part.role == Role::Barrel && pitch != 0. {
                turret::raise(
                    &mut mat,
                    pitch,
                    transform.map_or(socket, |t| t.point(socket)),
                );
            }
            if !matches!(pass, VoxelPass::Mount(_)) {
                // Depth follows the projected section boxes, including empty
                // space inside the model. A detached shadow is the lower face
                // of its box.
                let (scale, top) = match pass {
                    VoxelPass::GroundProjection(shadow) => {
                        (UNIT_SCALE * shadow.scale(), section.min[2])
                    }
                    _ => (UNIT_SCALE, section.max[2]),
                };
                for x in [section.min[0], section.max[0]] {
                    for y in [section.min[1], section.max[1]] {
                        for z in [section.min[2], top] {
                            let [u, v, w] = mul_mat_point(&mat, x, y, z);
                            let point = [ox + u * cos + v * sin, oy + u * sin - v * cos, w];
                            let [x, y, z] = transform.map_or(point, |t| t.point(point));
                            let row = (HALF_H * (x + y) - HEIGHT * z) * scale;
                            extent.0 = extent.0.min(row);
                            extent.1 = extent.1.max(row);
                        }
                    }
                }
            }
            if let VoxelPass::Mount(transform) = pass {
                transform.apply(part_index, &mut mat);
            }
            if let Some(cast) = shadow {
                let ground = transform.map(|t| t.ground);
                cast.project(part, section, (cos, sin), ground, &mut shadows);
                if matches!(pass, VoxelPass::GroundProjection(_)) {
                    continue;
                }
            }
            let normals = normals_for(section.normals_mode)?;
            if pal.pages.is_some()
                && !matches!(lit_normals, Some((mode, _)) if mode == section.normals_mode)
            {
                let pages =
                    voxel_light::light_pages(normals, cos, sin, pitch, transform.map(|t| t.body));
                lit_normals = Some((section.normals_mode, pages));
            }
            let step = section_step(section);
            let cover = match transform {
                Some(t) => t.body.coverage(step, cos, sin),
                None => coverage_from_step(step, cos, sin),
            };
            for v in &section.voxels {
                if v.color == 0 {
                    continue;
                }
                let lx = section.min[0] + (v.x as f32 + 0.5) * step[0];
                let ly = section.min[1] + (v.y as f32 + 0.5) * step[1];
                let lz = section.min[2] + (v.z as f32 + 0.5) * step[2];
                let local = mul_mat_point(&mat, lx, ly, lz);
                // VXL local Y is left-handed relative to map XY. Convert
                // after section animation and before world yaw, for all passes.
                let rx = (ox + local[0] * cos + local[1] * sin) * UNIT_SCALE;
                let ry = (oy + local[0] * sin - local[1] * cos) * UNIT_SCALE;
                let point = [rx, ry, local[2] * UNIT_SCALE];
                let [rx, ry, rz] = match scaled {
                    Some(t) => t.point(point),
                    None => point,
                };
                let sx = HALF_W * (rx - ry);
                let sy = HALF_H * (rx + ry) - HEIGHT * rz;
                let depth = rx + ry + rz * 2.0;
                let (index, normal) = match (pal.pages, &lit_normals) {
                    (Some(vpl), Some((_, table))) => {
                        let index = vpl.lookup(table[usize::from(v.normal)], v.color);
                        (index, indexed_material(index))
                    }
                    _ => {
                        let ni = usize::from(v.normal).min((normals.len() / 3).checked_sub(1)?) * 3;
                        let [x, y, z] =
                            mul_mat_normal(&mat, normals[ni], normals[ni + 1], normals[ni + 2]);
                        let world = [x * cos + y * sin, x * sin - y * cos, z];
                        let [x, y, z] = transform.map_or(world, |t| t.body.apply(world));
                        (v.color, normal_code(x, y, z, light))
                    }
                };
                let rgba = pal.colors.rgba(index, None);
                if rgba[3] == 0 {
                    continue;
                }
                body[part.role as usize].push(Frag {
                    sx,
                    sy,
                    z: depth,
                    normal,
                    r: rgba[0],
                    g: rgba[1],
                    b: rgba[2],
                    a: rgba[3],
                    hx: cover.0,
                    hy: cover.1,
                });
                expand(
                    &mut min_sx,
                    &mut min_sy,
                    &mut max_sx,
                    &mut max_sy,
                    sx,
                    sy,
                    cover.0,
                    cover.1,
                );
            }
        }
        if extent.0 <= extent.1 {
            // Each independently cached part gets a four-row margin on
            // either side before composing hull, turret and barrel.
            let center = ((extent.0 + extent.1) * 0.5) as i32;
            let span = (extent.1 - extent.0) as i32 + 8;
            model_top = model_top.min(center - span / 2);
            model_bottom = model_bottom.max(Some(center + span - span / 2));
        }
    }

    if body.iter().all(Vec::is_empty) && shadows.is_empty() {
        return None;
    }
    for p in &shadows {
        expand(
            &mut min_sx,
            &mut min_sy,
            &mut max_sx,
            &mut max_sy,
            p.sx,
            p.sy,
            p.hx,
            p.hy,
        );
    }
    let origin_x = min_sx.floor() as i32 - PAD;
    let origin_y = min_sy.floor() as i32 - PAD;
    let width = ((max_sx.ceil() as i32 - origin_x + PAD + 1).max(1) as usize).clamp(1, MAX_CANVAS);
    let height = ((max_sy.ceil() as i32 - origin_y + PAD + 1).max(1) as usize).clamp(1, MAX_CANVAS);
    let mut raster = VoxelRaster::new((origin_x, origin_y), (width, height));
    raster.paint(&shadows);
    // Depth sorts the voxels of one model. The models cover each other whole:
    // the turret assembly covers the hull, and the barrel covers the turret
    // only while it points towards the viewer.
    let order = if turret::barrel_in_front(mount.yaw.unwrap_or(body_rad)) {
        [Role::Hull, Role::Turret, Role::Barrel]
    } else {
        [Role::Hull, Role::Barrel, Role::Turret]
    };
    for role in order {
        let points = &body[role as usize];
        if points.is_empty() {
            continue;
        }
        if role != Role::Hull {
            raster.depth.fill(f32::NEG_INFINITY);
        }
        raster.paint(points);
    }
    Some(voxel_layers::Plane {
        x: origin_x,
        y: origin_y,
        w: width,
        h: height,
        rgba: raster.rgba,
        material: raster.material,
        model_bottom,
        model_top,
    })
}

/// Pixels of one voxel model while its parts are painted. `depth` keeps the
/// nearest point of each pixel. `origin` is the top left pixel relative to the
/// pivot of the model.
struct VoxelRaster {
    origin: (i32, i32),
    size: (usize, usize),
    rgba: Vec<u8>,
    depth: Vec<f32>,
    material: Vec<u8>,
}

impl VoxelRaster {
    fn new(origin: (i32, i32), (width, height): (usize, usize)) -> Self {
        let pixels = width * height;
        Self {
            origin,
            size: (width, height),
            rgba: vec![0; pixels * 4],
            depth: vec![f32::NEG_INFINITY; pixels],
            material: vec![0; pixels],
        }
    }

    fn paint(&mut self, points: &[Frag]) {
        let (left, top) = self.origin;
        let (width, height) = self.size;
        let out = self.rgba.as_mut_slice();
        let zbuf = self.depth.as_mut_slice();
        let material = self.material.as_mut_slice();
        for p in points {
            let hx = p.hx;
            let hy = p.hy;
            let x0 = ((p.sx - hx).floor() as i32 - left).max(0) as usize;
            let x1 = ((p.sx + hx).ceil() as i32 - left)
                .min(width as i32 - 1)
                .max(0) as usize;
            let y0 = ((p.sy - hy).floor() as i32 - top).max(0) as usize;
            let y1 = ((p.sy + hy).ceil() as i32 - top)
                .min(height as i32 - 1)
                .max(0) as usize;
            if x1 < x0 || y1 < y0 {
                continue;
            }
            let inv_hx2 = 1.0 / (hx * hx);
            let inv_hy2 = 1.0 / (hy * hy);
            for y in y0..=y1 {
                let dy = y as f32 + top as f32 + 0.5 - p.sy;
                let dy_term = dy * dy * inv_hy2;
                for x in x0..=x1 {
                    let dx = x as f32 + left as f32 + 0.5 - p.sx;
                    if dx * dx * inv_hx2 + dy_term > 1.0 {
                        continue;
                    }
                    let idx = y * width + x;
                    if p.z < zbuf[idx] {
                        continue;
                    }
                    zbuf[idx] = p.z;
                    material[idx] = p.normal;
                    let di = idx * 4;
                    out[di] = p.r;
                    out[di + 1] = p.g;
                    out[di + 2] = p.b;
                    out[di + 3] = p.a;
                }
            }
        }
    }
}

fn section_step(section: &Section) -> [f32; 3] {
    let sx = section.size[0] as f32;
    let sy = section.size[1] as f32;
    let sz = section.size[2] as f32;
    [
        if sx > 0.0 {
            (section.max[0] - section.min[0]) / sx
        } else {
            0.0
        },
        if sy > 0.0 {
            (section.max[1] - section.min[1]) / sy
        } else {
            0.0
        },
        if sz > 0.0 {
            (section.max[2] - section.min[2]) / sz
        } else {
            0.0
        },
    ]
}

fn coverage_from_step(step: [f32; 3], cos: f32, sin: f32) -> (f32, f32) {
    let mut hx = 0.0f32;
    let mut hy = 0.0f32;
    {
        let rx = step[0] * cos * UNIT_SCALE;
        let ry = step[0] * sin * UNIT_SCALE;
        hx = hx.max((HALF_W * (rx - ry)).abs() * 0.5);
        hy = hy.max((HALF_H * (rx + ry)).abs() * 0.5);
    }
    {
        let rx = -step[1] * sin * UNIT_SCALE;
        let ry = step[1] * cos * UNIT_SCALE;
        hx = hx.max((HALF_W * (rx - ry)).abs() * 0.5);
        hy = hy.max((HALF_H * (rx + ry)).abs() * 0.5);
    }
    hy = hy.max((HEIGHT * step[2] * UNIT_SCALE).abs() * 0.5);
    (hx.clamp(0.51, COVER_CAP), hy.clamp(0.51, COVER_CAP))
}

fn section_matrix(part: &VxlPart, section: &Section, ordinal: usize, frame: usize) -> [f32; 12] {
    let base = section.transform;
    let Some(hva) = &part.hva else {
        return base;
    };
    let mut section_index = hva
        .names
        .iter()
        .position(|n| n.eq_ignore_ascii_case(&section.name));
    if section_index.is_none()
        && hva.names.len() == part.sections.len()
        && ordinal < hva.names.len()
    {
        section_index = Some(ordinal);
    }
    let Some(section_index) = section_index else {
        return base;
    };
    if hva.frames.is_empty() {
        return base;
    }
    let f = frame % hva.frames.len();
    let row = &hva.frames[f];
    if section_index >= row.len() {
        return base;
    }
    // HVA frame matrices already include section pose — scale translation only,
    // do not multiply again by the VXL section base transform.
    scale_hva_translation(row[section_index], section.scale)
}

fn scale_hva_translation(mut mat: [f32; 12], multiplier: f32) -> [f32; 12] {
    let s = if multiplier.is_finite() {
        multiplier
    } else {
        1.0
    };
    mat[3] *= s;
    mat[7] *= s;
    mat[11] *= s;
    mat
}

/// Matrix multiply kept for regression checks only (HVA path no longer composes here).
#[cfg(test)]
fn mul_mat(a: &[f32; 12], b: &[f32; 12]) -> [f32; 12] {
    let mut r = [0.0f32; 12];
    for row in 0..3 {
        let i = row * 4;
        r[i] = a[i] * b[0] + a[i + 1] * b[4] + a[i + 2] * b[8];
        r[i + 1] = a[i] * b[1] + a[i + 1] * b[5] + a[i + 2] * b[9];
        r[i + 2] = a[i] * b[2] + a[i + 1] * b[6] + a[i + 2] * b[10];
        r[i + 3] = a[i] * b[3] + a[i + 1] * b[7] + a[i + 2] * b[11] + a[i + 3];
    }
    r
}

fn mul_mat_point(m: &[f32; 12], x: f32, y: f32, z: f32) -> [f32; 3] {
    [
        m[0] * x + m[1] * y + m[2] * z + m[3],
        m[4] * x + m[5] * y + m[6] * z + m[7],
        m[8] * x + m[9] * y + m[10] * z + m[11],
    ]
}

fn mul_mat_normal(m: &[f32; 12], x: f32, y: f32, z: f32) -> [f32; 3] {
    [
        m[0] * x + m[1] * y + m[2] * z,
        m[4] * x + m[5] * y + m[6] * z,
        m[8] * x + m[9] * y + m[10] * z,
    ]
}

/// World (X, Y-up, Z) → Rust map (X, Z, Y), then normalize.
fn light_dir_map() -> [f32; 3] {
    let lx = LIGHT_WORLD[0];
    let ly = LIGHT_WORLD[2];
    let lz = LIGHT_WORLD[1];
    let len = (lx * lx + ly * ly + lz * lz).sqrt().max(1e-6);
    [lx / len, ly / len, lz / len]
}

fn normal_code(nx: f32, ny: f32, nz: f32, light: [f32; 3]) -> u8 {
    let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-6);
    let dot = (nx * light[0] + ny * light[1] + nz * light[2]) / len;
    1 + (dot.clamp(0.0, 1.0) * 252.0).round() as u8
}

fn normals_for(mode: u8) -> Option<&'static [f32]> {
    // Lazily decode into process-static tables via OnceLock alternatives without std sync cost:
    // precompute at first use with a simple match returning decoded slices stored statically.
    match mode {
        1 => Some(decoded_normals(1)),
        2 => Some(decoded_normals(2)),
        3 => Some(decoded_normals(3)),
        4 => Some(decoded_normals(4)),
        _ => None,
    }
}

fn decoded_normals(mode: u8) -> &'static [f32] {
    use std::sync::OnceLock;
    static N1: OnceLock<Vec<f32>> = OnceLock::new();
    static N2: OnceLock<Vec<f32>> = OnceLock::new();
    static N3: OnceLock<Vec<f32>> = OnceLock::new();
    static N4: OnceLock<Vec<f32>> = OnceLock::new();
    let pack = match mode {
        1 => NORMALS_M1,
        2 => NORMALS_M2,
        3 => NORMALS_M3,
        _ => NORMALS_M4,
    };
    let cell = match mode {
        1 => &N1,
        2 => &N2,
        3 => &N3,
        _ => &N4,
    };
    cell.get_or_init(|| pack.iter().map(|&v| v as f32 / 127.0).collect())
        .as_slice()
}

enum FrameKind {
    Shadow,
    Terrain,
    Unit,
    Animation,
}

fn indexed_material(index: u8) -> u8 {
    if (240..=254).contains(&index) {
        crate::canvas::EMISSIVE
    } else {
        0
    }
}

/// Union of the frame rectangles inside the sheet, as left, top, width and height.
fn covered_area(
    frames: [Option<&rera21_assets::shp::Frame>; 2],
    (w, h): (usize, usize),
) -> (i32, i32, usize, usize) {
    let (mut x0, mut y0, mut x1, mut y1) = (w as i32, h as i32, 0, 0);
    for fr in frames
        .into_iter()
        .flatten()
        .filter(|fr| fr.width != 0 && fr.height != 0)
    {
        x0 = x0.min(fr.x);
        y0 = y0.min(fr.y);
        x1 = x1.max(fr.x + fr.width as i32);
        y1 = y1.max(fr.y + fr.height as i32);
    }
    let (x0, y0, x1, y1) = (x0.max(0), y0.max(0), x1.min(w as i32), y1.min(h as i32));
    if x0 >= x1 || y0 >= y1 {
        return (0, 0, 1, 1);
    }
    (x0, y0, (x1 - x0) as usize, (y1 - y0) as usize)
}

fn blit_frame_indices(
    image: &mut Image,
    fr: &rera21_assets::shp::Frame,
    pal: &Palette,
    kind: FrameKind,
) {
    let (sheet_w, sheet_h) = (image.w, image.h);
    for row in 0..fr.height {
        let dy = fr.y + row as i32;
        if dy < 0 || dy as usize >= sheet_h {
            continue;
        }
        for col in 0..fr.width {
            let dx = fr.x + col as i32;
            if dx < 0 || dx as usize >= sheet_w {
                continue;
            }
            let idx = fr.pixels[row * fr.width + col];
            if idx == 0 {
                continue;
            }
            let di = (dy as usize * sheet_w + dx as usize) * 4;
            if matches!(kind, FrameKind::Shadow) {
                let out = &mut image.pixels;
                // Only write where empty or replace with shadow (under body pass).
                if out[di + 3] == 0 {
                    out[di] = 0;
                    out[di + 1] = 0;
                    out[di + 2] = 0;
                    out[di + 3] = SHADOW_A;
                }
            } else {
                image.pixels[di..di + 4].copy_from_slice(&pal.rgba(idx, None));
                if matches!(kind, FrameKind::Unit)
                    && indexed_material(idx) == crate::canvas::EMISSIVE
                {
                    image.mark_emissive(di / 4);
                }
            }
        }
    }
}

/// 8-way clockwise facing (0=north, 2=east) → 32-step VXL yaw (+rx at east).
fn facing_to_vxl32(facing8: u8) -> u8 {
    let f = (facing8 % FACINGS) as i32;
    (((f - 2) * 4).rem_euclid(VXL_FACINGS)) as u8
}

/// Body yaw from 8-way map facing (same discrete path as pre-turret VXL).
fn facing8_to_rad(facing8: u8) -> f32 {
    let facing32 = facing_to_vxl32(facing8);
    (facing32 as f32 / VXL_FACINGS as f32) * PI * 2.0
}

/// Turret and barrel share one heading when it is set.
fn part_yaw_rad(role: Role, body_rad: f32, turret_rad: Option<f32>) -> f32 {
    match role {
        Role::Hull => body_rad,
        Role::Turret | Role::Barrel => turret_rad.unwrap_or(body_rad),
    }
}

/// Absolute turret yaw → radians: `(-yaw32/32 - 90)` degrees.
fn yaw32_to_rad(yaw32: u16) -> f32 {
    let yaw = (yaw32 % YAW32_CIRCLE) as f32;
    let deg = -(yaw / 32.0) - 90.0;
    deg * (PI / 180.0)
}

/// Test-only owned-key helper; production reuses `write_sprite_cache_key` into a buffer.
/// Turret / chassis yaw included only when present (prior entry budget).
/// Unscripted keys match the historical shape (no `|b` / `|t`). Moving infantry Panic
/// (`kind` infantry + `panicked` + `frame > 0`) appends `|P` so it never hits Walk.
/// Active Deploy / Deployed / Undeploy append `|D` / `|S` / `|U` plus finite anim.
/// Idle1 / Idle2 append `|A` / `|B` plus finite anim (never unit id or still ticks).
#[cfg(test)]
fn sprite_cache_key(type_id: &str, pose: SpritePose) -> String {
    let mut buf = String::new();
    write_sprite_cache_key(&mut buf, type_id, pose, None, None);
    buf
}

#[cfg(test)]
fn sprite_cache_key_stance(
    type_id: &str,
    pose: SpritePose,
    stance_tag: Option<(u8, usize)>,
) -> String {
    let mut buf = String::new();
    write_sprite_cache_key(&mut buf, type_id, pose, stance_tag, None);
    buf
}

#[cfg(test)]
fn sprite_cache_key_idle(type_id: &str, pose: SpritePose, idle_tag: Option<(u8, usize)>) -> String {
    let mut buf = String::new();
    write_sprite_cache_key(&mut buf, type_id, pose, None, idle_tag);
    buf
}

/// Stance cache slot tags: Deploy / Deployed / Undeploy (finite anim only).
const STANCE_TAG_DEPLOY: u8 = 0;
const STANCE_TAG_DEPLOYED: u8 = 1;
const STANCE_TAG_UNDEPLOY: u8 = 2;
/// Idle fidget cache slots (finite anim only; distinct from brace tags).
const IDLE_TAG_1: u8 = 1;
const IDLE_TAG_2: u8 = 2;

/// Resolve infantry stance into a cache tag without putting `elapsed` in the key.
///
/// Hot path: units already in `types` (positive or negative) reuse `key_buf` for an
/// uppercase id lookup — no `normalize_id` String. Misses fall through to
/// [`Art::resolve_type`]. `key_buf` is then cleared by [`write_sprite_cache_key`].
fn infantry_stance_cache_tag(
    art: &mut Art,
    lib: &Library,
    type_id: &str,
    pose: SpritePose,
) -> Option<(u8, usize)> {
    if pose.kind != KIND_INFANTRY {
        return None;
    }
    let stance = pose.stance?;
    let (deploy, deployed, undeploy) = match infantry_brace_seqs_from_types(art, type_id) {
        TypesBraceHit::Hit(deploy, deployed, undeploy) => (deploy, deployed, undeploy),
        TypesBraceHit::Negative => return None,
        TypesBraceHit::Miss => {
            let type_art = art.resolve_type(lib, type_id, pose.kind)?;
            match &type_art.kind {
                TypeKind::Infantry {
                    deploy,
                    deployed,
                    undeploy,
                    ..
                } => (*deploy, *deployed, *undeploy),
                _ => return None,
            }
        }
    };
    stance_cache_parts(stance, deploy, deployed, undeploy)
}

/// Result of a no-alloc `types` lookup for Deploy / Deployed / Undeploy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TypesBraceHit {
    /// Positive infantry entry — deploy / deployed / undeploy.
    Hit(Seq, Seq, Seq),
    /// Negative cache or non-infantry entry — do not resolve again.
    Negative,
    /// Absent from `types` — caller may [`Art::resolve_type`].
    Miss,
}

/// Borrow brace sequences from `types` via `key_buf` (trim + ASCII uppercase, no alloc).
fn infantry_brace_seqs_from_types(art: &mut Art, type_id: &str) -> TypesBraceHit {
    art.key_buf.clear();
    art.key_buf.push_str(type_id.trim());
    art.key_buf.make_ascii_uppercase();
    match art.types.get(art.key_buf.as_str()) {
        Some(None) => TypesBraceHit::Negative,
        Some(Some(type_art)) => match &type_art.kind {
            TypeKind::Infantry {
                deploy,
                deployed,
                undeploy,
                ..
            } => TypesBraceHit::Hit(*deploy, *deployed, *undeploy),
            _ => TypesBraceHit::Negative,
        },
        None => TypesBraceHit::Miss,
    }
}

fn stance_cache_parts(
    stance: InfantryStance,
    deploy: Seq,
    deployed: Seq,
    undeploy: Seq,
) -> Option<(u8, usize)> {
    match stance_draw(stance, deploy, deployed, undeploy) {
        StanceDraw::Deploy(anim) => Some((STANCE_TAG_DEPLOY, anim)),
        StanceDraw::Deployed(anim) => Some((STANCE_TAG_DEPLOYED, anim)),
        StanceDraw::Undeploy(anim) => Some((STANCE_TAG_UNDEPLOY, anim)),
        StanceDraw::Ordinary => None,
    }
}

/// Write a normalized ordinary-sprite key into `buf` (clears first; no ID truncation).
/// `stance_tag` / `idle_tag` are `(slot, anim)` with anim already bounded to the sequence.
fn write_sprite_cache_key(
    buf: &mut String,
    type_id: &str,
    pose: SpritePose,
    stance_tag: Option<(u8, usize)>,
    idle_tag: Option<(u8, usize)>,
) {
    buf.clear();
    let id_start = buf.len();
    buf.push_str(type_id.trim());
    buf[id_start..].make_ascii_uppercase();
    append_mount_key(buf, pose.turret_model);
    let face = pose.facing % FACINGS;
    let frame = pose.frame;
    let panic_slot = stance_tag.is_none()
        && idle_tag.is_none()
        && pose.kind == KIND_INFANTRY
        && pose.panicked
        && frame > 0;
    let panic_tag = if panic_slot { "|P" } else { "" };
    let _ = write!(
        buf,
        "|{}|{}|{}|{}",
        pose.kind,
        pose.owner.sprite_key(),
        face,
        frame
    );
    if pose.incline != Incline::default() {
        let _ = write!(buf, "|s{}", pose.incline.key());
    }
    match (pose.chassis_yaw32, pose.turret_yaw32) {
        (Some(body), Some(tur)) => {
            let _ = write!(
                buf,
                "|b{}|t{}{}",
                body % YAW32_CIRCLE,
                tur % YAW32_CIRCLE,
                panic_tag
            );
        }
        (Some(body), None) => {
            let _ = write!(buf, "|b{}{}", body % YAW32_CIRCLE, panic_tag);
        }
        (None, Some(tur)) => {
            let _ = write!(buf, "|t{}{}", tur % YAW32_CIRCLE, panic_tag);
        }
        (None, None) => {
            buf.push_str(panic_tag);
        }
    }
    if let Some((slot, anim)) = stance_tag {
        match slot {
            STANCE_TAG_DEPLOY => {
                let _ = write!(buf, "|D{}", anim);
            }
            STANCE_TAG_DEPLOYED => {
                let _ = write!(buf, "|S{}", anim);
            }
            STANCE_TAG_UNDEPLOY => {
                let _ = write!(buf, "|U{}", anim);
            }
            _ => {}
        }
    } else if let Some((slot, anim)) = idle_tag {
        match slot {
            IDLE_TAG_1 => {
                let _ = write!(buf, "|A{}", anim);
            }
            IDLE_TAG_2 => {
                let _ = write!(buf, "|B{}", anim);
            }
            _ => {}
        }
    }
}

/// Active brace sequence draw (or ordinary Ready/Walk/Panic).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StanceDraw {
    Ordinary,
    Deploy(usize),
    Deployed(usize),
    Undeploy(usize),
}

/// Deploy / Undeploy: one SHP frame per sim tick (`defaultRate` 15 @ 15 ticks/s).
/// Deployed loop: two ticks per frame (`defaultRate / 2`). Missing transition → target pose.
fn stance_draw(stance: InfantryStance, deploy: Seq, deployed: Seq, undeploy: Seq) -> StanceDraw {
    let elapsed = stance.elapsed as usize;
    if stance.deployed {
        if deploy.frames > 0 && elapsed < deploy.frames {
            return StanceDraw::Deploy(elapsed);
        }
        if deployed.frames > 0 {
            let after = if deploy.frames > 0 {
                elapsed.saturating_sub(deploy.frames)
            } else {
                elapsed
            };
            return StanceDraw::Deployed((after / 2) % deployed.frames);
        }
        // No Deployed sheet → ordinary Ready static (shared fast-path key).
        return StanceDraw::Ordinary;
    }
    if undeploy.frames > 0 && elapsed < undeploy.frames {
        return StanceDraw::Undeploy(elapsed);
    }
    StanceDraw::Ordinary
}

/// Infantry still / move / brace / idle sequence pick (ground Ready / Walk / Panic / Deploy* / Idle*).
///
/// Priority: brace Deploy/Deployed/Undeploy; then move Panic/Walk; then standing Idle1/2;
/// else Ready. Missing idle art stays Ready. Facing remap stays inside [`sequence_frame`]
/// once (no second reverse). Returns `(seq, anim, used_panic, only_facing_shp)`.
fn pick_infantry_draw(
    seqs: InfantrySeqs,
    frame: u32,
    panicked: bool,
    stance: Option<InfantryStance>,
    idle: Option<(u32, u32)>,
    idle_period: u32,
) -> (Seq, usize, bool, Option<u8>) {
    if let Some(st) = stance {
        match stance_draw(st, seqs.deploy, seqs.deployed, seqs.undeploy) {
            StanceDraw::Deploy(anim) => return (seqs.deploy, anim, false, None),
            StanceDraw::Deployed(anim) => return (seqs.deployed, anim, false, None),
            StanceDraw::Undeploy(anim) => return (seqs.undeploy, anim, false, None),
            StanceDraw::Ordinary => {
                // Still marked deployed but no Deployed sheet → real static Ready.
                if st.deployed {
                    return (seqs.ready, 0, false, None);
                }
            }
        }
    }
    if frame > 0 {
        let (seq, anim, used) =
            pick_infantry_seq(seqs.ready, seqs.walk, seqs.panic, frame, panicked);
        return (seq, anim, used, None);
    }
    if let Some((unit_id, still)) = idle
        && let Some((_, seq, anim, face)) = pick_idle_fidget(seqs, unit_id, still, idle_period)
    {
        return (seq, anim, false, face);
    }
    (seqs.ready, 0, false, None)
}

// Per-action intervals are measured in completed simulation steps. The
// number of images and directional stride are properties of the sprite.
const WALK_TICKS: u32 = 3;
const PANIC_TICKS: u32 = 4;

fn movement_frame(tick: u32, interval: u32, frames: usize) -> u32 {
    if tick == 0 || frames == 0 {
        return 0;
    }
    1 + (((tick - 1) / interval) as usize % frames) as u32
}

/// Infantry still / move sequence pick (ground Ready / Walk / Panic).
///
/// Order matches move-branch of findSequence for non-prone ground: still → Ready;
/// moving + panicked with authored Panic → Panic; else Walk; else Ready.
/// Facing remap stays inside [`sequence_frame`] once (no second reverse).
/// Returns `(seq, anim, used_panic)`.
fn pick_infantry_seq(
    ready: Seq,
    walk: Seq,
    panic: Seq,
    frame: u32,
    panicked: bool,
) -> (Seq, usize, bool) {
    if frame == 0 {
        return (ready, 0, false);
    }
    if panicked && panic.frames > 0 {
        let anim = (frame as usize - 1) % panic.frames;
        return (panic, anim, true);
    }
    if walk.frames > 0 {
        let anim = (frame as usize - 1) % walk.frames;
        return (walk, anim, false);
    }
    (ready, 0, false)
}

/// Standing Idle1/Idle2 after the idle-action cooldown; missing slots → `None` (Ready).
///
/// Period uses unit id as a stable substitute for the per-reset random in
/// `IdleActionFrequency * (1 − rand/2)`. Half of cycles skip the anim (turn-only branch).
/// Frame pace is [`IDLE_TICKS_PER_FRAME`]. TODO(compat): per-cycle random cooldown and
/// live facing turns are not modelled from still ticks alone.
/// Returns `(cache_slot, seq, anim, only_facing_shp)`.
fn pick_idle_fidget(
    seqs: InfantrySeqs,
    unit_id: u32,
    still: u32,
    period_full: u32,
) -> Option<(u8, Seq, usize, Option<u8>)> {
    let (n, slots) = idle_available(seqs);
    if n == 0 {
        return None;
    }
    let cooldown = idle_cooldown_ticks(unit_id, period_full);
    if cooldown == 0 || still < cooldown {
        return None;
    }
    let cycle = still / cooldown;
    let into = still % cooldown;
    if !idle_cycle_plays(unit_id, cycle) {
        return None;
    }
    let i = (unit_id.wrapping_add(cycle / 2) as usize) % n;
    let (tag, seq, face) = slots[i];
    let duration = (seq.frames as u32).saturating_mul(IDLE_TICKS_PER_FRAME);
    if into >= duration || seq.frames == 0 {
        return None;
    }
    let anim = (into / IDLE_TICKS_PER_FRAME) as usize % seq.frames;
    Some((tag, seq, anim, face))
}

fn idle_available(seqs: InfantrySeqs) -> (usize, [(u8, Seq, Option<u8>); 2]) {
    let mut slots = [(0u8, empty_seq(), None), (0u8, empty_seq(), None)];
    let mut n = 0usize;
    if seqs.idle1.frames > 0 {
        slots[n] = (IDLE_TAG_1, seqs.idle1, seqs.idle1_facing);
        n += 1;
    }
    if seqs.idle2.frames > 0 {
        slots[n] = (IDLE_TAG_2, seqs.idle2, seqs.idle2_facing);
        n += 1;
    }
    (n, slots)
}

fn idle_cycle_plays(unit_id: u32, cycle: u32) -> bool {
    unit_id
        .wrapping_mul(2654435761)
        .wrapping_add(cycle.wrapping_mul(1597334677))
        .is_multiple_of(2)
}

fn idle_cooldown_ticks(unit_id: u32, period_full: u32) -> u32 {
    let full = period_full.max(1);
    // random ∈ [0,1) via unit_id → reduce up to half the period.
    let reduce = full.saturating_mul(unit_id % 1000) / 2000;
    full.saturating_sub(reduce).max(1)
}

/// Minutes×900 ticks at random=0 from `[AudioVisual] IdleActionFrequency`.
fn idle_action_period_ticks(rules: &Ini) -> u32 {
    let raw = rules
        .get("AudioVisual", "IdleActionFrequency")
        .or_else(|| rules.get("AudioVisual", "idleActionFrequency"))
        .unwrap_or("0.15");
    let milli = parse_positive_thousandths(raw).unwrap_or(IDLE_ACTION_FREQ_MILLI_DEFAULT);
    // milli/1000 minutes × 60 s × ticks/s
    (milli.saturating_mul(60).saturating_mul(TICKS_PER_SECOND) / 1000).max(1)
}

fn parse_positive_thousandths(raw: &str) -> Option<u32> {
    let s = raw.trim();
    if s.is_empty() || s.starts_with('-') {
        return None;
    }
    if let Some(dot) = s.find('.') {
        let whole = if dot == 0 {
            0u32
        } else {
            s[..dot].parse().ok()?
        };
        let frac = &s[dot + 1..];
        let mut millis = 0u32;
        for (i, c) in frac.chars().take(3).enumerate() {
            let d = c.to_digit(10)?;
            millis = millis.saturating_add(d * 10u32.pow((2 - i) as u32));
        }
        Some(whole.saturating_mul(1000).saturating_add(millis))
    } else {
        let whole: u32 = s.parse().ok()?;
        Some(whole.saturating_mul(1000))
    }
}

/// Sequence field 4 direction letter → SHP facing index (N/E/S/W).
fn only_facing_from_token(token: &str) -> Option<u8> {
    match token.trim().as_bytes() {
        b"E" | b"e" => Some(5),
        b"S" | b"s" => Some(3),
        b"W" | b"w" => Some(1),
        b"N" | b"n" => Some(7),
        _ => None,
    }
}

/// Inverse of [`infantry_shp_facing`] for Idle onlyFacing locks.
fn shp_facing_to_map(shp: u8) -> u8 {
    (7u8.wrapping_sub(shp % FACINGS)) % FACINGS
}

/// Resolve standing Idle1/2 into `(slot, anim, only_facing)` without putting still ticks in the key.
fn infantry_idle_cache_tag(
    art: &mut Art,
    lib: &Library,
    type_id: &str,
    pose: SpritePose,
) -> Option<(u8, usize, Option<u8>)> {
    if pose.kind != KIND_INFANTRY || pose.frame > 0 {
        return None;
    }
    let (unit_id, still) = pose.idle?;
    let seqs = infantry_idle_sequences(art, lib, type_id)?;
    let (tag, _seq, anim, face) = pick_idle_fidget(seqs, unit_id, still, art.idle_action_ticks)?;
    Some((tag, anim, face))
}

const SENTRY_STAGE_TICKS: u32 = 4;

fn sentry_frame(seqs: InfantrySeqs, slot: u8, age: u32, facing: u8) -> Option<usize> {
    let (seq, lock) = match slot {
        IDLE_TAG_1 => (seqs.idle1, seqs.idle1_facing),
        IDLE_TAG_2 => (seqs.idle2, seqs.idle2_facing),
        _ => return None,
    };
    let stage = (age / SENTRY_STAGE_TICKS) as usize;
    if stage >= seq.frames {
        return None;
    }
    let facing = lock.map(shp_facing_to_map).unwrap_or(facing);
    Some(sequence_frame(
        seq.start,
        seq.frames,
        seq.facing_mult,
        facing,
        stage,
        0,
    ))
}

fn infantry_idle_sequences(art: &mut Art, lib: &Library, type_id: &str) -> Option<InfantrySeqs> {
    let (idle1, idle2, face1, face2) = match infantry_idle_seqs_from_types(art, type_id) {
        TypesIdleHit::Hit(a, b, f1, f2) => (a, b, f1, f2),
        TypesIdleHit::Negative => return None,
        TypesIdleHit::Miss => {
            let type_art = art.resolve_type(lib, type_id, KIND_INFANTRY)?;
            match &type_art.kind {
                TypeKind::Infantry {
                    idle1,
                    idle2,
                    idle1_facing,
                    idle2_facing,
                    ..
                } => (*idle1, *idle2, *idle1_facing, *idle2_facing),
                _ => return None,
            }
        }
    };
    Some(InfantrySeqs {
        ready: empty_seq(),
        walk: empty_seq(),
        panic: empty_seq(),
        deploy: empty_seq(),
        deployed: empty_seq(),
        undeploy: empty_seq(),
        idle1,
        idle2,
        idle1_facing: face1,
        idle2_facing: face2,
    })
}

/// Result of a no-alloc `types` lookup for Idle1 / Idle2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TypesIdleHit {
    Hit(Seq, Seq, Option<u8>, Option<u8>),
    Negative,
    Miss,
}

fn infantry_idle_seqs_from_types(art: &mut Art, type_id: &str) -> TypesIdleHit {
    art.key_buf.clear();
    art.key_buf.push_str(type_id.trim());
    art.key_buf.make_ascii_uppercase();
    match art.types.get(art.key_buf.as_str()) {
        Some(None) => TypesIdleHit::Negative,
        Some(Some(type_art)) => match &type_art.kind {
            TypeKind::Infantry {
                idle1,
                idle2,
                idle1_facing,
                idle2_facing,
                ..
            } => TypesIdleHit::Hit(*idle1, *idle2, *idle1_facing, *idle2_facing),
            _ => TypesIdleHit::Negative,
        },
        None => TypesIdleHit::Miss,
    }
}

/// Map facing 0 = north (−Y), clockwise → infantry SHP facing index.
const INFANTRY_SHP_FACING: [u8; 8] = [7, 6, 5, 4, 3, 2, 1, 0];
/// Vehicle SHP facing is independent of infantry: map 0–7 → [1,2,3,4,5,6,7,0].
const VEHICLE_SHP_FACING: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 0];

fn infantry_shp_facing(map_facing: u8) -> usize {
    INFANTRY_SHP_FACING[(map_facing % FACINGS) as usize] as usize
}

/// Vehicle SHP direction index. 8-way uses `VEHICLE_SHP_FACING`; 32-way multiplies by 4.
fn vehicle_shp_facing(map_facing: u8, facings: usize) -> usize {
    let facings = facings.max(1);
    let dir8 = VEHICLE_SHP_FACING[(map_facing % FACINGS) as usize] as usize;
    if facings > 8 {
        (dir8.saturating_mul(4)) % facings
    } else {
        dir8 % facings
    }
}

/// Infantry SHP body frame: `start + dir * facing_mult + anim`.
/// `facing_mult == 0` ignores direction. When `body_count > 0`, clamp into range.
fn sequence_frame(
    start: usize,
    frames: usize,
    facing_mult: usize,
    map_facing: u8,
    anim: usize,
    body_count: usize,
) -> usize {
    let fr = if frames > 0 { anim % frames } else { 0 };
    let raw = if facing_mult == 0 {
        start.saturating_add(fr)
    } else {
        let dir = infantry_shp_facing(map_facing);
        start
            .saturating_add(dir.saturating_mul(facing_mult))
            .saturating_add(fr)
    };
    if body_count > 0 {
        raw.min(body_count - 1)
    } else {
        raw
    }
}

/// Ownership tint for SHP infantry/buildings and VXL vehicles.
/// Skirmish seat table wins when the side slot is filled; otherwise campaign defaults.
/// Side 3 uses rules `[Colors] LightGrey` (`neutral`), never purple/red.
fn team_rgb(
    side: u8,
    player_color: u8,
    seat_colors: &[Option<u8>; rera21_profiles::seats::SIDE_SLOTS],
    neutral: [u8; 3],
) -> [u8; 3] {
    if let Some(idx) = seat_colors.get(side as usize).copied().flatten() {
        return house_ramp::seat_rgb(idx);
    }
    match side {
        0 => PLAYER_COLORS[(player_color as usize) % PLAYER_COLORS.len()],
        1 => [252, 0, 0],
        3 => neutral,
        _ => [164, 68, 212],
    }
}

fn theater_info(theater: &str) -> TheaterInfo {
    match theater.trim().to_ascii_lowercase().as_str() {
        "snow" => TheaterInfo {
            ext: ".sno".into(),
            new_theater: 'a',
            unit_pal: "unitsno.pal".into(),
        },
        "urban" => TheaterInfo {
            ext: ".urb".into(),
            new_theater: 'u',
            unit_pal: "uniturb.pal".into(),
        },
        "newurban" => TheaterInfo {
            ext: ".ubn".into(),
            new_theater: 'n',
            unit_pal: "unitubn.pal".into(),
        },
        "desert" => TheaterInfo {
            ext: ".des".into(),
            new_theater: 'd',
            unit_pal: "unitdes.pal".into(),
        },
        "lunar" => TheaterInfo {
            ext: ".lun".into(),
            new_theater: 'l',
            unit_pal: "unitlun.pal".into(),
        },
        _ => TheaterInfo {
            ext: ".tem".into(),
            new_theater: 't',
            unit_pal: "unittem.pal".into(),
        },
    }
}

fn load_ini_chain(lib: &Library, names: &[&str]) -> Ini {
    // First existing SHP/VXL candidate wins (no cross-file merge).
    for name in names {
        if !lib.has(name) {
            continue;
        }
        if let Ok(bytes) = lib.read(name)
            && let Ok(ini) = Ini::parse(&bytes)
        {
            return ini;
        }
    }
    Ini::default()
}

/// A building palette is a file prefix followed by the map theater suffix.
pub(crate) fn building_palette_file(prefix: &str, ext: &str) -> String {
    format!(
        "{}{}.pal",
        prefix.trim().to_ascii_lowercase(),
        ext.trim_start_matches('.')
    )
}

fn load_unit_palette(lib: &Library, theater: &TheaterInfo) -> Option<Palette> {
    // Theater unit*.pal first; fall back to unittem.pal.
    let candidates = if theater.unit_pal == "unittem.pal" {
        vec![theater.unit_pal.as_str()]
    } else {
        vec![theater.unit_pal.as_str(), "unittem.pal"]
    };
    for name in candidates {
        if !lib.has(name) {
            continue;
        }
        if let Ok(bytes) = lib.read(name)
            && let Ok(pal) = Palette::parse(&bytes)
        {
            return Some(pal);
        }
    }
    None
}

fn resolve_rules_image(rules: &Ini, type_id: &str) -> String {
    let image = rules
        .get(type_id, "Image")
        .or_else(|| rules.get(type_id, "image"))
        .unwrap_or(type_id)
        .trim();
    // Image= redirect yields the art/rules stem (E1→GI, MTNK→GTNK, MCV→faction MCV).
    if image.is_empty() || eq_ignore(image, "none") || eq_ignore(image, "null") {
        type_id.to_string()
    } else {
        image.to_string()
    }
}

/// `(Foundation w, h, art Height)` via rules Image → art section.
fn resolve_building_shape(rules: &Ini, art: &Ini, type_id: &str) -> (i32, i32, i32) {
    let rules_name = resolve_rules_image(rules, type_id);
    let art_name = resolve_art_section(art, &rules_name, type_id);
    let foundation = art
        .get(&art_name, "Foundation")
        .or_else(|| art.get(&art_name, "foundation"))
        .or_else(|| art.get(type_id, "Foundation"))
        .or_else(|| art.get(&rules_name, "Foundation"))
        .or_else(|| rules.get(type_id, "Foundation"))
        .or_else(|| rules.get(&rules_name, "Foundation"));
    let (w, h) = parse_building_foundation(foundation).unwrap_or((1, 1));
    let height_raw = rules
        .get(type_id, "Height")
        .or_else(|| art.get(&art_name, "Height"))
        .or_else(|| art.get(&art_name, "height"));
    let height = if height_raw.is_none() && foundation.is_none() && art.section(&art_name).is_none()
    {
        0
    } else {
        parse_building_height(height_raw)
    };
    (w, h, height)
}

fn parse_building_foundation(text: Option<&str>) -> Option<(i32, i32)> {
    rera21_match::rules::parse_foundation_size(text?)
}

/// Building art starts with a two-level roof. An explicit zero describes a flat object.
pub(crate) fn parse_building_height(text: Option<&str>) -> i32 {
    text.and_then(|raw| raw.trim().parse::<i32>().ok())
        .unwrap_or(2)
        .clamp(0, HEIGHT_MAX)
}

/// Mobile sheets share a centre anchor; buildings use the first tile vertex.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ShpAnchor {
    Infantry,
    Vehicle,
    Building,
}

/// Top-left offset from footpoint for a SHP sheet. Uses canvas size only.
fn shp_sprite_offset(anchor: ShpAnchor, sheet_w: usize, sheet_h: usize) -> (i32, i32) {
    match anchor {
        ShpAnchor::Infantry | ShpAnchor::Vehicle => {
            (-((sheet_w as i32) / 2), -((sheet_h as i32) / 2))
        }
        ShpAnchor::Building => building_sprite_offset(sheet_w, sheet_h),
    }
}

/// Top-left offset so the SHP sheet is centered on the first-cell top vertex.
pub(super) fn building_sprite_offset(sheet_w: usize, sheet_h: usize) -> (i32, i32) {
    (
        -((sheet_w as i32) / 2),
        -((sheet_h as i32) / 2) - BUILDING_TOP_DY,
    )
}

fn resolve_art_section(art: &Ini, rules_name: &str, type_id: &str) -> String {
    let mut candidates = Vec::new();
    let mut push = |n: &str| {
        let n = n.trim();
        if n.is_empty() || eq_ignore(n, "none") || eq_ignore(n, "null") {
            return;
        }
        if !candidates
            .iter()
            .any(|c: &String| c.eq_ignore_ascii_case(n))
        {
            candidates.push(n.to_string());
        }
    };
    push(rules_name);
    push(type_id);
    let mut chosen = rules_name.to_string();
    if chosen.is_empty() {
        chosen = type_id.to_string();
    }
    for name in &candidates {
        if art.section(name).is_some() {
            chosen = name.clone();
            break;
        }
    }
    // The rules image names both the voxel kit and its metadata. An art
    // Image entry redirects sprites only, even when it names another VXL.
    if flag_yes(art.get(&chosen, "Voxel")) {
        return chosen;
    }
    if let Some(image) = art
        .get(&chosen, "Image")
        .or_else(|| art.get(&chosen, "image"))
    {
        let image = image
            .trim()
            .trim_end_matches(".shp")
            .trim_end_matches(".SHP")
            .trim_end_matches(".vxl")
            .trim_end_matches(".VXL");
        if !image.is_empty()
            && !eq_ignore(image, "none")
            && !eq_ignore(image, "null")
            && art.section(image).is_some()
        {
            return image.to_string();
        }
    }
    chosen
}

fn resolve_image_stem(
    art: &Ini,
    rules: &Ini,
    art_name: &str,
    type_id: &str,
    theater: &TheaterInfo,
) -> String {
    if flag_yes(art.get(art_name, "Voxel")) {
        return art_name.to_owned();
    }
    let raw = art
        .get(art_name, "Image")
        .or_else(|| art.get(art_name, "image"))
        .or_else(|| rules.get(type_id, "Image"))
        .or_else(|| rules.get(type_id, "image"))
        .or_else(|| rules.get(art_name, "Image"))
        .unwrap_or(art_name);
    let stem = raw
        .trim()
        .trim_end_matches(".shp")
        .trim_end_matches(".SHP")
        .trim_end_matches(".vxl")
        .trim_end_matches(".VXL")
        .trim();
    let stem = if stem.is_empty() { type_id } else { stem };
    // The alternate sheet uses the base sequence and the theater unit palette.
    // Resolve the sprite name only after applying both Image redirects.
    if theater.new_theater == 'a'
        && flag_yes(rules.get(type_id, "AlternateArcticArt"))
        && !eq_ignore(stem, "none")
        && !eq_ignore(stem, "null")
    {
        format!("{stem}A")
    } else {
        stem.to_owned()
    }
}

fn classify_kind(
    rules: &Ini,
    art: &Ini,
    raw: &str,
    rules_name: &str,
    art_name: &str,
    kind_hint: u8,
) -> u8 {
    if flag_yes(art.get(art_name, "Voxel")) || flag_yes(art.get(art_name, "voxel")) {
        return KIND_VEHICLE;
    }
    if in_type_list(rules, "BuildingTypes", raw) || in_type_list(rules, "BuildingTypes", rules_name)
    {
        return KIND_BUILDING;
    }
    if in_type_list(rules, "InfantryTypes", raw) || in_type_list(rules, "InfantryTypes", rules_name)
    {
        return KIND_INFANTRY;
    }
    if in_type_list(rules, "VehicleTypes", raw)
        || in_type_list(rules, "VehicleTypes", rules_name)
        || in_type_list(rules, "AircraftTypes", raw)
        || in_type_list(rules, "AircraftTypes", rules_name)
    {
        return KIND_VEHICLE;
    }
    if art.get(art_name, "Sequence").is_some() || art.get(art_name, "sequence").is_some() {
        return KIND_INFANTRY;
    }
    if art.get(art_name, "Foundation").is_some()
        || art.get(art_name, "BibShape").is_some()
        || art.get(art_name, "ActiveAnim").is_some()
    {
        return KIND_BUILDING;
    }
    match kind_hint {
        KIND_INFANTRY => KIND_INFANTRY,
        KIND_VEHICLE => KIND_VEHICLE,
        KIND_BUILDING => KIND_BUILDING,
        _ => KIND_BUILDING,
    }
}

fn in_type_list(ini: &Ini, section: &str, name: &str) -> bool {
    let want = name.trim().to_ascii_lowercase();
    if want.is_empty() {
        return false;
    }
    let Some(entries) = ini.section(section) else {
        return false;
    };
    entries
        .iter()
        .any(|(_, v)| v.trim().eq_ignore_ascii_case(&want))
}

#[derive(Clone, Copy, Debug)]
struct InfantrySeqs {
    ready: Seq,
    walk: Seq,
    panic: Seq,
    deploy: Seq,
    deployed: Seq,
    undeploy: Seq,
    idle1: Seq,
    idle2: Seq,
    idle1_facing: Option<u8>,
    idle2_facing: Option<u8>,
}

fn empty_seq() -> Seq {
    Seq {
        start: 0,
        frames: 0,
        facing_mult: 0,
    }
}

fn infantry_sequence(art: &Ini, art_name: &str, body_count: usize) -> InfantrySeqs {
    let mut ready = Seq {
        start: 0,
        frames: 1,
        facing_mult: 1,
    };
    let mut walk = Seq {
        start: 0,
        frames: 1,
        facing_mult: 1,
    };
    // Missing Panic / Deploy* / Idle* stay empty (frames=0) — never forge from Walk/Ready.
    let mut panic = empty_seq();
    let mut deploy = empty_seq();
    let mut deployed = empty_seq();
    let mut undeploy = empty_seq();
    let mut idle1 = empty_seq();
    let mut idle2 = empty_seq();
    let mut idle1_facing = None;
    let mut idle2_facing = None;
    if let Some(seq_name) = art
        .get(art_name, "Sequence")
        .or_else(|| art.get(art_name, "sequence"))
    {
        let seq_name = seq_name.trim();
        if art.section(seq_name).is_some() {
            ready = parse_seq(
                art.get(seq_name, "Ready")
                    .or_else(|| art.get(seq_name, "Guard"))
                    .unwrap_or("0,1,1"),
            );
            walk = parse_seq(
                art.get(seq_name, "Walk")
                    .or_else(|| art.get(seq_name, "Ready"))
                    .unwrap_or("0,1,1"),
            );
            if let Some(raw) = art.get(seq_name, "Panic") {
                panic = parse_seq(raw);
            }
            if let Some(raw) = art.get(seq_name, "Deploy") {
                deploy = parse_seq(raw);
            }
            if let Some(raw) = art.get(seq_name, "Deployed") {
                deployed = parse_seq(raw);
            }
            if let Some(raw) = art.get(seq_name, "Undeploy") {
                undeploy = parse_seq(raw);
            }
            if let Some(raw) = art.get(seq_name, "Idle1") {
                let (seq, face) = parse_seq_facing(raw);
                idle1 = seq;
                idle1_facing = face;
            }
            if let Some(raw) = art.get(seq_name, "Idle2") {
                let (seq, face) = parse_seq_facing(raw);
                idle2 = seq;
                idle2_facing = face;
            }
        }
    }
    InfantrySeqs {
        ready: clamp_seq(ready, body_count),
        walk: clamp_seq(walk, body_count),
        panic: clamp_seq(panic, body_count),
        deploy: clamp_seq(deploy, body_count),
        deployed: clamp_seq(deployed, body_count),
        undeploy: clamp_seq(undeploy, body_count),
        idle1: clamp_seq(idle1, body_count),
        idle2: clamp_seq(idle2, body_count),
        idle1_facing,
        idle2_facing,
    }
}

fn parse_seq(raw: &str) -> Seq {
    parse_seq_facing(raw).0
}

fn parse_seq_facing(raw: &str) -> (Seq, Option<u8>) {
    let parts: Vec<&str> = raw.split(',').map(|p| p.trim()).collect();
    let start = parts
        .first()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(0)
        .max(0) as usize;
    let frames = parts
        .get(1)
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(0)
        .max(0) as usize;
    let facing_mult = parts
        .get(2)
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(0)
        .max(0) as usize;
    let only_facing = parts.get(3).copied().and_then(only_facing_from_token);
    (
        Seq {
            start,
            frames,
            facing_mult,
        },
        only_facing,
    )
}

fn clamp_seq(seq: Seq, body_count: usize) -> Seq {
    if body_count == 0 {
        return Seq {
            start: 0,
            frames: 0,
            facing_mult: 0,
        };
    }
    let start = seq.start.min(body_count.saturating_sub(1));
    let mut frames = seq.frames;
    let facing_mult = seq.facing_mult;
    if facing_mult > 0 {
        if frames > 0 {
            let max_dir = (FACINGS as usize) - 1;
            let dir_span = facing_mult.saturating_mul(max_dir);
            let room = body_count.saturating_sub(start).saturating_sub(dir_span);
            if room == 0 {
                frames = 0;
            } else if frames > room {
                frames = room;
            }
        }
    } else if start.saturating_add(frames) > body_count {
        frames = body_count.saturating_sub(start);
    }
    Seq {
        start,
        frames,
        facing_mult,
    }
}

fn resolve_shp(
    lib: &Library,
    image: &str,
    use_theater: bool,
    theater: &TheaterInfo,
) -> Option<String> {
    let stem = image.trim();
    if stem.is_empty() {
        return None;
    }
    let ext = if use_theater {
        theater.ext.as_str()
    } else {
        ".shp"
    };
    let mut file = format!("{}{}", stem.to_ascii_lowercase(), ext);
    file = apply_new_theater_if_needed(lib, stem, &file, theater);
    if lib.has(&file) {
        return Some(file);
    }
    if use_theater {
        let plain = format!("{}.shp", stem.to_ascii_lowercase());
        let swapped = apply_new_theater_if_needed(lib, stem, &plain, theater);
        if lib.has(&swapped) {
            return Some(swapped);
        }
        if lib.has(&plain) {
            return Some(plain);
        }
    }
    None
}

fn apply_new_theater_if_needed(
    lib: &Library,
    image_name: &str,
    filename: &str,
    theater: &TheaterInfo,
) -> String {
    let raw = image_name.as_bytes();
    if raw.len() < 2 {
        return filename.to_string();
    }
    let c0 = (raw[0] as char).to_ascii_uppercase();
    let c1 = (raw[1] as char).to_ascii_uppercase();
    if !"GNCY".contains(c0) || !"ATUDLN".contains(c1) {
        return filename.to_string();
    }
    apply_new_theater(lib, filename, theater)
}

fn apply_new_theater(lib: &Library, filename: &str, theater: &TheaterInfo) -> String {
    let lower = filename.to_ascii_lowercase();
    if lower.len() < 2 {
        return lower;
    }
    let head = &lower[..1];
    let rest = &lower[2..];
    let preferred = format!("{}{}{}", head, theater.new_theater, rest);
    if lib.has(&preferred) {
        return preferred;
    }
    let generic = format!("{head}g{rest}");
    if lib.has(&generic) {
        return generic;
    }
    lower
}

fn kind_hint_for_priority(id: &str) -> u8 {
    let u = id.to_ascii_uppercase();
    if u.contains("CNST") {
        KIND_BUILDING
    } else if u == "E1" || u == "GI" {
        KIND_INFANTRY
    } else {
        KIND_VEHICLE
    }
}

fn normalize_id(id: &str) -> String {
    id.trim().to_ascii_uppercase()
}

/// Regular snapshot identifiers are already in cache spelling. Own a key
/// only for alternate spelling, a mounted variant, or a cold insertion.
fn type_cache_key(id: &str) -> Cow<'_, str> {
    let id = id.trim();
    if id.bytes().any(|b| b.is_ascii_lowercase()) {
        Cow::Owned(id.to_ascii_uppercase())
    } else {
        Cow::Borrowed(id)
    }
}

fn is_synthetic(id: &str) -> bool {
    let id = id.trim();
    id.is_empty()
        || id.eq_ignore_ascii_case("BASE")
        || id.eq_ignore_ascii_case("TANK")
        || id.eq_ignore_ascii_case("INFANTRY")
}

/// Normalize an authored delay in whole game steps. Short
/// intervals use whole-tick speed presets. Faster local fast-forward modes
/// keep the fastest preset and advance along with the simulation.
pub(crate) fn normalized_delay(delay: u32, speed: u32) -> u32 {
    let level = speed.min(6) as usize;
    match delay {
        0 => 1,
        1 => [1, 1, 1, 1, 1, 2, 2][level],
        2 => [1, 2, 2, 2, 3, 3, 3][level],
        3 => [2, 2, 3, 3, 4, 4, 5][level],
        4 => [3, 4, 4, 4, 5, 6, 7][level],
        _ => delay * 8 / (7 - level as u32),
    }
}

pub(crate) fn flag_yes(value: Option<&str>) -> bool {
    match value {
        Some(s) => {
            let s = s.trim().to_ascii_lowercase();
            s == "yes" || s == "true" || s == "1"
        }
        None => false,
    }
}

fn flag_no(value: Option<&str>) -> bool {
    match value {
        Some(s) => {
            let s = s.trim().to_ascii_lowercase();
            s == "no" || s == "false" || s == "0"
        }
        None => false,
    }
}

fn eq_ignore(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// `cos(π/4) / cos(π/6)` — vertical lepton → tile-height scale.
pub(crate) fn beam_z_scale() -> f64 {
    std::f64::consts::FRAC_1_SQRT_2 / (std::f64::consts::PI / 6.0).cos()
}

/// Tile height steps → world Y (same space as beam amplitude).
pub(crate) fn beam_tile_height_to_world(height: f64) -> f64 {
    height * (BEAM_LEPTONS_PER_TILE / 2.0) * beam_z_scale()
}

/// World Y → tile height steps.
pub(crate) fn beam_world_to_tile_height(y: f64) -> f64 {
    y / ((BEAM_LEPTONS_PER_TILE / 2.0) * beam_z_scale())
}

/// Truncate toward zero to one decimal place.
pub(crate) fn beam_trunc1(value: f64) -> f64 {
    if value == 0.0 {
        return value;
    }
    if value >= 0.0 {
        (value * 10.0).floor() / 10.0
    } else {
        (value * 10.0).ceil() / 10.0
    }
}

/// Wave amplitude in lepton-Y for elapsed sim ticks since fire (`0..BEAM_LIFE_TICKS`).
pub(crate) fn beam_amplitude(elapsed_ticks: u32) -> f64 {
    let life = f64::from(BEAM_LIFE_TICKS);
    let elapsed = f64::from(elapsed_ticks.min(BEAM_LIFE_TICKS));
    let time_left = (1.0 - elapsed / life).max(0.0);
    beam_trunc1((BEAM_LEPTONS_PER_TILE / 6.0) * (1.0 - time_left))
}

/// Cell centre in lepton world `(X, Y-up, Z)` using terrain height steps.
pub(crate) fn beam_cell_world3(cell_x: i32, cell_y: i32, height_steps: u8) -> (f64, f64, f64) {
    (
        f64::from(cell_x) * BEAM_LEPTONS_PER_TILE,
        beam_tile_height_to_world(f64::from(height_steps)),
        f64::from(cell_y) * BEAM_LEPTONS_PER_TILE,
    )
}

/// Art.ini `PrimaryFireFLH` / `SecondaryFireFLH`: `forward,lateral,vertical` leptons.
/// Missing / empty / short → `None` (caller falls back to foot cell).
pub(crate) fn parse_fire_flh(raw: Option<&str>) -> Option<(i32, i32, i32)> {
    let text = raw?.trim();
    if text.is_empty() {
        return None;
    }
    let mut parts = text.split(',');
    let forward = parse_flh_component(parts.next()?)?;
    let lateral = parse_flh_component(parts.next()?)?;
    let vertical = parse_flh_component(parts.next()?)?;
    parts
        .next()
        .is_none()
        .then_some((forward, lateral, vertical))
}

fn parse_flh_component(raw: &str) -> Option<i32> {
    let n: f64 = raw.trim().parse().ok()?;
    // Reject runaway offsets before the distance-based wave sampler sees them.
    if !(f64::from(i16::MIN)..=f64::from(i16::MAX)).contains(&n) {
        return None;
    }
    Some(n.trunc() as i32)
}

/// Art.ini `TurretOffset` leptons along hull forward; absent / invalid → 0.
pub(crate) fn parse_turret_offset(raw: Option<&str>) -> i32 {
    parse_flh_component(raw.unwrap_or("")).unwrap_or(0)
}

/// Cell centre + muzzle delta → lepton world `(X, Y-up, Z)`.
pub(crate) fn beam_muzzle_world3(
    cell_x: i32,
    cell_y: i32,
    height_steps: u8,
    ox: i32,
    oy: i32,
    oz: i32,
) -> (f64, f64, f64) {
    let base = beam_cell_world3(cell_x, cell_y, height_steps);
    (
        base.0 + f64::from(ox),
        base.1 + f64::from(oy),
        base.2 + f64::from(oz),
    )
}

impl Art {
    pub(crate) fn beam_mount(&mut self, type_id: &str) -> BeamMount {
        if let Some(&mount) = self.beams.mounts.get(type_id) {
            return mount;
        }
        let image = resolve_rules_image(&self.rules, type_id);
        let section = resolve_art_section(&self.art_ini, &image, type_id);
        let fixed_pixels = if flag_yes(self.rules.get(type_id, "Turret")) {
            [None; 2]
        } else {
            ["PrimaryFirePixelOffset", "SecondaryFirePixelOffset"].map(|key| {
                let raw = self
                    .rules
                    .get(type_id, key)
                    .or_else(|| self.art_ini.get(&section, key))
                    .or_else(|| self.art_ini.get(type_id, key))?;
                let (x, y) = raw.split_once(',')?;
                Some([x.trim().parse().ok()?, y.trim().parse().ok()?])
            })
        };
        let sockets =
            [false, true].map(|elite| [0, 1].map(|slot| self.fire_flh(type_id, slot, elite)));
        let control_ports = [
            "AlternateFLH0",
            "AlternateFLH1",
            "AlternateFLH2",
            "AlternateFLH3",
            "AlternateFLH4",
        ]
        .map(|key| {
            let (f, l, h) = parse_fire_flh(self.art_ini.get(&section, key))
                .or_else(|| parse_fire_flh(self.art_ini.get(type_id, key)))
                .or(sockets[0][0])
                .unwrap_or_default();
            [f as i16, l as i16, h as i16]
        });
        let mount = BeamMount {
            control_ports,
            sockets,
            fixed_pixels,
            turret: self.turret_offset_leptons(type_id),
            turret_xy: ["TurretAnimX", "TurretAnimY"].map(|k| {
                self.rules
                    .get(type_id, k)
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(0)
            }),
        };
        self.beams.mounts.insert(type_id.to_owned(), mount);
        mount
    }

    /// `PrimaryFireFLH` / `SecondaryFireFLH` for a type id via art section resolve.
    /// Empty / synthetic / missing key → `None` (no kind guess).
    pub(crate) fn fire_flh(&self, type_id: &str, slot: u8, elite: bool) -> Option<(i32, i32, i32)> {
        let raw = type_id.trim();
        if raw.is_empty() || is_synthetic(raw) {
            return None;
        }
        let rules_name = resolve_rules_image(&self.rules, raw);
        let art_name = resolve_art_section(&self.art_ini, &rules_name, raw);
        let key = if slot == 0 {
            "PrimaryFireFLH"
        } else {
            "SecondaryFireFLH"
        };
        let numbered = if slot == 0 {
            "Weapon1FLH"
        } else {
            "Weapon2FLH"
        };
        let read = |field: &str| {
            parse_fire_flh(self.rules.get(raw, field))
                .or_else(|| parse_fire_flh(self.art_ini.get(&art_name, field)))
                .or_else(|| parse_fire_flh(self.art_ini.get(raw, field)))
        };
        if elite {
            let keys = if slot == 0 {
                ["ElitePrimaryFireFLH", "EliteWeapon1FLH"]
            } else {
                ["EliteSecondaryFireFLH", "EliteWeapon2FLH"]
            };
            if let Some(offset) = keys.into_iter().find_map(read) {
                return Some(offset);
            }
        }
        [key, numbered].into_iter().find_map(read)
    }

    /// `TurretOffset` leptons for a type id; missing → 0.
    pub(crate) fn turret_offset_leptons(&self, type_id: &str) -> i32 {
        let raw = type_id.trim();
        if raw.is_empty() || is_synthetic(raw) {
            return 0;
        }
        let rules_name = resolve_rules_image(&self.rules, raw);
        let art_name = resolve_art_section(&self.art_ini, &rules_name, raw);
        parse_turret_offset(
            self.art_ini
                .get(&art_name, "TurretOffset")
                .or_else(|| self.art_ini.get(raw, "TurretOffset")),
        )
    }
}

/// Project lepton world `(X, Y-up, Z)` to iso world pixels (camera applied by caller).
pub(crate) fn beam_world3_to_iso(x: f64, y: f64, z: f64) -> (i32, i32) {
    let rx = x / BEAM_LEPTONS_PER_TILE;
    let ry = z / BEAM_LEPTONS_PER_TILE;
    let h = beam_world_to_tile_height(y);
    let wx = ((rx - ry) * f64::from(HALF_W)).round() as i32;
    let wy = ((rx + ry - h) * f64::from(HALF_H)).round() as i32;
    (wx, wy)
}

/// Visit waveform samples without heap allocation.
/// `sample_count = 15 * distance_tiles`; Y gets `amplitude * sin(...)`.
pub(crate) fn beam_for_each_wave_point(
    source: (f64, f64, f64),
    target: (f64, f64, f64),
    amplitude: f64,
    mut visit: impl FnMut(f64, f64, f64),
) {
    let dx = target.0 - source.0;
    let dy = target.1 - source.1;
    let dz = target.2 - source.2;
    let len = (dx * dx + dy * dy + dz * dz).sqrt();
    if len.is_nan() || len <= 0.0 {
        visit(source.0, source.1, source.2);
        return;
    }
    let distance = len / BEAM_LEPTONS_PER_TILE;
    let sample_count = 15.0 * distance;
    if sample_count.is_nan() || sample_count <= 0.0 {
        visit(source.0, source.1, source.2);
        visit(target.0, target.1, target.2);
        return;
    }
    let mut index = 0i32;
    while f64::from(index) <= sample_count {
        let progress = f64::from(index) / sample_count;
        let y = source.1
            + dy * progress
            + amplitude
                * (progress * distance * (BEAM_LEPTONS_PER_TILE / std::f64::consts::PI)).sin();
        visit(source.0 + dx * progress, y, source.2 + dz * progress);
        index += 1;
    }
}

#[cfg(test)]
mod tests;
