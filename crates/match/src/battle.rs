//! Per-instance battle command surface. JSON DTOs stay outside `rera21_sim`.
mod abilities;
mod actions;
pub(crate) mod houses;
mod plan;
pub use plan::{PlanBlock, PlannedOrder};
pub use rera21_sim::battle::{
    BridgeKind, BridgeSite, BridgeSpec, ControlLoad, FixedFire, GrapplePose, MemberAction,
};
mod bindings;
pub(crate) use bindings::warhead_effects;
mod construction;
mod damage_fire;
pub use rera21_sim::battle::damage_fire::{DamageFireClip, DamageFireSample};
mod sale;
pub use sale::SaleCue;
mod camouflage;
pub use camouflage::{Camouflage, InfantryUniform, TerrainImage};
mod deploy;
mod producer_orders;
pub use producer_orders::BuildingGround;
mod control_orders;
mod effects;
mod facilities;
pub use facilities::{InfiltrationCue, InfiltrationKind};
mod factory;
mod feedback;
mod field;
mod foundation;
pub use field::{GroundCover, SceneryAction};
mod environment;
mod radiation_light;
pub use radiation_light::{LocalLight, RadiationField};
mod radial;
mod rubble;
mod sidebar_balance;
mod smudges;
pub use environment::SceneLight;
pub use radial::RadialIndicator;
pub use rera21_sim::battle::{
    DamageCue, DeploymentChange, DeploymentCue, FacilityCue, FragmentEffect, FragmentSample,
    GarrisonCue, GasEmitter, GasProfile, GasSample,
};
pub use rera21_sim::battle::{DeathSequence, FieldSmudge};
pub use rera21_sim::combat::debris;
pub use smudges::{GroundEffect, GroundMarks};
mod gatherers;
mod harvest;
mod home;
mod humans;
mod live;
mod map_view;
pub use map_view::MapView;
mod opening;
mod opponent;
pub(crate) use opponent::under_strength;
mod orders;
use rera21_parallel as parallel;
mod reinforcement;
pub(crate) mod response;
mod score;
mod settlement;
pub use score::SkirmishResult;
pub mod support;
mod underlay;
use underlay::FxRoute;
pub use underlay::{MaskedLaunch, MaskedMobile};
mod vision;
pub use vision::{BridgeRepairCue, SensorCue};
mod wings;
pub use wings::DeckEvent;

#[cfg(test)]
mod skirmish_tests;

pub(crate) use deploy::ScriptDeploy;

use base64::Engine;
use factory::Factory;
use harvest::Harvest;
use live::{LiveBattle, MissionHouses, NewUnit};
use rera21_profiles::classic;
use rera21_sim::battle::{
    Battle, CampaignEvent, KIND_BASE, MOBILITY_FLY, MOBILITY_WATER, SIDE_PLAYER, Shot, SpinProfile,
    SpinStage, Unit, UnitSpec, WeaponSpec, default_hp,
};
use rera21_sim::orders::admission::{Limits, QueueUpdate};
use rera21_sim::orders::{OrderFocus, OrderKind, OrderSpec};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use vision::{
    SightSource, VisionDto, VisionState, ally_reveal_applies, collect_bridge_repairs,
    shares_live_sight,
};

use crate::clock::MatchClock;
use crate::mission::{
    Arrival, Mission, MissionStatus, Sections as MissionSections, SightEffect, Survey,
};
use crate::rules::{Rules, Techno};

pub use factory::{Card, Current, Power, QueueView};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StructureReadout {
    Primary,
    Grid,
}
pub use feedback::{FeedbackPulse, OrderFeedback, PingPulse};
pub use opening::{
    Escort, MapOverride, OpeningBudget, OpeningPlan, OpeningRequest, OpeningSeat, OpeningSequence,
    OpeningState, SeatDraft, StartingForces, plan_opening_at, reorder_starts_farthest,
};
pub use rera21_sim::battle::{Ballistics, FieldSpan, FireParticleSample, SonicSpan};
pub use rera21_sim::battle::{
    BridgePiece, CombatVisual, CombatVisualKind, DriveSamples, GunMount, InfantryFall,
    InfantryStance, MissileSample, OrderTarget, PowerPhase, PowerupKind, RoundHold, WakeSample,
    slope_change,
};
pub use rera21_sim::map::terrain::{TerrainObject, ramp_rise};
/// Deterministic draw used by openings and local country fills.
pub use rera21_sim::time::random::Random;
pub use settlement::{ExitKind, LifeEvent};

/// Simulation age of the currently displayed tower head, in visits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrismHead {
    Rotating(u32),
    Charging(u32),
}

const MIN_SIZE: i32 = 1;
/// Largest side supported by the map planes and their serialized masks.
pub const MAX_MAP_AXIS: i32 = 2048;
const MIN_TICKS: u32 = 1;
const MAX_TICKS: u32 = 8;
const VERSE_SLOTS: usize = 11;
const SKIRMISH_ECONOMY_CREDITS: u32 = 10_000;
const MIN_FOUNDATION: i32 = 1;
const SIDE_NEUTRAL: u8 = 3;
const SIDE_PASSIVE: u8 = 2;
use rera21_profiles::seats::SIDE_MAX as SKIRMISH_SIDE_MAX;
/// Superweapon id cap; matches rules section/techno name limit.
const MAX_SUPPORT_KEY: usize = 256;

/// Monotonic salt so two host starts in the same millisecond still diverge.
static SKIRMISH_SEED_SEQ: AtomicU64 = AtomicU64::new(1);

/// Once-per-start host seed for interactive local skirmish (wall clock + salt).
///
/// Desktop records this on `Setup.seed` so the report can reproduce the draw.
/// Simulation hot paths must keep using an already-resolved seed, never this helper.
pub fn fresh_skirmish_seed() -> u32 {
    let salt = SKIRMISH_SEED_SEQ.fetch_add(1, Ordering::Relaxed);
    #[cfg(not(target_arch = "wasm32"))]
    let stamp = {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(1)
    };
    #[cfg(target_arch = "wasm32")]
    let stamp = salt.wrapping_mul(2_654_435_769);
    Random::from_parts(salt, stamp).state()
}

/// One skirmish seat in a multi-side start. Empty `skirmishSeats` keeps legacy 0/1 mode.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct SkirmishSeat {
    pub side: u8,
    pub team: u8,
    pub cpu: u8,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct UnitDto {
    pub id: u32,
    pub side: u8,
    pub kind: u8,
    pub x: i32,
    pub y: i32,
    pub hp: i32,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "typeId")]
    pub type_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "maxHp")]
    pub max_hp: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sight: Option<u16>,
    /// Active wing sortie craft; omitted when false. Not player-orderable.
    #[serde(default, skip_serializing_if = "is_false")]
    pub sortie: bool,
    /// Current move-stride duration in ticks while cooling down; omitted when 0.
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub stride: u16,
    /// Whole ticks already elapsed in the current stride; omitted when 0.
    /// Snapshot-only: start payloads cannot drive motion or visuals.
    #[serde(default, skip_serializing_if = "is_zero_u16", rename = "strideAge")]
    pub stride_age: u16,
    /// Flight height above the local surface, in leptons. Snapshot only.
    #[serde(default, skip_serializing_if = "is_zero_u32", rename = "airHeight")]
    pub air_height: u32,
    /// Mission flash overlay end tick (actions 104 / 131); omitted when 0.
    #[serde(default, skip_serializing_if = "is_zero_u32", rename = "flashUntil")]
    pub flash_until: u32,
    /// This unit belongs to a different house with local command authority.
    /// Presentation only. The session checks the current owner on dispatch.
    #[serde(default, skip_serializing_if = "is_false", rename = "sharedControl")]
    pub shared_control: bool,
}

impl UnitDto {
    pub fn player_commands(&self) -> bool {
        self.side == SIDE_PLAYER || self.shared_control
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero_u8(value: &u8) -> bool {
    *value == 0
}

/// A smoke particle in leptons relative to the center of a refinery's
/// anchor tile. The particle remains in world space after owner loss.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RefinerySmoke<'a> {
    pub owner: u32,
    pub cell: (i32, i32),
    pub offset: [i32; 3],
    pub image: &'a str,
    /// Rendering must retain particles whose type declares a nonzero Damage.
    pub damaging: bool,
    pub frame: u16,
    pub translucency: u8,
}

/// A map cell that belongs to a high bridge.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HighBridge {
    /// Direction of the road, known for the bridges of the map file.
    pub along_x: Option<bool>,
    /// False for the strip at the back, which carries no road.
    pub road: bool,
}

/// Row-major ground admission for mineral processing. A source-only tile
/// may sustain existing ore, but cannot receive a new overlay.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum MineralSurface {
    Blocked,
    Source,
    Spread,
}

/// Resolved map terrain clock. The SHP contributes its body frame count
/// once, at map load. The renderer never advances these clocks.
#[derive(Clone, Copy, Debug)]
pub struct TerrainAnimation {
    pub x: i32,
    pub y: i32,
    pub frames: u16,
    pub rate: u32,
    pub probability: f32,
    pub spawns_tiberium: bool,
}

/// First overlay and total variant count (flat plus slope) for a mineral image.
pub fn mineral_image_range(image: i32) -> Option<(u8, u8)> {
    match image {
        0 | 1 => Some((102, 20)),
        2 => Some((27, 12)),
        3 => Some((127, 20)),
        4 => Some((147, 20)),
        _ => None,
    }
}

/// A non-mineral overlay between image groups does not belong to either group.
pub fn mineral_base_for_id(id: u8) -> Option<u8> {
    (1..=4)
        .filter_map(mineral_image_range)
        .find_map(|(base, count)| (id >= base && id - base < count).then_some(base))
}

fn is_zero_u16(value: &u16) -> bool {
    *value == 0
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

/// Cargo and presentation phase of a visible harvester.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MinerView {
    pub ore: u32,
    pub gems: u32,
    pub capacity: u32,
    pub gathering: Option<u32>,
    pub unloading: bool,
}

#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
pub struct LaserDto {
    /// Physical endpoints of an emitted segment, in map leptons.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub segment: Option<[[i32; 3]; 2]>,
    pub duration: u16,
    /// Side and mission house of the shooter, if the ray has its colour.
    pub owner: Option<(u8, Option<u32>)>,
    pub width: u8,
    pub support_height: Option<u16>,
    pub reflected: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ShotDto {
    /// Discrete launch velocity in map X, map Y, height and downward gravity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arc: Option<[i32; 4]>,
    /// Guided launch or physical contact point relative to the centre of cell (0,0).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projectile_position: Option<[i32; 3]>,
    pub from: u32,
    pub to: u32,
    pub x: i32,
    pub y: i32,
    pub tx: i32,
    pub ty: i32,
    /// Fire or impact tick for this event.
    pub tick: u32,
    /// Predicted ticks at launch, actual ticks on impact. Guidance can change
    /// the duration in flight. Zero is an immediate contact.
    pub flight: u16,
    /// 0 instant, 1 arcing, 2 homing.
    pub style: u8,
    /// Safe SHP base name (no extension), e.g. `S_CLSN16`.
    pub anim: String,
    /// Local flash size (1..=63), emitted once at detonation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact_light: Option<u8>,
    /// Match-local animation timer, kept off the network and replay formats.
    #[serde(skip)]
    pub animation_id: u64,
    #[serde(skip)]
    pub rotary_pair: Option<(u8, bool)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gunner_mode: Option<u8>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub elite: bool,
    /// Laser metadata distinguishes straight optical pulses from radiation waves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub laser: Option<LaserDto>,
    /// Authored beam RGB, before owner remap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beam: Option<[u8; 3]>,
    /// Fired weapon slot (`0` primary / `1` secondary) for presentation FLH.
    pub slot: u8,
    /// Muzzle facing in yaw32 at fire time (`0` north, CCW).
    pub yaw32: u16,
    /// Hull bearing at fire time, independent of the turret swivel.
    pub hull_yaw32: u16,
    /// Height above the ground at the time of this event, in terrain steps.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub source_lift: u8,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub target_lift: u8,
    /// Flight height in leptons, separate from the surface height in terrain steps.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub source_air_height: u32,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub target_air_height: u32,
}

/// One carrier's limbo passengers in a snapshot. Omitted entirely when empty.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CargoDto {
    pub carrier: u32,
    /// Live presentation needs boarding order. The wire format uses ascending IDs.
    #[serde(serialize_with = "sorted_passengers")]
    pub passengers: Vec<u32>,
    /// Sum of boarded passenger `Size` values (default 1 when unresolved).
    pub used: u16,
}

fn sorted_passengers<S: serde::Serializer>(ids: &[u32], out: S) -> Result<S::Ok, S::Error> {
    if ids.is_sorted() {
        return ids.serialize(out);
    }
    let mut sorted = ids.to_vec();
    sorted.sort_unstable();
    sorted.serialize(out)
}

/// One mind-control link in a snapshot. Omitted entirely when empty.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ControlDto {
    pub controller: u32,
    pub target: u32,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", deny_unknown_fields)]
pub enum Request {
    #[serde(rename = "start")]
    Start(Box<StartRequest>),
    #[serde(rename = "step")]
    Step {
        ticks: u32,
        /// Ally unit ids for this step batch only; omitted → empty.
        #[serde(default)]
        selected: Vec<u32>,
    },
    #[serde(rename = "move")]
    Move { ids: Vec<u32>, x: i32, y: i32 },
    #[serde(rename = "gather")]
    Gather { ids: Vec<u32>, x: i32, y: i32 },
    /// Local object click. Do not expose a generic order through the wire protocol.
    #[serde(skip)]
    GroupTarget { ids: Vec<u32>, target: u32 },
    #[serde(rename = "dock")]
    Dock { ids: Vec<u32>, target: u32 },
    #[serde(rename = "attack")]
    Attack { ids: Vec<u32>, target: u32 },
    #[serde(skip)]
    ForceAttack { ids: Vec<u32>, target: u32 },
    #[serde(skip)]
    AttackGround { ids: Vec<u32>, x: i32, y: i32 },
    #[serde(rename = "attackTerrain")]
    AttackTerrain {
        ids: Vec<u32>,
        x: i32,
        y: i32,
        #[serde(default)]
        force: bool,
    },
    #[serde(rename = "produce")]
    Produce { kind: u8 },
    #[serde(rename = "cancel")]
    Cancel {},
    #[serde(rename = "repair")]
    Repair { id: u32 },
    #[serde(rename = "stop")]
    Stop { ids: Vec<u32> },
    #[serde(rename = "attackMove")]
    AttackMove { ids: Vec<u32>, x: i32, y: i32 },
    #[serde(rename = "guard")]
    Guard { ids: Vec<u32> },
    #[serde(rename = "guardArea")]
    GuardArea { ids: Vec<u32>, x: i32, y: i32 },
    #[serde(rename = "escort")]
    Escort { ids: Vec<u32>, target: u32 },
    #[serde(rename = "scatter")]
    Scatter { ids: Vec<u32> },
    #[serde(rename = "state")]
    State {},
    #[serde(rename = "build")]
    Build {
        #[serde(rename = "typeId")]
        type_id: String,
    },
    #[serde(rename = "pauseBuild")]
    PauseBuild {
        #[serde(rename = "typeId")]
        type_id: String,
    },
    #[serde(rename = "place")]
    Place {
        x: i32,
        y: i32,
        #[serde(default, rename = "typeId")]
        type_id: Option<String>,
    },
    #[serde(rename = "sell")]
    Sell { id: u32 },
    #[serde(rename = "sellWall")]
    SellWall { x: i32, y: i32 },
    #[serde(rename = "cancelBuild")]
    CancelBuild {
        #[serde(default, rename = "typeId")]
        type_id: Option<String>,
    },
    #[serde(rename = "cancelAllBuild")]
    CancelAllBuild {
        #[serde(rename = "typeId")]
        type_id: String,
    },
    #[serde(rename = "deploy")]
    Deploy { id: u32 },
    #[serde(rename = "setPrimary")]
    SetPrimary { id: u32 },
    /// Multi-select deploy / unload / brace toggle in one desktop order.
    /// Match filters by living ownership, control, and live capabilities.
    #[serde(rename = "deploySelected")]
    DeploySelected { ids: Vec<u32> },
    #[serde(rename = "board")]
    Board { ids: Vec<u32>, target: u32 },
    #[serde(rename = "unload")]
    Unload { id: u32 },
    #[serde(rename = "capture")]
    Capture { id: u32, target: u32 },
    #[serde(rename = "plantCharge")]
    PlantCharge { id: u32, target: u32 },
    #[serde(rename = "disarmCharge")]
    DisarmCharge { ids: Vec<u32>, target: u32 },
    #[serde(rename = "engineerRepair")]
    EngineerRepair { id: u32, target: u32 },
    #[serde(rename = "repairTarget")]
    RepairTarget { ids: Vec<u32>, target: u32 },
    #[serde(rename = "infiltrate")]
    Infiltrate { id: u32, target: u32 },
    #[serde(rename = "enterFacility")]
    EnterFacility { ids: Vec<u32>, target: u32 },
    #[serde(rename = "demolish")]
    Demolish { id: u32, target: u32 },
    #[serde(rename = "garrison")]
    Garrison { ids: Vec<u32>, target: u32 },
    #[serde(rename = "support")]
    Support { key: String, x: i32, y: i32 },
    /// A two-click ability enters the command stream only after confirmation.
    #[serde(rename = "chronoShift")]
    ChronoShift {
        key: String,
        source: [i32; 2],
        target: [i32; 2],
    },
}

/// Optional skirmish policies chosen by the host and recorded with the start.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct SkirmishAssists {
    pub miner_lane: bool,
    pub ai_exit: bool,
}

impl SkirmishAssists {
    pub fn disabled(&self) -> bool {
        !self.miner_lane && !self.ai_exit
    }
}

/// Authored buildings without a tactical entity still contribute to map
/// initialization. One record describes a whole site, independent of its tag.
#[derive(Debug, Deserialize, Serialize)]
pub struct HiddenSite {
    pub origin: [i32; 2],
    pub foundation: [i32; 2],
    pub owner: String,
    pub type_id: String,
    pub source_row: usize,
    /// Count of placed actors preceding this row in the opening visit order.
    #[serde(default)]
    pub visit: u64,
}

/// An authored tag may be discovered by sight even without a tactical object.
#[derive(Debug, Deserialize, Serialize)]
pub struct MapMarker {
    pub origin: [i32; 2],
    pub foundation: [i32; 2],
    pub owner: String,
    pub tag: String,
}

/// Groups `start` inputs so the handler stays within clippy's argument limit.
/// Boxed inside [`Request::Start`] for `large_enum_variant`; JSON stays flat.
#[derive(Debug, Deserialize, Serialize)]
pub struct StartRequest {
    #[serde(rename = "profileId")]
    pub profile_id: String,
    pub width: i32,
    pub height: i32,
    pub blocked: Vec<u32>,
    #[serde(default, rename = "blockedBits")]
    pub blocked_bits: String,
    /// Optional navigable water mask; same encoding as `blockedBits`.
    #[serde(default, rename = "waterBits")]
    pub water_bits: String,
    /// Theater open-water tiles when distinct from navigable water.
    #[serde(
        default,
        rename = "openWaterBits",
        skip_serializing_if = "String::is_empty"
    )]
    pub open_water_bits: String,
    /// Optional out-of-map / void mask; same encoding as `blockedBits`.
    #[serde(default, rename = "voidBits")]
    pub void_bits: String,
    pub units: Vec<UnitDto>,
    #[serde(default)]
    pub campaign: bool,
    /// rulesmd.ini / rules.ini `meta.sections`.
    #[serde(default)]
    pub rules: Option<MissionSections>,
    /// Authored infantry sequence lengths, indexed by techno id.
    #[serde(
        default,
        rename = "infantryDeployTiming",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub infantry_deploy_timing: BTreeMap<String, crate::rules::InfantryDeployTiming>,
    /// Campaign map `meta.sections` (caller should omit bulky *Pack* blocks).
    #[serde(default)]
    pub scenario: Option<MissionSections>,
    /// Decimal unit id string → typeId.
    #[serde(default)]
    pub types: BTreeMap<String, String>,
    /// 0 Allied, 1 Soviet, 2 Yuri.
    #[serde(default)]
    pub faction: u8,
    /// Country section id, independent of the lobby row and INI ordering.
    #[serde(default, rename = "playerCountry")]
    pub player_country: Option<String>,
    /// Resolved countries by combat side, independent of slot order.
    #[serde(default, rename = "skirmishCountries")]
    pub skirmish_countries: Vec<(u8, String)>,
    /// Ore cells as `[x, y, amount]`.
    #[serde(default)]
    pub ore: Vec<[i32; 3]>,
    /// Optional gem cells as `[x, y]`. Default empty keeps legacy requests.
    #[serde(default, rename = "gemCells")]
    pub gem_cells: Vec<[i32; 2]>,
    /// Optional explored-cell shroud (FogOfWar=no). Default off keeps legacy responses.
    #[serde(default)]
    pub shroud: bool,
    /// Decimal unit id string → map House name. Required for neutral mobiles.
    #[serde(default)]
    pub owners: BTreeMap<String, String>,
    /// Decimal unit id → map Tag id. Campaign world-event seed; default empty.
    /// Never emitted on snapshots. Bad keys / empty skipped.
    #[serde(default, rename = "objectTags")]
    pub object_tags: BTreeMap<String, String>,
    /// Sleep / Harmless for campaign actors and neutral map placements.
    #[serde(default)]
    pub sleeping: Vec<u32>,
    /// Explicit opening missions, keyed by final placement id.
    #[serde(default)]
    pub hunting: Vec<u32>,
    #[serde(default)]
    pub guarding: Vec<u32>,
    #[serde(default, rename = "areaGuarding")]
    pub area_guarding: Vec<u32>,
    #[serde(default)]
    pub sticky: Vec<u32>,
    #[serde(default)]
    pub harvesting: Vec<u32>,
    /// Authored map positions or planned skirmish spots, keyed by final unit id.
    #[serde(default, rename = "infantrySpots")]
    pub infantry_spots: Vec<(u32, u8)>,
    /// Native placement IDs whose surface is the authored bridge.
    #[serde(skip)]
    pub bridge_units: Vec<u32>,
    /// Native map placements retain the original health fraction until
    /// type Strength is resolved. Omitted for legacy baseline-HP requests.
    #[serde(skip)]
    pub map_health: HashMap<u32, u16>,
    /// Structures authored at zero health do not create live objects.
    #[serde(skip)]
    pub map_rubble: Vec<(i32, i32, String)>,
    /// Preplaced structures whose map row disallows computer repairs.
    #[serde(
        default,
        rename = "mapRepairDisabled",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub map_repair_disabled: Vec<u32>,
    /// Sparse scenario experience, in hundredths of a rank per final unit id.
    #[serde(
        default,
        rename = "mapVeterancy",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub map_veterancy: Vec<(u32, u32)>,
    /// Non-default campaign recruitment fields, keyed by final placement id.
    #[serde(
        default,
        rename = "mapRecruitment",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub map_recruitment: Vec<(u32, crate::mission::Recruitment)>,
    /// Final ids and raw facings in map object creation order.
    #[serde(
        default,
        rename = "placementOrder",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub placement_order: Vec<(u32, u8)>,
    /// Sorted creation slots for authored objects without a live entity.
    #[serde(
        default,
        rename = "unplacedReports",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub unplaced_reports: Vec<usize>,
    /// Cells under map buildings that are never shown, such as light posts.
    #[serde(default, rename = "hiddenCells", skip_serializing_if = "Vec::is_empty")]
    pub hidden_cells: Vec<[i32; 2]>,
    #[serde(default, rename = "hiddenSites", skip_serializing_if = "Vec::is_empty")]
    pub hidden_sites: Vec<HiddenSite>,
    #[serde(default, rename = "mapMarkers", skip_serializing_if = "Vec::is_empty")]
    pub map_markers: Vec<MapMarker>,
    /// Skirmish AI. Default false; only skirmish + rules + true starts it.
    #[serde(default, rename = "skirmishAi")]
    pub skirmish_ai: bool,
    #[serde(
        default,
        rename = "skirmishAssists",
        skip_serializing_if = "SkirmishAssists::disabled"
    )]
    pub skirmish_assists: SkirmishAssists,
    /// Campaign difficulty: `easy` / `normal` / `hard`. Omitted → `normal`.
    /// Ignored for skirmish; unknown values reject before mutating the session.
    #[serde(default = "default_start_difficulty")]
    pub difficulty: String,
    /// Optional decimal unit id → `[w, h]` footprint for multi-cell starts.
    #[serde(default)]
    pub foundations: BTreeMap<String, [i32; 2]>,
    /// Skirmish opening credits when rules are present. Omitted → 10000.
    /// Campaign credits come from the scenario.
    #[serde(default, rename = "startingCredits")]
    pub starting_credits: Option<u32>,
    /// Unspent starting force allowances, by side. Applied once, before
    /// the first snapshot and before an opponent evaluates its economy.
    #[serde(
        default,
        rename = "openingRefunds",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub opening_refunds: Vec<(u8, u32)>,
    /// Omitted when the host supplies a roster without running deployment.
    #[serde(
        default,
        rename = "openingState",
        skip_serializing_if = "Option::is_none"
    )]
    pub opening_state: Option<OpeningState>,
    /// Successfully placed skirmish purchases, excluding the construction
    /// vehicle and pre-existing map units. Shared by native and wire starts.
    #[serde(
        default,
        rename = "openingEscorts",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub opening_escorts: Vec<u32>,
    /// Multi-side skirmish seats. Empty → legacy 0/1 mode; non-empty rejects campaign.
    #[serde(default, rename = "skirmishSeats")]
    pub skirmish_seats: Vec<SkirmishSeat>,
    /// Online human seats occupy the first room rows. The remaining map
    /// starts can still belong to computer opponents.
    #[serde(default, rename = "online", skip_serializing_if = "std::ops::Not::not")]
    pub online: bool,
    /// Short-game win/loss (buildings / base units). Omitted → false.
    #[serde(default, rename = "shortGame")]
    pub short_game: bool,
    /// An explicit lobby choice overrides the rules default for this match.
    #[serde(default, rename = "mcvRedeploys")]
    pub mcv_redeploys: Option<bool>,
    /// Pre-resolved game seed for native callers. Omitted → 0.
    #[serde(default, rename = "simulationSeed")]
    pub simulation_seed: u32,
    /// Global variables the previous mission left set, one bit each.
    #[serde(default, rename = "missionGlobals")]
    pub mission_globals: u64,
}

impl Default for StartRequest {
    fn default() -> Self {
        Self {
            profile_id: String::new(),
            width: 0,
            height: 0,
            blocked: Vec::new(),
            blocked_bits: String::new(),
            water_bits: String::new(),
            open_water_bits: String::new(),
            void_bits: String::new(),
            units: Vec::new(),
            campaign: false,
            rules: None,
            infantry_deploy_timing: BTreeMap::new(),
            scenario: None,
            types: BTreeMap::new(),
            faction: 0,
            player_country: None,
            skirmish_countries: Vec::new(),
            ore: Vec::new(),
            gem_cells: Vec::new(),
            shroud: false,
            owners: BTreeMap::new(),
            object_tags: BTreeMap::new(),
            sleeping: Vec::new(),
            hunting: Vec::new(),
            guarding: Vec::new(),
            area_guarding: Vec::new(),
            sticky: Vec::new(),
            harvesting: Vec::new(),
            infantry_spots: Vec::new(),
            bridge_units: Vec::new(),
            map_health: HashMap::new(),
            map_rubble: Vec::new(),
            map_repair_disabled: Vec::new(),
            map_veterancy: Vec::new(),
            map_recruitment: Vec::new(),
            placement_order: Vec::new(),
            unplaced_reports: Vec::new(),
            hidden_cells: Vec::new(),
            hidden_sites: Vec::new(),
            map_markers: Vec::new(),
            skirmish_ai: false,
            skirmish_assists: SkirmishAssists::default(),
            difficulty: default_start_difficulty(),
            foundations: BTreeMap::new(),
            starting_credits: None,
            opening_refunds: Vec::new(),
            opening_state: None,
            opening_escorts: Vec::new(),
            skirmish_seats: Vec::new(),
            online: false,
            short_game: false,
            mcv_redeploys: None,
            simulation_seed: 0,
            mission_globals: 0,
        }
    }
}

/// Tick-0 map binds for the typed native start path only.
///
/// Applied once on a prepared battle before the first campaign script tick.
/// Not part of the JSON [`Request::Start`] ABI — callers keep using
/// [`BattleSession::set_map_ore`] for ore after a successful start.
#[derive(Debug, Clone)]
pub struct NativeOpening<'a> {
    /// Row-major playable mask (`true` = playable); length = width × height.
    pub playable: Vec<bool>,
    /// Row-major ground height (tile.z); length = width × height.
    pub ground_levels: Vec<u8>,
    /// Map facing byte per unit id → [`Battle::seed_turret`] / [`Battle::seed_body_yaw`].
    /// Map-forward degree remap is owned elsewhere; bytes are seeded as given.
    /// Borrowed so desktop / callers need not clone the full table.
    pub facings: &'a HashMap<u32, u8>,
    /// Theater terrain bytes (row-major); empty → Clear land until overlays stamp.
    pub terrain: Vec<u8>,
    /// Sparse non-flat TMP shapes in map coordinates.
    pub ramps: Vec<(i32, i32, u8)>,
    /// Terrain objects with ground occupation, independent of the surface and deck.
    pub terrain_objects: Vec<TerrainObject>,
    /// Authored overlays `(x, y, id, value)` for walls / bridges / ore marks.
    pub overlays: Vec<(i32, i32, u16, u8)>,
    /// Authored smudges `(x, y, kind, w, h, crater, burn)`.
    pub smudges: Vec<(i32, i32, u16, u8, u8, bool, bool)>,
    /// Explicit bridge pieces `(x, y, overlay_id, max_hp)` when not in overlays.
    pub bridges: Vec<(i32, i32, u16, u16)>,
}

fn default_start_difficulty() -> String {
    "normal".to_string()
}

/// Accepts only the three campaign difficulty tokens; otherwise `None`.
fn parse_start_difficulty(raw: &str) -> Option<&str> {
    match raw {
        "easy" | "normal" | "hard" => Some(raw),
        _ => None,
    }
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum BattleResponse {
    State {
        tick: u32,
        winner: Option<u8>,
        /// Boxed to keep `large_enum_variant` down; JSON stays a bare array.
        units: Box<Vec<UnitDto>>,
        credits: u32,
        /// Boxed like other roster fields; JSON stays a bare array.
        queue: Box<Vec<u8>>,
        remaining: u32,
        stock: bool,
        shots: Box<Vec<ShotDto>>,
        /// Per-impact FX for this step batch; omitted when empty. Independent of `shots`.
        #[serde(skip_serializing_if = "Option::is_none")]
        impacts: Option<Box<Vec<ShotDto>>>,
        catalog: Box<Vec<Card>>,
        /// Boxed `Current` (owns a `String`) to shrink the variant; JSON stays a bare object.
        current: Option<Box<Current>>,
        /// Non-empty production tabs only; omitted when every queue is idle.
        #[serde(skip_serializing_if = "Option::is_none")]
        queues: Option<Box<[QueueView]>>,
        power: Power,
        depleted: Box<Vec<[i32; 2]>>,
        /// Present on every response when `start.shroud` was true.
        #[serde(skip_serializing_if = "Option::is_none")]
        vision: Option<Box<VisionDto>>,
        /// Campaign-only mission HUD / end state; omitted for skirmish.
        #[serde(skip_serializing_if = "Option::is_none")]
        mission: Option<Box<MissionStatus>>,
        /// Boarded cargo grouped by carrier id; omitted when empty.
        #[serde(skip_serializing_if = "Option::is_none")]
        cargo: Option<Box<[CargoDto]>>,
        /// Active mind-control links; omitted when empty. Both ends must be visible.
        #[serde(skip_serializing_if = "Option::is_none")]
        controls: Option<Box<[ControlDto]>>,
        /// Living visible units currently in DeployFire brace stance; omitted when empty.
        #[serde(skip_serializing_if = "Option::is_none")]
        deployed: Option<Box<[u32]>>,
        /// Owned support powers (paradrop, …); omitted when none.
        #[serde(skip_serializing_if = "Option::is_none")]
        support: Option<Box<[support::SupportView]>>,
        /// Player paradrop descents in flight; omitted when none. Legacy clients ignore.
        #[serde(skip_serializing_if = "Option::is_none")]
        descents: Option<Box<[support::DescentView]>>,
    },
    Error {
        error: &'static str,
    },
}

impl BattleResponse {
    pub(crate) fn error(code: &'static str) -> Self {
        Self::Error { error: code }
    }
}

#[derive(Clone, Default)]
struct UnitMeta {
    type_id: Option<String>,
    max_hp: Option<i32>,
    sight: Option<u16>,
}

/// A visible muzzle at release. There is no target or flight information
/// here. Later changes in visibility still apply to tracers and map objects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeaponCue {
    pub tick: u32,
    pub from: u32,
    pub x: i32,
    pub y: i32,
    pub slot: u8,
    pub elite: bool,
    pub gunner_mode: Option<u8>,
    pub variant: u16,
    pub occupant: bool,
    type_key: u16,
}

impl WeaponCue {
    fn released(
        event: &Shot,
        visible: Option<&ShotDto>,
        battle: &Battle,
        vision: Option<&VisionState>,
    ) -> Option<Self> {
        let (type_key, variant) = event.effect.report?;
        // A tracer requires two endpoints. A report only needs a visible
        // muzzle. Reuse the tracer's source check whenever it survived.
        if event.effect.rotary_pair.is_some()
            || event.from == SHROUD_CLEARED_ID
            || !visible.map_or_else(
                || {
                    vision.is_none_or(|view| {
                        view.is_explored(event.x, event.y)
                            && shroud_source_visible(event.from, battle, view)
                    })
                },
                |shot| shot.from != SHROUD_CLEARED_ID,
            )
        {
            return None;
        }
        Some(Self {
            tick: event.tick,
            from: event.from,
            x: event.x,
            y: event.y,
            slot: event.slot,
            elite: event.effect.occupant_elite.unwrap_or(event.effect.elite),
            occupant: event.effect.occupant_elite.is_some(),
            gunner_mode: event.effect.gunner_mode,
            variant,
            type_key,
        })
    }
}

/// Presentation samples from a step batch. A hidden round may still be
/// in flight at batch end. Never expose its coordinates or velocity.
pub struct RoundBatch<'a> {
    pub visible: &'a [MissileSample],
    pub holds: &'a [RoundHold],
    obscured: &'a [(u32, u32, u8)],
    riders: &'a [(u32, u32, u16, Option<bool>)],
    session: &'a BattleSession,
}

impl RoundBatch<'_> {
    pub fn source_house(&self, id: u32) -> Option<u32> {
        self.session.campaign_unit_house(id)
    }

    /// The firing type can differ from both the carrier and the surviving
    /// entity at this id. Resolve the captured key without a roster scan.
    pub fn weapon_cues(&self) -> impl Iterator<Item = (&WeaponCue, Option<&str>)> {
        let rules = self.session.rules.as_ref();
        self.session.weapon_cues.iter().map(move |cue| {
            let key = cue
                .type_key
                .checked_sub(1)
                .and_then(|index| rules?.key_by_index(index));
            (cue, key)
        })
    }

    /// Successful releases only. Landing or later sight must not replay one.
    pub fn chute_cues(&self) -> &[(u32, [i32; 3])] {
        &self.session.chute_cues
    }

    /// First visible rim pulses, anchored in world leptons at emission.
    pub fn disk_charge_cues(&self) -> &[(u32, [i32; 3])] {
        &self.session.disk_charge_cues
    }

    /// Only a shot on the current step can share the actor's live action.
    pub fn infantry_release(&self, shot: &ShotDto) -> Option<(u16, u8, bool)> {
        if shot.tick != self.session.battle.as_ref()?.tick_count() {
            return None;
        }
        self.session
            .infantry_fire_pose(shot.from)
            .filter(|&(_, slot, _)| slot == shot.slot)
    }

    /// Carried shooters have no independent world sprite. Retain their
    /// weapon type only for a visible fire event in this batch.
    pub fn rider_type(&self, shot: &ShotDto) -> Option<&str> {
        let (name, rank) = self.port_shooter(shot)?;
        rank.is_none().then_some(name)
    }

    /// Resolve the occupant at release. The carrier can rotate its firing
    /// port, unload or change owner before the client paints this batch.
    pub fn port_shooter(&self, shot: &ShotDto) -> Option<(&str, Option<bool>)> {
        let i = self
            .riders
            .binary_search_by_key(&(shot.tick, shot.from), |e| (e.0, e.1))
            .ok()?;
        let (_, _, key, rank) = self.riders[i];
        Some((&self.session.rules.as_ref()?.get_by_index(key)?.id, rank))
    }

    pub fn obscured(&self, key: (u32, u32, u8)) -> bool {
        self.obscured.binary_search(&key).is_ok()
    }
}

/// Rigid parts share a single visible chassis sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VehicleAttitude {
    pub mount: Option<(u16, u16)>,
    pub contacts: [u8; 4],
    pub pitch_mrad: i16,
    pub roll_mrad: i16,
    pub animation: VehicleAnimation,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VehicleAnimation {
    /// Steps since the vehicle entered the map. Its barrel starts level.
    pub placement_age: Option<u32>,
    pub rotary_frame: Option<u32>,
    pub reentry_age: Option<u32>,
    pub frame: Option<u32>,
}

/// World anchor for a displayed control arc. Only visible bodies can be
/// associated with a sprite for interpolation.
pub struct ControlEndpoint<'a> {
    pub visible_id: Option<u32>,
    pub type_id: &'a str,
    pub position: [i32; 3],
    pub building: bool,
}

pub struct ControlArc<'a> {
    pub start: ControlEndpoint<'a>,
    pub end: ControlEndpoint<'a>,
    /// Side and mission house of the controller.
    pub owner: (u8, Option<u32>),
    pub port: usize,
    pub hull: Option<u16>,
    pub turret: Option<u16>,
}

/// Owned by the client until the previous frame's comparisons are finished.
/// This storage is never part of the simulation or save format.
#[derive(Default)]
#[expect(
    clippy::box_collection,
    reason = "Recycle the boxes owned by BattleResponse::State as well as their backing stores"
)]
struct SnapshotBuffers {
    units: Box<Vec<UnitDto>>,
    depleted: Box<Vec<[i32; 2]>>,
    deployed: Option<Box<[u32]>>,
    queue: Box<Vec<u8>>,
    catalog: Box<Vec<Card>>,
    current: Option<Box<Current>>,
    queues: Option<Box<[QueueView]>>,
    cargo: Option<Box<[CargoDto]>>,
}

type CombatEffect = (CombatVisual, Option<String>, Option<debris::Loss>);

fn effect_explored(event: &CombatVisual, vision: Option<&VisionState>) -> bool {
    vision.is_none_or(|v| {
        (0..event.footprint.1)
            .any(|dy| (0..event.footprint.0).any(|dx| v.is_explored(event.x + dx, event.y + dy)))
    })
}

/// One live battle per match instance. Failed `start` keeps the previous fight.
pub struct BattleSession {
    humans: BTreeMap<u8, humans::Human>,
    local_side: u8,
    retired: Option<SnapshotBuffers>,
    masked_rows: Vec<(usize, u32)>,
    battle: Option<Battle>,
    home_center: Option<[i32; 3]>,
    sidebar_balance: sidebar_balance::Balance,
    packing: Vec<producer_orders::Packing>,
    sales: Vec<sale::Sale>,
    sale_cues: Vec<SaleCue>,
    visuals: Vec<CombatEffect>,
    damage_cues: Vec<DamageCue>,
    damage_fire_types: Vec<String>,
    deployment_cues: Vec<DeploymentCue>,
    facility_cues: Vec<FacilityCue>,
    infiltration_cues: Vec<InfiltrationCue>,
    missile_samples: Vec<MissileSample>,
    underlay: underlay::Underlay,
    obscured_rounds: Vec<(u32, u32, u8)>,
    round_holds: Vec<RoundHold>,
    /// (step, visible source, unit type, occupied rank or None for a hull rider).
    rider_shots: Vec<(u32, u32, u16, Option<bool>)>,
    weapon_cues: Vec<WeaponCue>,
    chute_cues: Vec<(u32, [i32; 3])>,
    disk_charge_cues: Vec<(u32, [i32; 3])>,
    wake_samples: Vec<WakeSample>,
    fragment_effects: Vec<FragmentEffect>,
    ground_marks: GroundMarks,
    /// Profile economy flag retained for every snapshot after a successful start.
    stock: bool,
    width: i32,
    height: i32,
    /// Part of the map that is open to the players. Missions can move it.
    map_view: Option<MapView>,
    rules: Option<Rules>,
    mission: Option<Mission>,
    unit_meta: HashMap<u32, UnitMeta>,
    next_id: u32,
    factory: Factory,
    harvest: Harvest,
    /// Oil / tech cash clocks and General self-heal (see [`facilities`]).
    facilities: facilities::Facilities,
    /// Skirmish AI controllers ordered by side; empty when disabled, campaign, or no rules.
    opponents: Vec<opponent::Opponent>,
    vision: Option<VisionState>,
    screen_sight: Option<ScreenSight>,
    observer_rings: vision::ObserverRings,
    map_observers: Vec<vision::MapObserver>,
    satellite: vision::SatelliteSight,
    /// Unit ids already passed to `Mission::register_owner`.
    registered_owners: HashSet<u32>,
    /// Carrier wing ammo / craft lifecycle (see [`wings`]).
    wings: wings::Wings,
    /// Player support powers (paradrop / superweapons); see [`support`].
    support: support::Support,
    /// Hosted multi-seat skirmish win/loss; default keeps campaign / legacy idle.
    settlement: settlement::Settlement,
    /// Latest successful place → primary BuildingType factory delivery mark.
    /// `(factory_id, place_tick)`; cleared on restart. Display-only.
    building_delivery: Option<(u32, u32)>,
    /// Rules → abilities / field / warhead / sensor assembly.
    bindings: bindings::SessionBindings,
    environment: environment::Environment,
    radiation_field: std::sync::OnceLock<RadiationField>,
    light_revision: u64,
    /// Queued player actions (native / LocalSkirmish path).
    actions: actions::SessionActions,
    /// Wall-delta → sim steps with pause / fast-forward.
    clock: MatchClock,
    /// Local pause single-step latch (opening / test).
    opening_sync: opening::OpeningSync,
    /// Order / ping feedback pulses for the host HUD.
    feedback: feedback::SessionFeedback,
    /// Profile / lobby allow-pause (online keeps false).
    allow_pause: bool,
    /// Reused pre-tick living-building snapshot: (id, side, wall, insignificant).
    building_snap: Vec<(u32, u8, bool, bool)>,
    /// Reused destroy notes for stalemate (owner_neutral, defeated, wall, insignificant).
    destroy_notes: Vec<(bool, bool, bool, bool)>,
    /// Reused owner-change notes: (prev_neutral, still_allied).
    owner_notes: Vec<(bool, bool)>,
    /// Per-match AI strategy scratch: prepare once per tick, share across seats.
    strategy_share: opponent::StrategyShare,
    /// Unbound, temporarily controlled actors are not new recruits.
    crew_skip: HashSet<u32>,
    /// Reused live-sight source list for shroud refresh.
    sight_scratch: Vec<SightSource>,
    /// Sorted `(lo, hi)` ally pairs already shared-vision / AllyReveal synced.
    ally_vision_pairs: Vec<(u8, u8)>,
    /// Bridge repairs that the client has not presented yet.
    bridge_repairs: Vec<BridgeRepairCue>,
    sensor_cues: Vec<SensorCue>,
    /// True when the map grants radar or indexed buildings declare radar policy.
    radar_configured: bool,
}

impl Default for BattleSession {
    fn default() -> Self {
        Self {
            humans: BTreeMap::new(),
            local_side: SIDE_PLAYER,
            retired: None,
            masked_rows: Vec::new(),
            battle: None,
            home_center: None,
            sidebar_balance: Default::default(),
            packing: Vec::new(),
            sales: Vec::new(),
            sale_cues: Vec::new(),
            visuals: Vec::new(),
            damage_cues: Vec::new(),
            damage_fire_types: Vec::new(),
            deployment_cues: Vec::new(),
            facility_cues: Vec::new(),
            infiltration_cues: Vec::new(),
            missile_samples: Vec::new(),
            underlay: underlay::Underlay::default(),
            obscured_rounds: Vec::new(),
            round_holds: Vec::new(),
            rider_shots: Vec::new(),
            weapon_cues: Vec::new(),
            chute_cues: Vec::new(),
            disk_charge_cues: Vec::new(),
            wake_samples: Vec::new(),
            fragment_effects: Vec::new(),
            ground_marks: GroundMarks::default(),
            stock: false,
            width: 0,
            height: 0,
            map_view: None,
            rules: None,
            mission: None,
            unit_meta: HashMap::new(),
            next_id: 0,
            factory: Factory::default(),
            harvest: Harvest::default(),
            facilities: facilities::Facilities::default(),
            opponents: Vec::new(),
            vision: None,
            screen_sight: None,
            map_observers: Vec::new(),
            observer_rings: vision::ObserverRings::default(),
            satellite: vision::SatelliteSight::default(),
            registered_owners: HashSet::new(),
            wings: wings::Wings::default(),
            support: support::Support::default(),
            settlement: settlement::Settlement::default(),
            building_delivery: None,
            bindings: bindings::SessionBindings::default(),
            environment: Default::default(),
            radiation_field: Default::default(),
            light_revision: 1,
            actions: actions::SessionActions::new(0),
            clock: MatchClock::new(),
            opening_sync: opening::OpeningSync::default(),
            feedback: feedback::SessionFeedback::default(),
            allow_pause: false,
            building_snap: Vec::new(),
            destroy_notes: Vec::new(),
            owner_notes: Vec::new(),
            strategy_share: opponent::StrategyShare::default(),
            crew_skip: HashSet::new(),
            sight_scratch: Vec::new(),
            ally_vision_pairs: Vec::new(),
            bridge_repairs: Vec::new(),
            sensor_cues: Vec::new(),
            radar_configured: false,
        }
    }
}

/// Facility art is driven by successful entries, including units kept off the roster.
#[derive(Clone, Copy)]
pub enum FacilityPose<'a> {
    Repair(bool, u32),
    Recycle(u32),
    Absorber {
        loaded: bool,
        elapsed: Option<u32>,
    },
    SuperWeapon {
        open: bool,
        elapsed: Option<u32>,
    },
    Berth {
        vehicle: Option<&'a str>,
        hull: u16,
        mount: Option<(u16, u16)>,
        elapsed: u32,
        departing: Option<u32>,
    },
}

impl BattleSession {
    pub fn new() -> Self {
        Self::default()
    }

    /// Host wall-clock → bounded sim steps. Does not tick the battle by itself;
    /// callers issue [`Request::Step`] / [`Self::dispatch`] with the returned count.
    pub fn advance_clock(&mut self, delta_ms: f64) -> u32 {
        if self.allow_pause {
            if !self.opening_sync.should_run() {
                return 0;
            }
            // Single-step while paused: emit exactly one logic tick.
            if self.opening_sync.is_paused() {
                return 1;
            }
        }
        self.clock.advance(delta_ms)
    }

    pub fn match_clock(&self) -> &MatchClock {
        &self.clock
    }

    pub fn match_clock_mut(&mut self) -> &mut MatchClock {
        &mut self.clock
    }

    /// Local / test pause. No-op when the profile forbids pause.
    pub fn pause(&mut self) -> bool {
        if !self.allow_pause {
            return false;
        }
        self.opening_sync.pause();
        self.clock.pause();
        true
    }

    pub fn resume(&mut self) -> bool {
        if !self.allow_pause {
            return false;
        }
        self.opening_sync.resume();
        self.clock.resume();
        true
    }

    pub fn request_pause_step(&mut self) -> bool {
        if !self.allow_pause {
            return false;
        }
        self.opening_sync.request_step()
    }

    pub fn is_paused(&self) -> bool {
        self.opening_sync.is_paused() || self.clock.is_paused()
    }

    /// Deterministic skirmish opening plan (seats / budget / pause latch).
    pub fn plan_opening(
        &self,
        req: &opening::OpeningRequest,
        seed: u32,
    ) -> Result<opening::OpeningPlan, &'static str> {
        let mut rng = Random::from_seed(seed);
        opening::plan_opening(req, &mut rng)
    }

    /// Opening plan with farthest-start bias from map waypoint cells.
    ///
    /// `start_coords[i]` is the cell for 1-based start index `i + 1`.
    pub fn plan_opening_at(
        &self,
        req: &opening::OpeningRequest,
        start_coords: &[(i32, i32)],
        seed: u32,
    ) -> Result<opening::OpeningPlan, &'static str> {
        let mut rng = Random::from_seed(seed);
        opening::plan_opening_at(req, start_coords, &mut rng)
    }

    /// MP dialog flags for locked-ally asset handoff (`MustAlly` && !`AllyChangeAllowed`).
    ///
    /// Rules/[MultiplayerDialogSettings] parsing lives outside this card; the host
    /// (or a later rules path) should call this after start when the flags are known.
    pub fn set_mp_dialog(&mut self, must_ally: bool, ally_change_allowed: bool) {
        self.settlement
            .set_mp_dialog(must_ally, ally_change_allowed);
    }

    /// Push a typed action onto the local skirmish queue.
    pub fn push_action(&mut self, action: actions::PlayerAction) -> bool {
        self.actions.push(action)
    }

    /// Drain order feedback pulses for the host HUD / audio.
    pub fn drain_feedback(&mut self) -> Vec<FeedbackPulse> {
        self.feedback.drain_orders()
    }

    /// Drain map pings.
    pub fn drain_pings(&mut self) -> Vec<PingPulse> {
        self.feedback.drain_pings()
    }

    /// Resign the local player through settlement lifecycle.
    pub fn resign_player(&mut self) -> bool {
        if !self.humans.is_empty() {
            return self.resign_human(self.local_side);
        }
        let Some(battle) = self.battle.as_mut() else {
            return false;
        };
        self.settlement.resign(
            battle,
            self.rules.as_ref(),
            &self.unit_meta,
            self.local_side,
        )
    }

    /// Drop / leave a skirmish side.
    pub fn drop_player(&mut self, side: u8) -> bool {
        if !self.humans.is_empty() {
            self.select_actor(SIDE_PLAYER);
            self.sync_side_funds();
        }
        let Some(battle) = self.battle.as_mut() else {
            return false;
        };
        let ok = self
            .settlement
            .drop_player(battle, self.rules.as_ref(), &self.unit_meta, side);
        self.select_actor(self.local_side);
        ok
    }

    /// Mutual alliance at the instant a player opens the diplomacy screen.
    pub fn skirmish_allied(&self, side: u8) -> bool {
        self.battle.as_ref().is_some_and(|battle| {
            let side = self.view_side(side);
            battle.is_combatant(side)
                && battle.allied(self.local_side, side)
                && battle.allied(side, self.local_side)
        })
    }

    /// Current local seat, including transitions to observer during a match.
    pub fn local_is_observer(&self) -> bool {
        self.settlement.players().seat(self.actor()).observer
    }

    /// Observe-game promotion for `side`.
    pub fn observe_player(&mut self, side: u8) -> bool {
        let Some(battle) = self.battle.as_mut() else {
            return false;
        };
        self.settlement
            .observe(battle, self.rules.as_ref(), &self.unit_meta, side)
    }

    /// Reconnect a previously dropped side.
    pub fn reconnect_player(&mut self, side: u8) -> bool {
        self.settlement.reconnect(side)
    }

    /// Drain player lifecycle events (resign / drop / stalemate warning / …).
    pub fn drain_life_events(&mut self) -> Vec<LifeEvent> {
        let players = self.settlement.players_mut();
        let mut events = players.drain_events().to_vec();
        players.clear_events();
        for event in &mut events {
            match event {
                LifeEvent::Resigned { side, .. }
                | LifeEvent::Dropped { side, .. }
                | LifeEvent::Defeated { side, .. }
                | LifeEvent::Reconnected { side } => *side = self.view_side(*side),
                LifeEvent::StalemateWarning => {}
            }
        }
        events
    }

    /// A card may already be on screen when an infiltration succeeds.
    pub fn veteran_cameo(&self, type_id: &str) -> bool {
        let mask = self.factory.veteran_types();
        mask != 0
            && self.rules.as_ref().is_some_and(|rules| {
                rules
                    .get(type_id)
                    .is_some_and(|t| factory::catalog::veteran_cameo(mask, rules, t))
            })
    }

    pub fn selection_cost(&self, id: u32) -> u32 {
        self.battle
            .as_ref()
            .and_then(|battle| battle.selection_cost(id))
            .unwrap_or_default()
    }

    /// Map experience to the order used by rank navigation (highest first).
    pub fn unit_rank(&self, id: u32) -> u8 {
        self.battle
            .as_ref()
            .and_then(|b| b.veteran_level(id))
            .unwrap_or_default() as u8
    }

    /// The promotion clock is local presentation data, independent of selection.
    pub fn rank_insignia(&self, unit: &UnitDto) -> Option<(u8, Option<u32>)> {
        let battle = self.battle.as_ref()?;
        let (level, promoted) = battle.insignia_for(battle.human_side(), unit.id)?;
        Some((
            level as u8,
            promoted.map(|start| battle.tick_count().wrapping_sub(start)),
        ))
    }

    pub fn can_repair_structure(&self, id: u32) -> bool {
        !self.sales.iter().any(|sale| sale.id == id)
            && self
                .battle
                .as_ref()
                .is_some_and(|b| b.can_repair_structure(id))
    }

    pub fn repairing_structure(&self, id: u32) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|b| b.repairing_structure(id))
    }

    /// The unit owner's alliance controls disclosure of shared repair capability.
    pub fn repair_indicator(&self, unit: &UnitDto) -> Option<(bool, bool)> {
        let battle = self.battle.as_ref()?;
        let owner = self.view_side(unit.side);
        if unit.kind == KIND_BASE || !battle.allied(owner, self.local_side) {
            return None;
        }
        let infantry = unit.kind == rera21_sim::battle::KIND_INFANTRY;
        let biological = infantry || battle.rank_display(unit.id)?.2;
        let period = self.facilities.healing_period(owner, biological)?;
        if !infantry
            && self.rules.as_ref().is_some_and(|rules| {
                techno_for(&self.unit_meta, rules, unit.id)
                    .is_some_and(|t| rules.aircraft_type(t.index))
            })
        {
            return None;
        }
        let damaged = unit.max_hp.is_some_and(|max| unit.hp < max);
        Some((
            biological,
            damaged && period != 0 && battle.tick_count() % period <= 5,
        ))
    }

    /// Resolve the authored selection group once, including the mobile and
    /// deployed forms. The index is local to the immutable type table.
    pub fn selection_type(&self, id: u32) -> Option<(u16, Option<u16>)> {
        let rules = self.rules.as_ref()?;
        let t = techno_for(&self.unit_meta, rules, id)?;
        let alt = if t.kind == KIND_BASE {
            &t.undeploys_into
        } else {
            &t.deploys_into
        };
        let other = if alt.is_empty() {
            None
        } else {
            rules.get(alt).map(|v| v.index)
        };
        Some((t.index, other))
    }

    pub fn selectable_combatant(&self, id: u32) -> bool {
        self.rules
            .as_ref()
            .and_then(|rules| techno_for(&self.unit_meta, rules, id))
            .is_some_and(|t| {
                t.kind != KIND_BASE && t.marquee == Some(true) && t.selectable_combatant
            })
    }

    /// Only a previously selected local unit can be restored after its attack.
    pub fn reselect_after_launch(&self, id: u32) -> bool {
        self.battle
            .as_ref()
            .and_then(|battle| battle.boarding_infantry_type(id, battle.human_side()))
            .and_then(|index| self.rules.as_ref()?.abilities(index))
            .is_some_and(|profile| profile.reselect_if_limboed)
    }

    /// Preserve the logical object through door approaches, replans and arrival.
    /// A lost target must never expose its last navigation cell under the shroud.
    pub fn player_order_target(&self, id: u32) -> Option<OrderTarget> {
        let battle = self.battle.as_ref()?;
        if battle.winner().is_some() {
            return None;
        }
        let order = battle
            .player_interaction_target(id)
            .map(|target| OrderTarget::Approach { target })
            .or_else(|| self.harvest.order_target_for(id, battle.human_side()))
            .or_else(|| battle.player_order_target(id))?;
        if let OrderTarget::Attack { target }
        | OrderTarget::Approach { target }
        | OrderTarget::Repair { target } = order
        {
            let unit = unit_by_sorted_id(battle.units(), target)?;
            if unit.hp <= 0 || !unit_visible(unit, self.vision.as_ref(), battle) {
                return None;
            }
        }
        Some(order)
    }

    /// Bind per-cell ground height after a successful start.
    ///
    /// Forwards to [`Battle::set_ground_levels`] (exact cell-count length).
    /// Returns `false` when no battle is running or the length is rejected.
    /// Not part of the network request surface.
    pub fn set_ground_levels(&mut self, levels: Vec<u8>) -> bool {
        let Some(battle) = self.battle.as_mut() else {
            return false;
        };
        battle.set_ground_levels(levels)
    }

    /// Seed body and turret facing from map raw dirs at tick 0 only.
    ///
    /// Each `raw` is a facing byte `0..=255` already prepared for sim seed.
    /// Sim stores yaw via its map-facing helper (no second remap here). Turreted
    /// ids also seed the barrel; hull-bound non-turret ids still receive
    /// [`Battle::seed_body_yaw`]. No-op when no battle is running or tick ≠ 0.
    /// Prefer [`BattleSession::start_native`] so seeds land before tick-0 scripts.
    /// Not part of the network request surface.
    pub fn seed_turrets(&mut self, facings: &HashMap<u32, u8>) {
        let Some(battle) = self.battle.as_mut() else {
            return;
        };
        if battle.tick_count() != 0 {
            return;
        }
        seed_opening_facings(battle, facings);
    }

    /// Typed native start: same validation / commit as [`Request::Start`], plus
    /// one atomic playable + ground-level bind and one facing seed pass before
    /// the first `tick_teams`. Rejects without mutating the prior session when
    /// mask lengths disagree with `req.width × req.height`. Ore stays on
    /// [`BattleSession::set_map_ore`]. Does not change the JSON start ABI.
    pub fn start_native(
        &mut self,
        req: StartRequest,
        opening: NativeOpening<'_>,
    ) -> BattleResponse {
        self.start_native_with_spans(req, opening, &[])
    }

    /// Include the limits of bridges identified by terrain before start scripts run.
    pub fn start_native_with_spans(
        &mut self,
        req: StartRequest,
        opening: NativeOpening<'_>,
        spans: &[BridgeSite],
    ) -> BattleResponse {
        let response = self.start(req, Some(opening), spans);
        if matches!(response, BattleResponse::State { .. })
            && let Some(rules) = &self.rules
        {
            self.settlement
                .set_savour_delay(rules.general.audio_visual.savour_ticks);
        }
        response
    }

    /// Absolute turret yaw in 1/32° (0 north, 90 west, 180 south, 270 east).
    ///
    /// Resolves the unit via [`unit_by_sorted_id`] and withholds yaw when the
    /// unit fails [`unit_visible`] under the session shroud. Missing / non-turret
    /// units return `None`. Does not allocate or mutate session / DTO state.
    pub fn turret_yaw32(&self, id: u32) -> Option<u16> {
        self.turret_pose(id).map(|(yaw, _)| yaw)
    }

    /// Public appearance only. The passenger identity remains private.
    pub fn vehicle_mount(&self, id: u32) -> Option<(u16, u16)> {
        let battle = self.battle.as_ref()?;
        let unit = unit_by_sorted_id(battle.units(), id)?;
        if !unit_visible(unit, self.vision.as_ref(), battle) {
            return None;
        }
        battle.vehicle_mount(id)
    }

    pub fn vehicle_attitude(&self, id: u32) -> Option<VehicleAttitude> {
        let battle = self.battle.as_ref()?;
        let i = battle
            .units()
            .binary_search_by_key(&id, |unit| unit.id)
            .ok()?;
        if !unit_visible(&battle.units()[i], self.vision.as_ref(), battle) {
            return None;
        }
        Some(Self::chassis_sample(battle, i, id))
    }

    fn chassis_sample(battle: &Battle, i: usize, id: u32) -> VehicleAttitude {
        VehicleAttitude {
            mount: battle.vehicle_mount(id),
            contacts: battle.vehicle_surfaces_at(i),
            pitch_mrad: battle.vehicle_pitch_mrad_at(i),
            roll_mrad: battle
                .grapple_pose(id)
                .map_or_else(|| battle.hull_roll_mrad_at(i), |grip| grip.roll_mrad),
            animation: VehicleAnimation {
                placement_age: battle.placement_age_at(i),
                rotary_frame: battle.rotary_frame_at(i),
                reentry_age: battle.reentry_age_at(i),
                frame: battle.body_frame(id),
            },
        }
    }

    /// The rotation and age are exposed only for a visible mount.
    pub fn turret_pose(&self, id: u32) -> Option<(u16, u32)> {
        let battle = self.battle.as_ref()?;
        let unit = unit_by_sorted_id(battle.units(), id)?;
        if !unit_visible(unit, self.vision.as_ref(), battle) {
            return None;
        }
        battle.turret_pose(id)
    }

    /// Resolve a named campaign house once when binding presentation data.
    pub fn campaign_house_slot(&self, name: &str) -> Option<u32> {
        self.mission.as_ref()?.house_slot(name)
    }

    /// Tactical sides may contain several distinct campaign houses.
    pub fn campaign_unit_house(&self, id: u32) -> Option<u32> {
        self.mission.as_ref()?;
        self.battle.as_ref()?.mission_house(id)
    }

    /// Whether a unit on this side belongs to a house that never plays.
    pub fn passive_owner(&self, id: u32, side: u8) -> bool {
        match (self.campaign_unit_house(id), self.battle.as_ref()) {
            (Some(slot), Some(battle)) => battle.passive_house(slot),
            _ => side == SIDE_NEUTRAL,
        }
    }

    /// A visible opponent may be inspected, but its cargo is private.
    pub fn can_view_capacity(&self, owner: u8) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|b| b.allied(self.local_side, self.view_side(owner)))
    }

    fn visible_capacity_owner(&self, id: u32) -> Option<&Battle> {
        let battle = self.battle.as_ref()?;
        let unit = unit_by_sorted_id(battle.units(), id)?;
        (unit.hp > 0
            && battle.allied(self.local_side, unit.side)
            && unit_visible(unit, self.vision.as_ref(), battle))
        .then_some(battle)
    }

    /// Fixed-wing stores, including an empty load while returning to the pad.
    pub fn aircraft_ammo(&self, id: u32) -> Option<(u16, u16)> {
        let b = self.visible_capacity_owner(id)?;
        // Airstrike teams share a sortie owner but spend their fixed-wing load.
        if b.sortie_home(id).is_some() && b.airlift_stage(id).is_none() {
            b.craft_load(id)
        } else {
            b.aircraft_ammo(id)
        }
    }

    pub fn drain_deck_events(&mut self) -> impl Iterator<Item = DeckEvent> + '_ {
        self.wings.deck.drain(..)
    }

    pub fn sonic_waves(&self) -> impl Iterator<Item = (u32, u32, SonicSpan)> + '_ {
        self.battle.iter().flat_map(|b| b.sonic_waves())
    }

    /// Fields are cut off by the shroud, not by the visibility of their ends.
    pub fn magnetic_fields(&self) -> impl Iterator<Item = (u32, u32, FieldSpan)> + '_ {
        self.battle.iter().flat_map(|b| b.magnetic_fields())
    }

    pub fn attack_slot(&self, id: u32, request: &Request) -> Option<u8> {
        let battle = self.battle.as_ref()?;
        match *request {
            Request::Attack { target, .. }
            | Request::ForceAttack { target, .. }
            | Request::GroupTarget { target, .. } => battle.attack_slot(id, target),
            Request::AttackGround { x, y, .. } | Request::AttackTerrain { x, y, .. } => {
                battle.ground_attack_slot(id, x, y)
            }
            _ => None,
        }
    }

    pub fn diving(&self, id: u32) -> bool {
        self.battle.as_ref().is_some_and(|b| b.diving(id))
    }

    pub fn swimming(&self, id: u32) -> bool {
        self.battle.as_ref().is_some_and(|b| b.swimming(id))
    }

    pub fn can_sonic_rescue(&self, ids: &[u32], target: u32) -> bool {
        self.battle.as_ref().is_some_and(|b| {
            b.is_infested(target) && ids.iter().any(|&id| b.sonic_rescue(id, target))
        })
    }

    pub fn sonic_rescue(&self, ids: &[u32], target: u32) -> Option<Request> {
        let b = self.battle.as_ref()?;
        if !b.is_infested(target) {
            return None;
        }
        let ids: Vec<_> = ids
            .iter()
            .copied()
            .filter(|&id| b.sonic_rescue(id, target))
            .collect();
        (!ids.is_empty()).then_some(Request::ForceAttack { ids, target })
    }

    /// A grip is visible on its host even while the attacker's own body
    /// is absent from the unit list.
    pub fn grapple_pose(&self, id: u32) -> Option<GrapplePose> {
        let battle = self.battle.as_ref()?;
        let grip = battle.grapple_pose(id)?;
        self.visible_body(id)?;
        Some(grip)
    }

    pub fn underwater_opacity(&self, id: u32) -> u8 {
        self.battle
            .as_ref()
            .map_or(255, |b| b.underwater_opacity(id))
    }

    pub fn mobile_opacity(&self, id: u32) -> u8 {
        self.battle.as_ref().map_or(255, |b| b.mobile_opacity(id))
    }

    pub fn is_berserk(&self, id: u32) -> bool {
        self.battle.as_ref().is_some_and(|b| b.is_berserk(id))
    }

    pub fn designated_targets(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.wings.designated_targets()
    }

    /// Empty launchers can have a different hull model until a replacement is ready.
    pub fn empty_launcher(&self, id: u32) -> bool {
        self.battle
            .as_ref()
            .and_then(|b| b.rocket_rack(id))
            .is_some_and(|(ready, _, alternate)| alternate && ready == 0)
            || self.wings.empty_hull(id)
    }

    /// Public building indicators reveal counts only while the structure is visible.
    pub fn control_load(&self, id: u32) -> Option<ControlLoad> {
        let battle = self.battle.as_ref()?;
        let u = unit_by_sorted_id(battle.units(), id)?;
        if !unit_visible(u, self.vision.as_ref(), battle) {
            return None;
        }
        if !self.can_view_capacity(u.side)
            && (u.kind != KIND_BASE
                || !techno_for(&self.unit_meta, self.rules.as_ref()?, id)?.pips_draw_for_all)
        {
            return None;
        }
        battle.control_load(id)
    }

    /// Docked aircraft occupy berths even while reloading.
    pub fn docked_aircraft(&self, id: u32) -> Option<(usize, usize)> {
        let battle = self.visible_capacity_owner(id)?;
        if let Some((ready, total, _)) = battle.rocket_rack(id) {
            return Some((ready, total));
        }
        let host = techno_for(&self.unit_meta, self.rules.as_ref()?, id)?;
        let wing = host.wing.as_ref()?;
        wing.strike.is_none().then(|| self.wings.docked(id, wing))
    }

    /// Resolve type, size and vehicle status for passengers in a visible cargo row.
    /// Boarded units keep their type metadata while absent from the field.
    pub fn boarded_types<'a>(
        &'a self,
        row: &'a CargoDto,
    ) -> impl DoubleEndedIterator<Item = (&'a str, u8, bool)> + 'a {
        let rules = self
            .rules
            .as_ref()
            .filter(|_| self.visible_capacity_owner(row.carrier).is_some());
        let meta = &self.unit_meta;
        row.passengers.iter().filter_map(move |&id| {
            let ty = techno_for(meta, rules?, id)?;
            Some((
                ty.id.as_str(),
                ty.size,
                ty.kind == rera21_sim::battle::KIND_TANK,
            ))
        })
    }

    pub fn miner_view(&self, id: u32) -> Option<MinerView> {
        let battle = self.visible_capacity_owner(id)?;
        self.harvest.presentation(id, battle.tick_count())
    }

    /// Unloading changes the visible chassis even when the load is private.
    pub fn miner_unloading(&self, id: u32) -> bool {
        let Some(battle) = self.battle.as_ref() else {
            return false;
        };
        self.harvest
            .presentation(id, battle.tick_count())
            .is_some_and(|m| m.unloading)
            && self.visible_body(id).is_some()
    }

    /// A local elimination and a final team result are distinct. A surviving
    /// ally can win, but the defeated player still observes the closing turns.
    pub fn observing_skirmish_defeat(&self) -> bool {
        self.mission.is_none()
            && self.settlement.announcement().is_some()
            && self.settlement.defeated(self.local_side)
    }

    /// Local radar availability after the most recent economy change. An
    /// incomplete ruleset leaves the presentation layer's fallback intact.
    /// Scripted HUD outages remain part of the mission status.
    pub fn local_radar_online(&self) -> Option<bool> {
        if self.observing_skirmish_defeat() {
            return Some(true);
        }
        if !self.radar_configured {
            return None;
        }
        let battle = self.battle.as_ref()?;
        Some(battle.radar_enabled_with_power(battle.human_side(), self.factory.control_powered()))
    }

    /// The sidebar scales to installed building ratings, while its colors
    /// and the actual grid use current production and consumption.
    pub fn rated_power(&self) -> i32 {
        self.factory.rated_power
    }

    /// Consume the current presentation batch once, in simulation tick order.
    pub fn drain_bridge_repairs(&mut self) -> impl Iterator<Item = BridgeRepairCue> + '_ {
        self.bridge_repairs.drain(..)
    }

    /// Contacts from the last presented batch, in tick and unit order.
    pub fn drain_sensor_cues(&mut self) -> impl Iterator<Item = SensorCue> + '_ {
        self.sensor_cues.drain(..)
    }

    /// Current infantry spot used by the rendered feet and the pick target.
    pub fn infantry_sub_cell(&self, id: u32) -> Option<u8> {
        self.visible_infantry(id)?.unit_sub_cell(id)
    }

    fn visible_infantry(&self, id: u32) -> Option<&rera21_sim::battle::Battle> {
        let battle = self.battle.as_ref()?;
        let unit = unit_by_sorted_id(battle.units(), id)?;
        if unit.kind != rera21_sim::battle::KIND_INFANTRY
            || !unit_visible(unit, self.vision.as_ref(), battle)
        {
            return None;
        }
        Some(battle)
    }

    /// Fetch the spot and the walk clock under the same visibility check.
    pub fn infantry_step(&self, id: u32) -> Option<(u8, Option<(u32, u8)>)> {
        let battle = self.visible_infantry(id)?;
        Some((
            battle.unit_sub_cell(id).unwrap_or_default(),
            battle.walk_action(id),
        ))
    }

    /// Current and upcoming ground offsets for one visible drive track.
    pub fn drive_offsets_256(&self, id: u32) -> Option<[(i16, i16); 2]> {
        self.visible_body(id)?.drive_offsets_256(id)
    }

    pub fn drive_samples(&self, id: u32) -> Option<DriveSamples> {
        self.visible_body(id)?.drive_samples(id)
    }

    /// Falling actors have left the deck but never occupy the aircraft layer.
    pub fn visible_bridge_falls(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.battle.iter().flat_map(move |battle| {
            battle.bridge_falls().filter_map(move |id| {
                let u = unit_by_sorted_id(battle.units(), id)?;
                unit_visible(u, self.vision.as_ref(), battle)
                    .then_some((id, battle.bridge_fall_height(id)?))
            })
        })
    }

    pub fn visible_charge_flashes(&self) -> impl Iterator<Item = u32> + '_ {
        self.battle
            .iter()
            .flat_map(Battle::flashing_charges)
            .filter(|&id| self.visible_body(id).is_some())
    }

    /// Surface hover never changes which weapons can target this vehicle.
    pub fn visible_hover_clearances(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.battle.iter().flat_map(move |battle| {
            battle.hover_clearances().filter(move |&(id, height)| {
                height > 0
                    && unit_by_sorted_id(battle.units(), id)
                        .is_some_and(|u| u.hp > 0 && unit_visible(u, self.vision.as_ref(), battle))
            })
        })
    }

    pub fn bridge_shadow_at(&self, x: i32, y: i32) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|b| b.bridge_shadow_at(x, y))
    }

    /// Large composites use a separate depth gradient near an elevated
    /// span. Query the drawn cell, since the simulation may reserve ahead.
    pub fn split_bridge_model(&self, id: u32, x: i32, y: i32) -> bool {
        let Some(battle) = self.battle.as_ref() else {
            return false;
        };
        if !battle
            .quarters(id)
            .is_some_and(|q| q.too_big_to_fit_under_bridge)
        {
            return false;
        }
        let Some(grid) = battle.terrain_grid() else {
            return false;
        };
        grid.get(x, y).is_some_and(|c| c.is_high_bridge())
            || [
                (x, y - 1, true),
                (x, y + 1, true),
                (x - 1, y, false),
                (x + 1, y, false),
            ]
            .into_iter()
            .any(|(cx, cy, along_x)| {
                grid.get(cx, cy)
                    .is_some_and(|c| c.is_high_bridge() && c.bridge_along_x == Some(along_x))
            })
    }

    pub fn surface_position(&self, id: u32) -> Option<([i32; 3], bool)> {
        self.visible_body(id)?.surface_position(id)
    }

    /// Visible flight action and frame. Repeated drawing and picking are read-only.
    pub fn flight_infantry_pose(&self, id: u32) -> Option<(bool, u32)> {
        let battle = self.battle.as_ref()?;
        let pose = battle.flight_infantry_pose(id)?;
        self.visible_body(id)?;
        Some(pose)
    }

    /// Body direction overriding a walking or idle infantry sprite.
    pub fn infantry_body_yaw32(&self, id: u32) -> Option<u16> {
        let battle = self.battle.as_ref()?;
        let yaw = battle.infantry_body_yaw32(id)?;
        self.visible_body(id)?;
        Some(yaw)
    }

    /// Absolute vehicle hull angle, including turns before the next movement step.
    pub fn body_yaw32(&self, id: u32) -> Option<u16> {
        let battle = self.visible_body(id)?;
        battle.airframe_yaw32(id).or_else(|| battle.body_yaw32(id))
    }

    /// Visible chassis direction shared by hit testing and drawing.
    pub fn render_body_yaw32(&self, id: u32) -> Option<u16> {
        let battle = self.visible_body(id)?;
        battle
            .airframe_yaw32(id)
            .or_else(|| battle.render_body_yaw32(id))
    }

    /// Project only visible bodies. An embarked controller uses its host's
    /// visible position without exposing a passenger identity.
    pub fn visible_permanent_control(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.battle.iter().flat_map(move |b| {
            b.permanent_control()
                .filter(move |&(id, _)| self.visible_body(id).is_some() && !b.is_controlled(id))
        })
    }

    /// An attachment belongs to its visible target. Only expose the link
    /// origin when its carrier is separately visible to this viewer.
    pub fn visible_control_markers(&self) -> impl Iterator<Item = (Option<u32>, u32, u32)> + '_ {
        self.battle.iter().flat_map(move |b| {
            b.timed_control_links()
                .filter_map(move |(owner, target, age)| {
                    self.visible_body(target)?;
                    let source = if unit_by_sorted_id(b.units(), owner).is_some() {
                        Some(owner)
                    } else {
                        b.open_transporter(owner)
                    };
                    Some((
                        source.filter(|&id| self.visible_body(id).is_some()),
                        target,
                        age,
                    ))
                })
        })
    }

    pub fn visible_control_links(&self) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
        self.visible_control_markers()
            .filter_map(|(source, target, age)| Some((source?, target, age)))
    }

    /// Selection and the brief capture flash paint over shroud without
    /// granting vision, attaching a ring to a hidden body or making it pickable.
    pub fn control_arcs<'a>(
        &'a self,
        selected: &'a [u32],
        flash: Option<u32>,
        ports: &'a mut HashMap<u32, usize>,
    ) -> impl Iterator<Item = ControlArc<'a>> + 'a {
        ports.clear();
        self.battle
            .iter()
            .flat_map(|b| b.timed_control_links().map(move |(o, t, a)| (b, o, t, a)))
            .filter_map(move |(battle, owner, target, age)| {
                let source = if unit_by_sorted_id(battle.units(), owner).is_some() {
                    owner
                } else {
                    battle.open_transporter(owner)?
                };
                // Ports follow capture order even when a preceding arc is hidden.
                let next = ports.entry(source).or_default();
                let port = *next;
                *next += 1;
                if selected.binary_search(&source).is_err()
                    && !flash.is_some_and(|frames| {
                        age < frames || selected.binary_search(&target).is_ok()
                    })
                {
                    return None;
                }
                let point = |id| {
                    let mut position = battle.surface_position(id)?.0;
                    position[2] = position[2].saturating_add_unsigned(battle.air_height(id));
                    Some(ControlEndpoint {
                        visible_id: self.visible_body(id).map(|_| id),
                        type_id: self
                            .unit_meta
                            .get(&id)
                            .and_then(|m| m.type_id.as_deref())
                            .unwrap_or_default(),
                        position,
                        building: unit_by_sorted_id(battle.units(), id)?.kind == KIND_BASE,
                    })
                };
                Some(ControlArc {
                    start: point(source)?,
                    end: point(target)?,
                    owner: (
                        self.view_side(unit_by_sorted_id(battle.units(), source)?.side),
                        battle.mission_house(source),
                    ),
                    port,
                    hull: battle
                        .airframe_yaw32(source)
                        .or_else(|| battle.render_body_yaw32(source))
                        .or_else(|| battle.infantry_body_yaw32(source)),
                    turret: battle.turret_yaw32(source),
                })
            })
    }

    pub fn visible_drains(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.visible_timed_drains().map(|(from, to, _)| (from, to))
    }

    /// A link retains its age while outside the viewer's sight.
    pub fn visible_timed_drains(&self) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
        self.battle.iter().flat_map(move |b| {
            b.timed_drain_links().filter(move |&(owner, target, _)| {
                self.visible_body(owner).is_some() && self.visible_body(target).is_some()
            })
        })
    }

    pub fn has_psychic_coverage(&self) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|b| b.has_psychic_coverage(self.actor()))
    }

    pub fn visible_psychic_aim(&self, source: u32) -> Option<[i32; 3]> {
        let point = self.battle.as_ref()?.psychic_intent(self.actor(), source)?;
        self.visible_body(source)?;
        Some(point)
    }

    pub fn unit_offline(&self, id: u32) -> bool {
        self.battle.as_ref().is_some_and(|b| b.is_power_offline(id))
            && self.visible_body(id).is_some()
    }

    /// A new recruit that has not stepped out of its producer yet. It cannot
    /// be selected.
    pub fn recruit_inside(&self, id: u32) -> bool {
        self.battle.as_ref().is_some_and(|b| b.recruit_inside(id))
    }

    /// Visible infantry covered by the passenger and canopy animation.
    pub fn parachuting(&self, id: u32) -> bool {
        self.battle.as_ref().is_some_and(|b| {
            b.units()
                .binary_search_by_key(&id, |u| u.id)
                .is_ok_and(|i| {
                    b.parachuting_at(i)
                        && unit_visible_at(&b.units()[i], i, self.vision.as_ref(), b)
                })
        })
    }

    pub fn aircraft_airborne(&self, id: u32) -> bool {
        self.visible_body(id)
            .is_some_and(|b| b.aircraft_airborne(id))
    }

    fn visible_body(&self, id: u32) -> Option<&Battle> {
        let battle = self.battle.as_ref()?;
        let units = battle.units();
        let i = Unit::index_in_sorted(units, id)?;
        unit_visible_at(&units[i], i, self.vision.as_ref(), battle).then_some(battle)
    }

    pub fn locomotion_active(&self, id: u32) -> bool {
        self.visible_body(id)
            .is_some_and(|battle| battle.locomotion_active(id))
    }

    /// Scripted hull yaw in 1/32° when a ForceFacing turn actually changed facing.
    ///
    /// Same visibility gate as [`BattleSession::turret_yaw32`]: hidden / fogged
    /// units never leak yaw. Forwards to [`Battle::scripted_body_yaw32`].
    pub fn scripted_body_yaw32(&self, id: u32) -> Option<u16> {
        self.visible_body(id)?.scripted_body_yaw32(id)
    }

    /// A reverse build and a sale release the active structure channel.
    pub fn building_operational(&self, id: u32, needs_engineer: bool) -> Option<bool> {
        let battle = self.visible_body(id)?;
        let working = battle.building_operational(id, needs_engineer)?;
        Some(working && !self.folding(id))
    }

    /// Supply of the animations attached to a visible structure. A Floating
    /// Disc stops the work of its victim but not these animations.
    pub fn structure_supplied(&self, id: u32, needs_engineer: bool) -> Option<bool> {
        let supplied = self
            .visible_body(id)?
            .building_supplied(id, needs_engineer)?;
        Some(supplied && !self.folding(id))
    }

    fn folding(&self, id: u32) -> bool {
        self.sale_animation(id).is_some() || self.packing.iter().any(|p| p.id == id)
    }

    /// The house of a visible structure lost all generator output to a spy, its
    /// own Force Shield or a drained generator. A shortage does not count.
    pub fn structure_blacked_out(&self, id: u32) -> Option<bool> {
        let battle = self.visible_body(id)?;
        let side = unit_by_sorted_id(battle.units(), id)?.side;
        let frames = if side == battle.human_side() {
            self.factory.blackout_frames()
        } else if let Some(slot) = battle.mission_house(id) {
            return Some(battle.mission_blacked_out(slot) || battle.grid_drained(side));
        } else {
            self.opponents
                .iter()
                .find(|o| o.side() == side)
                .map_or(0, |o| o.blackout_frames())
        };
        Some(frames > 0 || battle.grid_drained(side))
    }

    /// In-progress kind-2 buildup `(elapsed, total)` sim ticks, if any.
    ///
    /// Resolves via [`unit_by_sorted_id`] and withholds when the unit fails
    /// [`unit_visible`] under the session shroud. Forwards to [`Battle::buildup`]
    /// otherwise (preset / ready / missing → `None`). Host-local; not on the
    /// network request surface.
    pub fn buildup(&self, id: u32) -> Option<(u32, u32)> {
        let battle = self.battle.as_ref()?;
        let unit = unit_by_sorted_id(battle.units(), id)?;
        if !unit_visible(unit, self.vision.as_ref(), battle) {
            return None;
        }
        battle.buildup(id)
    }

    /// Active ground war-factory delivery `(vehicle_id, elapsed_ticks)` for `id`.
    ///
    /// Forwards to [`Battle::factory_delivery`]. Missing battle / idle factory →
    /// `None`. Display-only; not on the network request surface.
    pub fn factory_delivery(&self, id: u32) -> Option<(u32, u32)> {
        self.battle.as_ref()?.factory_delivery(id)
    }

    pub fn factory_roof_open(&self, id: u32) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|b| b.factory_roof_open(id))
    }

    /// Carrying a load or digging, with a deterministic per-action age.
    pub fn worker_animation(&self, id: u32) -> Option<(bool, u32)> {
        let phase = self.harvest.worker_animation(self.battle.as_ref()?, id)?;
        self.visible_body(id)?;
        Some(phase)
    }

    pub fn facility_pose(&self, id: u32) -> Option<FacilityPose<'_>> {
        let battle = self.battle.as_ref()?;
        if let Some((active, age)) = self.service_arm(id) {
            return Some(FacilityPose::Repair(active, age));
        }
        if let Some((open, elapsed)) = self.support.housing(id, battle.tick_count()) {
            let unit = unit_by_sorted_id(battle.units(), id)?;
            return unit_visible(unit, self.vision.as_ref(), battle)
                .then_some(FacilityPose::SuperWeapon { open, elapsed });
        }
        let q = battle.quarters(id)?;
        if q.infantry_absorb {
            let unit = unit_by_sorted_id(battle.units(), id)?;
            if !unit_visible(unit, self.vision.as_ref(), battle) {
                return None;
            }
            let loaded = self.facilities.absorber_loaded(id, &self.unit_meta)?;
            let now = battle.tick_count();
            let (loaded, started) = match q.empty_layer_at {
                Some(visit) if !loaded && now >= visit => (false, Some(visit)),
                Some(_) => (true, q.facility_start),
                None => (loaded, q.facility_start),
            };
            let elapsed = started.map(|start| now.saturating_sub(start));
            return Some(FacilityPose::Absorber { loaded, elapsed });
        }
        let elapsed = battle.tick_count().saturating_sub(q.facility_start?);
        let unit = unit_by_sorted_id(battle.units(), id)?;
        if !unit_visible(unit, self.vision.as_ref(), battle) {
            return None;
        }
        if q.grinding {
            return Some(FacilityPose::Recycle(elapsed));
        }
        if q.bunker {
            let parked = battle.bunker_wall_pose(id);
            let departing = parked
                .is_none()
                .then(|| battle.departing_vehicle(id))
                .flatten();
            let Some(berth) = parked.or(departing) else {
                return Some(FacilityPose::Berth {
                    vehicle: None,
                    hull: 0,
                    mount: None,
                    elapsed,
                    departing: None,
                });
            };
            let vehicle = self.unit_meta.get(&berth.vehicle)?.type_id.as_deref()?;
            return Some(FacilityPose::Berth {
                vehicle: Some(vehicle),
                hull: berth.hull,
                mount: berth.mount,
                elapsed,
                departing: departing.map(|p| p.vehicle),
            });
        }
        None
    }

    pub fn vehicle_between_walls(&self, id: u32) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|b| b.vehicle_between_walls(id))
    }

    pub fn in_tank_berth(&self, id: u32) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|battle| battle.bunker_host(id).is_some())
    }

    pub fn grounded_emplacement(&self, ids: &[u32]) -> bool {
        matches!(ids, [id] if self.battle.as_ref().is_some_and(|b| b.grounded_emplacement(*id)))
    }

    pub fn full_control_reticle(&self, ids: &[u32], target: u32) -> bool {
        matches!(ids, [id] if self.battle.as_ref().is_some_and(|b| b.full_control_reticle(*id, target)))
    }

    /// Only a homogeneous battery of fixed guns owns the group pointer.
    /// A mobile escort or a deployed infantryman retains its own actions.
    pub fn fixed_selection(&self, ids: &[u32]) -> Option<FixedFire> {
        let (&first, rest) = ids.split_first()?;
        let kind = self.fixed_fire(first)?;
        (rest.is_empty()
            || (kind == FixedFire::Emplacement
                && rest.iter().all(|&id| self.fixed_fire(id) == Some(kind))))
        .then_some(kind)
    }

    pub fn fixed_fire(&self, id: u32) -> Option<FixedFire> {
        self.battle.as_ref()?.fixed_fire(id)
    }

    pub fn service_arm(&self, id: u32) -> Option<(bool, u32)> {
        let battle = self.battle.as_ref()?;
        let phase = battle.service_arm(id)?;
        let unit = unit_by_sorted_id(battle.units(), id)?;
        unit_visible(unit, self.vision.as_ref(), battle).then_some(phase)
    }

    /// Windup animation age of a visible tower, including support weapons.
    pub fn prism_charge_elapsed(&self, id: u32) -> Option<u32> {
        let battle = self.battle.as_ref()?;
        let age = battle.prism_charge_elapsed(id)?;
        let unit = unit_by_sorted_id(battle.units(), id)?;
        unit_visible(unit, self.vision.as_ref(), battle).then_some(age)
    }

    /// The same local phase is used for both sprite drawing and opaque picks.
    pub fn prism_head(&self, id: u32) -> Option<PrismHead> {
        let battle = self.battle.as_ref()?;
        let head = if let Some(elapsed) = battle.prism_charge_elapsed(id) {
            PrismHead::Charging(elapsed)
        } else {
            PrismHead::Rotating(battle.prism_rotation_elapsed(id)?)
        };
        let unit = unit_by_sorted_id(battle.units(), id)?;
        unit_visible(unit, self.vision.as_ref(), battle).then_some(head)
    }

    /// Elapsed sim ticks since the latest successful building-place delivery.
    ///
    /// A construction yard starts on placement. Naval yards enter their
    /// production sequence on the step following a launch, independently.
    pub fn building_delivery_elapsed(&self, id: u32) -> Option<u32> {
        if self
            .building_delivery
            .is_none_or(|(producer, _)| producer != id)
        {
            return self
                .factory
                .shipyard_delivery_elapsed(id, self.battle.as_ref()?.tick_count());
        }
        let &(factory_id, start_tick) = self.building_delivery.as_ref()?;
        if factory_id != id {
            return None;
        }
        let battle = self.battle.as_ref()?;
        let unit = unit_by_sorted_id(battle.units(), id)?;
        if unit.side != battle.human_side() || unit.hp <= 0 || unit.kind != 2 {
            return None;
        }
        if battle.buildup(id).is_some() {
            return None;
        }
        let tid = self.unit_meta.get(&id)?.type_id.as_deref()?;
        let techno = self.rules.as_ref()?.get(tid)?;
        if !techno.factory.eq_ignore_ascii_case("BuildingType") {
            return None;
        }
        Some(battle.tick_count().saturating_sub(start_tick))
    }

    /// Host-local chrono screen phase `(start_tick, age, duration)` for rendering.
    ///
    /// Campaign action 127 only. Age is the live sim tick minus `start_tick`.
    /// Returns `Some` solely while `duration > 0` and `0 <= age < 2 * duration + 45`
    /// (wide-int bound). Idle / skirmish / inactive / expired → `None`. Does not
    /// mutate mission status, timers, or input locks. Not on the network surface.
    pub fn chrono_screen_phase(&self) -> Option<(u32, u32, u32)> {
        let battle = self.battle.as_ref()?;
        let mission = self.mission.as_ref()?;
        mission.chrono_screen_phase(battle.tick_count())
    }

    /// Whether map cell `(x, y)` is explored for place preview / submission.
    ///
    /// No live battle, negative, or out-of-bounds → `false`. Active session with
    /// shroud off → `true` for every in-map cell. With shroud on, forwards to
    /// [`VisionState::is_explored`] without allocating.
    pub fn explored_cell(&self, x: i32, y: i32) -> bool {
        if self.battle.is_none() {
            return false;
        }
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return false;
        }
        match self.vision.as_ref() {
            None => true,
            Some(vision) => vision.is_explored(x, y),
        }
    }

    /// Potential deck anchors omitted from the initial map overlay pack.
    pub fn bridge_gaps(&self) -> impl Iterator<Item = (i32, i32, u16, u8)> + '_ {
        self.battle
            .iter()
            .flat_map(|battle| battle.field_bridge_gaps())
    }

    pub fn live_crates(&self) -> &[rera21_sim::battle::FieldCrate] {
        self.battle.as_ref().map_or(&[], |b| b.field_crates())
    }

    pub fn bridge_overlay(&self, x: i32, y: i32) -> Option<(u16, u8, bool)> {
        self.battle.as_ref()?.field_bridge_overlay(x, y)
    }

    pub fn bridge_height(&self, x: i32, y: i32) -> Option<u8> {
        let cell = self.battle.as_ref()?.terrain_grid()?.get(x, y)?;
        cell.bridge_land.map(|_| cell.bridge_elev)
    }

    /// The high bridge over a cell, including the strip behind the road.
    pub fn high_bridge(&self, x: i32, y: i32) -> Option<HighBridge> {
        let cell = self.battle.as_ref()?.terrain_grid()?.get(x, y)?;
        cell.is_high_bridge().then_some(HighBridge {
            along_x: cell.bridge_along_x,
            road: cell.bridge_land.is_some(),
        })
    }

    /// Render the bridge deck only for a unit actually travelling on it.
    pub fn deck_elevation(&self, id: u32, x: i32, y: i32) -> u8 {
        self.battle
            .as_ref()
            .map_or(0, |battle| deck_lift(battle, id, x, y))
    }

    pub fn radiation_revision(&self) -> u64 {
        self.battle.as_ref().map_or(0, Battle::radiation_revision)
    }

    pub fn radiation_light(&self) -> Option<([u8; 3], u16, u16)> {
        let rad = &self.rules.as_ref()?.general.radiation;
        Some((rad.color, rad.level_max.max(1), rad.light_factor_1000))
    }

    pub fn radiation_active(&self) -> bool {
        self.battle.as_ref().is_some_and(Battle::radiation_active)
    }

    pub fn radiation_at(&self, x: i32, y: i32) -> u16 {
        self.battle.as_ref().map_or(0, |b| b.rad_level_at(x, y))
    }

    pub fn charge_duration(&self) -> u32 {
        self.rules
            .as_ref()
            .map_or(0, |r| r.general.combat.ivan_timed_delay)
    }

    /// The same sight filter used by the countdown overlay, applied to the
    /// sparse charge list instead of probing every world entity each frame.
    pub fn visible_charges(&self) -> impl Iterator<Item = (u32, i32, i32)> + '_ {
        self.battle.iter().flat_map(move |b| {
            b.detected_ivan_targets().filter_map(move |id| {
                let unit = unit_by_sorted_id(b.units(), id)?;
                unit_visible(unit, self.vision.as_ref(), b).then_some((id, unit.x, unit.y))
            })
        })
    }

    pub fn charge_ticks(&self, id: u32) -> Option<u32> {
        let b = self.battle.as_ref()?;
        let ticks = b.visible_ivan_ticks(id)?;
        let unit = unit_by_sorted_id(b.units(), id)?;
        unit_visible(unit, self.vision.as_ref(), b).then_some(ticks)
    }

    /// A visible occupiable building shows its garrison to all sides. Read
    /// only real occupants, in arrival order, excluding reserved walk-in slots.
    pub fn shelter_occupants<'a>(
        &'a self,
        id: u32,
        cargo: &'a [CargoDto],
    ) -> Option<(u8, impl Iterator<Item = Option<&'a str>> + 'a)> {
        let battle = self.battle.as_ref()?;
        let unit = unit_by_sorted_id(battle.units(), id)?;
        if unit.kind != KIND_BASE || !unit_visible(unit, self.vision.as_ref(), battle) {
            return None;
        }
        let capacity = battle.quarters(id)?.capacity;
        if capacity == 0 {
            return None;
        }
        let row = cargo
            .binary_search_by_key(&id, |row| row.carrier)
            .ok()
            .map(|i| &cargo[i]);
        let occupants = row
            .into_iter()
            .flat_map(|row| row.passengers.iter())
            .map(move |rider| {
                self.unit_meta
                    .get(rider)
                    .and_then(|meta| meta.type_id.as_deref())
            });
        Some((capacity, occupants))
    }

    pub fn occupied_shelter(&self, target: u32) -> bool {
        self.battle.as_ref().is_some_and(|b| {
            b.is_shelter(target)
                && player_owned(b, &[target])
                && b.passengers_of(target).any(|u| u.hp > 0)
        })
    }

    pub fn repair_only_selection(&self, ids: &[u32]) -> bool {
        !ids.is_empty()
            && self
                .battle
                .as_ref()
                .is_some_and(|b| ids.iter().all(|&id| b.player_repair_weapon(id)))
    }

    pub fn is_player_engineer(&self, id: u32) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|b| b.is_player_engineer(id))
    }

    /// Friendly structures, neutral shelters and bridge huts use the service
    /// cursor even when at full health. Other houses use the capture cursor.
    pub fn engineer_service_site(&self, ids: &[u32], target: u32) -> bool {
        self.battle.as_ref().is_some_and(|battle| {
            battle.engineer_service_site(ids, target)
                && unit_by_sorted_id(battle.units(), target)
                    .is_some_and(|u| unit_visible(u, self.vision.as_ref(), battle))
        })
    }

    /// Scenery with `Selectable=no` can be a target but never an inspected object.
    pub fn inspectable(&self, target: u32) -> bool {
        self.rules
            .as_ref()
            .and_then(|rules| techno_for(&self.unit_meta, rules, target))
            .is_none_or(|techno| techno.marquee != Some(false))
    }

    pub fn mobile_selection(&self, ids: &[u32]) -> bool {
        self.battle.as_ref().is_some_and(|b| {
            ids.iter().any(|&id| {
                unit_by_sorted_id(b.units(), id).is_some_and(|u| u.kind != KIND_BASE && u.hp > 0)
            })
        })
    }

    /// Unexplored cells use the generic move pointer. On revealed ground a
    /// single member supplies the cursor, but each member decides whether to walk.
    pub fn deployment_blocks_pointer(&self, ids: &[u32], x: i32, y: i32) -> bool {
        self.explored_cell(x, y)
            && self.battle.as_ref().is_some_and(|battle| {
                battle
                    .cell_pointer_member(ids, x, y)
                    .is_some_and(|id| battle.infantry_holds_ground(id))
            })
    }

    /// Keep selection order for formation ties and voice feedback.
    pub fn retain_ground_movers(&self, ids: &mut Vec<u32>) {
        if let Some(battle) = &self.battle {
            ids.retain(|&id| {
                (self.humans.is_empty() || battle.player_controls(id))
                    && !battle.infantry_holds_ground(id)
            });
        }
    }

    pub fn boarding_approach(&self, ids: &[u32], target: u32) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|battle| ids.iter().any(|&id| battle.boarding_into(id, target)))
    }

    pub fn boarding_refused(&self, ids: &[u32], target: u32) -> bool {
        let (Some(battle), Some(rules)) = (self.battle.as_ref(), self.rules.as_ref()) else {
            return false;
        };
        let Some(host) = techno_for(&self.unit_meta, rules, target) else {
            return false;
        };
        if host.passengers == 0
            || ids.contains(&target)
            || !player_owned(battle, ids)
            || !unit_by_sorted_id(battle.units(), target)
                .is_some_and(|u| unit_visible(u, self.vision.as_ref(), battle))
        {
            return false;
        }
        let riders = ids
            .iter()
            .filter_map(|&id| Some((id, techno_for(&self.unit_meta, rules, id)?.size)));
        battle.boarding_refused(target, host.passengers, host.size_limit, riders)
    }

    pub fn attack_pointer(&self, ids: &[u32], target: u32) -> Option<MemberAction> {
        let action = self.battle.as_ref()?.attack_pointer(ids, target)?;
        if action == MemberAction::Sabotage
            && ids.len() > 1
            && !self.demolition_approach(ids, target)
        {
            return Some(MemberAction::Fire);
        }
        Some(action)
    }

    pub fn demolition_approach(&self, ids: &[u32], target: u32) -> bool {
        !ids.is_empty()
            && self.battle.as_ref().is_some_and(|battle| {
                ids.iter()
                    .all(|&id| battle.approaches_for_demolition(id, target))
            })
    }

    pub fn can_attack(&self, ids: &[u32], target: u32) -> bool {
        let Some(battle) = self.battle.as_ref() else {
            return false;
        };
        unit_by_sorted_id(battle.units(), target).is_some_and(|unit| {
            unit_visible(unit, self.vision.as_ref(), battle)
                && battle.can_player_attack(ids, target)
        })
    }

    fn group_selection(&self, ids: &[u32], target: u32) -> Option<&Battle> {
        let battle = self.battle.as_ref()?;
        let tgt = unit_by_sorted_id(battle.units(), target)?;
        (valid_ids_len(ids)
            && tgt.hp > 0
            && unit_visible(tgt, self.vision.as_ref(), battle)
            && player_owned(battle, ids))
        .then_some(battle)
    }

    /// Called after resolving a valid attack action for a visible object.
    pub fn attack_in_reach(&self, ids: &[u32], target: u32) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|b| b.attack_in_reach(ids, target))
    }

    pub fn can_move_over(&self, ids: &[u32], target: u32) -> bool {
        self.group_selection(ids, target)
            .is_some_and(|b| b.can_move_over(ids, target))
    }

    pub fn can_force_attack(&self, ids: &[u32], target: u32) -> bool {
        self.group_selection(ids, target)
            .is_some_and(|b| b.can_force_attack(ids, target))
    }

    pub fn ground_attack_reach(&self, ids: &[u32], x: i32, y: i32) -> Option<bool> {
        self.battle.as_ref()?.ground_attack_reach(ids, x, y)
    }

    fn force_attack(&mut self, mut ids: Vec<u32>, focus: OrderFocus) -> BattleResponse {
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        if !valid_ids_len(&ids) || !player_owned(battle, &ids) {
            return BattleResponse::error("invalid_request");
        }
        match focus {
            OrderFocus::Unit { id }
                if unit_by_sorted_id(battle.units(), id)
                    .is_some_and(|t| unit_visible(t, self.vision.as_ref(), battle)) =>
            {
                ids.retain(|&unit| battle.can_force_attack(&[unit], id));
            }
            OrderFocus::Cell { x, y } => {
                ids.retain(|&unit| battle.ground_attack_reach(&[unit], x, y).is_some());
            }
            _ => return BattleResponse::error("invalid_request"),
        }
        let Some(&unit) = ids.first() else {
            return BattleResponse::error("invalid_request");
        };
        let result = orders::dispatch_order(
            battle,
            &ids,
            OrderSpec::immediate(OrderKind::ForceAttack, focus),
            self.width,
            self.height,
        );
        if let Some(code) = result.err() {
            return BattleResponse::error(code);
        }
        let tick = battle.tick_count();
        self.harvest.interrupt(&ids, tick);
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(&ids);
        }
        let control = ids.iter().any(|&id| battle.uses_control_weapon(id));
        self.feedback
            .record_order(OrderKind::ForceAttack, tick, unit, focus, control);
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    pub fn has_house_entry_rules(&self, target: u32) -> bool {
        use rera21_sim::battle::BuildingUse;
        self.battle.as_ref().is_some_and(|battle| {
            // An allied bunker can still receive an approach order when
            // its owner cannot be commanded by this player.
            battle.quarters(target).is_some_and(|q| q.bunker)
                || matches!(
                    battle.facility_kind(target),
                    Some(BuildingUse::Service | BuildingUse::BioReactor)
                )
        })
    }

    pub fn group_pointer(&self, ids: &[u32], target: u32) -> Option<MemberAction> {
        self.group_selection(ids, target)?
            .group_pointer(ids, target)
    }

    fn group_target(&mut self, ids: Vec<u32>, target: u32) -> BattleResponse {
        if self.group_selection(&ids, target).is_none() {
            return BattleResponse::error("invalid_request");
        }
        let battle = self.battle.as_mut().expect("validated battle");
        // The simulation resolves the current pointer and validates each
        // recipient once, without a second ranking pass on release.
        let recipients = battle.order_group_target(ids, target);
        if let Some(&first) = recipients.first() {
            let tick = battle.tick_count();
            self.harvest.interrupt(&recipients, tick);
            if let Some(mission) = self.mission.as_mut() {
                mission.detach_orders(&recipients);
            }
            // Never acknowledge a rejected member. Mixed attacks still have
            // exactly one voice response, including mind-control weapons.
            let mut shooters = recipients.iter().copied().filter(|&id| {
                battle.player_order_target(id) == Some(OrderTarget::Attack { target })
            });
            if let Some(unit) = shooters.next() {
                let control = core::iter::once(unit)
                    .chain(shooters)
                    .any(|id| battle.uses_control_weapon(id));
                self.feedback.record_order(
                    OrderKind::Attack,
                    tick,
                    unit,
                    OrderFocus::Unit { id: target },
                    control,
                );
            } else if battle.player_interaction_target(first) == Some(target) {
                self.feedback.record_order(
                    OrderKind::Occupy,
                    tick,
                    first,
                    OrderFocus::Unit { id: target },
                    false,
                );
            }
            self.refresh_session_vision();
        }
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    /// Resolve a special click using live rules. No path queries or order mutation here.
    pub fn contextual_order(&self, ids: &[u32], target: u32) -> Option<Request> {
        let battle = self.battle.as_ref()?;
        let tgt = unit_by_sorted_id(battle.units(), target)?;
        if !valid_ids_len(ids)
            || !player_owned(battle, ids)
            || tgt.hp <= 0
            || !unit_visible(tgt, self.vision.as_ref(), battle)
        {
            return None;
        }
        if battle.disarm_cursor(ids, target) {
            let responders: Vec<_> = ids
                .iter()
                .copied()
                .filter(|&id| battle.can_disarm_charge(id, target))
                .collect();
            return (!responders.is_empty()).then_some(Request::DisarmCharge {
                ids: responders,
                target,
            });
        }
        if ids == [target] {
            if self.occupied_shelter(target) || battle.can_exit_facility(target) {
                return Some(Request::Unload { id: target });
            }
            return (battle.bunker_host(target).is_some() || battle.can_toggle_stance(target))
                .then_some(Request::Deploy { id: target });
        }
        if let [id] = ids
            && battle.can_plant_charge(*id, target)
        {
            return Some(Request::PlantCharge { id: *id, target });
        }
        // In a mission each repairer's house can have its own treaties.
        if tgt.kind != KIND_BASE
            && (battle.is_campaign() || battle.orders_allied(battle.human_side(), tgt.side))
        {
            let repairers: Vec<_> = ids
                .iter()
                .copied()
                .filter(|&id| battle.can_repair_target(id, target))
                .collect();
            if !repairers.is_empty() {
                return Some(Request::RepairTarget {
                    ids: repairers,
                    target,
                });
            }
        }
        if tgt.kind == rera21_sim::battle::KIND_TANK && !ids.contains(&target) {
            let rules = self.rules.as_ref()?;
            let host = techno_for(&self.unit_meta, rules, target)?;
            let riders = ids
                .iter()
                .filter_map(|&id| Some((id, techno_for(&self.unit_meta, rules, id)?.size)));
            let ids = battle.boarding_candidates(target, host.passengers, host.size_limit, riders);
            return (!ids.is_empty()).then_some(Request::Board { ids, target });
        }
        if tgt.kind == KIND_BASE {
            if let Some(order) = self.mining_dock_order(ids, target) {
                return Some(order);
            }
            for &id in ids {
                if battle.visible_ivan_ticks(target).is_none() {
                    match battle.engineer_target(id, target) {
                        Some(true) => return Some(Request::Capture { id, target }),
                        Some(false) => return Some(Request::EngineerRepair { id, target }),
                        None => {}
                    }
                }
                if battle.can_infiltrate(id, target) {
                    return Some(Request::Infiltrate { id, target });
                }
                if battle.can_demolish(id, target) {
                    return Some(Request::Demolish { id, target });
                }
            }
            if let Some(ids) = battle.facility_entrants(ids, target) {
                return Some(Request::EnterFacility { ids, target });
            }
        }
        None
    }

    fn plant_timed_charge(&mut self, id: u32, target: u32) -> BattleResponse {
        if !matches!(
            self.contextual_order(&[id], target),
            Some(Request::PlantCharge { .. })
        ) {
            return BattleResponse::error("invalid_charge");
        }
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        if battle.order_place_bomb(&[id], target, false) == 0 {
            return BattleResponse::error("invalid_charge");
        }
        self.harvest.interrupt(&[id], battle.tick_count());
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(&[id]);
        }
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn disarm_charge(&mut self, ids: &[u32], target: u32) -> BattleResponse {
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        if !valid_ids_len(ids)
            || !player_owned(battle, ids)
            || !unit_by_sorted_id(battle.units(), target)
                .is_some_and(|unit| unit_visible(unit, self.vision.as_ref(), battle))
        {
            return BattleResponse::error("invalid_disarm");
        }
        let tick = battle.tick_count();
        let accepted = battle.order_disarm_charge(ids, target);
        if accepted.is_empty() {
            return BattleResponse::error("invalid_disarm");
        }
        self.harvest.interrupt(accepted, tick);
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(accepted);
        }
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn repair_target(&mut self, ids: &[u32], target: u32) -> BattleResponse {
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        if !valid_ids_len(ids)
            || !player_owned(battle, ids)
            || !unit_by_sorted_id(battle.units(), target)
                .is_some_and(|t| unit_visible(t, self.vision.as_ref(), battle))
        {
            return BattleResponse::error("invalid_repair");
        }
        let tick = battle.tick_count();
        let accepted = battle.order_repair_target(ids, target);
        if accepted.is_empty() {
            return BattleResponse::error("invalid_repair");
        }
        self.harvest.interrupt(accepted, tick);
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(accepted);
        }
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn service_with_engineer(&mut self, id: u32, target: u32) -> BattleResponse {
        if !matches!(
            self.contextual_order(&[id], target),
            Some(Request::EngineerRepair { .. })
        ) {
            return BattleResponse::error("invalid_repair");
        }
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        if !battle.repair_building(id, target) {
            return BattleResponse::error("invalid_repair");
        }
        self.harvest.interrupt(&[id], battle.tick_count());
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(&[id]);
        }
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    /// Read-only garrison admission for local order UI (same static gates as sim).
    ///
    /// Requires a live battle, non-empty player-owned `ids`, a
    /// living explored target, then forwards to [`Battle::can_garrison`]. Does not
    /// mutate session / DTO state. Host-local; not on the network request surface.
    pub fn can_garrison(&self, ids: &[u32], target: u32) -> bool {
        if ids.is_empty() {
            return false;
        }
        let Some(battle) = self.battle.as_ref() else {
            return false;
        };
        if !player_owned(battle, ids) {
            return false;
        }
        let Some(tgt) = battle
            .units()
            .iter()
            .find(|unit| unit.id == target && unit.hp > 0)
        else {
            return false;
        };
        if let Some(vision) = self.vision.as_ref()
            && !unit_visible(tgt, Some(vision), battle)
        {
            return false;
        }
        battle.can_garrison(ids, target)
    }

    /// Bind the playable-cell mask at native tick 0 only.
    ///
    /// `cells` is row-major `width × height` (`true` = playable). Rejects when
    /// no battle is running, `tick ≠ 0`, or the length does not match the map.
    /// Forwards to [`Battle::set_playable`]; does not alter terrain, void,
    /// structures, vision, or mission scripts. Not part of the network surface.
    pub fn set_playable(&mut self, cells: Vec<bool>) -> bool {
        let Some(battle) = self.battle.as_mut() else {
            return false;
        };
        if battle.tick_count() != 0 {
            return false;
        }
        let expected = (self.width as usize).saturating_mul(self.height as usize);
        if cells.len() != expected {
            return false;
        }
        battle.set_playable(cells)
    }

    /// The area that is open to the players at the current step.
    pub fn map_view(&self) -> Option<MapView> {
        self.map_view
    }

    /// Take over the area a mission action has opened.
    fn apply_map_view(&mut self) {
        let Some(rect) = self.mission.as_mut().and_then(Mission::take_map_view) else {
            return;
        };
        let (Some(view), Some(battle)) = (self.map_view.as_mut(), self.battle.as_mut()) else {
            return;
        };
        *view = MapView::new(view.map, rect);
        let grid = battle.terrain_grid();
        let mut open = Vec::with_capacity((self.width * self.height).max(0) as usize);
        for y in 0..self.height {
            open.extend((0..self.width).map(|x| {
                let (level, ramp) = grid
                    .and_then(|g| g.get(x, y))
                    .map_or((0, 0), |c| (c.z, c.ramp));
                view.contains(x, y, level, ramp)
            }));
        }
        battle.reopen_playable(open);
        self.support.reopen_edges(*view, battle);
    }

    /// Retained footprint `(w, h)` for a living, visible kind-2 structure.
    ///
    /// Resolves via [`unit_by_sorted_id`], requires `hp > 0`, and withholds when
    /// the unit fails [`unit_visible`] under the session shroud. Forwards to
    /// [`Battle::structure_size`] otherwise. Does not invent fallbacks.
    pub fn structure_size(&self, id: u32) -> Option<(i32, i32)> {
        let battle = self.battle.as_ref()?;
        let unit = unit_by_sorted_id(battle.units(), id)?;
        if unit.hp <= 0 {
            return None;
        }
        if !unit_visible(unit, self.vision.as_ref(), battle) {
            return None;
        }
        battle.structure_size(id)
    }

    /// A single selected producer shows its role before its grid contribution.
    /// Inspection of another house never reveals a production or power state.
    pub fn structure_readout(&self, id: u32) -> Option<StructureReadout> {
        let battle = self.battle.as_ref()?;
        let unit = unit_by_sorted_id(battle.units(), id)?;
        if unit.side != battle.human_side()
            || unit.kind != KIND_BASE
            || unit.hp <= 0
            || (battle.buildup(id).is_some() && !self.packing.iter().any(|order| order.id == id))
            || !unit_visible(unit, self.vision.as_ref(), battle)
        {
            return None;
        }
        let techno = techno_for(&self.unit_meta, self.rules.as_ref()?, id)?;
        if self.factory.is_primary(id, techno) {
            Some(StructureReadout::Primary)
        } else {
            (techno.power > 0).then_some(StructureReadout::Grid)
        }
    }

    /// Classification for an already projected object. Hidden units are not
    /// exposed. A drawn building can consume a band without joining the group.
    pub fn marquee_candidate(&self, id: u32) -> Option<bool> {
        let battle = self.battle.as_ref()?;
        let unit = unit_by_sorted_id(battle.units(), id)?;
        if unit.hp <= 0 || !unit_visible(unit, self.vision.as_ref(), battle) {
            return None;
        }
        let building = unit.kind == KIND_BASE;
        // Both visible anchors consume a marquee. Neither can join it.
        // A miss would reinterpret release over the hull as a deploy click.
        if battle.is_power_offline(id)
            || battle.bunker_host(id).is_some()
            || (building && battle.bunker_vehicle(id).is_some())
            || battle.recruit_inside(id)
        {
            return Some(false);
        }
        let Some(techno) = self
            .rules
            .as_ref()
            .and_then(|r| techno_for(&self.unit_meta, r, id))
        else {
            return Some(!building);
        };
        let selectable = techno.marquee?;
        Some(
            selectable
                && (!building
                    || (!techno.undeploys_into.is_empty()
                        && battle.structure_size(id) == Some((1, 1)))),
        )
    }

    /// Bind native map ore overlays at tick 0 only.
    ///
    /// Each row is `[rx, ry, raw_data, price_per_portion]`. Validates the whole
    /// batch first (in-bounds cells, `data` in `0..=255`, `price` in `1..=65535`,
    /// no duplicate coordinates); on success forwards to [`Harvest::set_map_ore`].
    /// Failed batches leave harvest untouched. Not part of the network surface.
    pub fn set_map_ore(&mut self, cells: &[[i32; 4]]) -> bool {
        let Some(battle) = self.battle.as_mut() else {
            return false;
        };
        if battle.tick_count() != 0 {
            return false;
        }
        let width = self.width;
        let height = self.height;
        let mut seen = HashSet::with_capacity(cells.len());
        for row in cells {
            let x = row[0];
            let y = row[1];
            let data = row[2];
            let price = row[3];
            if x < 0 || y < 0 || x >= width || y >= height {
                return false;
            }
            if !(0..=255).contains(&data) {
                return false;
            }
            if !(1..=65535).contains(&price) {
                return false;
            }
            if !seen.insert((x, y)) {
                return false;
            }
        }
        if self.harvest.minerals_configured() {
            return false;
        }
        self.harvest.replace_map_ore(battle, cells);
        true
    }

    /// Publish map-ore cell draw updates since the last drain.
    ///
    /// Proxies [`Harvest::drain_ore_updates`]: `Some(data)` is the new live frame,
    /// `None` means the overlay was removed. Host-local draw only.
    pub fn drain_ore_updates(&mut self, apply: impl FnMut(i32, i32, Option<u8>)) {
        self.harvest.drain_ore_updates(apply);
    }

    /// Complete one host request, expiring transient pulses but leaving
    /// mission notifications pending until the host explicitly acknowledges them.
    pub fn handle_frame(&mut self, input: &[u8]) -> BattleResponse {
        let reply = self.handle(input);
        self.finish_pulses();
        reply
    }

    pub fn handle(&mut self, input: &[u8]) -> BattleResponse {
        if input.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
            return BattleResponse::error("invalid_request");
        }
        let request = match serde_json::from_slice::<Request>(input) {
            Ok(request) => request,
            Err(_) => return BattleResponse::error("invalid_request"),
        };
        self.dispatch(request)
    }

    /// Typed command entry used by the native desktop path.
    /// Retains locked-input rejection and all post-parse validation.
    pub fn dispatch(&mut self, request: Request) -> BattleResponse {
        let allow_when_locked = matches!(
            &request,
            Request::Start(_) | Request::Step { .. } | Request::State {}
        );
        if !allow_when_locked && self.mission.as_ref().is_some_and(Mission::input_locked) {
            return BattleResponse::error("input_locked");
        }
        match request {
            Request::Start(req) => self.start(*req, None, &[]),
            Request::Step { ticks, selected } => self.step(ticks, &selected),
            Request::Move { ids, x, y } => self.move_units(ids, x, y, OrderKind::Move),
            Request::Gather { ids, x, y } => self.gather_units(&ids, x, y),
            Request::Dock { ids, target } => self.dock_miners(&ids, target),
            Request::Attack { ids, target } => self.attack_units(&ids, target, false),
            Request::ForceAttack { ids, target } => {
                self.force_attack(ids, OrderFocus::Unit { id: target })
            }
            Request::AttackGround { ids, x, y } => {
                self.force_attack(ids, OrderFocus::Cell { x, y })
            }
            Request::AttackTerrain { ids, x, y, force } => self.attack_terrain(ids, x, y, force),
            Request::Produce { kind } => self.produce_unit(kind),
            Request::Cancel {} => self.cancel_produce(),
            Request::Repair { id } => self.repair_unit(id),
            Request::Stop { ids } => self.stop_units(&ids),
            Request::AttackMove { ids, x, y } => self.move_units(ids, x, y, OrderKind::AttackMove),
            Request::Guard { ids } => self.guard_units(ids, OrderFocus::None),
            Request::GuardArea { ids, x, y } => self.guard_units(ids, OrderFocus::Cell { x, y }),
            Request::Escort { ids, target } => {
                self.guard_units(ids, OrderFocus::Unit { id: target })
            }
            Request::Scatter { ids } => self.scatter_units(&ids),
            Request::State {} => self.state(),
            Request::Build { type_id } => self.build_unit(&type_id),
            Request::PauseBuild { type_id } => self.pause_build(&type_id),
            Request::Place { x, y, type_id } => self.place_structure(x, y, type_id.as_deref()),
            Request::Sell { id } => self.sell_structure(id),
            Request::SellWall { x, y } => self.sell_wall(x, y),
            Request::CancelBuild { type_id } => self.cancel_build(type_id.as_deref(), false),
            Request::CancelAllBuild { type_id } => self.cancel_build(Some(&type_id), true),
            Request::Deploy { id } => self.deploy_unit(id),
            Request::SetPrimary { id } => self.choose_primary(id),
            Request::DeploySelected { ids } => self.deploy_selected_units(&ids),
            Request::Board { ids, target } => self.board_units(&ids, target),
            Request::Unload { id } => self.unload_unit(id),
            Request::Capture { id, target } => self.capture_building(id, target),
            Request::EngineerRepair { id, target } => self.service_with_engineer(id, target),
            Request::RepairTarget { ids, target } => self.repair_target(&ids, target),
            Request::Infiltrate { id, target } => self.infiltrate_building(id, target),
            Request::EnterFacility { ids, target } => self.enter_facility(&ids, target),
            Request::PlantCharge { id, target } => self.plant_timed_charge(id, target),
            Request::DisarmCharge { ids, target } => self.disarm_charge(&ids, target),
            Request::Demolish { id, target } => self.demolish_building(id, target),
            Request::GroupTarget { ids, target } => self.group_target(ids, target),
            Request::Garrison { ids, target } => self.garrison_units(&ids, target),
            Request::Support { key, x, y } => self.activate_support(&key, x, y),
            Request::ChronoShift {
                key,
                source,
                target,
            } => {
                let Some(idx) = self.chrono_source(&key, source) else {
                    return BattleResponse::error("invalid_support");
                };
                if !self.valid_support_cell(target) {
                    return BattleResponse::error("invalid_support");
                }
                self.support.shift_pair(idx, source, target);
                self.snapshot_shots(Vec::new(), Vec::new())
            }
        }
    }

    fn start(
        &mut self,
        req: StartRequest,
        opening: Option<NativeOpening<'_>>,
        spans: &[BridgeSite],
    ) -> BattleResponse {
        let native = opening.is_some();
        let Some(profile) = classic::builtins().resolve(&req.profile_id) else {
            return BattleResponse::error("unknown_profile");
        };
        let Some(difficulty) = parse_start_difficulty(&req.difficulty) else {
            return BattleResponse::error("invalid_request");
        };
        if let Err(code) = validate_skirmish_seats(&req) {
            return BattleResponse::error(code);
        }
        // Native opening masks must match the start grid before any session write.
        if let Some(ref open) = opening {
            let cells = (req.width as usize).saturating_mul(req.height as usize);
            if open.playable.len() != cells || open.ground_levels.len() != cells {
                return BattleResponse::error("invalid_request");
            }
            if !open.terrain.is_empty() && open.terrain.len() != cells {
                return BattleResponse::error("invalid_request");
            }
        }
        let stock = profile.module.economy == classic::Economy::StockResources;

        let base_game = req.profile_id.eq_ignore_ascii_case("ra2");
        let mut rules = req
            .rules
            .as_ref()
            .map(|sections| Rules::for_session(sections, req.campaign, base_game));
        if let Some(rules) = rules.as_mut() {
            rules.bind_infantry_deploy_timing(&req.infantry_deploy_timing);
            rules.mp.mcv_redeploys =
                !req.campaign && req.mcv_redeploys.unwrap_or(rules.mp.mcv_redeploys);
        }
        let free_radar = req
            .scenario
            .as_ref()
            .and_then(|map| section_entry(map, "Basic", "FreeRadar"))
            .is_some_and(|value| crate::rules::parse_bool(value, false));
        let radar_configured = free_radar
            || req
                .rules
                .as_ref()
                .zip(rules.as_ref())
                .is_some_and(|(sections, rules)| {
                    sections.iter().any(|(id, entries)| {
                        entries
                            .iter()
                            .any(|(key, _)| key.eq_ignore_ascii_case("Radar"))
                            && rules.get(id).is_some_and(|t| t.kind == KIND_BASE)
                    })
                });
        let mut unit_meta = HashMap::new();
        let mut footprints = HashMap::new();
        let mut prepared = match prepare_battle(
            &req,
            rules.as_ref(),
            &mut unit_meta,
            &mut footprints,
            native,
        ) {
            Ok(battle) => battle,
            Err(code) => return BattleResponse::error(code),
        };
        let mut support =
            support::Support::for_session(req.rules.as_ref(), req.faction, rules.as_ref());
        support.configure_airspace(&req, rules.as_ref());
        let campaign_houses =
            houses::initialize(&mut prepared, &req, profile.module.continuous_production);
        if opening.is_some() || req.opening_state.is_some() {
            prepared.start_object_visits(&req.placement_order);
        }
        if let Some(state) = &req.opening_state
            && !req.placement_order.is_empty()
        {
            prepared.start_scenario_stream(state.map_stream(
                req.simulation_seed,
                base_game,
                req.skirmish_seats.len(),
            ));
        }
        prepared.initialize_map_loadouts(&req.placement_order, &req.unplaced_reports, |id| {
            let tid = unit_meta.get(&id)?.type_id.as_deref()?;
            opening_payload(rules.as_ref()?.get(tid)?)
        });
        if let Some(state) = &req.opening_state
            && (req.campaign || req.skirmish_seats.is_empty() || !state.resume(&mut prepared))
        {
            return BattleResponse::error("invalid_request");
        }
        prepared.reserve_hidden_cells(&req.hidden_cells);
        if let Err(code) = apply_skirmish_teams(&mut prepared, &req.skirmish_seats) {
            return BattleResponse::error(code);
        }
        if !req.campaign {
            prepared.set_miner_lane_assist(req.skirmish_assists.miner_lane);
            prepared.set_ai_exit_assist(req.skirmish_assists.ai_exit);
        }
        // Profile flag only — never infer from economy / filename / faction.
        prepared.set_strict_garrison(profile.module.strict_garrison);
        prepared.set_owner_only_depots(profile.module.owner_only_depots);
        prepared.set_aircraft_single_round(profile.module.aircraft_single_round);
        if let Some(rules) = &rules {
            prepared.set_aircraft_pose_dir(rules.general.audio_visual.pose_dir);
            let hover = &rules.general.hover;
            prepared.set_hover_suspension(
                hover.height_q16,
                hover.dampen_q16,
                hover.bob_ticks_q32,
                hover.gravity,
            );
            prepared.set_hover_travel(
                hover.acceleration_ticks_q32,
                hover.brake_ticks_q32,
                hover.boost_q16,
            );
            prepared.set_drive_stop_radius(rules.general.close_enough_256);
            prepared.set_guard_distances(rules.general.guard_mode_stray_256, base_game);
            prepared.set_missile_safety_altitude(rules.general.missile_safety_altitude);
            prepared.set_ground_move_ticks(rules.general.move_ticks);
            prepared.set_chrono_rules(rules.general.chrono);
            prepared.set_cheer_cooldown(rules.general.cheer_cooldown);
            prepared.set_passive_search(
                rules.general.normal_targeting_delay,
                rules.general.guard_aa_ticks,
            );
            let general = &rules.general;
            prepared.set_infantry_guard_ticks(
                general.guard_ground_ticks,
                general.area_guard_ticks,
                general.sticky_ticks,
                general.guard_area_targeting_delay,
            );
            let delays = general.ai_auto_deploy_frames;
            let fallback = match difficulty {
                "hard" if req.campaign => delays[0],
                "easy" if req.campaign => delays[2],
                _ => delays[1],
            };
            prepared.set_default_auto_deploy_delay(fallback);
            for seat in req.skirmish_seats.iter().filter(|seat| seat.cpu != 0) {
                prepared
                    .set_auto_deploy_delay(seat.side, delays[opponent::difficulty_row(seat.cpu)]);
            }
        }
        prepared.enable_production(stock);
        if req.campaign {
            prepared.set_campaign(true);
        }
        prepared.scenario_sleep(&req.sleeping);

        apply_unit_mobility(&mut prepared, rules.as_ref(), &unit_meta);
        // Bind VTOL controllers after initial layers are known. A clear surface
        // permits grounded spawns, an occupied surface requires an air start.
        configure_known_units(&mut prepared, rules.as_ref(), &unit_meta);
        if let Some(rules_ref) = rules.as_ref() {
            prepared.set_overload(rules_ref.overload.clone());
            use rera21_sim::battle::ControlOrders;
            prepared.enable_control_orders(if base_game {
                ControlOrders::Guard
            } else {
                ControlOrders::HouseDecision
            });
        }

        let mut factory = if rules.is_some() {
            Factory::new(req.faction)
        } else {
            Factory::default()
        };
        let mut harvest = Harvest::new(&req.ore).with_gems(&req.gem_cells);
        harvest.read_minerals(
            req.scenario.as_ref(),
            req.rules.as_ref(),
            req.campaign,
            profile.module.ore_twinkle_section,
        );
        harvest.bind_land(&mut prepared, req.scenario.as_ref(), req.rules.as_ref());
        let damage_fire_types = damage_fire::catalog(
            profile.module.damage_fire_section,
            req.scenario.as_ref(),
            req.rules.as_ref(),
        );
        let damage_smoke = harvest.read_smoke(
            req.scenario.as_ref(),
            req.rules.as_ref(),
            rules
                .iter()
                .flat_map(|r| r.iter())
                .filter(|unit| matches!(unit.kind, rera21_sim::battle::KIND_TANK | KIND_BASE))
                .map(|unit| (unit.id.as_str(), unit.strength.max(1))),
            req.campaign.then_some(&mut prepared),
        );

        let player_house = if req.campaign {
            campaign_player_house(req.scenario.as_ref())
        } else {
            None
        };
        // Bind the owning house and its country before building the first
        // catalog. Campaign house names need not be country identifiers.
        let country = if req.campaign {
            let field = |key| section_entry(req.scenario.as_ref()?, player_house.as_deref()?, key);
            if let Some(level) = field("TechLevel").and_then(|s| s.trim().parse::<i32>().ok()) {
                factory.set_max_tech(level);
            }
            field("Country")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or(player_house.as_deref())
        } else {
            if let Some(rules) = &rules {
                factory.set_max_tech(i32::from(rules.mp.tech_level));
            }
            req.player_country.as_deref()
        };
        let country = country.map(str::to_owned);
        factory.set_country(country.as_deref());
        let environment = environment::Environment::read(req.scenario.as_ref(), req.rules.as_ref());
        let map_view = req.scenario.as_ref().and_then(MapView::from_scenario);
        let mut mission = if req.campaign {
            req.scenario.map(|sections| {
                let mut mission = Mission::with_rules(
                    &filter_pack_sections(sections),
                    req.rules.as_ref(),
                    difficulty,
                );
                prepared.set_campaign_reload_rates(
                    mission.opening.player_rof,
                    mission.opening.computer_rof,
                );
                // Map openings tick the simulation before dispatching the
                // first live frame. Raw requests retain explicit tick timing.
                if native {
                    mission.bind_scenario_clock();
                }
                mission.bind_campaign_profile(&profile.module);
                mission.seed_recruitment(&req.map_recruitment);
                mission.carry_globals(req.mission_globals);
                mission
            })
        } else {
            None
        };

        let mut refunds = [0u32; rera21_profiles::seats::SIDE_SLOTS];
        if !req.opening_refunds.is_empty() {
            let mut occupied = [false; rera21_profiles::seats::SIDE_SLOTS];
            for seat in &req.skirmish_seats {
                occupied[usize::from(seat.side)] = true;
            }
            for &(side, value) in &req.opening_refunds {
                let index = usize::from(side);
                if !occupied.get_mut(index).is_some_and(std::mem::take) || rules.is_none() {
                    return BattleResponse::error("invalid_request");
                }
                refunds[index] = value;
            }
        }
        let mut start_credits = prepared.credits();
        if let Some(rules_ref) = rules.as_ref() {
            let credits = if req.campaign {
                mission
                    .as_ref()
                    .and_then(|m| m.opening.credits)
                    .unwrap_or_else(|| prepared.credits())
            } else {
                req.starting_credits.unwrap_or(SKIRMISH_ECONOMY_CREDITS)
            };
            start_credits = credits;
            prepared.set_economy(credits.saturating_add(refunds[0]));
            factory.refresh(&prepared, rules_ref, &unit_meta);
        }

        // Skirmish only: enabled flag + rules.
        // Base AI (hold-and-fire) uses the same gate; campaign / no-rules stay off.
        // Multi-seat: one Opponent per computer side, ascending side order.
        let opponents = if !req.campaign && req.skirmish_ai && rules.is_some() {
            prepared.set_base_ai(true);
            if req.skirmish_seats.is_empty() {
                vec![opponent::Opponent::new(start_credits)]
            } else {
                let mut list: Vec<_> = req
                    .skirmish_seats
                    .iter()
                    .filter(|seat| seat.cpu != 0)
                    .map(|seat| {
                        let mut ai = opponent::Opponent::for_side(
                            start_credits.saturating_add(refunds[usize::from(seat.side)]),
                            seat.side,
                            seat.cpu,
                        );
                        if let Some((_, country)) = req
                            .skirmish_countries
                            .iter()
                            .find(|(side, _)| *side == seat.side)
                        {
                            ai.set_country(country);
                        }
                        ai
                    })
                    .collect();
                opponent::Opponent::set_plan_order(&mut list, req.skirmish_seats.len());
                list
            }
        } else {
            Vec::new()
        };

        let mut registered_owners = HashSet::new();

        let mut next_id = prepared
            .units()
            .iter()
            .map(|unit| unit.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);

        reserve_starting_structures(&mut prepared, &unit_meta, &footprints, rules.as_ref());
        if let Some(rules_ref) = rules.as_ref() {
            factory::register_starting_aprons(&mut prepared, rules_ref, &unit_meta);
        }

        // Native path: playable / height / facings / terrain once after reserve,
        // before the first mission advance / script so t0 height, playable, and
        // yaw are live. Overlay / smudge / bridge packs seed after bindings.open.
        let mut pending_overlays: Vec<(i32, i32, u16, u8)> = Vec::new();
        let mut pending_smudges: Vec<(i32, i32, u16, u8, u8, bool, bool)> = Vec::new();
        let mut pending_bridges: Vec<(i32, i32, u16, u16)> = Vec::new();
        let mut pending_terrain: Vec<u8> = Vec::new();
        let mut pending_levels: Vec<u8> = Vec::new();
        let mut native_field_seed = false;
        let aircraft_facings = opening.as_ref().map(|o| o.facings);
        if let Some(open) = opening {
            let NativeOpening {
                playable,
                ground_levels,
                facings,
                terrain,
                ramps,
                terrain_objects,
                overlays,
                smudges,
                bridges,
            } = open;
            pending_overlays = overlays;
            pending_smudges = smudges;
            pending_bridges = bridges;
            pending_terrain = terrain.clone();
            pending_levels = ground_levels.clone();
            native_field_seed = true;
            apply_native_opening(
                &mut prepared,
                playable,
                ground_levels,
                facings,
                terrain,
                req.width,
                req.height,
            );
            if let Some(mut grid) = prepared.terrain_grid_mut() {
                if let Some(rules) = &rules {
                    grid.set_land_speeds(rules.land_speeds);
                }
                for (x, y, shape) in ramps {
                    if let Some(mut cell) = grid.get_mut(x, y) {
                        cell.ramp = shape;
                    }
                }
                let tree_hp = rules.as_ref().map_or(0, |r| r.general.tree_strength);
                for mut piece in terrain_objects {
                    if piece.hp == -1 {
                        piece.hp = tree_hp;
                    }
                    grid.place_object(piece);
                }
            }
        }

        // Support catalog before tick-0 effects so 129/132/133 can touch owned charges.
        support.bind_defenders(&req.skirmish_seats);
        support.configure_sky(
            environment.dominator_interval,
            environment.ambient_step_1000,
            environment.dominator.ambient,
        );

        // Field + bridges before first mission observe so event 31 can seed at tick 0.
        let seat_pairs: Vec<(u8, u8)> =
            req.skirmish_seats.iter().map(|s| (s.side, s.cpu)).collect();
        let field_open = bindings::FieldOpen {
            humans: bindings::human_seat_count(&seat_pairs, req.campaign),
            crates_appear: bindings::crates_appear(rules.as_ref(), req.campaign),
            seed: req.simulation_seed,
        };
        let mut vision_sides: Vec<u8> = if req.skirmish_seats.is_empty() {
            vec![0, 1]
        } else {
            req.skirmish_seats.iter().map(|s| s.side).collect()
        };
        vision_sides.sort_unstable();
        vision_sides.dedup();
        if free_radar {
            for &side in &vision_sides {
                prepared.set_free_radar(side, true);
            }
        }
        let bind_ctx = bindings::BindContext {
            faction: req.faction,
            country,
            vision_sides,
            map_w: req.width,
            map_h: req.height,
            grid_powered: factory.control_powered(),
        };
        // Birth uniforms and country-specific ranks need the actual owner on the first bind.
        let mut abilities = abilities::SessionAbilities::from_rules(
            rules.as_ref(),
            &mut prepared,
            bind_ctx.faction,
            bind_ctx.country.as_deref(),
            bind_ctx.grid_powered,
        );
        abilities.set_seat_countries(&req.skirmish_countries);
        // Opening script effects can cause a loss before the first price refresh.
        if let Some(rules) = rules.as_ref() {
            abilities.sync_crew_prices(&mut prepared, rules, &factory, &opponents);
        }
        if let Some(mission) = mission.as_mut() {
            mission.houses = campaign_houses;
            for &id in &req.map_repair_disabled {
                prepared.disable_computer_repair(id);
            }
            if let Some(rules) = rules.as_ref() {
                mission.bind_house_iq(rules);
            }
            // Campaign only: one script-RNG reset per mission load / replay.
            mission.set_script_seed(req.simulation_seed);
            if let (Some(sections), Some(catalog)) = (req.rules.as_ref(), rules.as_ref()) {
                mission.bind_patrol(sections, catalog);
            }
            seed_mission_owners(
                mission,
                &prepared,
                &req.owners,
                player_house.as_deref(),
                &mut registered_owners,
            );
            mission.seed_battle_houses(&mut prepared);
            houses::bind_plans(mission);
            prepared.configure_mission_sight(
                rules.as_ref().is_some_and(|r| r.intel_share()),
                mission.houses.passive_slots(mission),
            );
            if let Some(rules) = rules.as_ref() {
                prepared.set_mission_civilian(mission.houses.civilian_slot(mission, rules));
                let threshold = rules.general.skirmish_ai.iq_guard_area.unwrap_or(4);
                prepared.configure_mission_guards(mission.plans.iter().filter_map(|plan| {
                    Some((mission.house_slot(&plan.owner)?, plan.iq >= threshold))
                }));
                support.bind_house_factions(mission, rules);
                abilities.bind_campaign_crew(
                    &mut prepared,
                    rules,
                    mission,
                    player_house.as_deref(),
                );
            }
        }
        support.bind_air_routes(&mut prepared);
        support.sync(&prepared, &unit_meta, factory.control_powered());
        if !req.campaign {
            // Every skirmish seat starts allied with this one of the passive
            // map owners. The other stays open to direct attacks.
            for (id, _) in req
                .owners
                .iter()
                .filter(|(_, owner)| owner.trim().eq_ignore_ascii_case("Special"))
            {
                if let Ok(id) = id.parse() {
                    prepared.set_common_ally(id);
                }
            }
        }
        if rules.is_some() {
            for &(id, percent) in &req.map_veterancy {
                prepared.place_veterancy(id, percent.min(200) as i32);
            }
        }
        let mut session_bindings = bindings::SessionBindings::default();
        session_bindings.open_with_context(
            &mut prepared,
            rules.as_ref(),
            &unit_meta,
            field_open,
            bind_ctx,
            abilities,
        );
        if let Some(rules) = rules.as_ref() {
            for (&(index, mode), &payloads) in &rules.death_payloads {
                if let Some(unit) = rules.get_by_index(index) {
                    prepared.bind_death_payloads(
                        session_bindings.abilities.type_key_of(&unit.id),
                        mode,
                        payloads,
                    );
                }
            }
        }
        for (name, vent) in damage_smoke {
            prepared.bind_damage_smoke(session_bindings.abilities.type_key_of(name), vent);
        }
        prepared.field_set_lighting(environment.map.state());
        if let Some(m) = mission.as_mut() {
            m.set_map_lighting_profiles(environment.map.state(), environment.storm.state());
        }
        if native_field_seed {
            let w = req.width.max(0) as u16;
            let h = req.height.max(0) as u16;
            if let Some(rules) = rules.as_ref() {
                field::seed_crate_overlays(
                    &mut prepared,
                    rules,
                    req.campaign,
                    &mut pending_overlays,
                );
            }
            let (wall_sites, excluded) = field::wall_sources(mission.as_ref(), &req.hidden_sites);
            session_bindings.seed_field(
                &mut prepared,
                bindings::MapSurface {
                    width: w,
                    height: h,
                    terrain: &pending_terrain,
                    levels: &pending_levels,
                },
                field::MapPieces {
                    overlays: &pending_overlays,
                    smudges: &pending_smudges,
                    bridges: &pending_bridges,
                    hidden_wall_sites: &wall_sites,
                    excluded_wall_owners: &excluded,
                },
            );
            prepared.field_seed_bridge_spans(spans);
        }
        for &id in &req.bridge_units {
            let rows = prepared.units();
            let valid = rows
                .binary_search_by_key(&id, |unit| unit.id)
                .ok()
                .map(|i| &rows[i])
                .filter(|unit| unit.kind != KIND_BASE)
                .and_then(|unit| prepared.terrain_grid()?.get(unit.x, unit.y))
                .is_some_and(|cell| cell.bridge_land.is_some());
            if !valid || !prepared.set_loco_bridge(id, true) {
                return BattleResponse::error("invalid_layout");
            }
        }
        if let Some(catalog) = rules.as_ref() {
            rubble::bind(&mut prepared, catalog, &req.map_rubble);
        }
        session_bindings.rebind_roster(&mut prepared, rules.as_ref(), &unit_meta);
        if req.campaign {
            session_bindings.broadcasts.seed_owners(&prepared);
        }

        for &(id, facing) in &req.placement_order {
            prepared.seed_airport_heading(id, facing);
        }

        // The airport controller is bound after foundations are reserved.
        if let Some(facings) = aircraft_facings {
            for (&id, &yaw) in facings {
                if prepared.aircraft_offset_256(id).is_some() {
                    let _ = prepared.seed_body_yaw(id, yaw);
                }
            }
        }

        if !req.campaign
            && let Some(rules) = rules.as_ref()
        {
            prepared.set_approach_reset(rules.general.approach_reset_multiplier);
        }
        // Resolve authored spots after binding flight profiles and terrain,
        // before an opening mission can cause lift.
        if rules.is_some() {
            prepared.seed_infantry_spots(&req.infantry_spots);
        }
        if let Err(code) = bind_opening_escorts(
            &mut prepared,
            rules.as_ref(),
            &unit_meta,
            &req.opening_escorts,
        ) {
            return BattleResponse::error(code);
        }
        if req.campaign
            && let Some(rules) = rules.as_ref()
        {
            // Initial orders need the real weapons and target layers, but must
            // precede tick-zero scripts so explicit mission actions may override.
            let hunters: Vec<_> = req
                .hunting
                .into_iter()
                .filter(|&id| {
                    techno_for(&unit_meta, rules, id).is_some_and(|t| {
                        !rules.is_pad_aircraft(&t.id)
                            && (t.mobility != MOBILITY_FLY || t.jumpjet.is_some())
                    })
                })
                .collect();
            prepared.set_path_delays(rules.general.path_delay, rules.general.blockage_path_delay);
            prepared.configure_ground_hunt(
                rules.general.hunt_ticks,
                rules.general.approach_reset_multiplier,
                &req.placement_order,
            );
            if !hunters.is_empty() {
                let center =
                    home::opening_hunt_center(&prepared, rules, &unit_meta, factory.crew_prices());
                effects::dispatch_hunt(
                    &mut prepared,
                    Some(rules),
                    &mut unit_meta,
                    &mut harvest,
                    hunters,
                    center,
                );
            }
        }
        if let Some(rules) = rules.as_ref() {
            for &id in &req.area_guarding {
                if req.campaign
                    || unit_by_sorted_id(prepared.units(), id)
                        .is_some_and(|unit| unit.side == SIDE_NEUTRAL)
                {
                    prepared.scenario_area_guard(id);
                }
            }
            if req.campaign {
                for &id in &req.sticky {
                    prepared.scenario_sticky(id);
                }
            }
            for &id in &req.guarding {
                if !req.campaign
                    && !unit_by_sorted_id(prepared.units(), id)
                        .is_some_and(|unit| unit.side == SIDE_NEUTRAL)
                {
                    continue;
                }
                if techno_for(&unit_meta, rules, id)
                    .is_some_and(|t| t.jumpjet.is_some() && !t.harvester)
                {
                    prepared.scenario_jumpjet_guard(id);
                } else {
                    prepared.scenario_ground_guard(id, rules.general.guard_ground_ticks);
                }
            }
        }

        let mut sales = Vec::new();
        if let Some(mission) = mission.as_mut() {
            let object_tags = registerable_object_tags(&req.object_tags);
            mission.configure_world(req.rules.as_ref(), &object_tags);
            mission.register_markers(req.map_markers);
            for (id, timing) in &req.infantry_deploy_timing {
                let key = session_bindings.abilities.type_key_of(id);
                prepared.set_infantry_end_frames(key, timing.death);
                if let Some(rules) = rules.as_ref()
                    && let Some(unit) = rules.get(id)
                {
                    prepared.set_infantry_body_variants(key, rules.dead_bodies(unit.index).len());
                }
            }
            mission.observe_population_iter(prepared.units().iter(), prepared.credits(), |id| {
                unit_meta.get(&id)?.type_id.as_deref()
            });
            // Bridges already seeded → observe_bridges baselines event 31 at first read.
            observe_mission_world(mission, &prepared, rules.as_ref(), &unit_meta);
            mission.observe_types(
                rules.as_ref(),
                live_type_ids(prepared.units().iter(), &unit_meta),
            );
            prepared.clear_campaign_events();
            if native_field_seed {
                // Opening Tag timers precede the ore pass. Both precede any
                // reinforcements or other random work from tick-zero actions.
                mission.roll_delays(&mut prepared);
                harvest.seed_ore_twinkles(&mut prepared, &pending_overlays);
            }
            effects::ActionPass {
                sales: &mut sales,
                harvest: &mut harvest,
                battle: &mut prepared,
                rules: rules.as_mut(),
                meta: &mut unit_meta,
                next_id: &mut next_id,
                registered: &mut registered_owners,
                support: &mut support,
                bindings: &mut session_bindings,
                factory: &mut factory,
            }
            .advance(mission, &mut effects::Changes::default());
            // After tick-0 reinforcements: resolve pending team/building flashes.
            bind_session_flashes(mission, &prepared, &unit_meta);
            // Arrival-granted pads join ownership after spawn.
            support.sync(&prepared, &unit_meta, factory.control_powered());
        }

        if let Some(mission) = mission.as_mut() {
            // Tick 0 may already declare the result. Only a native battle lingers on it.
            let savour = rules
                .as_ref()
                .filter(|_| native)
                .map_or(0, |r| r.general.audio_visual.savour_ticks);
            if let Some(ending) = mission
                .ending()
                .filter(|e| e.due(prepared.tick_count(), savour))
            {
                prepared.end_campaign(ending.winner());
            }
            // Tick 0 team scripts after spawn + opening seeds; skip if already ended.
            if prepared.winner().is_none() {
                match rules.as_ref() {
                    Some(rules_ref) => {
                        let deploy = ScriptDeploy::new(
                            rules_ref,
                            &mut factory,
                            &mut unit_meta,
                            &mut session_bindings,
                        );
                        mission.tick_teams_with_deploy(&mut prepared, Some(deploy));
                    }
                    None => mission.tick_teams_with_deploy(&mut prepared, None),
                }
            }
            if let Some(rules_ref) = rules.as_ref() {
                factory.refresh(&prepared, rules_ref, &unit_meta);
            }
        }

        let screen_sight = req.shroud.then(|| {
            ScreenSight::new(
                req.width,
                req.height,
                req.rules
                    .as_ref()
                    .and_then(|r| section_entry(r, "General", "RevealByHeight"))
                    .is_none_or(|v| {
                        !matches!(
                            v.split(';')
                                .next()
                                .unwrap_or("")
                                .trim()
                                .to_ascii_lowercase()
                                .as_str(),
                            "no" | "false" | "0"
                        )
                    }),
            )
        });
        let vision = req.shroud.then(|| VisionState::new(req.width, req.height));

        // After tick-0 mission work; borrow rules sections before `req` ends.
        let mut facilities = facilities::Facilities::new(req.rules.as_ref(), &prepared, &unit_meta);
        // Spy / hospital / grind Quarters live before the first economy tick.
        facilities.set_spy_profile(base_game);
        prepared.set_clone_recycling(base_game);
        prepared.set_running_cover(base_game);
        facilities.bind_quarters(&mut prepared, &unit_meta);
        // Final ownership sync (no charge advance yet on open).
        support.sync(&prepared, &unit_meta, factory.control_powered());

        // Hosted seats only: defer auto-win and (re)build settlement on commit.
        // Failures above return early so the prior session stays untouched.
        let settlement = if !req.campaign && !req.skirmish_seats.is_empty() {
            prepared.manage_skirmish_end();
            settlement::Settlement::new(&req.skirmish_seats, req.short_game)
        } else {
            settlement::Settlement::default()
        };

        // Tick-0 arrivals may have added units — rebind sensors / rad flags once.
        session_bindings.rebind_roster(&mut prepared, rules.as_ref(), &unit_meta);
        let (grow_tib, grow_vein) = if let Some(ref m) = mission {
            (m.tiberium_growth(), m.vein_growth())
        } else {
            bindings::growth_flags(rules.as_ref(), req.campaign)
        };
        harvest.set_growth_flags(grow_tib, grow_vein);
        if let Some(rules) = rules.as_ref() {
            harvest.bind_player_miners(&mut prepared, rules, &unit_meta, &req.guarding);
            if req.campaign && !req.harvesting.is_empty() {
                harvest.start_harvesting(&mut prepared, rules, &unit_meta, &req.harvesting);
            }
        }

        // Local pause only when the profile allows and this is not a campaign.
        let allow_pause = profile.module.opening.allow_pause && !req.campaign && !req.online;

        // A new counter rolls up from zero. The treasury is already spendable.
        self.sidebar_balance = sidebar_balance::Balance::default();
        self.retired = None;
        self.battle = Some(prepared);
        self.packing.clear();
        self.sales = sales;
        self.sale_cues.clear();
        self.ground_marks = GroundMarks::default();
        self.visuals.clear();
        self.damage_cues.clear();
        self.deployment_cues.clear();
        self.facility_cues.clear();
        self.infiltration_cues.clear();
        self.support.cues.clear();
        self.missile_samples.clear();
        self.underlay.expansion_blasts = !base_game;
        self.underlay.clear();
        self.obscured_rounds.clear();
        self.round_holds.clear();
        self.rider_shots.clear();
        self.weapon_cues.clear();
        self.chute_cues.clear();
        self.disk_charge_cues.clear();
        self.wake_samples.clear();
        self.fragment_effects.clear();
        self.damage_fire_types = damage_fire_types;
        self.stock = stock;
        self.width = req.width;
        self.height = req.height;
        self.map_view = map_view;
        self.rules = rules;
        self.mission = mission;
        self.unit_meta = unit_meta;
        self.next_id = next_id;
        self.factory = factory;
        self.harvest = harvest;
        self.facilities = facilities;
        self.opponents = opponents;
        self.vision = vision;
        self.screen_sight = screen_sight;
        self.observer_rings = vision::ObserverRings::for_profile(
            profile.id,
            self.rules
                .as_ref()
                .map_or(0, |r| r.general.leptons_per_sight_increase),
        );
        self.bind_map_observers(&req.hidden_sites);
        self.satellite = vision::SatelliteSight::default();
        self.registered_owners = registered_owners;
        self.wings = wings::Wings::default();
        self.support = support;
        self.settlement = settlement;
        self.building_delivery = None;
        self.environment = environment;
        self.reset_radiation_field();
        self.bindings = session_bindings;
        self.actions = actions::SessionActions::new(0);
        self.clock = MatchClock::new();
        self.opening_sync = opening::OpeningSync::default();
        self.feedback.finish_frame();
        self.allow_pause = allow_pause;
        self.strategy_share = opponent::StrategyShare::default();
        self.crew_skip.clear();
        self.sight_scratch.clear();
        self.ally_vision_pairs.clear();
        self.bridge_repairs.clear();
        self.sensor_cues.clear();
        self.radar_configured = radar_configured;
        for seat in &req.skirmish_seats {
            self.settlement.players_mut().set_credits(
                seat.side,
                start_credits.saturating_add(refunds[usize::from(seat.side)]),
            );
        }
        // Bind AI rule kits once at open; tick_with_share refreshes when Rules mutate.
        if let Some(rules) = self.rules.as_ref() {
            for opp in &mut self.opponents {
                opp.bind_rules(rules);
                self.harvest
                    .set_virtual_purifiers(opp.side(), opp.virtual_purifiers(rules));
                self.settlement
                    .players_mut()
                    .set_credits(opp.side(), opp.credits());
            }
        }
        self.open_humans(&req.skirmish_seats, &req.skirmish_countries, req.faction);
        // Bind tick-zero arrivals before revealing. Mission effects override live sight.
        if self.vision.is_some() || !self.bindings.broadcasts.is_empty() {
            self.sync_gap_fields();
            self.visit_humans(Self::paint_local_vision);
        }
        if let (Some(screen), Some(mission), Some(battle)) =
            (&self.screen_sight, &mut self.mission, &self.battle)
        {
            screen.survey(mission, battle, Survey::Opening);
            let sight = mission.drain_sight();
            self.apply_mission_sight(sight);
        }
        self.apply_map_view();
        // Seed shared vision + AllyReveal for seats that already share alliances.
        self.sync_opening_shared_vision();
        self.sync_diplomacy_vision(true);
        self.visit_humans(|session| session.refresh_home_center(true));
        self.state()
    }

    fn step(&mut self, ticks: u32, selected: &[u32]) -> BattleResponse {
        self.step_while(ticks, selected, || true)
    }

    /// Run one local presentation batch. The host can stop between complete
    /// ticks, never inside a tick. Fixed steps and network commands use step().
    pub fn step_while(
        &mut self,
        ticks: u32,
        selected: &[u32],
        mut continue_batch: impl FnMut() -> bool,
    ) -> BattleResponse {
        if !(MIN_TICKS..=MAX_TICKS).contains(&ticks) {
            return BattleResponse::error("invalid_ticks");
        }
        if self.battle.is_none() {
            return BattleResponse::error("no_session");
        }
        // Locked at batch entry: drop selected for the whole step so unlock mid-batch
        // (action 47) cannot apply a selection injected while locked.
        let selected: &[u32] = if self.mission.as_ref().is_some_and(Mission::input_locked) {
            &[]
        } else {
            selected
        };
        self.select_actor(SIDE_PLAYER);
        let (span, shots, impacts) = self.advance_batch(ticks, selected, &mut continue_batch, true);
        self.select_actor(self.local_side);
        // Multi-tick batches must respect both event-time and final visibility.
        if span == 1 {
            self.snapshot_visible(shots, impacts)
        } else {
            self.snapshot_shots(shots, impacts)
        }
    }

    /// Local saves record the effective mission selection at the beginning
    /// of each live batch, including lock transitions. During restoration the
    /// host may regroup those steps but must preserve each selection boundary.
    /// No clock, UI, sound or network command participates in restoration.
    pub fn advance_saved(&mut self, ticks: u32, selected: &[u32]) -> bool {
        let Some(battle) = self.battle.as_ref() else {
            return false;
        };
        let Some(end) = battle.tick_count().checked_add(ticks) else {
            return false;
        };
        self.select_actor(SIDE_PLAYER);
        self.advance_batch(ticks, selected, || true, false);
        self.select_actor(self.local_side);
        // Loading a save must not announce eliminations from the replay.
        self.settlement.players_mut().clear_events();
        drop(self.drain_structure_announcements());
        drop(self.drain_bridge_repairs());
        drop(self.drain_sale_cues());
        self.finish_feedback_frame();
        self.battle.as_ref().is_some_and(|b| b.tick_count() == end)
    }

    pub fn saved_input_locked(&self) -> bool {
        self.mission.as_ref().is_some_and(Mission::input_locked)
    }

    /// A digest includes combatants hidden by fog. Do not expose those units
    /// or rely on a filtered renderer snapshot for save validation.
    pub fn save_stamp(&self) -> Option<u64> {
        self.battle.as_ref().map(Battle::save_stamp)
    }

    /// Simulation diagnostics include pending service and sales without consuming
    /// presentation events or changing the versioned save journal.
    pub fn sync_stamp(&self) -> Option<u64> {
        let battle = self.battle.as_ref()?;
        let mut state = rera21_sim::battle::SyncStamp::new(battle.sync_stamp());
        state.word(self.next_id);
        self.wings.stamp(&mut state, battle);
        self.stamp_humans(&mut state);
        self.stamp_sales(&mut state);
        if let Some(mission) = &self.mission {
            for plan in &mission.plans {
                state.word(plan.credits);
            }
        }
        for ai in &self.opponents {
            ai.stamp_decisions(&mut state);
        }
        self.facilities.stamp_income(&mut state);
        self.harvest.stamp_terrain(&mut state);
        Some(state.finish())
    }

    /// State at a save boundary, independent of frame-local notification queues.
    pub fn saved_state(&self) -> BattleResponse {
        if self.battle.is_none() {
            return BattleResponse::error("no_session");
        }
        let mut state =
            self.project_snapshot(Vec::new(), Vec::new(), SnapshotBuffers::default(), None);
        if let BattleResponse::State {
            mission: Some(mission),
            ..
        } = &mut state
        {
            mission.cues.clear();
        }
        state
    }

    fn advance_batch(
        &mut self,
        ticks: u32,
        selected: &[u32],
        mut continue_batch: impl FnMut() -> bool,
        presenting: bool,
    ) -> (u32, Vec<ShotDto>, Vec<ShotDto>) {
        // Bound presentation events even when the host does not consume them.
        drop(self.drain_doorway_births());
        drop(self.drain_structure_announcements());
        self.sensor_cues.clear();
        drop(self.drain_bridge_repairs());
        drop(self.drain_sale_cues());
        self.visuals.clear();
        self.damage_cues.clear();
        self.deployment_cues.clear();
        self.facility_cues.clear();
        self.infiltration_cues.clear();
        self.support.cues.clear();
        self.missile_samples.clear();
        self.underlay.clear();
        self.obscured_rounds.clear();
        self.round_holds.clear();
        self.rider_shots.clear();
        self.weapon_cues.clear();
        self.chute_cues.clear();
        self.disk_charge_cues.clear();
        self.wake_samples.clear();
        self.fragment_effects.clear();
        let mut shots = Vec::new();
        let mut impacts = Vec::new();
        let mut span = ticks;
        for index in 0..ticks {
            // Let the first tick make progress even when the last paint overran.
            if index != 0 && !continue_batch() {
                span = index;
                break;
            }
            // Already ended: stop the batch; keep the terminal frame (no re-tick / shot replay).
            if self.campaign_ended() {
                break;
            }
            if let Some(battle) = &self.battle {
                self.sidebar_balance
                    .advance(battle.human_credits(self.local_side).unwrap_or_default());
            }
            // Settlement runs before Battle::tick clears last turn's visuals.
            // Capture only the new suffix, even on a turn that ends the match.
            let battle = self.battle.as_ref().unwrap();
            let first_visual = battle.combat_visuals().len();
            let first_impact = battle.impacts().len();
            // Flush queued native actions before settlement / sim (baseline processActions).
            self.flush_session_actions();
            // Hosted settlement first; a finish here skips the rest of this logic step.
            {
                let battle = self.battle.as_mut().unwrap();
                self.settlement
                    .check(battle, self.rules.as_ref(), &self.unit_meta);
                if presenting {
                    let casualties = battle.combat_visuals().len() > first_visual;
                    if battle.impacts().len() > first_impact {
                        // A death weapon detonates during settlement, before the
                        // next projectile pass clears the previous step's impacts.
                        self.collect_impacts(first_impact, &mut impacts);
                        self.collect_damage_cues();
                    }
                    if casualties {
                        self.collect_combat_visuals(first_visual);
                    }
                }
            }
            if self.campaign_ended() {
                self.refresh_session_vision();
                break;
            }
            // Tick 0 only: unfold idle AI MCVs once after check, before the first sim tick.
            // Later idle retries stay on opponent's 8-tick cadence.
            let tick0 = self
                .battle
                .as_ref()
                .is_some_and(|battle| battle.tick_count() == 0);
            if tick0
                && !self.opponents.is_empty()
                && let Some(rules) = self.rules.as_ref()
            {
                let battle = self.battle.as_mut().unwrap();
                battle.prepare_side_rows();
                for opponent in &self.opponents {
                    let side = opponent.side();
                    if !self.settlement.defeated(side) {
                        deploy::deploy_idle_ai(battle, rules, &mut self.unit_meta, side);
                    }
                }
            }
            {
                // Snapshot living buildings so post-tick destroy / owner flips can
                // clear the stalemate clock (baseline NotifyDestroy / NotifyOwnerChange).
                // Reuses building_snap; marks cached at bind / first sight (no per-tick
                // rules string scan, no fresh Vec alloc).
                self.building_snap.clear();
                {
                    let battle = self.battle.as_ref().unwrap();
                    for (_, u) in battle.building_rows() {
                        if u.hp > 0 {
                            self.building_snap.push((u.id, u.side, false, false));
                        }
                    }
                }
                for entry in &mut self.building_snap {
                    let (wall, insignificant) = self.bindings.ensure_building_mark(
                        entry.0,
                        KIND_BASE,
                        &self.unit_meta,
                        self.rules.as_ref(),
                    );
                    entry.2 = wall;
                    entry.3 = insignificant;
                }
                let powered = self.factory.control_powered();
                self.sync_foreign_grid(true);
                if self.bindings.is_live() {
                    let battle = self.battle.as_mut().unwrap();
                    self.bindings.prepare_tick(
                        battle,
                        self.rules.as_ref(),
                        &self.unit_meta,
                        powered,
                    );
                }
                let battle = self.battle.as_mut().unwrap();
                battle.set_control_power(powered);
                self.harvest.advance_minerals(battle);
                if let Some(rules) = &self.rules {
                    self.harvest.dispatch_harvest_routes(
                        battle,
                        rules,
                        &self.unit_meta,
                        self.vision.as_ref(),
                        |owner, side| {
                            if let Some((mission, slot)) = self.mission.as_ref().zip(owner) {
                                mission.houses.ore_is_short(slot)
                            } else {
                                self.opponents
                                    .iter()
                                    .any(|seat| seat.side() == side && seat.ore_is_short())
                            }
                        },
                    );
                }
                let rules = self.rules.as_ref();
                if let Some(rules) = rules {
                    self.bindings.abilities.sync_crew_prices(
                        battle,
                        rules,
                        &self.factory,
                        &self.opponents,
                    );
                    for (&side, human) in &self.humans {
                        let abilities = &mut self.bindings.abilities;
                        let house = abilities
                            .unit_country(battle, 0, side)
                            .and_then(|name| rules.country(name))
                            .map_or_else(
                                || abilities.house_side_for(rules, side),
                                |country| country.side as u8,
                            );
                        abilities.bind_crew_prices(
                            battle,
                            rules,
                            side,
                            house,
                            human.factory.crew_prices(),
                        );
                    }
                }
                let explored = |side, x, y| {
                    let vision = if side == SIDE_PLAYER {
                        self.vision.as_ref()
                    } else {
                        self.humans.get(&side).and_then(|h| h.vision.as_ref())
                    };
                    vision.is_none_or(|v| v.is_explored(x, y))
                };
                let mission = &mut self.mission;
                let opponents = &mut self.opponents;
                battle.tick_with_accounts(&explored, |world| {
                    self.wings.refresh_formations(world);
                    if let Some(rules) = rules {
                        self.support.discharge_clouds(world, rules);
                        // Crew escaping before the object pass can already walk this step.
                        Self::bind_crew_arrivals(
                            &mut LiveBattle::new(
                                world,
                                rules,
                                &mut self.unit_meta,
                                &mut self.next_id,
                            ),
                            &mut self.bindings,
                            &self.settlement,
                            mission.as_mut().map(|mission| MissionHouses {
                                mission,
                                registered: &mut self.registered_owners,
                            }),
                        );
                    }
                    world.sync_flight_ids(&mut self.next_id);
                    move |account, cost| {
                        let balance = Self::external_balance(account, mission.as_mut(), opponents);
                        let Some(balance) = balance.filter(|b| **b >= cost) else {
                            return false;
                        };
                        *balance -= cost;
                        true
                    }
                });
                battle.sync_flight_ids(&mut self.next_id);
                Self::settle_refinery_transfers(battle, self.mission.as_mut(), &mut self.opponents);
                if let Some(rules) = rules {
                    control_orders::advance(
                        battle,
                        rules,
                        self.mission.as_mut(),
                        &self.opponents,
                        &self.factory,
                        &self.facilities,
                        &self.unit_meta,
                    );
                }
                self.destroy_notes.clear();
                self.owner_notes.clear();
                // Linear merge: building_snap and units() are both id-sorted.
                {
                    let units = battle.units();
                    let mut ui = 0usize;
                    for &(id, prev_side, wall, insignificant) in &self.building_snap {
                        while ui < units.len() && units[ui].id < id {
                            ui += 1;
                        }
                        let cur = if ui < units.len() && units[ui].id == id {
                            Some(&units[ui])
                        } else {
                            None
                        };
                        match cur {
                            Some(u) if u.hp > 0 => {
                                if u.side != prev_side {
                                    let prev_neutral = prev_side == SIDE_NEUTRAL;
                                    let still_allied = battle.allied(prev_side, u.side);
                                    self.owner_notes.push((prev_neutral, still_allied));
                                }
                            }
                            _ => {
                                let owner_neutral = prev_side == SIDE_NEUTRAL;
                                let owner_defeated = self.settlement.defeated(prev_side);
                                self.destroy_notes.push((
                                    owner_neutral,
                                    owner_defeated,
                                    wall,
                                    insignificant,
                                ));
                            }
                        }
                    }
                }
                for &(owner_neutral, owner_defeated, wall, insignificant) in &self.destroy_notes {
                    self.settlement.note_destroy_building(
                        owner_neutral,
                        owner_defeated,
                        wall,
                        insignificant,
                        false,
                    );
                }
                for &(prev_neutral, still_allied) in &self.owner_notes {
                    self.settlement
                        .note_owner_change(true, prev_neutral, still_allied);
                }
            }
            if let (Some(battle), Some(rules)) = (&mut self.battle, &self.rules) {
                deploy::finish_human_unfolds(
                    battle,
                    rules,
                    &mut self.factory,
                    &mut self.unit_meta,
                    &mut self.humans,
                );
            }
            // Order effects once — produced by the single tick_order_queues inside Battle::tick.
            self.visit_humans(Self::finish_packing);
            self.advance_sales();
            self.repair_computer_buildings();
            self.apply_session_order_effects();
            {
                let battle = self.battle.as_mut().unwrap();
                battle.capture_sinking_decks(|id, key| {
                    let alternate = self
                        .rules
                        .as_ref()
                        .and_then(|rules| self.bindings.abilities.techno_for_type_key(rules, key))
                        .and_then(|unit| unit.wing.as_ref())
                        .is_some_and(|wing| wing.alternate);
                    (self.wings.empty_hull(id), alternate)
                });
                // Spawn / recover wing craft from this tick's AirLaunch requests.
                self.wings.strike_tick(
                    battle,
                    self.rules.as_ref(),
                    &self.support,
                    &mut self.unit_meta,
                    &mut self.next_id,
                );
                self.wings.service(
                    battle,
                    self.rules.as_ref(),
                    &mut self.unit_meta,
                    &mut self.next_id,
                    &self.support,
                );
                for id in self.wings.launched.drain(..) {
                    self.bindings
                        .bind_unit(battle, self.rules.as_ref(), &self.unit_meta, id);
                }
            }
            // Drain field grants + ability pulses once (no second field/ability tick).
            self.tick_session_bindings();
            // Animation visits precede the houses' production decisions.
            // Both consume the same deterministic scenario stream.
            self.settle_ground_marks();
            // Ended this tick: skip mission + economy; keep this frame, stop the batch.
            // Later steps also no-op at the guard above (sim ticks stay frozen).
            if self.campaign_ended() {
                // Filter FX under the terminal vision for this fire tick.
                self.refresh_session_vision();
                if presenting {
                    self.collect_tick_fx(&mut shots, &mut impacts);
                } else {
                    let battle = self.battle.as_mut().unwrap();
                    battle.clear_deployment_cues();
                    battle.clear_damage_cues();
                    drop(battle.drain_impact_debris());
                    drop(battle.take_combat_losses());
                }
                break;
            }
            // Worker missions share the scenario stream with house decisions.
            // Only visit their timers here. Income stays in the economy pass.
            if let (Some(battle), Some(rules)) = (&mut self.battle, &self.rules)
                && battle.winner().is_none()
            {
                self.harvest.visit_missions(battle, rules, &self.unit_meta);
                let first = self.next_id;
                self.support.visit_transports(&mut LiveBattle::new(
                    battle,
                    rules,
                    &mut self.unit_meta,
                    &mut self.next_id,
                ));
                self.bind_additions(first);
                if let (Some(battle), Some(mission)) = (&mut self.battle, &mut self.mission) {
                    self.support
                        .bind_air_teams(battle, mission, &mut self.registered_owners);
                }
            }
            let sight = self.apply_mission_tick(selected);
            self.settle_campaign();
            if !self.campaign_ended() {
                // AI reads combat_wounds inside tick_economy (shared hit rebuild).
                self.tick_economy();
                // Support / SW after AI read — same-tick power wounds do not feed AI anger.
                self.drive_support();
            }
            // Only an irrevocable local defeat enters the closing spectator
            // view. Capture it before the last turn consumes the decision.
            let deciding = self.mission.is_none() && self.settlement.announcement().is_some();
            if let Some(battle) = self.battle.as_mut() {
                self.settlement.collect_scores(battle);
                self.settlement.complete_if_due(battle);
            }
            // Live sight first; scripted drain_sight may reveal or re-cover afterward.
            self.refresh_session_vision();
            self.apply_mission_sight(sight);
            let scans: Vec<_> = self.support.drain_sight().collect();
            if deciding || !scans.is_empty() {
                self.visit_humans(|session| {
                    let defeated = deciding && session.settlement.defeated(session.actor());
                    let Some(vision) = session.vision.as_mut() else {
                        return;
                    };
                    for &scan in &scans {
                        apply_scan(
                            session.battle.as_ref().unwrap(),
                            scan,
                            session.observer_rings,
                            vision,
                            session.screen_sight.as_mut(),
                            session.bindings.vision_bank_mut(),
                        );
                    }
                    if defeated {
                        // Playback only. Never write to the shared sight bank.
                        vision.apply_effect(SightEffect::RevealAll);
                        if let Some(screen) = session.screen_sight.as_mut() {
                            screen.plane.apply_effect(SightEffect::RevealAll);
                        }
                    }
                });
            }
            // Accumulate after this tick's vision so shroud matches fire-time sight,
            // not a later re-cover in the same fast-forward batch.
            if presenting {
                self.collect_tick_fx(&mut shots, &mut impacts);
            } else {
                // Never let discarded combat visuals retain destruction records.
                let battle = self.battle.as_mut().unwrap();
                battle.clear_deployment_cues();
                battle.clear_damage_cues();
                drop(battle.drain_impact_debris());
                drop(battle.take_combat_losses());
            }
            // Mission/rewards/texts for the ending frame are kept; stop further iterations.
            if self.campaign_ended() {
                break;
            }
        }
        self.expire_radiation_field();
        (span, shots, impacts)
    }

    /// Drain only the last step batch. Each event carries its original tick
    /// even when the client advances several ticks between presentations.
    pub fn warp_arrivals(&self) -> impl Iterator<Item = (u32, i32, i32, u32)> + '_ {
        self.visuals.iter().filter_map(|(event, _, _)| {
            matches!(event.kind, CombatVisualKind::WarpArrival { .. }).then_some((
                event.target,
                event.x,
                event.y,
                event.tick,
            ))
        })
    }

    pub fn drain_combat_visuals(
        &mut self,
    ) -> impl Iterator<Item = (CombatVisual, Option<String>)> + '_ {
        self.drain_combat_effects()
            .map(|(event, name, _)| (event, name))
    }

    fn collect_facility_cues(&mut self) {
        let Some(battle) = self.battle.as_mut() else {
            return;
        };
        if battle.facility_cues().is_empty() {
            return;
        }
        let sight = self.vision.as_ref();
        self.facility_cues
            .extend(battle.facility_cues().iter().copied().filter(|cue| {
                match cue {
                    FacilityCue::Garrison(g) => g.side == self.local_side,
                    FacilityCue::Captured {
                        prior_side, side, ..
                    } => (*prior_side == self.local_side) != (*side == self.local_side),
                    FacilityCue::Serviced { side, .. } => *side == self.local_side,
                    FacilityCue::Recycled { side, building, .. }
                    | FacilityCue::Repaired { side, building, .. } => {
                        *side == self.local_side
                            || unit_by_sorted_id(battle.units(), *building)
                                .is_some_and(|u| unit_visible(u, sight, battle))
                    }
                }
            }));
        battle.clear_facility_cues();
    }

    pub fn drain_infiltration_cues(&mut self) -> impl Iterator<Item = InfiltrationCue> + '_ {
        let viewer = self.local_side;
        self.infiltration_cues.drain(..).map(move |mut cue| {
            cue.spy = Self::project_side(viewer, cue.spy);
            cue.victim = Self::project_side(viewer, cue.victim);
            cue
        })
    }

    pub fn drain_facility_cues(
        &mut self,
    ) -> impl Iterator<Item = (FacilityCue, Option<&str>)> + '_ {
        self.collect_facility_cues();
        let rules = self.rules.as_ref();
        let viewer = self.local_side;
        self.facility_cues.drain(..).map(move |mut cue| {
            let side = match &mut cue {
                FacilityCue::Garrison(g) => &mut g.side,
                FacilityCue::Captured {
                    side, prior_side, ..
                } => {
                    *prior_side = Self::project_side(viewer, *prior_side);
                    side
                }
                FacilityCue::Repaired { side, .. }
                | FacilityCue::Recycled { side, .. }
                | FacilityCue::Serviced { side, .. } => side,
            };
            *side = Self::project_side(viewer, *side);
            let source = match cue {
                FacilityCue::Captured {
                    source: Some(key), ..
                }
                | FacilityCue::Recycled {
                    source: Some(key), ..
                } => rules
                    .and_then(|r| r.get_by_index(key))
                    .map(|t| t.id.as_str()),
                _ => None,
            };
            (cue, source)
        })
    }

    pub fn drain_garrison_cues(&mut self) -> impl Iterator<Item = GarrisonCue> + '_ {
        self.drain_facility_cues().filter_map(|(cue, _)| match cue {
            FacilityCue::Garrison(garrison) => Some(garrison),
            FacilityCue::Captured { .. }
            | FacilityCue::Recycled { .. }
            | FacilityCue::Repaired { .. }
            | FacilityCue::Serviced { .. } => None,
        })
    }

    fn collect_deployment_cues(&mut self) {
        let Some(battle) = self.battle.as_mut() else {
            return;
        };
        if battle.deployment_cues().is_empty() {
            return;
        }
        let sight = self.vision.as_ref();
        self.deployment_cues
            .extend(battle.deployment_cues().iter().copied().filter(|cue| {
                cue.side == self.local_side
                    || unit_by_sorted_id(battle.units(), cue.id)
                        .is_some_and(|u| unit_visible(u, sight, battle))
            }));
        battle.clear_deployment_cues();
    }

    /// A command may commit a form change between simulation steps.
    pub fn drain_deployment_cues(&mut self) -> impl Iterator<Item = (DeploymentCue, &str)> + '_ {
        self.collect_deployment_cues();
        let rules = self.rules.as_ref();
        let viewer = self.local_side;
        self.deployment_cues.drain(..).filter_map(move |mut cue| {
            cue.side = Self::project_side(viewer, cue.side);
            let name = rules?.get_by_index(cue.source)?.id.as_str();
            Some((cue, name))
        })
    }

    fn collect_damage_cues(&mut self) {
        let Some(battle) = self.battle.as_mut() else {
            return;
        };
        if battle.damage_cues().is_empty() {
            return;
        }
        let sight = self.vision.as_ref();
        self.damage_cues
            .extend(battle.damage_cues().iter().copied().filter(|e| {
                e.side == self.local_side
                    || unit_by_sorted_id(battle.units(), e.target)
                        .is_some_and(|u| unit_visible(u, sight, battle))
            }));
        battle.clear_damage_cues();
    }

    pub fn drain_damage_cues(&mut self) -> impl Iterator<Item = DamageCue> + '_ {
        // A command can also change HP directly between two simulation steps.
        self.collect_damage_cues();
        let viewer = self.local_side;
        self.damage_cues.drain(..).map(move |mut cue| {
            cue.side = Self::project_side(viewer, cue.side);
            cue
        })
    }

    pub fn drain_combat_effects(
        &mut self,
    ) -> impl Iterator<Item = (CombatVisual, Option<String>, Option<debris::Loss>)> + '_ {
        self.visuals
            .drain(..)
            .map(Self::project_effect(self.local_side))
    }

    // Project only the presentation copy, after visibility and ownership checks.
    fn project_effect(viewer: u8) -> impl FnMut(CombatEffect) -> CombatEffect {
        move |(mut event, name, loss)| {
            event.side = Self::project_side(viewer, event.side);
            match &mut event.kind {
                CombatVisualKind::ControlTaken {
                    previous_side: side,
                }
                | CombatVisualKind::InfantryMutation { owner: side, .. } => {
                    *side = Self::project_side(viewer, *side);
                }
                _ => {}
            }
            (event, name, loss)
        }
    }

    pub fn configure_impact_timing(&mut self, mut lifetime: impl FnMut(&str) -> u32) {
        self.configure_impact_clocks(|name| (lifetime(name), 1));
    }

    /// Bind total duration and the per-frame timer for each impact image.
    pub fn configure_impact_clocks(&mut self, mut clock: impl FnMut(&str) -> (u32, u32)) {
        if let (Some(battle), Some(rules)) = (&mut self.battle, &self.rules) {
            battle.set_rocket_exhaust_clocks(
                clock(MissileSample::TAKEOFF),
                clock(MissileSample::MOTOR_TRAIL),
            );
            if battle.is_campaign() {
                let mut cache = BTreeMap::new();
                for unit in rules.iter().filter(|unit| unit.kind == 0) {
                    let key = self.bindings.abilities.type_key_of(&unit.id);
                    let clocks = rules
                        .dead_bodies(unit.index)
                        .iter()
                        .map(|name| *cache.entry(name).or_insert_with(|| clock(name)));
                    battle.set_infantry_body_clocks(key, clocks);
                }
            }
            if let Some(name) = &rules.controlled_animation {
                battle.set_control_ring_clock(clock(name).1);
            }
            battle.set_impact_clocks(rules.weapons.impact_timing(clock));
        }
    }

    pub fn configure_muzzle_timing(&mut self, lifetime: impl FnMut(&str) -> u32) {
        if let (Some(battle), Some(rules)) = (&mut self.battle, &self.rules) {
            battle.set_muzzle_timing(rules.weapons.muzzle_timing(lifetime));
        }
    }

    pub fn configure_muzzle_clocks(&mut self, clock: impl FnMut(&str) -> (u32, u32)) {
        if let (Some(battle), Some(rules)) = (&mut self.battle, &self.rules) {
            battle.set_muzzle_clocks(rules.weapons.muzzle_timing(clock));
        }
    }

    /// Bind the death clip's MakeInfantry index and end visit once at load.
    pub fn configure_mutation(&mut self, animation: Option<(usize, u32)>, ion_ticks: u32) {
        if let (Some(battle), Some(rules)) = (&mut self.battle, &self.rules) {
            battle.set_ion_ticks(ion_ticks);
            self.bindings
                .abilities_mut()
                .bind_mutation(battle, rules, animation);
        }
    }

    pub fn configure_death_sequence(&mut self, code: u8, sequence: DeathSequence) {
        if let Some(battle) = &mut self.battle {
            battle.set_death_sequence(code, sequence);
        }
    }

    pub fn configure_death_gas(
        &mut self,
        bind: impl FnOnce(&Rules) -> (Vec<GasProfile>, Vec<GasEmitter>),
    ) {
        if let (Some(battle), Some(rules)) = (&mut self.battle, &self.rules) {
            let (profiles, emitters) = bind(rules);
            battle.set_death_gas(profiles, emitters);
        }
    }

    pub fn visible_fire_particles(&self) -> impl Iterator<Item = FireParticleSample<'_>> + '_ {
        self.battle
            .iter()
            .flat_map(|b| b.fire_particles())
            .filter(|sample| {
                let [x, y, _] = sample.position;
                self.vision.as_ref().is_none_or(|v| {
                    v.is_explored((x + 128).div_euclid(256), (y + 128).div_euclid(256))
                })
            })
    }

    pub fn visible_overload_sparks(
        &self,
    ) -> impl Iterator<Item = rera21_sim::battle::SparkSample> + '_ {
        self.battle
            .iter()
            .flat_map(|b| b.overload_sparks())
            .filter(|sample| {
                let [x, y, _] = sample.position;
                self.explored_cell((x + 128).div_euclid(256), (y + 128).div_euclid(256))
            })
    }

    pub fn visible_gas(&self) -> impl Iterator<Item = GasSample> + '_ {
        self.battle
            .iter()
            .flat_map(|b| b.active_gas())
            .filter(|sample| {
                let [x, y, _] = sample.position;
                self.vision.as_ref().is_none_or(|v| {
                    v.is_explored((x + 128).div_euclid(256), (y + 128).div_euclid(256))
                })
            })
    }

    pub fn set_infantry_blast_ticks(&mut self, ticks: u32) {
        if let Some(battle) = &mut self.battle {
            battle.set_infantry_blast_ticks(ticks);
        }
    }

    /// Bind only for a local campaign or skirmish. There is no wire
    /// option for clients to change synchronized timing using local art.
    pub fn set_local_move_flash_ticks(&mut self, ticks: u32) {
        if let Some(battle) = &mut self.battle {
            battle.set_local_move_flash_ticks(ticks);
        }
    }

    pub fn impact_age(&self, id: u64) -> Option<u32> {
        self.battle.as_ref()?.impact_age(id)
    }

    pub fn configure_vehicle_losses(
        &mut self,
        profile: impl FnMut(&str, &Rules) -> debris::Profile,
    ) {
        self.bind_loss_profiles(false, profile);
    }

    pub fn configure_combat_losses(
        &mut self,
        profile: impl FnMut(&str, &Rules) -> debris::Profile,
    ) {
        self.bind_loss_profiles(true, profile);
    }

    fn bind_loss_profiles(
        &mut self,
        buildings: bool,
        mut profile: impl FnMut(&str, &Rules) -> debris::Profile,
    ) {
        let (Some(battle), Some(rules)) = (&mut self.battle, &self.rules) else {
            return;
        };
        let mut profiles = BTreeMap::new();
        for unit in rules.iter().filter(|t| {
            t.kind == rera21_sim::battle::KIND_TANK || (buildings && t.kind == KIND_BASE)
        }) {
            let key = self.bindings.abilities.type_key_of(&unit.id);
            if key != 0 {
                profiles.insert(key, profile(&unit.id, rules));
            }
        }
        if buildings {
            battle.set_impact_debris(
                rules
                    .weapons
                    .impact_debris()
                    .map(|(index, name)| (index, profile(name, rules)))
                    .collect(),
            );
        }
        battle.set_loss_profiles(profiles);
    }

    /// Draw the simulated physical bodies without placing them back in
    /// the selectable roster or revealing trajectories through the shroud.
    pub fn visible_wrecks(&self) -> impl Iterator<Item = (&rera21_sim::battle::WreckPose, &str)> {
        self.battle
            .iter()
            .flat_map(|battle| battle.wreck_poses())
            .filter_map(|pose| {
                let [x, y, _] = pose.position;
                if self.vision.as_ref().is_some_and(|v| {
                    !v.is_explored((x + 128).div_euclid(256), (y + 128).div_euclid(256))
                }) {
                    return None;
                }
                let unit = self
                    .bindings
                    .abilities
                    .techno_for_type_key(self.rules.as_ref()?, pose.type_key)?;
                Some((pose, unit.id.as_str()))
            })
    }

    /// Keep the presentation history while a hull is off camera. A hidden
    /// hull exposes no position, ownership or type to the draw loop.
    pub fn oldest_sinking_tick(&self) -> Option<u32> {
        Some(self.battle.as_ref()?.sinking_hulls().first()?.started)
    }

    pub fn visible_sinking(
        &self,
    ) -> impl Iterator<Item = (&rera21_sim::battle::SinkingHull, &str)> {
        self.battle
            .iter()
            .flat_map(|battle| battle.sinking_hulls())
            .filter_map(|hull| {
                let [x, y, _] = hull.position;
                if self.vision.as_ref().is_some_and(|v| {
                    !v.is_explored((x + 128).div_euclid(256), (y + 128).div_euclid(256))
                }) {
                    return None;
                }
                let unit = self
                    .bindings
                    .abilities
                    .techno_for_type_key(self.rules.as_ref()?, hull.type_key)?;
                Some((hull, unit.id.as_str()))
            })
    }

    pub fn fragment_sample(&self, id: u64) -> Option<FragmentSample> {
        self.battle.as_ref()?.fragment_sample(id)
    }

    pub fn drain_fragment_effects(&mut self) -> impl Iterator<Item = FragmentEffect> + '_ {
        self.fragment_effects.drain(..)
    }

    /// Trail positions visible at their emission step.
    pub fn drain_wakes(&mut self) -> impl Iterator<Item = WakeSample> + '_ {
        self.wake_samples.drain(..)
    }

    /// Visible positions collected during the most recent batch of steps.
    pub fn visible_missiles(&self) -> &[MissileSample] {
        &self.missile_samples
    }

    /// Draw each combat step once, including the intermediate samples of a
    /// batch. The event-time shroud is authoritative for each sample.
    pub fn missile_samples(&mut self) -> &[MissileSample] {
        self.round_samples().0
    }

    pub fn round_samples(&mut self) -> (&[MissileSample], &[RoundHold]) {
        let batch = self.round_batch();
        (batch.visible, batch.holds)
    }

    pub fn round_batch(&mut self) -> RoundBatch<'_> {
        self.missile_samples
            .sort_unstable_by_key(|s| (s.key(), s.tick));
        self.round_holds.sort_unstable_by_key(|s| (s.key(), s.tick));
        self.underlay.order();
        self.obscured_rounds.sort_unstable();
        self.rider_shots.sort_unstable();
        RoundBatch {
            riders: &self.rider_shots,
            session: self,
            visible: &self.missile_samples,
            holds: &self.round_holds,
            obscured: &self.obscured_rounds,
        }
    }

    fn collect_tick_fx(&mut self, shots: &mut Vec<ShotDto>, impacts: &mut Vec<ShotDto>) {
        self.select_actor(self.local_side);
        self.collect_deployment_cues();
        self.collect_facility_cues();
        self.collect_damage_cues();
        self.collect_impacts(0, impacts);
        let listening = !self.local_is_observer() && !self.observing_skirmish_defeat();
        let battle = self.battle.as_mut().expect("session present");
        if listening {
            for i in battle.sensed_enemies(battle.human_side()) {
                let u = &battle.units()[i];
                if unit_visible_at(u, i, self.vision.as_ref(), battle) {
                    self.sensor_cues.push(SensorCue {
                        x: u.x,
                        y: u.y,
                        tick: battle.tick_count(),
                    });
                }
            }
        }
        let vision = self.vision.as_ref();
        for (drop, _) in self.support.released_at(battle.tick_count()) {
            if support::Support::visible_descent(drop, battle, vision) {
                self.chute_cues.push(drop.source);
            }
        }
        for &effect in battle.fragment_effects() {
            let [x, y, _] = effect.position;
            if vision
                .is_none_or(|v| v.is_explored((x + 128).div_euclid(256), (y + 128).div_euclid(256)))
            {
                self.fragment_effects.push(effect);
            }
        }
        battle.visit_wakes(|wake| {
            let [x, y, _] = wake.position;
            if vision.is_none_or(|v| {
                v.is_explored((x + 128).div_euclid(256), (y + 128).div_euclid(256))
                    && shroud_id_visible(wake.from, battle, v)
            }) {
                self.wake_samples.push(wake);
            }
        });
        // Keep every visible sample, but only the current set of hidden
        // flights. Absence from both sets on the final step ends a flight.
        self.obscured_rounds.clear();
        for sample in battle.missile_samples() {
            let x = sample.position[0].saturating_add(128).div_euclid(256);
            let y = sample.position[1].saturating_add(128).div_euclid(256);
            let visible = vision.is_none_or(|v| {
                v.is_explored(x, y) && shroud_source_visible(sample.from, battle, v)
            });
            underlay::record(
                sample,
                visible,
                &mut self.missile_samples,
                &mut self.underlay.samples,
            );
            if !visible {
                self.obscured_rounds.push(sample.key());
            }
        }
        for &hold in battle.round_holds() {
            let visible = vision.is_none_or(|v| shroud_id_visible(hold.from, battle, v));
            underlay::record(
                hold,
                visible,
                &mut self.round_holds,
                &mut self.underlay.holds,
            );
        }
        self.collect_combat_visuals(0);
        self.collect_shots(shots);
        self.select_actor(SIDE_PLAYER);
    }

    fn collect_combat_visuals(&mut self, first: usize) {
        let battle = self.battle.as_mut().expect("session present");
        let mut losses = battle.take_combat_losses();
        let vision = self.vision.as_ref();
        for &event in &battle.combat_visuals()[first..] {
            // Weather is global. Do not trim an overhead cloud to the
            // explored footprint or expose any units beneath it.
            let overhead = matches!(
                event.kind,
                CombatVisualKind::Power(
                    PowerPhase::StormCloud { .. }
                        | PowerPhase::StormBolt { .. }
                        | PowerPhase::StormApproaching
                        | PowerPhase::StormStart
                )
            );
            // The shutter belongs to the visible aircraft. Its ground cell
            // can still be shrouded because the scan is projected at altitude.
            let own_camera = matches!(event.kind, CombatVisualKind::Power(PowerPhase::SpyCamera))
                && sight_contributor(battle, event.side);
            let global_reveal = event.kind == CombatVisualKind::CratePickup(PowerupKind::Reveal);
            let masked =
                !overhead && !own_camera && !global_reveal && !effect_explored(&event, vision);
            if masked
                && (!self.underlay.expansion_blasts
                    || !matches!(
                        event.kind,
                        CombatVisualKind::VehicleDeath
                            | CombatVisualKind::BuildingDeath
                            | CombatVisualKind::AirLoss { .. }
                            | CombatVisualKind::WreckImpact { .. }
                            | CombatVisualKind::BridgeBlast
                            | CombatVisualKind::CrashImpact
                    ))
            {
                continue;
            }
            if matches!(
                event.kind,
                CombatVisualKind::TurretMotion { turning: true }
                    | CombatVisualKind::UnitCreated
                    | CombatVisualKind::ProductFinished
            ) && !unit_by_sorted_id(battle.units(), event.target)
                .is_some_and(|u| u.hp > 0 && unit_visible(u, vision, battle))
            {
                continue;
            }
            let name = match event.kind {
                CombatVisualKind::AirLoss { type_key }
                | CombatVisualKind::WreckImpact { type_key } => self
                    .rules
                    .as_ref()
                    .and_then(|rules| self.bindings.abilities.techno_for_type_key(rules, type_key))
                    .map(|unit| unit.id.clone()),
                CombatVisualKind::InfantryRemains {
                    type_key, variant, ..
                } => self.rules.as_ref().and_then(|rules| {
                    let unit = self
                        .bindings
                        .abilities
                        .techno_for_type_key(rules, type_key)?;
                    rules
                        .dead_bodies(unit.index)
                        .get(usize::from(variant))
                        .cloned()
                }),
                CombatVisualKind::BridgeBlast => self.rules.as_ref().and_then(|rules| {
                    // Cosmetic variants must not advance the scenario stream.
                    let clips = &rules.general.bridge_explosions;
                    let offset = event.x as u32 ^ (event.y as u32).rotate_left(16) ^ event.tick;
                    let mix = offset.wrapping_mul(2_654_435_761);
                    let index = (u64::from(mix) * clips.len() as u64) >> 32;
                    clips.get(index as usize).cloned()
                }),
                CombatVisualKind::CratePickup(kind) => self
                    .rules
                    .as_ref()
                    .and_then(|r| r.pickup_animation(kind))
                    .map(str::to_owned),
                CombatVisualKind::WallCrushed { overlay } => self
                    .rules
                    .as_ref()
                    .and_then(|r| r.wall_names.get(&overlay))
                    .cloned(),
                CombatVisualKind::UnitCreated
                | CombatVisualKind::ProductFinished
                | CombatVisualKind::ControlReleased
                | CombatVisualKind::Crushed
                | CombatVisualKind::VehicleCrushed
                | CombatVisualKind::ShipSinking
                | CombatVisualKind::CrashStarted
                | CombatVisualKind::CrashImpact
                | CombatVisualKind::InfantryDeath { .. }
                | CombatVisualKind::InfantryDeathClip { .. }
                | CombatVisualKind::InfantryMutation { .. }
                | CombatVisualKind::AirborneInfantryDeath(_)
                | CombatVisualKind::VehicleDeath
                | CombatVisualKind::BuildingDeath => self
                    .unit_meta
                    .get(&event.target)
                    .and_then(|m| m.type_id.clone()),
                _ => None,
            };
            let loss = if matches!(
                event.kind,
                CombatVisualKind::VehicleDeath
                    | CombatVisualKind::BuildingDeath
                    | CombatVisualKind::AirLoss { .. }
                    | CombatVisualKind::WreckImpact { .. }
            ) {
                losses.remove(&event.target)
            } else {
                None
            };
            if masked {
                self.underlay.effects.push((event, name, loss));
            } else {
                self.visuals.push((event, name, loss));
            }
        }
    }

    fn collect_shots(&mut self, shots: &mut Vec<ShotDto>) {
        let battle = self.battle.as_ref().expect("session present");
        let vision = self.vision.as_ref();
        let rules = self.rules.as_ref();
        let first = shots.len();
        append_visible_fx(
            shots,
            battle.shots(),
            battle,
            vision,
            rules,
            FxRoute::Launch,
            |event, visible, masked| {
                if let Some((shot, muzzle)) = masked {
                    self.underlay.release(shot, muzzle, event, battle);
                }
                if let Some(cue) = WeaponCue::released(event, visible, battle, vision) {
                    if cue.occupant
                        && let Some(key) = cue.type_key.checked_sub(1)
                    {
                        self.rider_shots
                            .push((cue.tick, cue.from, key, Some(cue.elite)));
                    }
                    self.weapon_cues.push(cue);
                }
            },
        );
        if battle.carried_count() != 0
            && let Some(rules) = rules
        {
            for shot in &shots[first..] {
                if shot.from != SHROUD_CLEARED_ID
                    && unit_by_sorted_id(battle.units(), shot.from).is_none()
                    && battle.open_transporter(shot.from).is_some()
                    && let Some(id) = self
                        .unit_meta
                        .get(&shot.from)
                        .and_then(|m| m.type_id.as_deref())
                    && let Some(techno) = rules.get(id)
                {
                    self.rider_shots
                        .push((shot.tick, shot.from, techno.index, None));
                }
            }
        }
        // Ring segments carry precise event-time coordinates. Discard
        // hidden endpoints instead of attaching them to a scrubbed id.
        for (event, endpoints) in battle.disk_segments() {
            let raw = shot_dto(event, rules);
            let visible = match vision {
                Some(view) => shroud_shot(raw, battle, view),
                None => Some(raw),
            };
            if let Some(cue) = WeaponCue::released(event, visible.as_ref(), battle, vision) {
                self.weapon_cues.push(cue);
            }
            let Some(mut dto) = visible.filter(|s| s.from == event.from && s.to == event.to) else {
                continue;
            };
            if let Some(laser) = &mut dto.laser {
                laser.segment = Some(*endpoints);
            }
            if event.effect.laser.is_some_and(|laser| laser.starts_charge) {
                self.disk_charge_cues.push((dto.from, endpoints[0]));
            }
            shots.push(dto);
        }
    }

    fn collect_impacts(&mut self, first: usize, impacts: &mut Vec<ShotDto>) {
        let battle = self.battle.as_mut().expect("session present");
        for (event, source, burst) in battle.drain_impact_debris() {
            if self
                .vision
                .as_ref()
                .is_some_and(|v| !v.is_explored(event.x, event.y))
            {
                continue;
            }
            let name = match source {
                debris::Source::Weapon(index) => {
                    let Some(id) = self
                        .rules
                        .as_ref()
                        .and_then(|r| r.weapons.impact_debris_name(index))
                    else {
                        continue;
                    };
                    Some(id.to_owned())
                }
                debris::Source::Metallic => None,
            };
            self.visuals.push((event, name, Some(burst)));
        }
        append_visible_fx(
            impacts,
            &battle.impacts()[first..],
            battle,
            self.vision.as_ref(),
            self.rules.as_ref(),
            FxRoute::Contact,
            |_, _, masked| {
                if let Some((mut dto, _)) = masked {
                    dto.to = SHROUD_CLEARED_ID;
                    // A covered interception still ends the flight, even
                    // when this profile suppresses the blast at its origin.
                    if !self.underlay.expansion_blasts {
                        dto.anim.clear();
                        dto.impact_light = None;
                    }
                    self.underlay.contacts.push(dto);
                }
            },
        );
    }

    fn campaign_ended(&self) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|battle| battle.winner().is_some())
    }

    /// End the battle once the declared result has been savoured.
    fn settle_campaign(&mut self) {
        let Some(ending) = self.mission.as_ref().and_then(Mission::ending) else {
            return;
        };
        if let Some(battle) = self.battle.as_mut()
            && ending.due(battle.tick_count(), self.settlement.savour_delay())
        {
            battle.end_campaign(ending.winner());
        }
    }

    fn apply_mission_tick(&mut self, selected: &[u32]) -> Vec<SightEffect> {
        if self.mission.is_none() || self.battle.is_none() {
            return Vec::new();
        }
        {
            let battle = self.battle.as_mut().expect("checked above");
            let mission = self.mission.as_mut().expect("checked above");
            let rules = self.rules.as_ref();
            let unit_meta = &self.unit_meta;
            // A transfer between two houses on the same tactical side still changes
            // who may use the factory. Transient controllers never replace its owner.
            for event in battle.campaign_events() {
                if let CampaignEvent::OwnerChanged { id } = *event
                    && let Some(unit) = unit_by_sorted_id(battle.units(), id)
                    && !battle.is_controlled(id)
                {
                    let side = unit.side;
                    let owner = battle.mission_house(id).or_else(|| {
                        (side == SIDE_NEUTRAL)
                            .then(|| mission.house_slot("Neutral"))
                            .flatten()
                    });
                    if let Some(slot) = owner {
                        mission.register_house_slot(id, slot);
                        self.registered_owners.insert(id);
                    } else {
                        mission.forget_owner(id);
                        self.registered_owners.remove(&id);
                    }
                }
            }
            self.crew_skip.clear();
            for (_, target) in battle.control_links() {
                if !self.registered_owners.contains(&target) {
                    self.crew_skip.insert(target);
                }
            }
            // Bind new field units before counting, even if their producer is
            // computer controlled. Passenger owners persist while transported.
            for unit in battle.population_units() {
                if unit.hp > 0
                    && !self.registered_owners.contains(&unit.id)
                    && !self.crew_skip.contains(&unit.id)
                    && let Some(slot) = battle.mission_house(unit.id)
                {
                    mission.register_house_slot(unit.id, slot);
                    self.registered_owners.insert(unit.id);
                }
            }
            let passengers = || battle.passengers().map(|(_, unit)| unit);
            let population = battle
                .population_units()
                .chain(passengers())
                .filter(|unit| !self.crew_skip.contains(&unit.id));
            mission.observe_population_iter(population, battle.credits(), |id| {
                unit_meta.get(&id)?.type_id.as_deref()
            });
            mission.houses.supply.player_blackout = self.factory.blackout_frames() > 0;
            observe_mission_world(mission, battle, rules, unit_meta);
            // Prior-frame shroud only; no shroud → never pretend explored. Locked → empty.
            let focus_buf;
            let focus: &[u32] = if mission.input_locked() || selected.is_empty() {
                &[]
            } else {
                focus_buf = ally_selected_on_field(battle, selected);
                focus_buf.as_ref()
            };
            if let Some(screen) = &self.screen_sight {
                screen.survey(mission, battle, Survey::Step);
            }
            mission.observe_selection(focus);
            mission.observe_types(
                rules,
                live_type_ids(battle.units().iter().chain(passengers()), unit_meta),
            );
            mission.count_retiring_infantry(battle, rules);
            // New events emitted by actions belong to the next observe window.
            battle.clear_campaign_events();
            // Helpers leave before a trigger or a team can give them another task.
            if let Some(rules) = rules {
                mission.defend_bases(battle, rules, |id| techno_for(unit_meta, rules, id));
            }
        }
        let mut changes = effects::Changes::default();
        let (mut pass, mission) = self.mission_pass();
        pass.advance(mission, &mut changes);
        let sight = mission.drain_sight();
        self.apply_map_view();
        if changes.arrivals {
            self.survey_objects(Survey::Placed);
        }
        self.finish_mission_actions(changes);
        // After advance + spawn: run team scripts once; stop once the campaign ended.
        if !self.campaign_ended() {
            if let (Some(battle), Some(mission), Some(rules)) = (
                self.battle.as_mut(),
                self.mission.as_mut(),
                self.rules.as_ref(),
            ) {
                let deploy = ScriptDeploy::new(
                    rules,
                    &mut self.factory,
                    &mut self.unit_meta,
                    &mut self.bindings,
                );
                // Live Support so IronCurtain / ChronoSphere use real charges.
                mission.tick_teams_with_support(battle, Some(deploy), Some(&mut self.support));
            } else if let (Some(battle), Some(mission)) =
                (self.battle.as_mut(), self.mission.as_mut())
            {
                mission.tick_teams_with_support(battle, None, Some(&mut self.support));
            }
        }
        sight
    }

    fn mission_pass(&mut self) -> (effects::ActionPass<'_>, &mut Mission) {
        (
            effects::ActionPass {
                sales: &mut self.sales,
                harvest: &mut self.harvest,
                battle: self.battle.as_mut().expect("active campaign"),
                rules: self.rules.as_mut(),
                meta: &mut self.unit_meta,
                next_id: &mut self.next_id,
                registered: &mut self.registered_owners,
                support: &mut self.support,
                bindings: &mut self.bindings,
                factory: &mut self.factory,
            },
            self.mission.as_mut().expect("active campaign"),
        )
    }

    fn apply_mission_sight(&mut self, mut effects: Vec<SightEffect>) {
        let mut changes = effects::Changes::default();
        let mut fired = false;
        // Nested reveals precede the next action. Each delivery retires
        // at least one object, including for cyclic trigger graphs.
        effects.reverse();
        while let Some(effect) = effects.pop() {
            let (Some(vision), Some(screen), Some(battle), Some(mission)) = (
                &mut self.vision,
                &mut self.screen_sight,
                &mut self.battle,
                &mut self.mission,
            ) else {
                return;
            };
            let reveals = !matches!(effect, SightEffect::Hide { .. } | SightEffect::Reset);
            apply_sight_effects(vision, Some(screen), battle, [effect]);
            if reveals && screen.survey(mission, battle, Survey::Reveal) {
                let (mut pass, mission) = self.mission_pass();
                if pass.discover(mission, &mut changes) {
                    fired = true;
                    effects.extend(mission.drain_sight().into_iter().rev());
                }
            }
        }
        if fired {
            self.finish_mission_actions(changes);
            self.settle_campaign();
        }
    }

    fn finish_mission_actions(&mut self, changes: effects::Changes) {
        if changes.arrivals && self.bindings.is_live() {
            let battle = self.battle.as_mut().expect("active campaign");
            self.bindings
                .rebind_roster(battle, self.rules.as_ref(), &self.unit_meta);
        }
        for id in changes.reveal {
            self.apply_ally_reveal_for_unit(id);
        }
        // Mission actions 85/86 rewrite growth gates — push into harvest once per tick.
        if let Some(mission) = self.mission.as_ref() {
            self.harvest
                .set_growth_flags(mission.tiberium_growth(), mission.vein_growth());
        }
        // Campaign MakeAlly / house diplomacy → shared fog + AllyReveal (not every tick copy).
        self.sync_diplomacy_vision(false);
        // Same-tick flash bind after reinforcements (even when none spawned).
        {
            let battle = self.battle.as_ref().expect("checked above");
            let mission = self.mission.as_mut().expect("checked above");
            bind_session_flashes(mission, battle, &self.unit_meta);
        }
    }

    fn move_units(&mut self, mut ids: Vec<u32>, x: i32, y: i32, kind: OrderKind) -> BattleResponse {
        if kind == OrderKind::Move
            && let [id] = ids.as_slice()
            && let Some(b) = self.battle.as_ref()
            && unit_by_sorted_id(b.units(), *id).is_some_and(|unit| unit.kind == KIND_BASE)
            && (self.building_ground(*id).is_none() || !b.cell_playable(x, y))
        {
            return BattleResponse::error("invalid_request");
        }
        if !valid_ids_len(&ids) {
            return BattleResponse::error("invalid_request");
        }
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        if !orders::in_map(x, y, self.width, self.height) || !player_owned(battle, &ids) {
            return BattleResponse::error("invalid_request");
        }
        // Validate the full request first. A rejected recipient must not lose
        // its script, boarding reservation, or current order to a mixed move.
        let accepted = battle.issue_immediate_move(&mut ids, kind, x, y);
        if ids.is_empty() {
            return self.snapshot_shots(Vec::new(), Vec::new());
        }
        let ids = ids.as_slice();
        let tick = battle.tick_count();
        let focus = OrderFocus::Cell { x, y };
        if accepted == 0 {
            return BattleResponse::error("invalid_request");
        }
        if matches!(kind, OrderKind::Move | OrderKind::AttackMove)
            && ids.iter().any(|&id| {
                unit_by_sorted_id(battle.units(), id).is_some_and(|u| u.kind != KIND_BASE)
            })
        {
            battle.note_player_move_flash();
        }
        battle.cancel_boarding(ids);
        self.harvest.interrupt(ids, tick);
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(ids);
        }
        self.feedback.record_order(kind, tick, ids[0], focus, false);
        self.refresh_session_vision();
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn attack_units(&mut self, ids: &[u32], target: u32, terrain: bool) -> BattleResponse {
        if !valid_ids_len(ids) {
            return BattleResponse::error("invalid_request");
        }
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        if !player_owned(battle, ids) || !battle.player_opposes_target(ids, target) {
            return BattleResponse::error("invalid_request");
        }
        if !terrain
            && !unit_by_sorted_id(battle.units(), target)
                .is_some_and(|u| u.hp > 0 && unit_visible(u, self.vision.as_ref(), battle))
        {
            return BattleResponse::error("invalid_request");
        }
        let tick = battle.tick_count();
        // An enemy can be valid while every selected weapon is ineligible.
        // Return the unchanged state without replaying or acknowledging a shot.
        let (ids, control) = battle.order_attack_with_feedback(ids, target);
        if ids.is_empty() {
            return self.snapshot_shots(Vec::new(), Vec::new());
        }
        self.harvest.interrupt(ids, tick);
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(ids);
        }
        let unit = ids.first().copied().unwrap_or(0);
        if control {
            self.feedback.record_class(
                feedback::feedback_for_control(),
                tick,
                unit,
                -1,
                -1,
                target,
            );
        } else {
            self.feedback.record_order(
                OrderKind::Attack,
                tick,
                unit,
                OrderFocus::Unit { id: target },
                false,
            );
        }
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn produce_unit(&mut self, kind: u8) -> BattleResponse {
        if kind > 1 {
            return BattleResponse::error("invalid_request");
        }
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        // Real rules use factory.build / tech tree; close the legacy kind bypass.
        if self.rules.is_some() {
            return BattleResponse::error("invalid_request");
        }
        if let Err(code) = battle.produce(kind) {
            return BattleResponse::error(code);
        }
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn cancel_produce(&mut self) -> BattleResponse {
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        if let Err(code) = battle.cancel() {
            return BattleResponse::error(code);
        }
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn repair_computer_buildings(&mut self) {
        let (Some(battle), Some(rules)) = (self.battle.as_mut(), self.rules.as_ref()) else {
            return;
        };
        let policy = &rules.general.skirmish_ai;
        let Some(iq) = policy.iq_repair_sell else {
            return;
        };
        let reserve = policy.credit_reserve.unwrap_or(0);
        for i in 0..battle.computer_repair_sites().len() {
            let (id, side, owner) = battle.computer_repair_sites()[i];
            if let Some(mission) = &mut self.mission {
                let Some((plan, ready, row)) =
                    owner.and_then(|slot| mission.houses.repair_account(slot))
                else {
                    continue;
                };
                let Some(plan) = mission.plans.get_mut(plan).filter(|plan| plan.iq >= iq) else {
                    continue;
                };
                battle.service_computer_repair(
                    id,
                    &mut plan.credits,
                    ready,
                    reserve,
                    policy.repair_delay[row],
                );
            } else if let Ok(i) = self
                .opponents
                .binary_search_by_key(&side, opponent::Opponent::side)
                && let Some((balance, ready, row)) = self.opponents[i].repair_account(iq)
            {
                battle.service_computer_repair(
                    id,
                    balance,
                    ready,
                    reserve,
                    policy.repair_delay[row],
                );
            }
        }
    }

    fn repair_unit(&mut self, id: u32) -> BattleResponse {
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        if !player_owned(battle, &[id]) {
            return BattleResponse::error("invalid_request");
        }
        if self.sales.iter().any(|order| order.id == id) {
            return BattleResponse::error("invalid_request");
        }
        if let Err(code) = battle.repair(id) {
            return BattleResponse::error(code);
        }
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn stop_units(&mut self, ids: &[u32]) -> BattleResponse {
        if !valid_ids_len(ids) {
            return BattleResponse::error("invalid_request");
        }
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        let pending = battle.order_effects().len();
        let spec = OrderSpec::immediate(OrderKind::Stop, OrderFocus::None);
        let result = orders::dispatch_order(battle, ids, spec, self.width, self.height);
        if let Some(code) = result.err() {
            return BattleResponse::error(code);
        }
        battle.cancel_boarding(ids);
        // Move and Stop both interrupt mining. Only the accepted Stop batch
        // enters Guard, even when another drive was issued in this same tick.
        let mut stopped = Vec::new();
        for effect in &battle.order_effects()[pending..] {
            if let rera21_sim::battle::OrderEffect::HarvestStop { unit } = *effect {
                stopped.push(unit);
            }
        }
        stopped.sort_unstable();
        stopped.dedup();
        self.drain_session_order_effects(&stopped);
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    pub fn can_escort(&self, ids: &[u32], target: u32) -> bool {
        self.visible_body(target)
            .is_some_and(|b| b.can_guard(ids, OrderFocus::Unit { id: target }))
    }

    pub fn can_guard_area(&self, ids: &[u32], x: i32, y: i32) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|b| b.can_guard(ids, OrderFocus::Cell { x, y }))
    }

    fn guard_units(&mut self, mut ids: Vec<u32>, focus: OrderFocus) -> BattleResponse {
        if !valid_ids_len(&ids)
            || focus
                .unit()
                .is_some_and(|id| self.visible_body(id).is_none())
        {
            return BattleResponse::error("invalid_request");
        }
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        if !player_owned(battle, &ids) {
            return BattleResponse::error("invalid_request");
        }
        if focus.is_none() {
            // An untargeted Guard resolves per actor. Only accepted members
            // end their prior job. Drain now so a same-tick Move or Stop wins.
            let spec = OrderSpec::immediate(OrderKind::Guard, focus);
            if battle.issue_player_orders(&ids, spec) != 0 {
                self.apply_session_order_effects();
            }
            return self.snapshot_shots(Vec::new(), Vec::new());
        }
        ids.retain(|id| battle.can_guard(core::slice::from_ref(id), focus));
        let kind = OrderKind::GuardArea;
        let ids = ids.as_slice();
        let tick = battle.tick_count();
        let spec = OrderSpec::immediate(kind, focus);
        let result = orders::dispatch_order(battle, ids, spec, self.width, self.height);
        if let Some(code) = result.err() {
            return BattleResponse::error(code);
        }
        battle.cancel_boarding(ids);
        self.harvest.interrupt(ids, tick);
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(ids);
        }
        let unit = ids.first().copied().unwrap_or(0);
        self.feedback.record_order(kind, tick, unit, focus, false);
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn scatter_units(&mut self, ids: &[u32]) -> BattleResponse {
        if !valid_ids_len(ids) {
            return BattleResponse::error("invalid_request");
        }
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        let tick = battle.tick_count();
        let spec = OrderSpec::immediate(OrderKind::Scatter, OrderFocus::None);
        let result = orders::dispatch_order(battle, ids, spec, self.width, self.height);
        if let Some(code) = result.err() {
            return BattleResponse::error(code);
        }
        battle.cancel_boarding(ids);
        self.harvest.interrupt(ids, tick);
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(ids);
        }
        let unit = ids.first().copied().unwrap_or(0);
        self.feedback
            .record_order(OrderKind::Scatter, tick, unit, OrderFocus::None, false);
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn board_units(&mut self, ids: &[u32], target: u32) -> BattleResponse {
        if self.battle.is_none() {
            return BattleResponse::error("no_session");
        }
        if ids.is_empty() {
            return BattleResponse::error("invalid_transport");
        }
        // Resolve Rules sizes before mutably borrowing the battle.
        let (capacity, size_limit, sized) = {
            let Some(rules) = self.rules.as_ref() else {
                return BattleResponse::error("invalid_transport");
            };
            let battle = self.battle.as_ref().expect("checked above");
            if !player_owned(battle, ids)
                || !unit_by_sorted_id(battle.units(), target)
                    .is_some_and(|u| unit_visible(u, self.vision.as_ref(), battle))
            {
                return BattleResponse::error("invalid_transport");
            }
            let Some(carrier) = techno_for(&self.unit_meta, rules, target) else {
                return BattleResponse::error("invalid_transport");
            };
            if carrier.passengers == 0 {
                return BattleResponse::error("invalid_transport");
            }
            let mut sized: Vec<(u32, u8)> = Vec::with_capacity(ids.len());
            for &id in ids {
                let Some(passenger) = techno_for(&self.unit_meta, rules, id) else {
                    return BattleResponse::error("invalid_transport");
                };
                sized.push((id, passenger.size));
            }
            (carrier.passengers, carrier.size_limit, sized)
        };
        let battle = self.battle.as_mut().expect("checked above");
        if !battle.board(&sized, target, capacity, size_limit) {
            return BattleResponse::error("invalid_transport");
        }
        let tick = battle.tick_count();
        self.harvest.interrupt(ids, tick);
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(ids);
        }
        self.refresh_session_vision();
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn unload_unit(&mut self, id: u32) -> BattleResponse {
        match self.apply_unload_unit(id) {
            Ok(_) => {
                if let Some(mission) = self.mission.as_mut() {
                    mission.detach_orders(&[id]);
                }
                self.refresh_session_vision();
                self.snapshot_shots(Vec::new(), Vec::new())
            }
            Err(code) => BattleResponse::error(code),
        }
    }

    fn garrison_units(&mut self, ids: &[u32], target: u32) -> BattleResponse {
        if self.battle.is_none() {
            return BattleResponse::error("no_session");
        }
        // Same static gates as [`Self::can_garrison`] before the mutating sim order.
        if !self.can_garrison(ids, target) {
            return BattleResponse::error("invalid_garrison");
        }
        let battle = self.battle.as_mut().expect("checked above");
        if !battle.garrison(ids, target) {
            return BattleResponse::error("invalid_garrison");
        }
        let tick = battle.tick_count();
        self.harvest.interrupt(ids, tick);
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(ids);
        }
        self.refresh_session_vision();
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn capture_building(&mut self, id: u32, target: u32) -> BattleResponse {
        if self.battle.is_none() {
            return BattleResponse::error("no_session");
        }
        // Use the same live house, visibility and target checks as the cursor.
        if !matches!(
            self.contextual_order(&[id], target),
            Some(Request::Capture { .. })
        ) {
            return BattleResponse::error("invalid_capture");
        }
        let battle = self.battle.as_mut().expect("checked above");
        if !battle.capture(id, target) {
            return BattleResponse::error("invalid_capture");
        }
        let tick = battle.tick_count();
        self.harvest.interrupt(&[id], tick);
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(&[id]);
        }
        // Occupation / engineer capture: AllyReveal the new owner's base footprint.
        self.apply_ally_reveal_for_unit(target);
        self.refresh_session_vision();
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn infiltrate_building(&mut self, id: u32, target: u32) -> BattleResponse {
        if !matches!(
            self.contextual_order(&[id], target),
            Some(Request::Infiltrate { .. })
        ) {
            return BattleResponse::error("invalid_infiltration");
        }
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        if !battle.infiltrate(id, target) {
            return BattleResponse::error("invalid_infiltration");
        }
        self.harvest.interrupt(&[id], battle.tick_count());
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(&[id]);
        }
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn enter_facility(&mut self, ids: &[u32], target: u32) -> BattleResponse {
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        let Some(kind) = battle.facility_kind(target) else {
            return BattleResponse::error("invalid_facility");
        };
        if !valid_ids_len(ids)
            || !player_owned(battle, ids)
            || !unit_by_sorted_id(battle.units(), target)
                .is_some_and(|u| unit_visible(u, self.vision.as_ref(), battle))
            || !battle.enter(ids, target, kind)
        {
            return BattleResponse::error("invalid_facility");
        }
        self.harvest.interrupt(ids, battle.tick_count());
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(ids);
        }
        self.refresh_session_vision();
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn demolish_building(&mut self, id: u32, target: u32) -> BattleResponse {
        if self.battle.is_none() {
            return BattleResponse::error("no_session");
        }
        {
            let battle = self.battle.as_ref().expect("checked above");
            if !player_owned(battle, &[id]) {
                return BattleResponse::error("invalid_request");
            }
            let Some(tgt) = battle
                .units()
                .iter()
                .find(|unit| unit.id == target && unit.side == SIDE_NEUTRAL && unit.hp > 0)
            else {
                return BattleResponse::error("invalid_request");
            };
            if !battle.can_demolish(id, target) {
                return BattleResponse::error("invalid_request");
            }
            if let Some(vision) = self.vision.as_ref()
                && !unit_visible(tgt, Some(vision), battle)
            {
                return BattleResponse::error("invalid_request");
            }
        }
        let battle = self.battle.as_mut().expect("checked above");
        if !battle.demolish(id, target) {
            return BattleResponse::error("invalid_request");
        }
        let tick = battle.tick_count();
        self.harvest.interrupt(&[id], tick);
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(&[id]);
        }
        self.refresh_session_vision();
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn build_unit(&mut self, type_id: &str) -> BattleResponse {
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        if self.rules.is_none() {
            return BattleResponse::error("invalid_request");
        }
        let result = self.factory.build(battle, type_id);
        match result {
            Ok(()) => self.snapshot_shots(Vec::new(), Vec::new()),
            Err(code) => BattleResponse::error(code),
        }
    }

    fn place_structure(&mut self, x: i32, y: i32, type_id: Option<&str>) -> BattleResponse {
        if self.battle.is_none() {
            return BattleResponse::error("no_session");
        }
        if self.rules.is_none() {
            return BattleResponse::error("invalid_request");
        }
        // Ready building only: every footprint cell must already be explored.
        // empty_queue / not_ready / invalid_type stay with factory (higher priority).
        let mut placement = None;
        if let Some((tid, w, h)) = self.factory.ready_building(type_id) {
            if !self.placement_explored(x, y, w, h) {
                return BattleResponse::error("cannot_place");
            }
            placement = self.rules.as_ref().and_then(|r| r.get(tid));
        }
        // Delivery mark excludes the structure committed by this place only.
        let prior_next = self.next_id;
        let result = {
            let Some(battle) = self.battle.as_mut() else {
                return BattleResponse::error("no_session");
            };
            let Some(rules) = self.rules.as_ref() else {
                return BattleResponse::error("invalid_request");
            };
            match type_id {
                Some(type_id) => self.factory.place_type(
                    battle,
                    rules,
                    &mut self.unit_meta,
                    &mut self.next_id,
                    (x, y),
                    type_id,
                ),
                None => {
                    self.factory
                        .place(battle, rules, &mut self.unit_meta, &mut self.next_id, x, y)
                }
            }
        };
        match result {
            Ok(()) => {
                if let (Some(mission), Some(techno)) = (&mut self.mission, placement) {
                    mission.record_player_product(techno);
                }
                let wall = placement.is_some_and(|t| t.wall);
                self.bind_additions(prior_next);
                self.settlement.note_place_building(wall);
                let exclude = self
                    .battle
                    .as_ref()
                    .and_then(|b| {
                        b.units()
                            .iter()
                            .filter(|u| {
                                u.side == b.human_side()
                                    && u.kind == 2
                                    && u.hp > 0
                                    && u.id >= prior_next
                            })
                            .map(|u| u.id)
                            .min()
                    })
                    .unwrap_or(prior_next);
                self.note_building_delivery(exclude);
                self.refresh_session_vision();
                self.snapshot_shots(Vec::new(), Vec::new())
            }
            Err(code) => BattleResponse::error(code),
        }
    }

    /// Record the primary BuildingType factory after a successful place only.
    ///
    /// Queue ready / failed place / MCV unfold / cancel must not call this.
    /// Does not touch economy, production queues, durations, or wire protocol.
    fn note_building_delivery(&mut self, exclude_id: u32) {
        let Some(factory_id) = self.pick_delivery_factory(exclude_id) else {
            return;
        };
        let Some(tick) = self.battle.as_ref().map(Battle::tick_count) else {
            return;
        };
        self.building_delivery = Some((factory_id, tick));
    }

    /// Own completed BuildingType factory used for the place delivery anim.
    ///
    /// A completed primary delivers first. A yard which is folding or
    /// changing ownership cannot deliver the building it just lost.
    fn pick_delivery_factory(&self, exclude_id: u32) -> Option<u32> {
        let battle = self.battle.as_ref()?;
        let rules = self.rules.as_ref()?;
        let eligible = |u: &Unit| {
            u.id != exclude_id
                && u.side == battle.human_side()
                && u.hp > 0
                && u.kind == KIND_BASE
                && battle.buildup(u.id).is_none()
                && !battle.is_controlled(u.id)
                && techno_for(&self.unit_meta, rules, u.id)
                    .is_some_and(|t| t.factory.eq_ignore_ascii_case(factory::FACTORY_BUILDING))
        };
        self.factory
            .primary_yard()
            .and_then(|id| unit_by_sorted_id(battle.units(), id))
            .filter(|u| eligible(u))
            .or_else(|| battle.units().iter().find(|u| eligible(u)))
            .map(|u| u.id)
    }

    /// A wall is sold by map coordinate. It has no unit, refund or mission tag.
    fn sell_wall(&mut self, x: i32, y: i32) -> BattleResponse {
        if self.battle.is_none() {
            return BattleResponse::error("no_session");
        }
        if !self.can_sell_wall(x, y)
            || !self
                .battle
                .as_mut()
                .is_some_and(|b| b.field_clear_overlay(x, y))
        {
            return BattleResponse::error("invalid_target");
        }
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn placement_explored(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        for dy in 0..h {
            for dx in 0..w {
                if !self.explored_cell(x.saturating_add(dx), y.saturating_add(dy)) {
                    return false;
                }
            }
        }
        true
    }

    fn pause_build(&mut self, type_id: &str) -> BattleResponse {
        if self.battle.is_none() {
            return BattleResponse::error("no_session");
        }
        if self.rules.is_none() {
            return BattleResponse::error("invalid_request");
        }
        match self.factory.pause_build(type_id) {
            Ok(()) => self.snapshot_shots(Vec::new(), Vec::new()),
            Err(code) => BattleResponse::error(code),
        }
    }

    fn cancel_build(&mut self, type_id: Option<&str>, all: bool) -> BattleResponse {
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        if self.rules.is_none() {
            return BattleResponse::error("invalid_request");
        }
        let result = match type_id {
            Some(type_id) if all => self.factory.cancel_type_all(battle, type_id),
            Some(type_id) => self.factory.cancel_type(battle, type_id),
            None => self.factory.cancel(battle),
        };
        match result {
            Ok(()) => self.snapshot_shots(Vec::new(), Vec::new()),
            Err(code) => BattleResponse::error(code),
        }
    }

    fn deploy_unit(&mut self, id: u32) -> BattleResponse {
        match self.apply_deploy_unit(id) {
            Ok(need_vision) => {
                if let Some(mission) = self.mission.as_mut() {
                    mission.detach_orders(&[id]);
                }
                if need_vision {
                    self.refresh_session_vision();
                }
                self.snapshot_shots(Vec::new(), Vec::new())
            }
            Err(code) => BattleResponse::error(code),
        }
    }

    /// Single-unit deploy without snapshot: brace toggle, else MCV morph.
    /// `Ok(true)` when vision must refresh (morph); toggle leaves fog alone.
    fn apply_deploy_unit(&mut self, id: u32) -> Result<bool, &'static str> {
        let Some(battle) = self.battle.as_mut() else {
            return Err("no_session");
        };
        let Some(rules) = self.rules.as_ref() else {
            return Err("invalid_request");
        };
        if let Some(host) = battle.bunker_host(id)
            && battle.player_controls(id)
        {
            return battle
                .exit_building(host)
                .then_some(true)
                .ok_or("invalid_request");
        }
        // Stance changes keep the same unit and its current controller.
        if battle.toggle_stance(id) {
            return Ok(false);
        }
        if battle.is_controlled(id) {
            return Err("invalid_request");
        }
        deploy::try_deploy(battle, rules, &mut self.factory, &mut self.unit_meta, id)
    }

    /// Unload / evacuate without snapshot. `Ok(true)` always refreshes vision on success.
    fn apply_unload_unit(&mut self, id: u32) -> Result<bool, &'static str> {
        let Some(battle) = self.battle.as_mut() else {
            return Err("no_session");
        };
        if !player_owned(battle, &[id]) {
            return Err("invalid_transport");
        }
        let ok = if let Some(host) = battle.bunker_host(id) {
            battle.exit_building(host)
        } else if battle.is_shelter(id) {
            battle.begin_shelter_exit(id)
        } else if battle.can_exit_facility(id) {
            battle.exit_building(id)
        } else {
            battle.unload(id)
        };
        if !ok {
            return Err("invalid_transport");
        }
        Ok(true)
    }

    /// Inspect the same actionable units before either rejecting a planned
    /// deployment or executing a group command. Consult the carrier index in selection order.
    fn deploy_actions<'a>(
        &'a self,
        battle: &'a Battle,
        rules: &'a Rules,
        ids: &'a [u32],
    ) -> impl Iterator<Item = (u32, deploy::DeploySelectedAction)> + 'a {
        use deploy::DeploySelectedAction::*;
        ids.iter().copied().filter_map(move |id| {
            let unit = unit_by_sorted_id(battle.units(), id)?;
            if unit.hp <= 0 || !battle.player_controls(id) || battle.sortie_home(id).is_some() {
                return None;
            }
            let captive = battle.is_controlled(id);
            if battle.bunker_host(id).is_some() || battle.can_toggle_stance(id) {
                Some((id, Toggle))
            } else if captive {
                None
            } else if battle.passengers_of(id).next().is_some() {
                Some((id, Unload))
            } else if deploy::can_morph_unit(battle, rules, &self.unit_meta, unit) {
                Some((id, Morph))
            } else {
                None
            }
        })
    }

    pub fn has_deploy_action(&self, ids: &[u32]) -> bool {
        let (Some(battle), Some(rules)) = (&self.battle, &self.rules) else {
            return false;
        };
        !ids.is_empty() && self.deploy_actions(battle, rules, ids).next().is_some()
    }

    /// Multi-select deploy: dedupe by stable order, classify from pre-exec state,
    /// keep passthrough independently, prefer undeployed toggles (else pack all),
    /// reuse single-unit apply paths, one final snapshot.
    fn deploy_selected_units(&mut self, ids: &[u32]) -> BattleResponse {
        if !valid_ids_len(ids) {
            return BattleResponse::error("invalid_request");
        }
        if self.battle.is_none() {
            return BattleResponse::error("no_session");
        }
        if self.rules.is_none() {
            return BattleResponse::error("invalid_request");
        }

        let unique = deploy::dedupe_stable(ids);
        let plan = {
            let battle = self.battle.as_ref().expect("checked above");
            let rules = self.rules.as_ref().expect("checked above");
            let classified: Vec<_> = self.deploy_actions(battle, rules, &unique).collect();
            let undeployed = |id: u32| !battle.is_deployed(id);
            deploy::order_deploy_selected(&classified, undeployed)
        };

        if plan.is_empty() {
            return BattleResponse::error("invalid_request");
        }

        let mut succeeded = Vec::with_capacity(plan.len());
        let mut need_vision = false;
        for (id, action) in plan {
            let applied = match action {
                deploy::DeploySelectedAction::Unload => self.apply_unload_unit(id),
                deploy::DeploySelectedAction::Toggle | deploy::DeploySelectedAction::Morph => {
                    self.apply_deploy_unit(id)
                }
            };
            if let Ok(vision) = applied {
                succeeded.push(id);
                need_vision |= vision;
            }
        }

        if succeeded.is_empty() {
            return BattleResponse::error("invalid_request");
        }
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(&succeeded);
        }
        if need_vision {
            self.refresh_session_vision();
        }
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    fn state(&mut self) -> BattleResponse {
        if self.battle.is_none() {
            return BattleResponse::error("no_session");
        }
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    /// Apply the same profiles as opening units, without rebuilding the live roster.
    /// The producer allocates increasing IDs, but reservations can leave gaps.
    fn bind_additions(&mut self, first: u32) {
        if self.next_id <= first || !self.bindings.is_live() {
            return;
        }
        let Some(battle) = self.battle.as_mut() else {
            return;
        };
        let start = battle.units().partition_point(|unit| unit.id < first);
        for i in start..battle.units().len() {
            let id = battle.units()[i].id;
            if id >= self.next_id {
                break;
            }
            let _ = self
                .bindings
                .bind_unit(battle, self.rules.as_ref(), &self.unit_meta, id);
        }
    }

    fn tick_economy(&mut self) {
        let Some(rules) = self.rules.as_ref() else {
            return;
        };
        let Some(battle) = self.battle.as_mut() else {
            return;
        };
        if battle.winner().is_some() {
            return;
        }
        // One house visit for all outages. Expire old timers before accepting
        // new spy events or shields, including houses with idle factories.
        battle.advance_mission_blackouts();
        self.factory.decay_blackout();
        for opponent in &mut self.opponents {
            opponent.decay_blackout();
        }
        // Snapshot combatant purses before spy settle (player ledger + AI wallets).
        self.facilities.set_side_purse(0, battle.credits());
        for (&side, human) in &mut self.humans {
            human.factory.decay_blackout();
            self.facilities
                .set_side_purse(side, battle.human_credits(side).unwrap_or_default());
        }
        for opp in &self.opponents {
            self.facilities.set_side_purse(opp.side(), opp.credits());
        }
        let first_new_id = self.next_id;
        // Player + computer miners + slave spawn in one pass.
        let mut income = [0u32; 256];
        self.harvest.tick_with_slaves(
            battle,
            rules,
            &mut self.unit_meta,
            &mut self.next_id,
            harvest::OreIncome {
                sides: &mut income,
                mission: self.mission.as_mut(),
            },
            self.vision.as_ref(),
        );
        for (id, side) in self.harvest.drain_vain_searches() {
            if let Some(mission) = self.mission.as_mut() {
                if let Some(house) = battle.mission_house(id) {
                    let meta = &self.unit_meta;
                    mission.houses.note_ore_shortage(battle, rules, meta, house);
                }
            } else if let Some(seat) = self.opponents.iter_mut().find(|o| o.side() == side) {
                seat.note_ore_shortage(battle, rules, &self.unit_meta);
            }
        }
        self.harvest
            .flush_crew_morphs(battle, rules, &mut self.factory, &mut self.unit_meta);
        // Facility cash / self-heal / spy settle + stolen-tech catalog updates.
        self.facilities.tick_with_factory(
            battle,
            &self.unit_meta,
            &mut income,
            &mut self.factory,
            self.mission.as_mut(),
        );
        let id_before = self.next_id;
        self.factory.tick_with_side_income(
            &mut LiveBattle::new(battle, rules, &mut self.unit_meta, &mut self.next_id),
            Some(factory::FreeCredit::sides(
                &mut income,
                self.bindings.abilities(),
            )),
            |product| {
                if let Some(mission) = self.mission.as_mut() {
                    mission.record_player_product(product);
                }
            },
        );
        // Every factory sees the same owner-ordered world and draws IDs from
        // the same sequence. Ore, oil and recycling have already run once.
        for (&side, human) in &mut self.humans {
            if self.settlement.defeated(side) {
                continue;
            }
            battle.select_human(side);
            battle.grant(std::mem::take(&mut income[usize::from(side)]));
            human
                .factory
                .set_extra_output(self.facilities.extra_power(side));
            human.factory.tick_with_side_income(
                &mut LiveBattle::new(battle, rules, &mut self.unit_meta, &mut self.next_id),
                Some(factory::FreeCredit::sides(
                    &mut income,
                    self.bindings.abilities(),
                )),
                |_| {},
            );
            self.factory
                .doorway_births
                .append(&mut human.factory.doorway_births);
            battle.select_human(SIDE_PLAYER);
        }
        let produced = self.next_id > id_before;
        // Feed each Opponent. Defeated seats stay skipped for the rest of the match.
        // Computer miner income already landed in `income` via tick_with_slaves.
        if !self.opponents.is_empty() {
            // Before per-AI tick: sweep every AI FreeUnit queue (including
            // defeated seats) via side income so A→B ownership refunds land on the
            // completion-time owner. Per-AI tick then sees an empty Ready set.
            for i in 0..self.opponents.len() {
                self.opponents[i].sweep_pending_into(
                    &mut LiveBattle::new(battle, rules, &mut self.unit_meta, &mut self.next_id),
                    factory::FreeCredit::sides(&mut income, self.bindings.abilities()),
                );
            }
            // One shared base/hit rebuild per logic tick; seats reuse it.
            if rules.has_skirmish_teams {
                opponent::Opponent::prepare_team_strategy(
                    &mut self.strategy_share,
                    &self.opponents,
                    battle,
                    &income,
                    &self.factory,
                    &self.support,
                );
            } else {
                opponent::Opponent::prepare_strategy_share(&mut self.strategy_share, battle);
            }
            battle.with_team_searches(|battle| {
                for i in 0..self.opponents.len() {
                    let side = self.opponents[i].side();
                    if self.settlement.defeated(side) {
                        continue;
                    }
                    let gained = income[usize::from(side)];
                    self.opponents[i].tick_with_share(
                        &mut LiveBattle::new(battle, rules, &mut self.unit_meta, &mut self.next_id),
                        gained,
                        &self.strategy_share,
                        &mut self.support,
                    );
                    self.sales.append(&mut self.opponents[i].liquidation_sales);
                    self.factory
                        .doorway_births
                        .append(&mut self.opponents[i].doorway_births);
                    if let Some(producer) = self.opponents[i].ship_launch.take() {
                        self.factory.record_launch(producer, battle.tick_count());
                    }
                }
            });
        }
        let spawned = produced || self.next_id > id_before;
        self.bind_additions(first_new_id);
        // Consume infiltrate follow-ups: shroud reset, AI credit losses, AI blackouts.
        self.apply_infiltrate_effects();
        // Keep settlement purses in lockstep for stalemate factory-credit clears.
        self.sync_side_funds();
        // A newly spawned production id clears the stalemate clock (baseline onProduce).
        if spawned {
            self.settlement.note_produce();
        }
    }

    /// Campaign computers can share a side, or have no skirmish controller.
    fn blackout_foreign(
        battle: &mut Battle,
        opponents: &mut [opponent::Opponent],
        owner: support::PowerOwner,
        frames: u32,
    ) {
        if let Some(slot) = owner.house {
            battle.blackout_mission_house(slot, owner.side, frames);
        } else if let Some(opp) = opponents.iter_mut().find(|o| o.side() == owner.side) {
            opp.apply_power_blackout(frames);
        }
    }

    /// Apply [`facilities::Facilities::take_infiltrate_effects`] to vision + AI purses.
    fn apply_infiltrate_effects(&mut self) {
        let effects = self.facilities.take_infiltrate_effects();
        for cue in effects.cues {
            if let InfiltrationKind::SuperWeapon(rule) = cue.kind {
                self.support.sabotage((cue.victim, cue.victim_house), rule);
            }
            if cue.spy == self.local_side || cue.victim == self.local_side {
                self.infiltration_cues.push(cue);
            }
        }
        for side in effects.shroud_reset {
            self.apply_human_sight(side, false);
        }
        for (side_i, delta) in effects.side_credits.iter().enumerate() {
            if *delta == 0 {
                continue;
            }
            let side = side_i as u8;
            if let Some(opp) = self.opponents.iter_mut().find(|o| o.side() == side) {
                opp.apply_credit_delta(*delta);
            } else if side == 0 {
                // Player victim losses already hit the ledger inside credit_spy.
            } else if self.humans.contains_key(&side) {
                let b = self.battle.as_mut().unwrap();
                if *delta > 0 {
                    b.grant_human(side, *delta as u32);
                } else {
                    b.spend_human(
                        side,
                        delta
                            .unsigned_abs()
                            .min(b.human_credits(side).unwrap_or_default()),
                    );
                }
            } else {
                let cur = self.settlement.players().seat(side).credits;
                let next = if *delta >= 0 {
                    cur.saturating_add(*delta as u32)
                } else {
                    cur.saturating_sub((-*delta) as u32)
                };
                self.settlement.players_mut().set_credits(side, next);
            }
        }
        if let Some(battle) = &mut self.battle {
            for (owner, frames) in effects.power_blackout {
                if let Some(human) = self.humans.get_mut(&owner.side) {
                    human.factory.apply_power_blackout(frames);
                } else {
                    Self::blackout_foreign(battle, &mut self.opponents, owner, frames);
                }
            }
        }
        for (spy_side, tech) in effects.stolen_tech {
            if let Some(human) = self.humans.get_mut(&spy_side) {
                human.factory.add_stolen_tech(tech);
            } else if let Some(opp) = self.opponents.iter_mut().find(|o| o.side() == spy_side) {
                opp.note_stolen_tech(tech);
            }
        }
        for (spy_side, kind) in effects.veteran_factory {
            if let Some(human) = self.humans.get_mut(&spy_side) {
                human.factory.add_veteran_type(kind);
            } else if let Some(opp) = self.opponents.iter_mut().find(|o| o.side() == spy_side) {
                opp.note_veteran_factory(kind);
            }
        }
    }

    /// Mirror player + AI ledgers into settlement for stalemate credit tracking.
    fn sync_side_funds(&mut self) {
        if let Some(battle) = self.battle.as_ref() {
            self.settlement
                .players_mut()
                .set_credits(0, battle.human_credits(0).unwrap_or_default());
            for &side in self.humans.keys() {
                self.settlement
                    .players_mut()
                    .set_credits(side, battle.human_credits(side).unwrap_or_default());
            }
        }
        for opp in &self.opponents {
            self.settlement
                .players_mut()
                .set_credits(opp.side(), opp.credits());
        }
    }

    /// Drain SessionActions through ExternalActions + order dispatch.
    fn flush_session_actions(&mut self) {
        if self.actions.pending_len() == 0 || self.battle.is_none() {
            return;
        }
        let limits = Limits {
            total: 999,
            per_kind: 999,
            build: None,
        };
        let width = self.width;
        let height = self.height;
        let tick = self.battle.as_ref().map(|b| b.tick_count()).unwrap_or(0);
        let mut pending = ExternPending::default();
        {
            let battle = self.battle.as_mut().unwrap();
            let mut hooks = ExternBridge {
                pending: &mut pending,
                feedback: &mut self.feedback,
                tick,
            };
            let mut ctx = actions::ApplyCtx {
                battle,
                width,
                height,
                side: 0,
                production_limits: limits,
                external: &mut hooks,
            };
            let _ = self.actions.dequeue_and_apply(&mut ctx);
        }
        self.apply_extern_pending(pending);
        // Alliance intents from ToggleAlliance → shared-vision merge (form only).
        self.settle_alliance_vision();
    }

    /// Seed VisionBank shared layers for seats that start allied (team / overlay).
    fn sync_opening_shared_vision(&mut self) {
        if !self.bindings.is_live() {
            return;
        }
        let Some(battle) = self.battle.as_ref() else {
            return;
        };
        let mut sides: Vec<u8> = Vec::new();
        for side in 0..=SKIRMISH_SIDE_MAX {
            if battle.is_combatant(side) {
                sides.push(side);
            }
        }
        if sides.is_empty() {
            sides.extend_from_slice(&[0, 1]);
        }
        // Collect (viewer, peers) while battle is borrowed, then sync after drop.
        let mut jobs: Vec<(u8, Vec<u8>)> = Vec::new();
        for &viewer in &sides {
            let mut peers = Vec::new();
            for &peer in &sides {
                if battle.orders_allied(viewer, peer) {
                    peers.push(peer);
                }
            }
            if peers.len() > 1 {
                jobs.push((viewer, peers));
            }
        }
        for (viewer, peers) in jobs {
            let _ = self.bindings.sync_shared_vision(viewer, &peers);
            for &peer in &peers {
                self.remember_ally_pair(viewer, peer);
            }
        }
    }

    /// Drain sim alliance intents and merge fog for newly formed pairs.
    fn settle_alliance_vision(&mut self) {
        if !self.bindings.is_live() {
            return;
        }
        let Some(battle) = self.battle.as_mut() else {
            return;
        };
        let intents: Vec<_> = battle.alliance_intents().to_vec();
        if intents.is_empty() {
            return;
        }
        battle.clear_alliance_intents();
        let formed: Vec<(u8, u8)> = intents
            .into_iter()
            .filter(|i| i.form)
            .map(|i| (i.from, i.to))
            .collect();
        if formed.is_empty() {
            return;
        }
        let mut sides: Vec<u8> = Vec::new();
        for side in 0..=SKIRMISH_SIDE_MAX {
            if battle.is_combatant(side) {
                sides.push(side);
            }
        }
        let mut jobs: Vec<(u8, Vec<u8>)> = Vec::new();
        for &(from, to) in &formed {
            for viewer in [from, to] {
                let mut peers = Vec::new();
                for &peer in &sides {
                    if battle.orders_allied(viewer, peer) {
                        peers.push(peer);
                    }
                }
                if peers.len() > 1 {
                    jobs.push((viewer, peers));
                }
            }
        }
        let mut touch_player = false;
        for (viewer, peers) in &jobs {
            if self.bindings.sync_shared_vision(*viewer, peers)
                && (*viewer == 0 || peers.contains(&0))
            {
                touch_player = true;
            }
            // Record pairs so sync_diplomacy_vision does not re-merge next tick.
            for &peer in peers {
                self.remember_ally_pair(*viewer, peer);
            }
        }
        // AllyReveal footprints at the moment the alliance forms.
        for &(from, to) in &formed {
            self.apply_ally_reveal_between(from, to);
        }
        if let Some(battle) = self.battle.as_mut() {
            battle.detection_refresh_diplomacy();
        }
        if touch_player
            && let (Some(vision), Some(bank)) = (self.vision.as_mut(), self.bindings.vision_bank())
            && let Some(layer) = bank.get(0)
        {
            let _ = vision.merge_explored_from(layer);
        }
    }

    /// Diff current mutual alliances against [`Self::ally_vision_pairs`].
    /// On new pairs: shared-vision merge + AllyReveal base footprints.
    /// `force` re-syncs every current pair (opening seed).
    fn sync_diplomacy_vision(&mut self, force: bool) {
        if !self.bindings.is_live() {
            return;
        }
        let Some(battle) = self.battle.as_ref() else {
            return;
        };
        let mut sides: Vec<u8> = Vec::new();
        for side in 0..=SKIRMISH_SIDE_MAX {
            if battle.is_combatant(side) {
                sides.push(side);
            }
        }
        if sides.is_empty() {
            sides.extend_from_slice(&[0, 1]);
        }
        let mut current: Vec<(u8, u8)> = Vec::new();
        for i in 0..sides.len() {
            for j in (i + 1)..sides.len() {
                let a = sides[i];
                let b = sides[j];
                if battle.allied(a, b) && battle.allied(b, a) {
                    current.push(pair_key(a, b));
                }
            }
        }
        current.sort_unstable();
        current.dedup();
        let mut fresh: Vec<(u8, u8)> = Vec::new();
        if force {
            fresh.extend_from_slice(&current);
        } else {
            for &pair in &current {
                if !self.ally_vision_pairs.binary_search(&pair).is_ok() {
                    fresh.push(pair);
                }
            }
        }
        if fresh.is_empty() && !force {
            self.ally_vision_pairs = current;
            return;
        }
        for &(a, b) in &fresh {
            let peers_a = [a, b];
            let _ = self.bindings.sync_shared_vision(a, &peers_a);
            let _ = self.bindings.sync_shared_vision(b, &peers_a);
            self.apply_ally_reveal_between(a, b);
        }
        // Opening force: also merge every current peer group (teams > 2).
        if force && let Some(battle) = self.battle.as_ref() {
            let mut jobs: Vec<(u8, Vec<u8>)> = Vec::new();
            for &viewer in &sides {
                let mut peers = Vec::new();
                for &peer in &sides {
                    if battle.orders_allied(viewer, peer) {
                        peers.push(peer);
                    }
                }
                if peers.len() > 1 {
                    jobs.push((viewer, peers));
                }
            }
            for (viewer, peers) in jobs {
                let _ = self.bindings.sync_shared_vision(viewer, &peers);
            }
        }
        self.visit_humans(|session| {
            let side = session.actor();
            if let (Some(vision), Some(bank)) =
                (session.vision.as_mut(), session.bindings.vision_bank())
                && let Some(layer) = bank.get(side)
            {
                let _ = vision.merge_explored_from(layer);
            }
        });
        if let Some(battle) = self.battle.as_mut() {
            battle.detection_refresh_diplomacy();
        }
        self.ally_vision_pairs = current;
    }

    fn remember_ally_pair(&mut self, a: u8, b: u8) {
        if a == b {
            return;
        }
        let key = pair_key(a, b);
        if let Err(i) = self.ally_vision_pairs.binary_search(&key) {
            self.ally_vision_pairs.insert(i, key);
        }
    }

    /// AllyReveal: paint each living base of `owner` onto `viewer`'s fog (and reverse).
    fn apply_ally_reveal_between(&mut self, a: u8, b: u8) {
        let ally_reveal = self.rules.as_ref().is_some_and(|r| r.intel_share());
        if !ally_reveal {
            return;
        }
        let campaign = self.mission.is_some();
        let a_def = self.settlement.defeated(a);
        let b_def = self.settlement.defeated(b);
        let Some(battle) = self.battle.as_ref() else {
            return;
        };
        if !battle.allied(a, b) || !battle.allied(b, a) {
            return;
        }
        let reveal_a = ally_reveal_applies(ally_reveal, a, b, true, a_def, b_def, campaign);
        let reveal_b = ally_reveal_applies(ally_reveal, b, a, true, b_def, a_def, campaign);
        if !reveal_a && !reveal_b {
            return;
        }
        let mut jobs = Vec::new();
        for unit in battle.units() {
            if unit.hp <= 0 || unit.kind != KIND_BASE {
                continue;
            }
            let radius = self.observer_rings.radius(
                battle,
                unit.id,
                self.unit_meta.get(&unit.id).and_then(|m| m.sight),
                observer_floor(battle, unit.x, unit.y),
            );
            if reveal_a && unit.side == b {
                jobs.push((a, unit.x, unit.y, radius));
            }
            if reveal_b && unit.side == a {
                jobs.push((b, unit.x, unit.y, radius));
            }
        }
        for (viewer, x, y, radius) in jobs {
            self.reveal_building_to(viewer, x, y, radius);
        }
    }

    /// AllyReveal for one living building (birth / capture / occupation).
    fn apply_ally_reveal_for_unit(&mut self, id: u32) {
        let ally_reveal = self.rules.as_ref().is_some_and(|r| r.intel_share());
        if !ally_reveal {
            return;
        }
        let campaign = self.mission.is_some();
        let Some(battle) = self.battle.as_ref() else {
            return;
        };
        let Some(unit) = battle.units().iter().find(|u| u.id == id && u.hp > 0) else {
            return;
        };
        if unit.kind != KIND_BASE {
            return;
        }
        let owner = unit.side;
        let x = unit.x;
        let y = unit.y;
        let radius = self.observer_rings.radius(
            battle,
            id,
            self.unit_meta.get(&id).and_then(|m| m.sight),
            observer_floor(battle, unit.x, unit.y),
        );
        let mut viewers: Vec<u8> = Vec::new();
        for side in 0..=SKIRMISH_SIDE_MAX {
            if side == owner || !battle.is_combatant(side) {
                continue;
            }
            if !battle.allied(side, owner) || !battle.allied(owner, side) {
                continue;
            }
            let ok = ally_reveal_applies(
                ally_reveal,
                side,
                owner,
                true,
                self.settlement.defeated(side),
                self.settlement.defeated(owner),
                campaign,
            );
            if ok {
                viewers.push(side);
            }
        }
        for viewer in viewers {
            self.reveal_building_to(viewer, x, y, radius);
        }
    }

    fn reveal_building_to(&mut self, viewer: u8, x: i32, y: i32, radius: i32) {
        if radius == 0 {
            return;
        }
        if let Some(bank) = self.bindings.vision_bank_mut() {
            let _ = bank.reveal_building_for(viewer, x, y, 1, 1, radius);
        }
        if viewer != SIDE_PLAYER && !self.humans.contains_key(&viewer) {
            return;
        }
        let prior = self.actor();
        self.select_actor(viewer);
        if let Some(vision) = self.vision.as_mut() {
            vision.reveal_building(x, y, 1, 1, radius);
            if let (Some(screen), Some(battle)) = (&mut self.screen_sight, &self.battle) {
                let dz = ground_sight_shift(battle, x, y);
                screen.plane.reveal_building(x - dz, y - dz, 1, 1, radius);
            }
        }
        self.select_actor(prior);
    }

    /// Open the whole map for the local player without discovering anything.
    fn feed_whole_map(&mut self) {
        self.survey_objects(Survey::BeforeFeed);
        if let Some(vision) = self.vision.as_mut() {
            vision.apply_effect(SightEffect::RevealAll);
            if let Some(screen) = &mut self.screen_sight {
                screen.plane.apply_effect(SightEffect::RevealAll);
            }
        }
        self.survey_objects(Survey::Feed);
    }

    fn survey_objects(&mut self, survey: Survey) {
        if let (Some(screen), Some(battle), Some(mission)) =
            (&self.screen_sight, &self.battle, &mut self.mission)
        {
            screen.survey(mission, battle, survey);
        }
    }

    fn apply_extern_pending(&mut self, pending: ExternPending) {
        for (x, y, type_key) in pending.places {
            let type_id = self
                .factory
                .catalog_type(type_key as usize)
                .map(str::to_owned);
            if let Some(tid) = type_id {
                let _ = self.place_structure(x, y, Some(tid.as_str()));
            }
        }
        for id in pending.sells {
            let _ = self.sell_structure(id);
        }
        if let Some(battle) = self.battle.as_mut() {
            for (id, enable) in pending.repairs {
                if !enable || !self.sales.iter().any(|sale| sale.id == id) {
                    battle.set_auto_repair(id, enable);
                }
            }
        }
        for (key, x, y) in pending.supports {
            // Support keys are names; numeric wire keys map via catalog later.
            let _ = (key, x, y);
        }
        for (queue_type, update, item_key, qty) in pending.production {
            let _ = (queue_type, update, item_key, qty);
            // Production admits through Factory once item_key→type_id is bound.
        }
        if pending.resign {
            let _ = self.resign_player();
        }
        for side in pending.drops {
            let _ = self.drop_player(side);
        }
        for (x, y) in pending.pings {
            let tick = self.battle.as_ref().map(|b| b.tick_count()).unwrap_or(0);
            self.feedback.record_ping(tick, x, y);
        }
    }

    /// Apply sim order side-effects onto harvest / board / deploy / factory hooks.
    fn apply_session_order_effects(&mut self) {
        self.drain_session_order_effects(&[]);
    }

    fn drain_session_order_effects(&mut self, stopped: &[u32]) {
        let Some(battle) = self.battle.as_mut() else {
            return;
        };
        let tick = battle.tick_count();
        if battle.order_effects().is_empty() {
            return;
        }
        let mut gather_buf: Vec<(u32, i32, i32, u32)> = Vec::new();
        let mut dock_buf: Vec<(u32, u32)> = Vec::new();
        let mut board_buf: Vec<(u32, u32)> = Vec::new();
        let mut deploy_buf: Vec<u32> = Vec::new();
        let mut stop_buf: Vec<u32> = Vec::new();
        let mut search_buf: Vec<u32> = Vec::new();
        let mut rally_buf: Vec<(u32, i32, i32)> = Vec::new();
        let mut primary_buf: Vec<u32> = Vec::new();
        let mut reset_buf: Vec<u32> = Vec::new();
        let mut receipt_buf: Vec<(feedback::OrderFeedback, u32)> = Vec::new();
        {
            let mut gather_at = |unit: u32, x: i32, y: i32, t: u32| {
                gather_buf.push((unit, x, y, t));
            };
            let mut rearm_dock = |unit: u32, dock: u32| {
                dock_buf.push((unit, dock));
            };
            let mut board = |unit: u32, carrier: u32| {
                board_buf.push((unit, carrier));
            };
            let mut deploy = |unit: u32| {
                deploy_buf.push(unit);
            };
            let mut interrupt_harvest = |id: u32| stop_buf.push(id);
            let mut search_ore = |id: u32| search_buf.push(id);
            let mut set_rally = |building: u32, x: i32, y: i32| {
                rally_buf.push((building, x, y));
            };
            let mut set_primary = |building: u32| {
                primary_buf.push(building);
            };
            let mut reset_rally = |building: u32| {
                reset_buf.push(building);
            };
            // Snapshot effects for HUD receipts before the full drain clears them.
            for effect in battle.order_effects() {
                let fb = feedback::feedback_for_effect(effect);
                if !fb.is_none() {
                    let unit = match *effect {
                        rera21_sim::battle::OrderEffect::GatherAt { unit, .. }
                        | rera21_sim::battle::OrderEffect::HarvestSearch { unit }
                        | rera21_sim::battle::OrderEffect::HarvestStop { unit }
                        | rera21_sim::battle::OrderEffect::RearmDock { unit, .. }
                        | rera21_sim::battle::OrderEffect::Board { unit, .. }
                        | rera21_sim::battle::OrderEffect::Deploy { unit }
                        | rera21_sim::battle::OrderEffect::Cheer { unit } => unit,
                        rera21_sim::battle::OrderEffect::RallyAt { building, .. }
                        | rera21_sim::battle::OrderEffect::RallyReset { building }
                        | rera21_sim::battle::OrderEffect::SetPrimary { building } => building,
                    };
                    receipt_buf.push((fb, unit));
                }
            }
            orders::apply_order_effects_full(
                battle,
                tick,
                &mut orders::OrderEffectHooks {
                    interrupt_harvest: &mut interrupt_harvest,
                    search_ore: &mut search_ore,
                    gather_at: &mut gather_at,
                    rearm_dock: &mut rearm_dock,
                    board: &mut board,
                    deploy: &mut deploy,
                    set_rally: &mut set_rally,
                    set_primary: &mut set_primary,
                    reset_rally: &mut reset_rally,
                },
            );
        }
        if !stop_buf.is_empty() {
            stop_buf.sort_unstable();
            stop_buf.dedup();
            if let Some(mission) = self.mission.as_mut() {
                mission.detach_orders(&stop_buf);
            }
            if !stopped.is_empty()
                && let Some(rules) = self.rules.as_ref()
            {
                self.harvest
                    .stop(battle, stopped, rules.general.guard_ground_ticks);
                stop_buf.retain(|id| stopped.binary_search(id).is_err());
            }
            if !stop_buf.is_empty() {
                self.harvest.interrupt_ordered(&stop_buf, tick);
            }
        }
        if !search_buf.is_empty() {
            if let Some(mission) = self.mission.as_mut() {
                mission.detach_orders(&search_buf);
            }
            self.harvest.search_ordered(&search_buf, tick);
        }
        for &(unit, x, y, t) in &gather_buf {
            if let Some(battle) = self.battle.as_mut() {
                self.harvest.gather_at(battle, &[unit], x, y, t);
            }
        }
        if let (Some(battle), Some(rules)) = (self.battle.as_mut(), self.rules.as_ref()) {
            self.harvest
                .dock_at(battle, rules, &self.unit_meta, &dock_buf, tick);
        }
        for &(building, x, y) in &rally_buf {
            self.apply_building_ground(building, x, y);
        }
        for &building in &primary_buf {
            self.promote_factory(building);
        }
        for &building in &reset_buf {
            if let Some((x, y)) = self.default_rally_cell(building) {
                self.factory.reset_rally(building, x, y);
            }
        }
        for &(fb, unit) in &receipt_buf {
            self.feedback.record_class(fb, tick, unit, -1, -1, 0);
        }
        // Board needs Rules sizes — reuse the JSON board path per pair.
        let boards = board_buf;
        let deploys = deploy_buf;
        for (unit, carrier) in boards {
            let _ = self.board_units(&[unit], carrier);
        }
        for unit in deploys {
            let _ = self.apply_deploy_unit(unit);
        }
    }

    /// Default rally cell just outside the producer footprint.
    fn default_rally_cell(&self, building: u32) -> Option<(i32, i32)> {
        let battle = self.battle.as_ref()?;
        let unit = battle.units().iter().find(|u| u.id == building)?;
        let (w, h) = battle.structure_size(building).unwrap_or((1, 1));
        Some((unit.x.saturating_add(w), unit.y.saturating_add(h / 2)))
    }

    /// Field + ability clocks + mutation/survivor spawn drains.
    fn tick_session_bindings(&mut self) {
        if let Some(battle) = self.battle.as_mut() {
            // A vehicle that unfolds into a building changes its type.
            for id in battle.take_converted() {
                self.bindings
                    .bind_unit(battle, self.rules.as_ref(), &self.unit_meta, id);
            }
        }
        if !self.bindings.is_live() {
            if let Some(battle) = self.battle.as_mut() {
                collect_bridge_repairs(
                    &mut self.bridge_repairs,
                    battle.drain_radar_pulses(),
                    self.local_side,
                );
            }
            return;
        }
        if self.battle.is_none() {
            return;
        }
        let grid_powered = self.factory.control_powered();
        let mut credit_grants: Vec<(u8, i32)> = Vec::new();
        let mut reveal_sides: Vec<u8> = Vec::new();
        let mut reset_sides: Vec<u8> = Vec::new();
        let mut ore_cells = Vec::new();
        {
            let battle = self.battle.as_mut().unwrap();
            {
                let mut add_credits = |side: u8, amount: i32| {
                    credit_grants.push((side, amount));
                };
                let mut reveal_map = |side: u8| {
                    reveal_sides.push(side);
                };
                let mut reset_shroud = |side: u8| {
                    reset_sides.push(side);
                };
                let mut place_ore = |x: i32, y: i32, bail: u8| {
                    ore_cells.push([x, y, i32::from(bail), 25]);
                };
                let mut sink = field::FieldSink {
                    add_credits: &mut add_credits,
                    reveal_map: &mut reveal_map,
                    reset_shroud: &mut reset_shroud,
                    place_ore: &mut place_ore,
                };
                self.bindings.settle_after_sim(
                    battle,
                    self.rules.as_ref(),
                    &self.unit_meta,
                    &mut sink,
                    grid_powered,
                );
            }
            collect_bridge_repairs(
                &mut self.bridge_repairs,
                battle.drain_radar_pulses(),
                self.local_side,
            );
        }
        for (side, amount) in credit_grants {
            self.credit_pickup(side, amount);
        }
        for i in 0..self.bindings.grant_scratch.len() {
            let grant = self.bindings.grant_scratch[i];
            if let Some(mission) = self.mission.as_mut() {
                mission.observe_crate_pickup(grant.picker);
            }
            if let Some(seat) = self.settlement.players_mut().seat_mut(grant.side) {
                seat.crates_picked = seat.crates_picked.saturating_add(1);
            }
            match grant.kind {
                PowerupKind::Unit => self.award_crate_vehicle(grant),
                PowerupKind::Icbm => {
                    let house = self
                        .battle
                        .as_ref()
                        .and_then(|b| b.mission_house(grant.picker));
                    self.support.gift_icbm_missile((grant.side, house));
                }
                _ => {}
            }
        }
        self.bindings.grant_scratch.clear();
        // Each picker updates the bank and their own world and screen views.
        for &side in &reveal_sides {
            self.apply_human_sight(side, true);
        }
        for &side in &reset_sides {
            self.apply_human_sight(side, false);
        }
        // Single-cell ore upsert — never wipe the rest of the map layer.
        if !ore_cells.is_empty()
            && let Some(battle) = self.battle.as_mut()
        {
            self.harvest.refresh_map_ore(battle, &ore_cells);
        }
        // Mutation / survivor / delayed births once per tick (no twin immediate spawn).
        self.drain_ability_spawns();
    }

    fn bind_crew_arrivals(
        live: &mut LiveBattle<'_>,
        bindings: &mut bindings::SessionBindings,
        settlement: &settlement::Settlement,
        mut houses: Option<MissionHouses<'_>>,
    ) {
        let rules = live.rules;
        while live.battle.has_crew_arrivals()
            && advance_next_id(live.battle, live.meta, live.next_id)
        {
            let id = *live.next_id;
            let Some((key, side)) = live.battle.place_next_crew(id) else {
                continue;
            };
            let Some(t) = bindings.abilities.techno_for_type_key(rules, key) else {
                continue;
            };
            *live.next_id += 1;
            if let (Some(houses), Some(slot)) = (houses.as_mut(), live.battle.mission_house(id)) {
                houses.mission.register_house_slot(id, slot);
                houses.registered.insert(id);
            }
            live.meta.insert(
                id,
                UnitMeta {
                    type_id: Some(t.id.clone()),
                    max_hp: Some(t.strength.max(1)),
                    sight: Some(t.sight),
                },
            );
            let _ = configure_techno(live.battle, id, t);
            if settlement.players().seat(side).is_ai() {
                let _ = live.battle.power_set_hunt(id, true);
            }
            let _ = bindings.bind_unit(live.battle, Some(rules), live.meta, id);
            live.battle
                .activate_survivor(id, rules.general.guard_ground_ticks);
            live.battle.configure_survivor_idle(
                id,
                rules.general.audio_visual.idle_period_q16,
                rules
                    .abilities(t.index)
                    .is_some_and(|profile| profile.fraidycat),
                abilities::grazing_idle(&t.id),
            );
        }
    }

    fn drain_ability_spawns(&mut self) {
        if self.battle.is_none() || !self.bindings.is_live() {
            return;
        }
        let mutations: Vec<_> = {
            let battle = self.battle.as_mut().unwrap();
            self.bindings
                .abilities_mut()
                .drain_mutations(battle)
                .to_vec()
        };
        let survivors: Vec<_> = {
            let battle = self.battle.as_mut().unwrap();
            if let Some(rules) = &self.rules {
                let first = battle.units().len();
                Self::bind_crew_arrivals(
                    &mut LiveBattle::new(battle, rules, &mut self.unit_meta, &mut self.next_id),
                    &mut self.bindings,
                    &self.settlement,
                    self.mission.as_mut().map(|mission| MissionHouses {
                        mission,
                        registered: &mut self.registered_owners,
                    }),
                );
                battle.visit_crew_escapes(first);
            }
            self.bindings
                .abilities_mut()
                .drain_survivors(battle)
                .to_vec()
        };
        let delayed: Vec<_> = {
            let battle = self.battle.as_mut().unwrap();
            self.bindings.abilities_mut().drain_delayed(battle).to_vec()
        };
        for job in mutations {
            self.spawn_mutation_job(job);
        }
        for plan in survivors {
            self.spawn_survivor_plan(plan);
        }
        for job in delayed {
            self.spawn_delayed_child(job);
        }
    }

    /// Spawn genetic-mutator replacement infantry after the MakeInfantry delay.
    fn spawn_mutation_job(&mut self, job: rera21_sim::battle::MutationJob) {
        let resolved = self.rules.as_ref().and_then(|rules| {
            let techno = self
                .bindings
                .abilities()
                .techno_for_type_key(rules, job.infantry_type)?;
            if techno.kind != 0 {
                return None;
            }
            Some(NewUnit::from(techno))
        });
        let Some(recruit) = resolved else {
            return;
        };
        let Some(battle) = self.battle.as_mut() else {
            return;
        };
        if !advance_next_id(battle, &self.unit_meta, &mut self.next_id) {
            return;
        }
        let victim = job.victim;
        let id = self.next_id;
        let unit = Unit {
            id,
            side: victim.owner,
            x: victim.x,
            y: victim.y,
            hp: recruit.hp,
            kind: rera21_sim::battle::KIND_INFANTRY,
        };
        if !battle.spawn_mutant(unit, recruit.mobility, victim.sub_cell, victim.on_bridge) {
            return;
        }
        if let Some(house) = victim.house {
            battle.assign_mission_house(id, house);
        }
        self.next_id += 1;
        self.unit_meta.insert(id, recruit.meta());
        let hunt = self.settlement.players().seat(victim.owner).is_ai();
        self.finish_spawn_bind(id, &recruit.type_id, hunt);
    }

    /// Spawn the crew that leaves a sold unit.
    fn spawn_survivor_plan(&mut self, plan: rera21_sim::battle::SurvivorPlan) {
        let count = plan.crew_count.min(5);
        if count == 0 {
            return;
        }
        let sale = plan.from_building && self.sales.iter().any(|order| order.id == plan.source);
        let crew_key = self.bindings.abilities().crew_type_for_plan(&plan);
        let eng_key = self.bindings.abilities().engineer_type();
        for i in 0..count {
            let key = if plan.engineer == Some(i) && eng_key > 0 {
                eng_key
            } else {
                crew_key
            };
            let resolved = self.rules.as_ref().and_then(|rules| {
                let techno = self.bindings.abilities().techno_for_type_key(rules, key)?;
                if techno.kind != 0 {
                    return None;
                }
                Some(NewUnit::from(techno))
            });
            let Some(recruit) = resolved else {
                continue;
            };
            let _ = if sale {
                self.spawn_sale_crew(plan.source, plan.side, &recruit)
            } else {
                self.spawn_infantry_near(plan.side, plan.x, plan.y, &recruit)
            };
        }
    }

    /// Delayed child birth (air regen / launch pause / generic).
    fn spawn_delayed_child(&mut self, job: rera21_sim::battle::DelayedSpawn) {
        let resolved = self.rules.as_ref().and_then(|rules| {
            let techno = self
                .bindings
                .abilities()
                .techno_for_type_key(rules, job.child_type)?;
            Some(NewUnit::from(techno))
        });
        let Some(child) = resolved else {
            return;
        };
        let _ = (job.parent, job.kind, job.ammo);
        if child.kind == 0 {
            let _ = self.spawn_infantry_near(job.side, job.x, job.y, &child);
            return;
        }
        self.place_mobile(job.side, job.x, job.y, &child);
    }

    fn place_mobile(&mut self, side: u8, x: i32, y: i32, new: &NewUnit) -> bool {
        let id = {
            let Some(battle) = self.battle.as_mut() else {
                return false;
            };
            if !advance_next_id(battle, &self.unit_meta, &mut self.next_id) {
                return false;
            }
            let id = self.next_id;
            let unit = Unit {
                id,
                side,
                x,
                y,
                hp: new.hp,
                kind: new.kind,
            };
            if !battle.reinforce_as(unit, new.mobility) {
                return false;
            }
            self.unit_meta.insert(id, new.meta());
            self.next_id = self.next_id.saturating_add(1);
            id
        };
        self.finish_spawn_bind(id, &new.type_id, false);
        true
    }

    /// Place infantry near `(x, y)` walking a 3×3; returns spawned id.
    fn spawn_infantry_near(&mut self, side: u8, x: i32, y: i32, new: &NewUnit) -> Option<u32> {
        let id = {
            let battle = self.battle.as_mut()?;
            const CELL_3X3: [(i32, i32); 9] = [
                (0, 0),
                (1, 0),
                (-1, 0),
                (0, 1),
                (0, -1),
                (1, 1),
                (1, -1),
                (-1, 1),
                (-1, -1),
            ];
            let mut placed = None;
            for &(dx, dy) in &CELL_3X3 {
                let px = x.saturating_add(dx);
                let py = y.saturating_add(dy);
                if px < 0 || py < 0 || px >= self.width || py >= self.height {
                    continue;
                }
                if !advance_next_id(battle, &self.unit_meta, &mut self.next_id) {
                    return None;
                }
                let id = self.next_id;
                let unit = Unit {
                    id,
                    side,
                    x: px,
                    y: py,
                    hp: new.hp,
                    kind: 0,
                };
                if !battle.reinforce_as(unit, new.mobility) {
                    continue;
                }
                self.unit_meta.insert(id, new.meta());
                self.next_id = self.next_id.saturating_add(1);
                placed = Some(id);
                break;
            }
            placed
        }?;
        self.finish_spawn_bind(id, &new.type_id, false);
        Some(id)
    }

    /// Configure techno + ability/sensor binds after a successful reinforce.
    fn finish_spawn_bind(&mut self, id: u32, type_id: &str, hunt: bool) {
        let Some(battle) = self.battle.as_mut() else {
            return;
        };
        if let Some(rules) = self.rules.as_ref()
            && let Some(techno) = rules.get(type_id)
        {
            let _ = configure_techno(battle, id, techno);
        }
        if hunt {
            let _ = battle.power_set_hunt(id, true);
        }
        let _ = self
            .bindings
            .bind_unit(battle, self.rules.as_ref(), &self.unit_meta, id);
    }

    /// Grants follow the living buildings. Every controller reports its own grid.
    fn sync_support_owners(&mut self) {
        let powered = self.factory.control_powered();
        let (Some(battle), Some(_)) = (self.battle.as_ref(), self.rules.as_ref()) else {
            return;
        };
        let opponents = &self.opponents;
        self.support.sync_grid(battle, &self.unit_meta, |side| {
            if side == SIDE_PLAYER {
                powered
            } else if let Some(human) = self.humans.get(&side) {
                human.factory.control_powered()
            } else {
                opponents
                    .iter()
                    .find(|o| o.side() == side)
                    .is_none_or(|o| o.grid_online())
            }
        });
    }

    /// After economy/power refresh: sync ownership (no charge), then one charge/flight tick.
    /// Uses `control_powered()` only — never clones the production catalog.
    ///
    /// Call site must stay after AI wound ingest (`tick_economy`) so support
    /// splash settles once without contaminating the same-tick shared hit table.
    fn drive_support(&mut self) {
        self.sync_support_owners();
        // The power of a computer house can date from before the new building,
        // and that building itself can cause the shortage that holds its weapon.
        if self.support.newly_granted() {
            if self.mission.is_some() {
                self.sync_foreign_grid(true);
            } else if !self.opponents.is_empty()
                && let (Some(battle), Some(rules)) = (&mut self.battle, &self.rules)
            {
                battle.prepare_side_rows();
                for opponent in &mut self.opponents {
                    opponent.refresh(battle, rules, &self.unit_meta);
                }
            }
            self.sync_support_owners();
        }
        let Some(battle) = self.battle.as_mut() else {
            return;
        };
        let Some(rules) = self.rules.as_ref() else {
            return;
        };
        let mut live = LiveBattle::new(battle, rules, &mut self.unit_meta, &mut self.next_id);
        if let Some(mission) = &self.mission {
            for (side, house, level) in mission.houses.power_visits(live.battle.tick_count()) {
                let target = mission.power_target(house);
                self.support
                    .fire_campaign_strategy(&mut live, side, house, target, level);
            }
        }
        self.support.tick(&mut live);
        for (side, id) in self.support.drain_captures() {
            if self.settlement.players().seat(side).is_ai() {
                battle.power_set_hunt(id, true);
            }
        }
        let mut grid_changed = false;
        for (owner, frames) in self.support.drain_blackouts() {
            if owner.side == SIDE_PLAYER {
                self.factory.apply_power_blackout(frames);
                self.factory.refresh(battle, rules, &self.unit_meta);
            } else if let Some(human) = self.humans.get_mut(&owner.side) {
                human.factory.apply_power_blackout(frames);
                battle.select_human(owner.side);
                human.factory.refresh(battle, rules, &self.unit_meta);
                battle.select_human(SIDE_PLAYER);
            } else {
                Self::blackout_foreign(battle, &mut self.opponents, owner, frames);
            }
            grid_changed = true;
        }
        if grid_changed {
            self.sync_support_owners();
        }
    }

    pub fn curtain_tint(&self, id: u32) -> Option<(bool, u16)> {
        self.battle.as_ref()?.curtain_tint(id)
    }

    pub fn configure_power_art(
        &mut self,
        clouds: &[(u32, u32)],
        bolts: usize,
        lift: u16,
        rise: (u32, u32),
        second: u32,
    ) {
        self.support
            .bind_power_art(clouds, bolts, lift, rise, second);
    }

    pub fn support_preview(&self, key: &str) -> Option<(f32, u32)> {
        self.support.support_preview(key)
    }

    /// Session-side gates for `{op:support}`; module checks readiness / placement.
    ///
    /// Order: key → session → ended → bounds → shroud → rules/activate (grant / cooldown).
    /// `input_locked` is rejected earlier in [`Self::dispatch`].
    pub fn can_target_shield(&self, x: i32, y: i32) -> bool {
        self.valid_support_cell([x, y])
    }

    fn valid_support_cell(&self, [x, y]: [i32; 2]) -> bool {
        (0..self.width).contains(&x)
            && (0..self.height).contains(&y)
            && self.vision.as_ref().is_none_or(|v| v.is_explored(x, y))
    }

    fn chrono_source(&self, key: &str, cell: [i32; 2]) -> Option<usize> {
        if key.is_empty()
            || key.len() > MAX_SUPPORT_KEY
            || self.battle.is_none()
            || self.rules.is_none()
            || self.campaign_ended()
            || self.mission.as_ref().is_some_and(Mission::input_locked)
            || !self.valid_support_cell(cell)
        {
            return None;
        }
        self.support.ready_sphere(key)
    }

    /// Source placement is local UI state and survives no cancellation or save.
    pub fn can_place_chrono_source(&self, key: &str, cell: [i32; 2]) -> bool {
        self.chrono_source(key, cell).is_some()
    }

    pub fn chrono_preview(&self, key: &str, destination: bool) -> Option<(f32, u32)> {
        self.support.chrono_preview(key, destination)
    }

    pub fn in_chrono_transition(&self, id: u32) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|b| b.in_chrono_transition(id))
    }

    fn activate_support(&mut self, key: &str, x: i32, y: i32) -> BattleResponse {
        if key.is_empty() || key.len() > MAX_SUPPORT_KEY {
            return BattleResponse::error("invalid_support");
        }
        if self.battle.is_none() {
            return BattleResponse::error("no_session");
        }
        if self.campaign_ended() {
            return BattleResponse::error("invalid_support");
        }
        // Some powers can target unexplored terrain. Never inspect the
        // contents of the destination when deciding whether to accept it.
        let valid = if self.support.allows_unexplored(key) {
            self.battle
                .as_ref()
                .is_some_and(|b| b.power_in_bounds(x, y) && b.cell_playable(x, y))
        } else {
            self.valid_support_cell([x, y])
        };
        if !valid {
            return BattleResponse::error("invalid_support");
        }
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        let Some(rules) = self.rules.as_ref() else {
            return BattleResponse::error("invalid_support");
        };
        let ok = self.support.activate(
            key,
            x,
            y,
            &mut LiveBattle::new(battle, rules, &mut self.unit_meta, &mut self.next_id),
        );
        if !ok {
            return BattleResponse::error("invalid_support");
        }
        self.refresh_session_vision();
        self.snapshot_shots(Vec::new(), Vec::new())
    }

    /// Projected map for the native shroud. Rules, radar and target selection
    /// retain the original ground coordinates and visibility revision.
    pub fn projected_shroud(&self) -> Option<(u32, &[u8])> {
        let layer = &self.screen_sight.as_ref()?.plane;
        Some((layer.revision(), layer.explored_bytes()))
    }

    fn paint_local_vision(&mut self) {
        let mut order = self.sync_satellite();
        let Some(battle) = self.battle.as_ref() else {
            return;
        };
        collect_sight_sources(
            battle,
            &self.unit_meta,
            self.observer_rings,
            &mut self.sight_scratch,
            self.screen_sight.as_mut(),
            order.as_mut(),
        );
        for observer in &self.map_observers {
            if !observer.shared && battle.mission_sight_from(Some(observer.house)) != Some(true) {
                continue;
            }
            if let Some(visits) = &mut order {
                visits.push((observer.visit, self.sight_scratch.len()));
            }
            self.sight_scratch.push(observer.source);
            if let Some(screen) = &mut self.screen_sight {
                screen.sources.push((observer.source, observer.height));
            }
        }
        self.bindings.broadcasts.observe(
            battle,
            self.observer_rings,
            &mut self.sight_scratch,
            self.screen_sight.as_mut(),
            order.as_mut(),
        );
        self.bindings
            .refresh_broadcast_sight(battle.tick_count() == 0);
        // Leaving a transport activates the passenger in midair. Its initial
        // look uses the release height. Falling in place does not sweep a
        // column of cells; landing resumes ordinary unit observation.
        for (drop, visit) in self.support.released_at(battle.tick_count()) {
            if !battle
                .mission_sight_from(drop.house)
                .unwrap_or_else(|| sight_contributor(battle, drop.side))
            {
                continue;
            }
            let Some(unit) = self.rules.as_ref().and_then(|r| r.get(&drop.type_id)) else {
                continue;
            };
            if unit.sight == 0 {
                continue;
            }
            let floor = observer_floor(battle, drop.x, drop.y);
            let z = floor.saturating_add(i32::try_from(drop.height).unwrap_or(i32::MAX));
            let radius = self
                .observer_rings
                .ring(self.observer_rings.elevated(unit.sight, z));
            let offset = ScreenSight::height_shift(z) - ScreenSight::height_shift(floor);
            if let Some(visits) = order.as_mut() {
                visits.push((visit, self.sight_scratch.len()));
            }
            self.sight_scratch.push(SightSource::observer(
                drop.x - offset,
                drop.y - offset,
                radius,
            ));
            if let Some(layer) = self.screen_sight.as_mut() {
                layer
                    .sources
                    .push((SightSource::observer(drop.x, drop.y, radius), z));
            }
        }
        if let Some(world) = self.vision.as_mut() {
            if let (Some(order), Some(screen)) = (order, self.screen_sight.as_mut()) {
                self.satellite
                    .rebuild(battle, world, screen, &self.sight_scratch, order);
            } else {
                world.refresh_from(&self.sight_scratch);
                if let Some(layer) = self.screen_sight.as_mut() {
                    layer.refresh(battle);
                }
            }
        }
    }

    fn refresh_session_vision(&mut self) {
        // Every house reads the same detection step. Refresh direct sight over
        // the fields before retiring the batch, including in multi-tick calls.
        self.sync_gap_fields();
        self.visit_humans(Self::refresh_human_vision);
        if let Some(battle) = &mut self.battle {
            battle.clear_gap_pulses();
        }
    }

    fn refresh_human_vision(&mut self) {
        self.paint_local_vision();
        self.refresh_home_center(false);
        // Multi-faction bank: share ordinary sources, not the private satellite feed.
        let side = self.actor();
        if let Some(bank) = self.bindings.vision_bank_mut() {
            bank.refresh_side(side, &self.sight_scratch);
        }
        if let (Some(battle), Some(world)) = (&self.battle, &mut self.vision) {
            let aircraft_radius = self.rules.as_ref().map_or(0, |rules| {
                self.observer_rings
                    .ring(rules.general.attacking_aircraft_sight_range)
            });
            ScreenSight::fire(
                battle,
                aircraft_radius,
                world,
                self.screen_sight.as_mut(),
                self.bindings.vision_bank_mut(),
            );
        }
    }

    fn snapshot_shots(&mut self, shots: Vec<ShotDto>, impacts: Vec<ShotDto>) -> BattleResponse {
        let battle = self.battle.as_ref().expect("session present");
        let vision = self.vision.as_ref();
        let (shots, impacts) = shroud_projectiles(shots, impacts, battle, vision);
        self.snapshot_visible(shots, impacts)
    }

    /// Return a response only after its last presentation consumer has finished.
    /// Errors have no buffers and leave any pending allocation intact.
    pub fn recycle_response(&mut self, response: BattleResponse) {
        if let BattleResponse::State {
            units,
            depleted,
            deployed,
            queue,
            catalog,
            current,
            queues,
            cargo,
            ..
        } = response
        {
            self.retired = Some(SnapshotBuffers {
                units,
                depleted,
                deployed,
                queue,
                catalog,
                current,
                queues,
                cargo,
            });
        }
    }

    fn snapshot_visible(&mut self, shots: Vec<ShotDto>, impacts: Vec<ShotDto>) -> BattleResponse {
        let buffers = self.retired.take().unwrap_or_default();
        let mut masked = std::mem::take(&mut self.masked_rows);
        masked.clear();
        let snapshot = self.project_snapshot(shots, impacts, buffers, Some(&mut masked));
        self.masked_rows = masked;
        snapshot
    }

    /// Build a state response from FX that were already shroud-filtered (or empty).
    fn project_snapshot(
        &self,
        mut shots: Vec<ShotDto>,
        mut impacts: Vec<ShotDto>,
        buffers: SnapshotBuffers,
        mut masked: Option<&mut Vec<(usize, u32)>>,
    ) -> BattleResponse {
        let battle = self.battle.as_ref().expect("session present");
        if self.local_side != SIDE_PLAYER {
            for shot in shots.iter_mut().chain(&mut impacts) {
                if let Some((side, _)) = shot.laser.as_mut().and_then(|laser| laser.owner.as_mut())
                {
                    *side = self.view_side(*side);
                }
            }
        }
        let SnapshotBuffers {
            mut units,
            mut depleted,
            deployed,
            mut queue,
            mut catalog,
            mut current,
            mut queues,
            cargo,
        } = buffers;
        let power = self
            .factory
            .project_into(&mut catalog, &mut current, &mut queues);
        queue.clear();
        queue.extend_from_slice(battle.queue());
        depleted.clear();
        depleted.extend(self.harvest.depleted_cells());
        let vision = self.vision.as_ref();
        let mut deployed = deployed.unwrap_or_default().into_vec();
        deployed.clear();
        let mut written = 0;
        for (index, unit) in battle.units().iter().enumerate() {
            if battle.rocket_aircraft_at(index) {
                continue;
            }
            if !unit_visible_at(unit, index, vision, battle) {
                // Keep only row keys, never a second roster. Resolve artwork
                // after the viewport and the shroud mask are both available.
                if unit.hp > 0
                    && !unit.in_parasite_limbo()
                    && vision.is_some()
                    && let Some(rows) = masked.as_mut()
                {
                    rows.push((index, unit.id));
                }
                continue;
            }
            if unit.hp > 0 && battle.is_deployed_at(index) {
                deployed.push(unit.id);
            }
            // Fog-filtered roster only: never expose flashUntil for shrouded units.
            // Expire by scene tick so clients never see a stale overlay.
            let flash_until = self
                .mission
                .as_ref()
                .map(|mission| mission.flash_until(unit.id))
                .filter(|&until| until > battle.tick_count())
                .unwrap_or(0);
            let uniform = if unit.kind == rera21_sim::battle::KIND_INFANTRY {
                battle
                    .disclosed_infantry_type(battle.human_side(), index)
                    .and_then(|key| self.rules.as_ref()?.get_by_index(key.checked_sub(1)?))
            } else {
                None
            };
            // Slots follow visible order, not identity. Reuse only storage.
            let mut type_id = units.get_mut(written).and_then(|slot| slot.type_id.take());
            let meta = self.unit_meta.get(&unit.id);
            let shown = if let Some(apparent) = uniform {
                type_id
                    .get_or_insert_with(String::new)
                    .clone_from(&apparent.id);
                UnitMeta {
                    type_id,
                    max_hp: Some(apparent.strength),
                    sight: Some(apparent.sight),
                }
            } else if let Some(meta) = meta {
                type_id.clone_from(&meta.type_id);
                UnitMeta {
                    type_id,
                    max_hp: meta.max_hp,
                    sight: meta.sight,
                }
            } else {
                UnitMeta::default()
            };
            let mut dto = unit_dto(
                unit,
                shown,
                battle.sortie_home(unit.id).is_some(),
                battle.stride_ticks(unit.id),
                battle.stride_age(unit.id),
                battle.air_height(unit.id),
                flash_until,
            );
            dto.side = self.view_side(dto.side);
            dto.shared_control = self.mission.is_some()
                && unit.side != SIDE_PLAYER
                && battle.player_controls_at(index);
            if let Some(apparent) = uniform {
                let hp = meta
                    .and_then(|meta| meta.max_hp)
                    .unwrap_or(apparent.strength)
                    .max(1);
                dto.hp = ((i64::from(unit.hp) * i64::from(apparent.strength)) / i64::from(hp))
                    .clamp(i64::from(unit.hp > 0), i64::from(apparent.strength.max(1)))
                    as i32;
            }
            if let Some(slot) = units.get_mut(written) {
                *slot = dto;
            } else {
                units.push(dto);
            }
            written += 1;
        }
        units.truncate(written);
        let impacts = if impacts.is_empty() {
            None
        } else {
            Some(Box::new(impacts))
        };
        let mission = self
            .mission
            .as_ref()
            .map(|mission| Box::new(mission.status()));
        // Populate the native overlay only on the visible snapshot copy.
        let mut descents = self.support.descents(battle, vision);
        if let Some(drops) = descents.as_deref_mut() {
            for drop in drops {
                drop.bind_visuals(battle);
                drop.side = self.view_side(drop.side);
            }
        }
        BattleResponse::State {
            tick: battle.tick_count(),
            winner: battle.winner().map(|result| self.local_result(result)),
            units,
            credits: battle.credits(),
            queue,
            remaining: battle.remaining(),
            stock: self.stock,
            shots: Box::new(shots),
            impacts,
            catalog,
            current,
            queues,
            power,
            depleted,
            vision: vision.map(|v| Box::new(v.dto())),
            mission,
            cargo: cargo_snapshot(battle, &self.unit_meta, self.rules.as_ref(), vision, cargo),
            controls: controls_snapshot(battle, vision),
            deployed: (!deployed.is_empty()).then(|| deployed.into_boxed_slice()),
            support: self.support.view(),
            descents,
        }
    }
}

/// Deferred ExternalActions payloads applied after the action queue drains.
#[derive(Default)]
struct ExternPending {
    places: Vec<(i32, i32, u32)>,
    sells: Vec<u32>,
    repairs: Vec<(u32, bool)>,
    supports: Vec<(u32, i32, i32)>,
    production: Vec<(u8, QueueUpdate, u32, u32)>,
    resign: bool,
    drops: Vec<u8>,
    pings: Vec<(i32, i32)>,
}

/// Bridges action-queue externals without borrowing the whole session.
struct ExternBridge<'a> {
    pending: &'a mut ExternPending,
    feedback: &'a mut feedback::SessionFeedback,
    tick: u32,
}

impl actions::ExternalActions for ExternBridge<'_> {
    fn place_building(&mut self, x: i32, y: i32, type_key: u32) -> bool {
        self.pending.places.push((x, y, type_key));
        true
    }

    fn sell_object(&mut self, id: u32) -> bool {
        self.pending.sells.push(id);
        true
    }

    fn toggle_repair(&mut self, id: u32, enable: bool) -> bool {
        self.pending.repairs.push((id, enable));
        true
    }

    fn activate_support(&mut self, key: u32, x: i32, y: i32) -> bool {
        self.pending.supports.push((key, x, y));
        true
    }

    fn update_production(
        &mut self,
        queue_type: u8,
        update: QueueUpdate,
        item_key: u32,
        quantity: u32,
    ) -> bool {
        self.pending
            .production
            .push((queue_type, update, item_key, quantity));
        true
    }

    fn resign(&mut self) -> bool {
        self.pending.resign = true;
        true
    }

    fn drop_player(&mut self, side: u8) -> bool {
        self.pending.drops.push(side);
        true
    }

    fn ping(&mut self, x: i32, y: i32) {
        self.pending.pings.push((x, y));
        self.feedback.record_ping(self.tick, x, y);
    }
}

/// Living units present in `unit_meta`, yielding each `type_id` without clones.
fn live_type_ids<'a>(
    units: impl Iterator<Item = &'a Unit> + 'a,
    unit_meta: &'a HashMap<u32, UnitMeta>,
) -> impl Iterator<Item = &'a str> + 'a {
    units
        .filter(|unit| unit.hp > 0)
        .filter_map(|unit| unit_meta.get(&unit.id)?.type_id.as_deref())
}

/// Resolve a unit's Techno via its session type id. No type / missing rules → None.
fn techno_for<'a>(
    unit_meta: &HashMap<u32, UnitMeta>,
    rules: &'a Rules,
    id: u32,
) -> Option<&'a Techno> {
    let tid = unit_meta.get(&id)?.type_id.as_deref()?;
    rules.get(tid)
}

/// Group limbo passengers by carrier id (sorted). Empty → omit from JSON.
/// Hidden carriers (and their loads) are dropped so enemy transport stays secret.
fn cargo_snapshot(
    battle: &Battle,
    unit_meta: &HashMap<u32, UnitMeta>,
    rules: Option<&Rules>,
    vision: Option<&VisionState>,
    retired: Option<Box<[CargoDto]>>,
) -> Option<Box<[CargoDto]>> {
    if battle.carried_count() == 0 {
        return None;
    }
    let units = battle.units();
    let mut cargo = retired.map(|rows| rows.into_vec()).unwrap_or_default();
    let mut written = 0;
    for (carrier, group) in battle.passenger_groups() {
        let Some(host) = unit_by_sorted_id(units, carrier) else {
            continue;
        };
        // Only occupied shelters disclose their garrison to non-allies.
        if host.hp <= 0
            || (!battle.allied(battle.human_side(), host.side)
                && !(host.kind == KIND_BASE && battle.is_shelter(carrier)))
            || !unit_visible(host, vision, battle)
        {
            continue;
        }
        let mut riders = group.peekable();
        if riders.peek().is_none() {
            continue;
        }
        // Slots track visible order. Never reuse a previous owner's data.
        if written == cargo.len() {
            cargo.push(CargoDto {
                carrier,
                passengers: Vec::new(),
                used: 0,
            });
        }
        let row = &mut cargo[written];
        row.carrier = carrier;
        row.used = 0;
        row.passengers.clear();
        for unit in riders {
            let size = rules
                .and_then(|rules| techno_for(unit_meta, rules, unit.id))
                .map(|techno| techno.size)
                .unwrap_or(1);
            row.used = row.used.saturating_add(u16::from(size));
            row.passengers.push(unit.id);
        }
        written += 1;
    }
    cargo.truncate(written);
    (!cargo.is_empty()).then(|| cargo.into_boxed_slice())
}

/// Living, visible mind-control links ordered by controller then target. Empty → omit.
fn controls_snapshot(battle: &Battle, vision: Option<&VisionState>) -> Option<Box<[ControlDto]>> {
    let units = battle.units();
    let mut links: Vec<ControlDto> = battle
        .control_links()
        .filter_map(|(controller, target)| {
            let c = unit_by_sorted_id(units, controller).filter(|unit| unit.hp > 0)?;
            let t = unit_by_sorted_id(units, target).filter(|unit| unit.hp > 0)?;
            if unit_visible(c, vision, battle) && unit_visible(t, vision, battle) {
                Some(ControlDto { controller, target })
            } else {
                None
            }
        })
        .collect();
    if links.is_empty() {
        return None;
    }
    links.sort_unstable_by_key(|link| (link.controller, link.target));
    Some(links.into_boxed_slice())
}

use vision::ScreenSight;

fn observer_floor(battle: &Battle, x: i32, y: i32) -> i32 {
    battle
        .terrain_grid()
        .and_then(|g| g.get(x, y))
        .map_or(0, |tile| tile.surface_z(false, 0, 0))
}

fn ground_sight_shift(battle: &Battle, x: i32, y: i32) -> i32 {
    battle
        .terrain_grid()
        .and_then(|grid| grid.get(x, y))
        .map_or(0, |c| i32::from(c.z) / 2)
}

fn apply_scan(
    battle: &Battle,
    scan: support::Scan,
    rings: vision::ObserverRings,
    world: &mut VisionState,
    screen: Option<&mut ScreenSight>,
    bank: Option<&mut vision::VisionBank>,
) {
    // A camera photographs the terrain under the projected aircraft. As for
    // an airborne passenger, world cells already include the floor projection.
    let support::Scan {
        x,
        y,
        radius,
        height,
        side,
    } = scan;
    let floor = observer_floor(battle, x, y);
    let projected = ScreenSight::height_shift(floor.saturating_add(height));
    let offset = projected - ScreenSight::height_shift(floor);
    // Both camera and remote viewing use the observer's discrete sight table.
    // Trigger waypoints have a separate height conversion before projection.
    let radius = rings.ring(radius.clamp(0, i32::from(u16::MAX)) as u16);
    let observe = |plane: &mut VisionState, shift: i32| {
        plane.reveal_building(x - shift, y - shift, 1, 1, radius);
    };
    let local = sight_contributor(battle, side);
    if let Some(bank) = bank {
        if let Some(layer) = bank.get_mut(side) {
            observe(layer, offset);
        }
        if local
            && side != battle.human_side()
            && let Some(layer) = bank.get_mut(battle.human_side())
        {
            observe(layer, offset);
        }
    }
    if local {
        observe(world, offset);
        if let Some(layer) = screen {
            observe(&mut layer.plane, projected);
        }
    }
}

fn apply_sight_effects(
    vision: &mut VisionState,
    mut screen: Option<&mut ScreenSight>,
    battle: &mut Battle,
    effects: impl IntoIterator<Item = SightEffect>,
) {
    for effect in effects {
        if let SightEffect::Zone { x, y } = effect {
            ScreenSight::reveal_zone(vision, screen.as_deref_mut(), battle, x, y);
            continue;
        }
        if let Some(layer) = screen.as_deref_mut() {
            match effect {
                SightEffect::Waypoint { x, y, radius } => {
                    layer.reveal_waypoint(battle, x, y, radius)
                }
                _ => {
                    let mut projected = effect.clone();
                    if let SightEffect::Reveal { x, y, .. } | SightEffect::Hide { x, y, .. } =
                        &mut projected
                    {
                        let dz = ground_sight_shift(battle, *x, *y);
                        *x -= dz;
                        *y -= dz;
                    }
                    layer.plane.apply_effect(projected);
                }
            }
        }
        vision.apply_effect(effect);
    }
}

fn collect_sight_sources(
    battle: &Battle,
    unit_meta: &HashMap<u32, UnitMeta>,
    rings: vision::ObserverRings,
    out: &mut Vec<SightSource>,
    mut screen: Option<&mut ScreenSight>,
    mut order: Option<&mut Vec<(u64, usize)>>,
) {
    out.clear();
    if let Some(layer) = screen.as_deref_mut() {
        layer.sources.clear();
    }
    for (ui, unit) in battle.units().iter().enumerate() {
        if unit.hp <= 0
            || unit.in_parasite_limbo()
            || !unit_grants_sight(battle, ui, unit.side)
            || battle.parachuting_at(ui)
        {
            continue;
        }
        let meta = unit_meta.get(&unit.id);
        let sight = meta
            .and_then(|m| m.sight)
            .or_else(|| battle.rocket_sight_at(ui));
        if sight == Some(0) {
            continue;
        }
        let Some([x, y, height]) = battle.sight_origin(ui) else {
            continue;
        };
        let radius = rings.radius(battle, unit.id, sight, height);
        if radius == 0 {
            continue;
        }
        let source = SightSource::observer(unit.x, unit.y, radius);
        if let Some(visits) = order.as_deref_mut() {
            visits.push((battle.sight_visit_order(ui), out.len()));
        }
        out.push(source);
        if let Some(layer) = screen.as_deref_mut() {
            layer.sources.push((SightSource { x, y, ..source }, height));
        }
    }
}

fn pair_key(a: u8, b: u8) -> (u8, u8) {
    if a <= b { (a, b) } else { (b, a) }
}

#[inline]
fn unit_grants_sight(battle: &Battle, index: usize, side: u8) -> bool {
    battle
        .mission_sight_at(index)
        .unwrap_or_else(|| sight_contributor(battle, side))
}

/// Live sight for player / passive ally, or configured skirmish allies of side 0.
fn sight_contributor(battle: &Battle, side: u8) -> bool {
    if battle.skirmish_configured() {
        battle.allied(battle.human_side(), side)
    } else {
        shares_live_sight(side)
    }
}

fn unit_visible(unit: &Unit, vision: Option<&VisionState>, battle: &Battle) -> bool {
    let Some(index) = Unit::index_in_sorted(battle.units(), unit.id) else {
        return false;
    };
    unit_visible_at(unit, index, vision, battle)
}

fn unit_visible_at(
    unit: &Unit,
    index: usize,
    vision: Option<&VisionState>,
    battle: &Battle,
) -> bool {
    if unit.in_parasite_limbo() {
        return false;
    }
    vision::visible_at(
        battle,
        index,
        battle.human_side(),
        vision,
        unit_grants_sight(battle, index, unit.side),
    )
}

/// Reserved id for shroud-scrubbed endpoints (never a live unit).
const SHROUD_CLEARED_ID: u32 = 0;

/// Apply shroud rules to fire trails and impact FX. No vision → passthrough.
/// Unit ids must already be sorted (battle API invariant).
fn shroud_projectiles(
    shots: Vec<ShotDto>,
    impacts: Vec<ShotDto>,
    battle: &Battle,
    vision: Option<&VisionState>,
) -> (Vec<ShotDto>, Vec<ShotDto>) {
    let Some(vision) = vision else {
        return (shots, impacts);
    };
    if shots.is_empty() && impacts.is_empty() {
        return (shots, impacts);
    }
    let shots = shots
        .into_iter()
        .filter_map(|shot| shroud_shot(shot, battle, vision))
        .collect();
    let impacts = impacts
        .into_iter()
        .filter_map(|shot| shroud_impact(shot, battle, vision))
        .collect();
    (shots, impacts)
}

pub(in crate::battle) fn unit_by_sorted_id(units: &[Unit], id: u32) -> Option<&Unit> {
    Unit::index_in_sorted(units, id).map(|idx| &units[idx])
}

/// Fog unit ids are not visible; missing/dead ids keep their wire value.
fn shroud_id_visible(id: u32, battle: &Battle, vision: &VisionState) -> bool {
    if id == SHROUD_CLEARED_ID {
        return true;
    }
    let source = unit_by_sorted_id(battle.units(), id)
        .or_else(|| unit_by_sorted_id(battle.units(), battle.open_transporter(id)?));
    match source {
        Some(unit) => unit_visible(unit, Some(vision), battle),
        None => true,
    }
}

/// For a launched unit, the caller checks the visible round or origin cell.
/// Its absent ground position must neither hide the round nor expose the body.
fn shroud_source_visible(id: u32, battle: &Battle, vision: &VisionState) -> bool {
    let Some(i) = Unit::index_in_sorted(battle.units(), id) else {
        return shroud_id_visible(id, battle, vision);
    };
    let unit = &battle.units()[i];
    if unit.in_parasite_limbo() {
        battle.body_visible_at(battle.human_side(), i)
    } else {
        unit_visible_at(unit, i, Some(vision), battle)
    }
}

/// Fire trails: both endpoints must be explored; scrub fog unit ids.
fn shroud_shot(shot: ShotDto, battle: &Battle, vision: &VisionState) -> Option<ShotDto> {
    if !vision.is_explored(shot.x, shot.y) || !vision.is_explored(shot.tx, shot.ty) {
        return None;
    }
    Some(scrub_origin(shot, battle, vision))
}

fn scrub_origin(mut shot: ShotDto, battle: &Battle, vision: &VisionState) -> ShotDto {
    if !shroud_source_visible(shot.from, battle, vision) {
        shot.from = SHROUD_CLEARED_ID;
        shot.elite = false;
        shot.rotary_pair = None;
        shot.gunner_mode = None;
        shot.arc = None;
        shot.projectile_position = None;
        if let Some(laser) = shot.laser.as_mut() {
            laser.owner = None;
        }
        shot.slot = 0;
        shot.yaw32 = 0;
        shot.hull_yaw32 = 0;
        shot.source_lift = 0;
        shot.source_air_height = 0;
    }
    if !shroud_id_visible(shot.to, battle, vision) {
        shot.to = SHROUD_CLEARED_ID;
        shot.arc = None;
        shot.target_lift = 0;
        shot.target_air_height = 0;
    }
    shot
}

/// Impacts: explored landing may show; scrub invisible source / fog target ids.
fn shroud_impact(shot: ShotDto, battle: &Battle, vision: &VisionState) -> Option<ShotDto> {
    if !vision.is_explored(shot.tx, shot.ty) {
        return None;
    }
    Some(scrub_impact(shot, battle, vision))
}

fn scrub_impact(mut shot: ShotDto, battle: &Battle, vision: &VisionState) -> ShotDto {
    let source_visible =
        vision.is_explored(shot.x, shot.y) && shroud_source_visible(shot.from, battle, vision);
    if !source_visible {
        shot.from = SHROUD_CLEARED_ID;
        shot.elite = false;
        shot.rotary_pair = None;
        shot.gunner_mode = None;
        shot.arc = None;
        if let Some(laser) = shot.laser.as_mut() {
            laser.owner = None;
        }
        shot.slot = 0;
        shot.yaw32 = 0;
        shot.hull_yaw32 = 0;
        shot.source_lift = 0;
        shot.source_air_height = 0;
        shot.x = shot.tx;
        shot.y = shot.ty;
    }
    if !shroud_id_visible(shot.to, battle, vision) {
        shot.to = SHROUD_CLEARED_ID;
        shot.projectile_position = None;
        shot.arc = None;
        shot.target_lift = 0;
        shot.target_air_height = 0;
    }
    shot
}

fn deck_lift(battle: &Battle, id: u32, x: i32, y: i32) -> u8 {
    let Some(cell) = battle.terrain_grid().and_then(|grid| grid.get(x, y)) else {
        return 0;
    };
    if cell.has_bridge()
        && (battle.unit_on_bridge(id)
            || battle
                .open_transporter(id)
                .is_some_and(|carrier| battle.unit_on_bridge(carrier)))
    {
        cell.bridge_elev
    } else {
        0
    }
}

/// Event volume follows the simulated volley. Preserve order and allow neither
/// ordinary fire nor hidden shots to displace a later visible effect.
fn append_visible_fx(
    out: &mut Vec<ShotDto>,
    events: &[Shot],
    battle: &Battle,
    vision: Option<&VisionState>,
    rules: Option<&Rules>,
    route: FxRoute,
    mut on_release: impl FnMut(&Shot, Option<&ShotDto>, Option<(ShotDto, bool)>),
) {
    out.extend(events.iter().filter_map(|event| {
        if event.effect.laser.is_some_and(|ray| ray.charging) {
            return None;
        }
        let redirected = match event.effect.contact {
            rera21_sim::battle::ShotContact::Redirected {
                intended_x,
                intended_y,
            } => {
                if vision.is_some_and(|v| !v.is_explored(intended_x, intended_y)) {
                    on_release(event, None, None);
                    return None;
                }
                true
            }
            _ => false,
        };
        // Classify before resolving art. Hidden instantaneous weapons
        // have no flight, but an exposed muzzle still has a local effect.
        let covered = vision.and_then(|v| {
            let launch = matches!(route, FxRoute::Launch);
            let origin = !launch || v.is_explored(event.x, event.y);
            if origin && v.is_explored(event.tx, event.ty) {
                return None;
            }
            Some(launch && origin && shroud_source_visible(event.from, battle, v))
        });
        if let Some(muzzle) = covered
            && (redirected || (matches!(route, FxRoute::Launch) && !muzzle && event.flight == 0))
        {
            on_release(event, None, None);
            return None;
        }
        let mut dto = shot_dto(event, rules);
        dto.source_lift = deck_lift(battle, dto.from, dto.x, dto.y);
        if !redirected {
            dto.target_lift = deck_lift(battle, dto.to, dto.tx, dto.ty);
        }
        if let Some(muzzle) = covered {
            on_release(event, None, Some((dto, muzzle)));
            return None;
        }
        let visible = match (vision, route) {
            (Some(v), FxRoute::Launch) => scrub_origin(dto, battle, v),
            (Some(v), FxRoute::Contact) => scrub_impact(dto, battle, v),
            (None, _) => dto,
        };
        on_release(event, Some(&visible), None);
        Some(visible)
    }));
}

fn shot_dto(shot: &Shot, rules: Option<&Rules>) -> ShotDto {
    let (anim, impact_light) = rules.map_or((shot.anim, None), |r| r.weapons.shot_art(shot));
    ShotDto {
        arc: shot.effect.arc,
        projectile_position: shot.effect.projectile_position,
        from: shot.from,
        to: shot.to,
        x: shot.x,
        y: shot.y,
        tx: shot.tx,
        ty: shot.ty,
        tick: shot.tick,
        flight: shot.flight,
        style: shot.style,
        anim: anim_name(&anim),
        impact_light,
        animation_id: shot.effect.animation_id,
        rotary_pair: shot.effect.rotary_pair,
        gunner_mode: shot.effect.gunner_mode,
        elite: shot.effect.elite,
        laser: shot.effect.laser.map(|s| LaserDto {
            segment: None,
            duration: s.duration,
            owner: s.owner,
            width: s.width,
            support_height: s.support_height,
            reflected: s.reflected,
        }),
        beam: shot.beam,
        slot: shot.slot,
        yaw32: shot.yaw32,
        hull_yaw32: shot.hull_yaw32,
        source_lift: 0,
        source_air_height: shot.effect.source_air_height,
        target_air_height: shot.effect.target_air_height,
        target_lift: 0,
    }
}

/// NUL-padded SHP stem → safe ASCII base name (no extension / path bytes).
fn anim_name(anim: &[u8; 16]) -> String {
    let end = anim.iter().position(|&b| b == 0).unwrap_or(anim.len());
    anim[..end]
        .iter()
        .copied()
        .filter(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        .map(char::from)
        .collect()
}

fn unit_dto(
    unit: &Unit,
    meta: UnitMeta,
    sortie: bool,
    stride: u16,
    stride_age: u16,
    air_height: u32,
    flash_until: u32,
) -> UnitDto {
    UnitDto {
        id: unit.id,
        side: unit.side,
        kind: unit.kind,
        x: unit.x,
        y: unit.y,
        hp: unit.hp,
        type_id: meta.type_id,
        max_hp: meta.max_hp,
        sight: meta.sight,
        sortie,
        stride,
        stride_age,
        air_height,
        flash_until,
        shared_control: false,
    }
}

/// After spawn: feed living `(id, kind, typeId)` into mission flash resolution.
fn bind_session_flashes(
    mission: &mut Mission,
    battle: &Battle,
    unit_meta: &HashMap<u32, UnitMeta>,
) {
    let tick = battle.tick_count();
    mission.bind_flashes(
        tick,
        battle
            .units()
            .iter()
            .filter(|unit| unit.hp > 0)
            .map(|unit| {
                let type_id = unit_meta
                    .get(&unit.id)
                    .and_then(|meta| meta.type_id.as_deref())
                    .unwrap_or("");
                (unit.id, unit.kind, type_id)
            }),
    );
}

fn valid_ids_len(ids: &[u32]) -> bool {
    !ids.is_empty()
}

fn player_owned(battle: &Battle, ids: &[u32]) -> bool {
    for &id in ids {
        match unit_by_sorted_id(battle.units(), id) {
            Some(unit)
                if unit.hp > 0
                    && battle.player_controls(id)
                    && battle.sortie_home(id).is_none() => {}
            _ => return false,
        }
    }
    true
}

/// Filter focus pulses to living, locally controlled units on the field (binary id lookup).
/// All-valid slices are borrowed; unknown / non-player ids force a filtered copy.
fn ally_selected_on_field<'a>(battle: &Battle, selected: &'a [u32]) -> Cow<'a, [u32]> {
    let units = battle.units();
    let slice = selected;
    let all_valid = slice.iter().all(|&id| {
        matches!(
            unit_by_sorted_id(units, id),
            Some(unit) if unit.hp > 0 && battle.player_controls(id) && battle.sortie_home(id).is_none()
        )
    });
    if all_valid {
        return Cow::Borrowed(slice);
    }
    let mut out = Vec::new();
    for &id in slice {
        match unit_by_sorted_id(units, id) {
            Some(unit)
                if unit.hp > 0
                    && battle.player_controls(id)
                    && battle.sortie_home(id).is_none() =>
            {
                out.push(id)
            }
            _ => {}
        }
    }
    Cow::Owned(out)
}

/// Structural seat checks before `prepare_battle`. Empty seats → legacy mode.
fn validate_skirmish_seats(req: &StartRequest) -> Result<(), &'static str> {
    if req.skirmish_seats.is_empty() && !req.online {
        return Ok(());
    }
    if req.campaign {
        return Err("invalid_request");
    }
    use rera21_profiles::seats::{
        MAX_TEAMS, ONLINE_INITIAL_SEATS, SIDE_SLOTS, SOLO_MAX_SEATS, row_for_side,
    };
    let n = req.skirmish_seats.len();
    if !(2..=SOLO_MAX_SEATS).contains(&n) {
        return Err("invalid_request");
    }
    let mut seen = [false; SIDE_SLOTS];
    for seat in &req.skirmish_seats {
        if row_for_side(seat.side).is_none_or(|row| seat.cpu == 0 && row >= ONLINE_INITIAL_SEATS)
            || usize::from(seat.team) > MAX_TEAMS
            || seat.cpu > 3
            || (seat.side == 0 && seat.cpu != 0)
            || (!req.online && seat.side != 0 && seat.cpu == 0)
            || std::mem::replace(&mut seen[seat.side as usize], true)
        {
            return Err("invalid_request");
        }
    }
    if !seen[0] {
        return Err("invalid_request");
    }
    let team0 = req.skirmish_seats[0].team;
    if team0 != 0 && req.skirmish_seats.iter().all(|seat| seat.team == team0) {
        return Err("invalid_request");
    }
    Ok(())
}

/// After prepare: each seat must field a living unit; then register diplomacy.
fn apply_skirmish_teams(battle: &mut Battle, seats: &[SkirmishSeat]) -> Result<(), &'static str> {
    if seats.is_empty() {
        return Ok(());
    }
    battle.prepare_side_rows();
    for seat in seats {
        let present = battle.units_on_side(seat.side).any(|(_, unit)| unit.hp > 0);
        if !present {
            return Err("invalid_request");
        }
    }
    if !battle.set_skirmish_seats(seats.iter().map(|s| (s.side, s.team, s.cpu != 0))) {
        return Err("invalid_request");
    }
    Ok(())
}

/// Carry the anchor's surface policy through to the full foundation. An
/// authored site occupies real tiles even where new construction is illegal.
#[derive(Clone, Copy)]
struct StartingFootprint {
    size: (i32, i32),
    authored: bool,
}

/// A purchased escort starts with a house-specific watch after weapons and
/// mobility are bound. Preplaced units retain their authored rank and orders.
fn bind_opening_escorts(
    battle: &mut Battle,
    rules: Option<&Rules>,
    meta: &HashMap<u32, UnitMeta>,
    escorts: &[u32],
) -> Result<(), &'static str> {
    if escorts.is_empty() {
        return Ok(());
    }
    let rules = rules.ok_or("invalid_request")?;
    if !battle.skirmish_configured() || escorts.len() > battle.units().len() {
        return Err("invalid_request");
    }
    let eligible: HashSet<_> = rules.opening_types.iter().copied().collect();
    let mut claimed = vec![false; battle.units().len()];
    for &id in escorts {
        let index = Unit::index_in_sorted(battle.units(), id).ok_or("invalid_request")?;
        let unit = battle.units()[index];
        let techno = techno_for(meta, rules, id).ok_or("invalid_request")?;
        if id == 0
            || std::mem::replace(&mut claimed[index], true)
            || !battle.is_combatant(unit.side)
            || unit.kind != techno.kind
            || !eligible.contains(&techno.index)
        {
            return Err("invalid_request");
        }
        if rules.general.veteran.initial_veteran {
            battle.seed_veterancy(id, 100);
        }
        if battle.ai_team_active(unit.side) {
            battle.scenario_area_guard(id);
        } else {
            battle.scenario_ground_guard(id, rules.general.guard_ground_ticks);
        }
    }
    Ok(())
}

fn prepare_battle(
    req: &StartRequest,
    rules: Option<&Rules>,
    unit_meta: &mut HashMap<u32, UnitMeta>,
    footprints: &mut HashMap<u32, StartingFootprint>,
    native: bool,
) -> Result<Battle, &'static str> {
    let width = req.width;
    let height = req.height;
    if !(MIN_SIZE..=MAX_MAP_AXIS).contains(&width) || !(MIN_SIZE..=MAX_MAP_AXIS).contains(&height) {
        return Err("invalid_size");
    }
    if req.units.is_empty() {
        return Err("invalid_units");
    }

    let cells = (width as usize)
        .checked_mul(height as usize)
        .ok_or("invalid_size")?;
    let blocked = resolve_blocked(cells, &req.blocked, &req.blocked_bits)?;
    let water = resolve_optional_bits(cells, &req.water_bits)?;
    let open_water = if req.open_water_bits.is_empty() {
        None
    } else {
        Some(packed_bits(cells, &req.open_water_bits)?)
    };
    let voids = resolve_optional_bits(cells, &req.void_bits)?;
    // Surfaces bound when either optional mask is present (matches Battle::set_surfaces).
    let has_surfaces = water.is_some() || voids.is_some();

    let max_side = if req.campaign { 2 } else { 1 };
    let seat_sides: Option<HashSet<u8>> = if req.skirmish_seats.is_empty() {
        None
    } else {
        Some(req.skirmish_seats.iter().map(|seat| seat.side).collect())
    };
    let mut has_player = false;
    let mut has_enemy = false;
    let mut seen_ids = HashSet::with_capacity(req.units.len());
    let mut occupied = HashSet::with_capacity(req.units.len());
    let skirmish = !req.campaign && seat_sides.is_some();
    let plan: &[(u32, u8)] = if skirmish { &req.infantry_spots } else { &[] };
    if plan.len() > req.units.len() {
        return Err("invalid_layout");
    }
    let mut planned = HashMap::with_capacity(plan.len());
    for &(id, spot) in plan {
        if planned.insert(id, spot).is_some() {
            return Err("invalid_layout");
        }
    }
    let mut infantry_spots = HashMap::<(i32, i32, bool), (u8, usize, u8)>::new();
    // MOBILITY_FLY mobiles only; ground (land/water/amphibious/buildings) stay in occupied.
    let mut air_occupied = HashSet::with_capacity(req.units.len());
    let mut deck_occupied = HashSet::with_capacity(req.bridge_units.len());
    let on_deck: HashSet<_> = req.bridge_units.iter().copied().collect();
    // Pre-resolve type so side-3 shelters can claim their full rectangle.
    let mut pending: Vec<(UnitDto, Option<String>)> = Vec::with_capacity(req.units.len());
    for unit in &req.units {
        let zero_structure =
            unit.kind == KIND_BASE && unit.hp == 0 && req.map_health.get(&unit.id) == Some(&0);
        if unit.kind > 2 || (unit.hp <= 0 && !zero_structure) {
            return Err("invalid_units");
        }
        if !seen_ids.insert(unit.id) {
            return Err("invalid_units");
        }
        if unit.side == 0 {
            has_player = true;
        } else if seat_sides
            .as_ref()
            .is_some_and(|seats| seats.contains(&unit.side))
            || unit.side == 1
        {
            // Registered skirmish seats or legacy side-1 enemy.
            has_enemy = true;
        }
        let type_id = req
            .types
            .get(&unit.id.to_string())
            .cloned()
            .or_else(|| unit.type_id.clone())
            .filter(|id| !id.is_empty());
        let foundation = parse_foundation_override(&req.foundations, unit.id)?;
        // Neutral units use their authored map positions, including the center.
        let requested = planned
            .remove(&unit.id)
            .filter(|_| unit.side != SIDE_NEUTRAL);
        let can_share = (skirmish && native
            || requested.is_some()
            || ((req.campaign || unit.side == SIDE_NEUTRAL) && !req.infantry_spots.is_empty()))
            && unit.kind == rera21_sim::battle::KIND_INFANTRY
            && unit.id != 0
            && foundation.is_none()
            && type_id
                .as_deref()
                .and_then(|id| rules?.get(id))
                .is_some_and(|t| t.kind == unit.kind && t.mobility != MOBILITY_FLY);
        if let Some(spot) = requested
            && (!can_share || !rera21_sim::map::occupancy::INFANTRY_SUB_CELLS.contains(&spot))
        {
            return Err("invalid_layout");
        }
        if unit.kind == KIND_BASE
            && foundation.is_some_and(|(w, h)| unit.x > width - w || unit.y > height - h)
        {
            return Err("invalid_layout");
        }
        if unit.side == SIDE_NEUTRAL && unit.kind == 2 {
            // Validate the authored building independently of its current
            // owner and interaction flags. Mission triggers can transfer it.
            let Some(rules) = rules else {
                return Err("invalid_units");
            };
            let Some(tid) = type_id.as_deref() else {
                return Err("invalid_units");
            };
            let Some(techno) = rules.get(tid) else {
                return Err("invalid_units");
            };
            if techno.kind != 2 {
                return Err("invalid_units");
            }
            let shelter = techno.quarters.capacity > 0;
            let capturable_site = techno.special.capturable && techno.quarters.capacity == 0;
            if !shelter
                && !capturable_site
                && !techno.quarters.bridge_repair_hut
                && !req
                    .rules
                    .as_ref()
                    .is_some_and(|sections| crate::rules::map_structure(sections, tid))
            {
                return Err("invalid_units");
            }
            let (w, h) = resolve_start_foundation(foundation, Some(techno), tid, unit.kind);
            // Authored sites need physical tiles, not a buildable surface.
            // Keep the blocked-mask contract for external layouts.
            let excluded = if native {
                voids.as_deref()
            } else {
                Some(blocked.as_slice())
            };
            claim_footprint(
                (unit.x, unit.y),
                (w, h),
                (width, height),
                cells,
                excluded,
                &mut occupied,
            )?;
            footprints.insert(
                unit.id,
                StartingFootprint {
                    size: (w, h),
                    authored: native,
                },
            );
            pending.push((unit.clone(), type_id));
        } else {
            if unit.side == SIDE_NEUTRAL {
                admit_neutral_mobile(req, rules, unit, type_id.as_deref(), foundation)?;
            } else if let Some(ref seats) = seat_sides {
                // Multi-seat skirmish: only registered combatants; side 2 stays excluded.
                if unit.side == SIDE_PASSIVE || !seats.contains(&unit.side) {
                    return Err("invalid_units");
                }
            } else if unit.side > max_side {
                return Err("invalid_units");
            }
            let deck = on_deck.contains(&unit.id);
            if can_share {
                // The first soldier reserves the anchor on its physical
                // layer below. Further soldiers share only that layer.
                let key = (unit.x, unit.y, deck);
                let reserved = requested.map_or(0, |spot| 1u8 << spot);
                if let Some((side, count, mask)) = infantry_spots.get_mut(&key) {
                    if *side != unit.side
                        || *count >= OpeningBudget::INFANTRY_PER_CELL
                        || *mask & reserved != 0
                    {
                        return Err("invalid_layout");
                    }
                    *count += 1;
                    *mask |= reserved;
                    pending.push((unit.clone(), type_id));
                    continue;
                }
                infantry_spots.insert(key, (unit.side, 1, reserved));
            }
            let air = unit_uses_air_layer(rules, type_id.as_deref(), unit.kind);
            if unit.kind == 2 {
                // Ordinary buildings: claim only the anchor here. Full (W,H) goes into
                // footprints; reserve_starting_structures paints later and tolerates crowding.
                // Do not claim_footprint — partial failure left occupied residue and blocked
                // later units on non-anchor cells of multi-cell starts.
                let techno = type_id
                    .as_deref()
                    .and_then(|tid| rules.and_then(|r| r.get(tid)));
                let (w, h) = resolve_start_foundation(
                    foundation,
                    techno,
                    type_id.as_deref().unwrap_or(""),
                    unit.kind,
                );
                // A scenario can author an occupied building on a cliff or
                // other impassable terrain. Its anchor still needs a real tile
                // and cannot overlap another anchor. Construction is separate.
                let authored =
                    native && req.campaign && techno.is_some_and(|t| t.kind == unit.kind);
                let excluded = if authored {
                    voids.as_deref()
                } else {
                    Some(blocked.as_slice())
                };
                claim_footprint(
                    (unit.x, unit.y),
                    (1, 1),
                    (width, height),
                    cells,
                    excluded,
                    &mut occupied,
                )?;
                footprints.insert(
                    unit.id,
                    StartingFootprint {
                        size: (w, h),
                        authored,
                    },
                );
            } else if air {
                claim_air_anchor_cell(
                    (unit.x, unit.y),
                    (width, height),
                    cells,
                    &blocked,
                    has_surfaces,
                    voids.as_deref(),
                    &mut air_occupied,
                )?;
                if let Some(size) = foundation {
                    footprints.insert(
                        unit.id,
                        StartingFootprint {
                            size,
                            authored: false,
                        },
                    );
                }
            } else if deck {
                claim_air_anchor_cell(
                    (unit.x, unit.y),
                    (width, height),
                    cells,
                    &blocked,
                    true,
                    voids.as_deref(),
                    &mut deck_occupied,
                )?;
            } else if native
                && req.campaign
                && unit.kind == rera21_sim::battle::KIND_TANK
                && foundation.is_none()
                && type_id
                    .as_deref()
                    .and_then(|id| rules?.get(id))
                    .is_some_and(|t| t.locomotor == Some(rera21_sim::battle::LocomotorKind::Hover))
            {
                // An authored hovercraft may sit on a rock edge. Reserve the
                // ground layer without opening a route through that terrain.
                claim_footprint(
                    (unit.x, unit.y),
                    (1, 1),
                    (width, height),
                    cells,
                    voids.as_deref(),
                    &mut occupied,
                )?;
            } else {
                claim_anchor_cell(
                    (unit.x, unit.y),
                    (width, height),
                    cells,
                    &blocked,
                    &mut occupied,
                )?;
                if let Some(size) = foundation {
                    footprints.insert(
                        unit.id,
                        StartingFootprint {
                            size,
                            authored: false,
                        },
                    );
                }
            }
            pending.push((unit.clone(), type_id));
        }
    }
    if !planned.is_empty() {
        return Err("invalid_layout");
    }
    if !req.campaign && (!has_player || !has_enemy) {
        return Err("invalid_units");
    }

    let sim_units = pending
        .into_iter()
        .map(|(unit, type_id)| {
            let mut hp = unit.hp;
            let mut meta = UnitMeta {
                type_id: type_id.clone(),
                max_hp: None,
                sight: unit.sight,
            };
            if let (Some(rules), Some(tid)) = (rules, type_id.as_deref())
                && let Some(techno) = rules.get(tid)
                && techno.strength > 0
            {
                hp = match req.map_health.get(&unit.id) {
                    Some(&fraction) => map_hp(unit.kind, fraction, techno.strength),
                    None => scale_hp(unit.hp, unit.kind, techno.strength),
                };
                meta.type_id = Some(techno.id.clone());
                meta.max_hp = Some(techno.strength);
                meta.sight = Some(techno.sight);
            }
            unit_meta.insert(unit.id, meta);
            Unit {
                id: unit.id,
                side: unit.side,
                x: unit.x,
                y: unit.y,
                hp,
                kind: unit.kind,
            }
        })
        .collect();
    let mut battle = Battle::new_with_infantry_plan(
        width,
        height,
        sim_units,
        blocked,
        (skirmish && (native || !plan.is_empty())).then_some(req.simulation_seed),
        plan,
    );
    battle.seed_scenario(req.simulation_seed);
    if water.is_some() || voids.is_some() {
        battle.set_surfaces(
            water.unwrap_or_else(|| vec![false; cells]),
            voids.unwrap_or_else(|| vec![false; cells]),
        );
    }
    if let Some(bits) = open_water {
        battle.set_open_water_tiles(bits);
    }
    Ok(battle)
}

/// Neutral mobile rows require an explicit map house, a matching rules
/// type and no foundation. They never register a combatant seat.
fn admit_neutral_mobile(
    req: &StartRequest,
    rules: Option<&Rules>,
    unit: &UnitDto,
    type_id: Option<&str>,
    foundation: Option<(i32, i32)>,
) -> Result<(), &'static str> {
    if unit.kind > 1 {
        return Err("invalid_units");
    }
    if foundation.is_some() {
        return Err("invalid_units");
    }
    let Some(rules) = rules else {
        return Err("invalid_units");
    };
    let Some(tid) = type_id else {
        return Err("invalid_units");
    };
    let Some(techno) = rules.get(tid) else {
        return Err("invalid_units");
    };
    if techno.kind != unit.kind {
        return Err("invalid_units");
    }
    let owner = req
        .owners
        .get(&unit.id.to_string())
        .map(String::as_str)
        .unwrap_or("");
    if !is_neutral_map_owner(owner) {
        return Err("invalid_units");
    }
    Ok(())
}

/// `owners[id]` must be Neutral / Special / Civilian (trim, ASCII case-insensitive).
fn is_neutral_map_owner(name: &str) -> bool {
    let name = name.trim();
    name.eq_ignore_ascii_case("neutral")
        || name.eq_ignore_ascii_case("special")
        || name.eq_ignore_ascii_case("civilian")
}

/// Parse optional `start.foundations` entry; both axes must fit the map format.
fn parse_foundation_override(
    foundations: &BTreeMap<String, [i32; 2]>,
    id: u32,
) -> Result<Option<(i32, i32)>, &'static str> {
    let Some([w, h]) = foundations.get(&id.to_string()) else {
        return Ok(None);
    };
    if !(MIN_FOUNDATION..=MAX_MAP_AXIS).contains(w) || !(MIN_FOUNDATION..=MAX_MAP_AXIS).contains(h)
    {
        return Err("invalid_layout");
    }
    Ok(Some((*w, *h)))
}

/// Explicit start override > rules Techno foundation > hardcoded type fallback.
fn resolve_start_foundation(
    override_fh: Option<(i32, i32)>,
    techno: Option<&Techno>,
    type_id: &str,
    kind: u8,
) -> (i32, i32) {
    if let Some(fh) = override_fh {
        return fh;
    }
    if let Some(techno) = techno {
        return factory::techno_foundation(techno);
    }
    factory::foundation_of(type_id, kind)
}

/// Rules `mobility == MOBILITY_FLY` and non-building → separate air occupancy layer.
/// Missing rules / type keep the legacy single ground layer.
fn unit_uses_air_layer(rules: Option<&Rules>, type_id: Option<&str>, kind: u8) -> bool {
    if kind == 2 {
        return false;
    }
    rules
        .and_then(|rules| type_id.and_then(|tid| rules.get(tid)))
        .is_some_and(|techno| techno.mobility == MOBILITY_FLY)
}

/// Occupy a single anchor cell; reject OOB, blocked, or overlap.
fn claim_anchor_cell(
    (x, y): (i32, i32),
    (width, height): (i32, i32),
    cells: usize,
    blocked: &[bool],
    occupied: &mut HashSet<usize>,
) -> Result<(), &'static str> {
    if x < 0 || y < 0 || x >= width || y >= height {
        return Err("invalid_layout");
    }
    let cell = (y as usize)
        .checked_mul(width as usize)
        .and_then(|row| row.checked_add(x as usize))
        .ok_or("invalid_layout")?;
    if cell >= cells || blocked[cell] {
        return Err("invalid_layout");
    }
    if !occupied.insert(cell) {
        return Err("invalid_layout");
    }
    Ok(())
}

/// Air-layer anchor: OOB / void / same-air overlap reject; may sit over ground.
/// Without surfaces, blocked-only maps keep the legacy blocked rejection.
fn claim_air_anchor_cell(
    (x, y): (i32, i32),
    (width, height): (i32, i32),
    cells: usize,
    blocked: &[bool],
    has_surfaces: bool,
    voids: Option<&[bool]>,
    air_occupied: &mut HashSet<usize>,
) -> Result<(), &'static str> {
    if x < 0 || y < 0 || x >= width || y >= height {
        return Err("invalid_layout");
    }
    let cell = (y as usize)
        .checked_mul(width as usize)
        .and_then(|row| row.checked_add(x as usize))
        .ok_or("invalid_layout")?;
    if cell >= cells {
        return Err("invalid_layout");
    }
    if has_surfaces {
        if voids.is_some_and(|mask| mask.get(cell).copied().unwrap_or(false)) {
            return Err("invalid_layout");
        }
    } else if blocked[cell] {
        return Err("invalid_layout");
    }
    if !air_occupied.insert(cell) {
        return Err("invalid_layout");
    }
    Ok(())
}

/// Claim a site only within the physical map and outside other footprints.
fn claim_footprint(
    (x, y): (i32, i32),
    (w, h): (i32, i32),
    (width, height): (i32, i32),
    cells: usize,
    excluded: Option<&[bool]>,
    occupied: &mut HashSet<usize>,
) -> Result<(), &'static str> {
    if x < 0 || y < 0 || w > width - x || h > height - y {
        return Err("invalid_layout");
    }
    for dy in 0..h {
        for dx in 0..w {
            let cx = x.checked_add(dx).ok_or("invalid_layout")?;
            let cy = y.checked_add(dy).ok_or("invalid_layout")?;
            if cx < 0 || cy < 0 || cx >= width || cy >= height {
                return Err("invalid_layout");
            }
            let cell = (cy as usize)
                .checked_mul(width as usize)
                .and_then(|row| row.checked_add(cx as usize))
                .ok_or("invalid_layout")?;
            if cell >= cells || excluded.is_some_and(|mask| mask[cell]) {
                return Err("invalid_layout");
            }
            if !occupied.insert(cell) {
                return Err("invalid_layout");
            }
        }
    }
    Ok(())
}

/// Paint multi-cell footprints for living kind-2 units present at start.
/// Failures (terrain / overlap) are ignored so a campaign can still begin.
/// Larger footprints (e.g. construction yards) are reserved first.
fn reserve_starting_structures(
    battle: &mut Battle,
    unit_meta: &HashMap<u32, UnitMeta>,
    footprints: &HashMap<u32, StartingFootprint>,
    rules: Option<&Rules>,
) {
    let mut reserves: Vec<_> = battle
        .units()
        .iter()
        .filter(|unit| unit.hp > 0 && unit.kind == 2)
        .map(|unit| {
            let footprint = footprints.get(&unit.id).copied().unwrap_or_else(|| {
                // Prepare always records kind-2 sizes; fallback keeps old clients working.
                let type_id = unit_meta
                    .get(&unit.id)
                    .and_then(|meta| meta.type_id.as_deref())
                    .unwrap_or("");
                StartingFootprint {
                    size: factory::foundation_of(type_id, unit.kind),
                    authored: false,
                }
            });
            let (w, h) = footprint.size;
            (unit.id, w, h, footprint.authored)
        })
        .collect();
    reserves.sort_by(|a, b| {
        let area_a = a.1.saturating_mul(a.2);
        let area_b = b.1.saturating_mul(b.2);
        area_b.cmp(&area_a).then_with(|| a.0.cmp(&b.0))
    });
    for (id, w, h, site) in reserves {
        let bib = w > 1
            && rules.is_some_and(|rules| {
                techno_for(unit_meta, rules, id).is_some_and(|t| {
                    rules.refinery_apron(t.index)
                        || rules.factory_lane(t.index).is_some_and(|lane| lane.apron)
                })
            });
        if site {
            battle.reserve_starting_site_with_bib(id, w, h, bib);
        } else if bib {
            battle.reserve_starting_factory(id, w, h);
        } else {
            battle.reserve_structure(id, w, h);
        }
    }
}

fn configure_known_units(
    battle: &mut Battle,
    rules: Option<&Rules>,
    unit_meta: &HashMap<u32, UnitMeta>,
) {
    let Some(rules) = rules else {
        return;
    };
    let ids: Vec<u32> = battle.units().iter().map(|unit| unit.id).collect();
    for id in ids {
        let Some(tid) = unit_meta.get(&id).and_then(|meta| meta.type_id.as_deref()) else {
            continue;
        };
        let Some(techno) = rules.get(tid) else {
            continue;
        };
        let _ = configure_techno(battle, id, techno);
    }
}

/// Bind per-unit surface mobility from techno rules (default land = 0).
/// Water-bound buildings use [`MOBILITY_WATER`] so later footprint reserve walks water cells.
/// Must run before [`reserve_starting_structures`] so flyers leave the ground layer first.
fn apply_unit_mobility(
    battle: &mut Battle,
    rules: Option<&Rules>,
    unit_meta: &HashMap<u32, UnitMeta>,
) {
    let mut modes: Vec<(u32, u8)> = battle
        .units()
        .iter()
        .map(|unit| {
            let mode = rules
                .and_then(|rules| {
                    let tid = unit_meta.get(&unit.id)?.type_id.as_deref()?;
                    Some(techno_spawn_mobility(rules.get(tid)?))
                })
                .unwrap_or(0);
            (unit.id, mode)
        })
        .collect();
    // Lift flyers first so same-cell ground marks restore before structure reserve.
    modes.sort_by(|a, b| {
        let rank = |mode: u8| if mode == MOBILITY_FLY { 0u8 } else { 1 };
        rank(a.1).cmp(&rank(b.1)).then_with(|| a.0.cmp(&b.0))
    });
    for (id, mode) in modes {
        // Failures (KIND_BASE cannot fly, void, layer conflict) leave prior mobility.
        let _ = battle.set_mobility(id, mode);
    }
}

/// Buildings with `water_bound` spawn/reserve as water; everyone else keeps techno.mobility.
fn techno_spawn_mobility(techno: &Techno) -> u8 {
    if techno.kind == KIND_BASE && techno.water_bound {
        MOBILITY_WATER
    } else {
        techno.mobility
    }
}

#[cfg(test)]
fn spawn_arrivals(
    live: &mut LiveBattle<'_>,
    houses: Option<MissionHouses<'_>>,
    support: &mut support::Support,
    arrivals: Vec<Arrival>,
) {
    let bindings = &mut bindings::SessionBindings::default();
    spawn_bound_arrivals(
        live,
        houses,
        support,
        bindings,
        arrivals,
        &mut reinforcement::SeaEntries::default(),
    );
}

/// Place the units that a mission sends. A type without rules arrives as an
/// ordinary soldier.
fn spawn_bound_arrivals(
    live: &mut LiveBattle<'_>,
    mut houses: Option<MissionHouses<'_>>,
    support: &mut support::Support,
    bindings: &mut bindings::SessionBindings,
    arrivals: Vec<Arrival>,
    sea_entries: &mut reinforcement::SeaEntries,
) {
    let rules = live.rules;
    let mut remaining = arrivals.into_iter();
    let mut first_ship = None;
    let mut previous_group = 0;
    let mut first_member = None;
    let mut entry = reinforcement::GroundEntry::Waypoint;
    let mut lines_left = 0;
    while let Some(first) = remaining.as_slice().first() {
        let group = first.group;
        if group != 0
            && group != previous_group
            && first.airlift.is_none()
            && let Some(houses) = houses.as_mut()
            && houses.mission.pending_full_transport(group)
        {
            let lines = remaining.as_slice();
            let count = lines
                .iter()
                .take_while(|a| a.group == group && a.airlift.is_none())
                .count();
            if reinforcement::spawn_loaded(live, houses, bindings, &lines[..count]) {
                houses.mission.finish_full_transport(group);
                let _ = remaining.nth(count - 1);
                continue;
            }
        }
        // Unscripted deliveries all have group zero. Never carry a leader
        // from a completed column into the following independent action.
        if previous_group != group
            || first.ground_team_lines != 0
            || (group == 0 && lines_left == 0)
        {
            first_member = None;
        }
        previous_group = group;
        if lines_left == 0 {
            first_ship = None;
            lines_left = first.ground_team_lines;
            entry = reinforcement::GroundEntry::resolve(live, &remaining.as_slice()[..lines_left]);
        }
        let ordinary = lines_left != 0;
        lines_left = lines_left.saturating_sub(1);
        let mut arrival = remaining.next().expect("arrival at the front of the slice");
        if let Some(lift) = arrival.airlift.take() {
            if let Some(houses) = houses.as_mut()
                && let Some(id) = support.launch_air_team(*lift, arrival, live, houses.mission)
            {
                houses.registered.insert(id);
            }
            continue;
        }
        let techno = rules.get(&arrival.type_id);
        let mobility = techno.map(techno_spawn_mobility).unwrap_or(0);
        let trainee = rera21_sim::battle::Trainee {
            mobility,
            speed: techno.and_then(|t| t.speed_class),
        };
        let door = entry.foot_exit(live.battle, trainee, (arrival.x, arrival.y));
        for _ in 0..arrival.count {
            if !advance_next_id(live.battle, live.meta, live.next_id) {
                return;
            }
            let id = *live.next_id;
            let through = match entry {
                reinforcement::GroundEntry::Workshop(id, offset) => live
                    .battle
                    .reinforcement_lane(id, offset)
                    .map(|way| (id, way)),
                _ => door,
            };
            if through.is_none()
                && !matches!(
                    entry,
                    reinforcement::GroundEntry::Waypoint
                        | reinforcement::GroundEntry::Infantry
                        | reinforcement::GroundEntry::Vehicles
                )
            {
                // The task force is created before delivery. Refused members
                // consume their report choices but never join the live team.
                live.battle.allocate_unit_report();
                *live.next_id += 1;
                continue;
            }
            let (kind, hp, meta, bind) = match techno {
                Some(techno) if techno.strength > 0 => {
                    let meta = UnitMeta {
                        type_id: Some(techno.id.clone()),
                        max_hp: Some(techno.strength),
                        sight: Some(techno.sight),
                    };
                    (techno.kind.min(2), techno.strength, meta, Some(techno))
                }
                _ => (
                    0,
                    default_hp(0),
                    UnitMeta {
                        type_id: Some(arrival.type_id.clone()),
                        max_hp: None,
                        sight: None,
                    },
                    None,
                ),
            };
            let unit = Unit {
                id,
                side: arrival.side,
                x: arrival.x,
                y: arrival.y,
                hp,
                kind,
            };
            let placed = if let Some((producer, way)) = through {
                let layer = if bind.is_some_and(|t| t.jumpjet.is_some()) {
                    rera21_sim::battle::MOBILITY_LAND
                } else {
                    mobility
                };
                live.battle
                    .spawn_reinforcement_infantry(unit, layer, producer, way)
            } else if ordinary
                && mobility == MOBILITY_WATER
                && bind.is_some_and(|t| {
                    t.kind == rera21_sim::battle::KIND_TANK && t.naval.ship.is_some()
                })
            {
                sea_entries.place(
                    live.battle,
                    unit,
                    &arrival.owner,
                    *first_ship.get_or_insert(id),
                )
            } else if matches!(entry, reinforcement::GroundEntry::Infantry)
                && let Some(first_member) = first_member
            {
                live.battle
                    .reinforce_infantry_member(unit, mobility, first_member)
            } else if matches!(entry, reinforcement::GroundEntry::Vehicles)
                && let Some(first_member) = first_member
            {
                live.battle
                    .reinforce_vehicle_member(unit, mobility, first_member)
            } else if let Some(first_member) = first_member {
                live.battle.reinforce_team_member(
                    unit,
                    mobility,
                    first_member,
                    bind.is_some_and(|t| t.passengers > 0),
                )
            } else {
                live.battle.reinforce_as(unit, mobility)
            };
            if !placed {
                // No free cell for this arrival; try later arrivals.
                break;
            }
            if let Some(percent) = arrival.veteran_percent {
                live.battle.place_veterancy(id, percent);
            }
            // Never overwrite an existing meta/id mapping.
            live.meta.entry(id).or_insert(meta);
            if let Some(techno) = bind {
                let _ = configure_arrival(live.battle, id, techno);
                live.battle.orient_rolling_arrival(id, arrival.heading);
            }
            if matches!(entry, reinforcement::GroundEntry::Infantry) {
                live.battle.begin_column_walk(id);
            }
            if group != 0
                || matches!(
                    entry,
                    reinforcement::GroundEntry::Infantry | reinforcement::GroundEntry::Vehicles
                )
            {
                first_member.get_or_insert(id);
            }
            if let Some((producer, way)) = through {
                live.battle.face_recruit(id, producer, way);
                if !matches!(entry, reinforcement::GroundEntry::Workshop(..)) {
                    live.battle.send_recruit(id, producer, Some(way.outside));
                }
            }
            if let Some(houses) = houses.as_mut() {
                houses.assign(live.battle, id, &arrival.owner);
                houses.mission.bind_arrival(arrival.group, id);
            }
            if bind.is_some_and(|t| t.mobility == MOBILITY_FLY && t.jumpjet.is_none()) {
                reinforcement::deliver_aircraft(live, bindings, &arrival, id);
            }
            *live.next_id = live.next_id.saturating_add(1);
        }
    }
}

/// Bump `next_id` past any id already present in the battle, cargo, or meta map.
fn advance_next_id(battle: &Battle, unit_meta: &HashMap<u32, UnitMeta>, next_id: &mut u32) -> bool {
    loop {
        if *next_id == u32::MAX {
            return false;
        }
        let taken = unit_meta.contains_key(next_id)
            || unit_by_sorted_id(battle.units(), *next_id).is_some()
            || battle.is_carried(*next_id);
        if !taken {
            return true;
        }
        *next_id = next_id.saturating_add(1);
    }
}

/// Bind native opening masks, facings, and detailed terrain once on a tick-0
/// prepared battle.
///
/// Lengths are pre-validated by [`BattleSession::start`]. Facing seeds reuse the
/// same turret + hull path as [`BattleSession::seed_turrets`]. Terrain bytes bind
/// through [`Battle::bind_terrain`] so bridge / wall overlays can stamp decks.
fn apply_native_opening(
    battle: &mut Battle,
    playable: Vec<bool>,
    levels: Vec<u8>,
    facings: &HashMap<u32, u8>,
    terrain: Vec<u8>,
    width: i32,
    height: i32,
) {
    let _ = battle.set_ground_levels(levels.clone());
    let _ = battle.set_playable(playable);
    seed_opening_facings(battle, facings);
    let w = width.max(0) as u16;
    let h = height.max(0) as u16;
    let cells = usize::from(w).saturating_mul(usize::from(h));
    if cells == 0 || levels.len() != cells {
        return;
    }
    let terrain = if terrain.len() == cells {
        terrain
    } else {
        // Missing theater plane → Clear land; overlays still stamp walls/bridges.
        vec![1u8; cells]
    };
    if let Some(grid) = rera21_sim::map::terrain::Grid::from_surface(w, h, &terrain, &levels) {
        let _ = battle.bind_terrain(grid);
    }
}

fn seed_opening_facings(battle: &mut Battle, facings: &HashMap<u32, u8>) {
    for (&id, &raw) in facings {
        let _ = battle.seed_turret(id, raw);
        let _ = battle.seed_body_yaw(id, raw);
    }
}

/// Initial value for a map placement whose type has no rules entry.
pub fn default_map_hp(kind: u8, fraction: u16) -> i32 {
    map_hp(kind, fraction, default_hp(kind))
}

fn map_hp(kind: u8, fraction: u16, strength: i32) -> i32 {
    use rera21_sim::combat::health::Health;
    let maximum = strength.max(0) as u32;
    let health = if kind == KIND_BASE {
        Health::building_from_map_health(fraction, maximum)
    } else {
        Health::from_map_health(fraction, maximum)
    };
    health.current as i32
}

/// Frontend sends baseline 100/240/800; scale into real Strength proportionally.
fn scale_hp(baseline_hp: i32, kind: u8, strength: i32) -> i32 {
    let base = default_hp(kind);
    if base <= 0 || strength <= 0 || baseline_hp <= 0 {
        return baseline_hp;
    }
    let scaled = (i64::from(baseline_hp) * i64::from(strength)) / i64::from(base);
    scaled.clamp(1, i64::from(i32::MAX)) as i32
}

/// Bind the resolved weapon pair once for every spawn and transformation.
fn configure_techno(battle: &mut Battle, id: u32, techno: &Techno) -> bool {
    bind_techno(battle, id, techno, rera21_sim::battle::JumpjetStart::Placed)
}

fn configure_arrival(battle: &mut Battle, id: u32, techno: &Techno) -> bool {
    bind_techno(
        battle,
        id,
        techno,
        rera21_sim::battle::JumpjetStart::Reinforcement,
    )
}

fn bind_techno(
    battle: &mut Battle,
    id: u32,
    techno: &Techno,
    start: rera21_sim::battle::JumpjetStart,
) -> bool {
    if !battle.configure_catalog_unit(id, Some(techno.index), techno_to_spec(techno)) {
        return false;
    }
    let (primary, secondary) = weapon_pair(techno);
    let primary_b = primary.map(|weapon| weapon.ballistics).unwrap_or_default();
    let secondary_b = secondary
        .map(|weapon| weapon.ballistics)
        .unwrap_or_default();
    if !battle.configure_ballistics(id, primary_b, secondary_b)
        || (!techno.burst_tail.is_empty() && !battle.configure_burst_tail(id, &techno.burst_tail))
    {
        return false;
    }
    for (slot, weapon) in [(0, primary), (1, secondary)] {
        let mut profile = battle.impact_profile(id, slot);
        let next = weapon.and_then(|w| w.radiation);
        let scatter = weapon.map_or(0, |w| w.flak_scatter_256);
        if next.is_none() && profile.rad_level == 0 && profile.flak_scatter_256 == scatter {
            continue;
        }
        profile.flak_scatter_256 = scatter;
        profile.rad_level = next.map_or(0, |site| site.level);
        profile.rad_radius_256 = next.map_or(0, |site| site.radius_256);
        if !battle.configure_impact(id, slot, profile) {
            return false;
        }
    }
    battle.configure_body_rates(id, techno.body_rates);
    if !battle.configure_naval(id, techno.naval) {
        return false;
    }
    // Only a positive drain consults the owner's power ratio.
    let mut special = techno.special;
    if techno.kind == KIND_BASE {
        special.powered &= techno.power.checked_neg().is_some_and(|drain| drain > 0);
        special.needs_engineer = techno.needs_engineer;
    }
    if !battle.configure_special(id, special) {
        return false;
    }
    // Bind the hull before the flight controller sets its initial bearing.
    if let Some(step32) = techno.body_turn
        && !battle.configure_body_turn(id, step32)
    {
        return false;
    }
    if let Some(profile) = techno.jumpjet
        && !battle.configure_jumpjet_start(id, profile, start)
    {
        return false;
    }
    // After specials only; re-running each tick would drop an active brace stash.
    if !battle.configure_stance(id, techno.brace) {
        return false;
    }
    if let Some(deploy) = techno.infantry_deploy
        && !battle.configure_infantry_deploy(id, deploy)
    {
        return false;
    }
    // Spin after stance so stage-0 weapons replace the active pair without clearing brace.
    let spun = match &techno.spin {
        Some(rules) => battle.configure_spin_with_elite(
            id,
            spin_rules_to_profile(rules),
            spin_stages(&rules.elite),
        ),
        None => true,
    };
    if !spun {
        return false;
    }
    // Quarters then lift; default / non-shelter / non-transport profiles still succeed.
    // TechLevel=-1 map shelters: auto-evac at red + empty → civilian (via map_garrison).
    let mut quarters = techno.quarters;
    quarters.map_garrison = techno.tech_level == -1;
    if !battle.configure_quarters(id, quarters) {
        return false;
    }
    if !battle.configure_lift(id, techno.passengers, techno.size_limit, techno.size) {
        return false;
    }
    // Bind once per spawn or morph. A shared scale alone cannot
    // distinguish a ground drive from a teleport or hover locomotor.
    if let Some(kind) = techno.locomotor {
        if !battle.configure_travel(id, kind, techno.fixed_route) {
            return false;
        }
        if !battle.configure_drive_accel(
            id,
            techno.drive_acceleration.is_some(),
            techno.drive_acceleration.unwrap_or(0),
        ) {
            return false;
        }
    }
    if !battle.configure_motion(id, techno.movement_scale) {
        return false;
    }
    if !battle.configure_speed_class(id, techno.speed_class) {
        return false;
    }
    // Wing launcher bits (0 clears). Match layer spawns craft from AirLaunch requests.
    let slots = techno.wing.as_ref().map(|wing| wing.slots).unwrap_or(0);
    if !battle.configure_wing(id, slots) {
        return false;
    }
    // C4 sapper delay / building CanC4; no new command — Attack path uses these flags.
    if !battle.configure_c4(id, techno.c4_delay, techno.can_c4) {
        return false;
    }
    if !battle.configure_close_range(id, techno.close_range) {
        return false;
    }
    // GuardRange / CanPassiveAquire bind before the search traits; 0 keeps weapon-range detect.
    if !battle.configure_guard_256(id, techno.guard_range_256, techno.no_passive)
        || !battle.configure_air_range_bonus(id, techno.air_range_bonus_256)
    {
        return false;
    }
    // Auto-acquire only; manual attack / script attack / capture / script sell stay open.
    if !battle.configure_search(id, techno.search) {
        return false;
    }
    // Turret bind after weapons so guided/omni follow weapon_pair promotion.
    if let Some(step32) = techno.turret {
        let (primary, secondary) = weapon_pair(techno);
        let guided = [
            primary.is_some_and(|w| w.guided),
            secondary.is_some_and(|w| w.guided),
        ];
        let omni = [
            primary.is_some_and(|w| w.omni),
            secondary.is_some_and(|w| w.omni),
        ];
        if !battle.configure_turret(id, step32, guided, omni) {
            return false;
        }
        battle.configure_turret_spin(id, techno.turret_spins);
        if techno.turret_rotate_sound {
            battle.track_turret_motion(id);
        }
    }
    true
}

/// Convert rules spin ladder into sim profile: each stage → two WeaponSpec + Ballistics.
fn spin_rules_to_profile(rules: &crate::rules::SpinRules) -> SpinProfile {
    SpinProfile {
        stages: spin_stages(&rules.stages),
        up: rules.up,
        down: rules.down,
    }
}

fn spin_stages(stages: &[(u32, crate::rules::Weapon, crate::rules::Weapon)]) -> Vec<SpinStage> {
    stages
        .iter()
        .map(|(threshold, ground, air)| SpinStage {
            threshold: *threshold,
            weapons: [weapon_to_spec(ground), weapon_to_spec(air)],
            ballistics: [ground.ballistics, air.ballistics],
        })
        .collect()
}

/// Promote lone secondary into the primary slot; never duplicate it as secondary.
/// Mind-control primary (`special.capacity > 0`) drops secondary to block attack bypass.
fn weapon_pair(techno: &Techno) -> (Option<&crate::rules::Weapon>, Option<&crate::rules::Weapon>) {
    // Shelter guns belong to the firing seats. The first occupant supplies
    // the live weapon through the port, and the last departure removes it.
    if techno.quarters.capacity != 0 {
        return (None, None);
    }
    let pair = match (&techno.primary, &techno.secondary) {
        (Some(primary), secondary) => (Some(primary), secondary.as_ref()),
        (None, Some(secondary)) => (Some(secondary), None),
        (None, None) => (None, None),
    };
    if techno.special.capacity > 0 {
        (pair.0, None)
    } else {
        pair
    }
}

fn opening_payload(techno: &Techno) -> Option<rera21_sim::battle::RocketRules> {
    let (primary, secondary) = weapon_pair(techno);
    primary
        .and_then(|w| w.ballistics.rocket)
        .or_else(|| secondary.and_then(|w| w.ballistics.rocket))
}

fn techno_to_spec(techno: &Techno) -> UnitSpec {
    let (primary, secondary) = weapon_pair(techno);
    let (damage, range_256, rof, verses, targets) = match primary {
        Some(weapon) => (
            weapon.damage,
            weapon.range_256,
            weapon.rof,
            verses_array(&weapon.verses),
            weapon.targets,
        ),
        None => (0, 0, 0, [0; VERSE_SLOTS], 0),
    };
    UnitSpec {
        max_hp: techno.strength.max(1),
        range_256,
        damage,
        rof,
        speed: techno.speed,
        armor: armor_index(&techno.armor),
        verses,
        targets,
        secondary: secondary.map(weapon_to_spec),
    }
}

fn weapon_to_spec(weapon: &crate::rules::Weapon) -> WeaponSpec {
    WeaponSpec {
        targets: weapon.targets,
        range_256: weapon.range_256,
        damage: weapon.damage,
        rof: weapon.rof,
        verses: verses_array(&weapon.verses),
    }
}

fn verses_array(verses: &[i32]) -> [i32; VERSE_SLOTS] {
    // Missing Verses → 100% (1000 millipercent). Explicit 0 stays 0.
    let mut out = [1000; VERSE_SLOTS];
    for (i, &v) in verses.iter().take(VERSE_SLOTS).enumerate() {
        out[i] = v;
    }
    out
}

pub fn armor_index(name: &str) -> u8 {
    match name.trim().to_ascii_lowercase().as_str() {
        "flak" => 1,
        "plate" => 2,
        "light" => 3,
        "medium" => 4,
        "heavy" => 5,
        "wood" => 6,
        "steel" => 7,
        "concrete" => 8,
        "special_1" | "special1" => 9,
        "special_2" | "special2" => 10,
        _ => 0,
    }
}

fn filter_pack_sections(sections: MissionSections) -> MissionSections {
    sections
        .into_iter()
        .filter(|(name, _)| !name.to_ascii_lowercase().contains("pack"))
        .collect()
}

/// `Basic.Player` house name from campaign map sections.
fn campaign_player_house(scenario: Option<&MissionSections>) -> Option<String> {
    let sections = scenario?;
    section_entry(sections, "Basic", "Player")
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

/// Keep only decimal unit-id keys with non-empty tag values for world registration.
fn registerable_object_tags(tags: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (key, tag) in tags {
        if tag.is_empty() {
            continue;
        }
        if key.parse::<u32>().is_err() {
            continue;
        }
        out.insert(key.clone(), tag.clone());
    }
    out
}

/// Air-capable units may be parked on the surface.
fn observe_mission_world(
    mission: &mut Mission,
    battle: &Battle,
    rules: Option<&Rules>,
    unit_meta: &HashMap<u32, UnitMeta>,
) {
    mission.observe_world(battle, |id| {
        let type_id = unit_meta.get(&id)?.type_id.as_deref()?;
        let airborne = rules
            .and_then(|rules| rules.get(type_id))
            .is_some_and(|techno| {
                if techno.jumpjet.is_some() {
                    battle.air_height(id) != 0
                } else {
                    techno.mobility == MOBILITY_FLY
                }
            });
        Some((type_id, airborne))
    });
    if let Some(rules) = rules {
        mission.observe_rallies(battle, |id| techno_for(unit_meta, rules, id));
        mission.houses.supply.observe(battle, rules, unit_meta);
        mission.observe_grid(battle, |id| techno_for(unit_meta, rules, id));
    }
    mission.observe_losses(battle, |id| unit_meta.get(&id)?.type_id.as_deref());
}

/// Register start ownership: explicit `owners` (real ids only, bounded), then
/// unregistered side-0 → `Basic.Player`. Other sides are never guessed.
fn seed_mission_owners(
    mission: &mut Mission,
    battle: &Battle,
    owners: &BTreeMap<String, String>,
    player_house: Option<&str>,
    registered: &mut HashSet<u32>,
) {
    let live: HashSet<u32> = battle
        .units()
        .iter()
        .filter(|unit| unit.hp > 0)
        .map(|unit| unit.id)
        .collect();
    for (key, name) in owners {
        if name.is_empty() {
            continue;
        }
        let Ok(id) = key.parse::<u32>() else {
            continue;
        };
        if !live.contains(&id) || registered.contains(&id) {
            continue;
        }
        mission.register_owner(id, name);
        registered.insert(id);
    }
    let Some(player) = player_house.filter(|name| !name.is_empty()) else {
        return;
    };
    for unit in battle.units() {
        if unit.side != 0
            || unit.hp <= 0
            || registered.contains(&unit.id)
            || battle.sortie_home(unit.id).is_some()
        {
            continue;
        }
        mission.register_owner(unit.id, player);
        registered.insert(unit.id);
    }
}

fn section_entry<'a>(sections: &'a MissionSections, section: &str, key: &str) -> Option<&'a str> {
    let entries = sections
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(section))
        .map(|(_, entries)| entries.as_slice())?;
    entries
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

/// Size already validated. Rejects both channels non-empty; decodes bits only after that.
fn resolve_blocked(
    cells: usize,
    blocked_indices: &[u32],
    blocked_bits: &str,
) -> Result<Vec<bool>, &'static str> {
    let indices_nonempty = !blocked_indices.is_empty();
    let bits_nonempty = !blocked_bits.is_empty();
    if indices_nonempty && bits_nonempty {
        return Err("invalid_layout");
    }
    if bits_nonempty {
        return bits_from_base64(cells, blocked_bits);
    }
    let mut blocked = vec![false; cells];
    for &index in blocked_indices {
        let index = index as usize;
        if index >= cells {
            return Err("invalid_layout");
        }
        blocked[index] = true;
    }
    Ok(blocked)
}

/// Optional surface mask: empty string → absent (compatible); else same as blockedBits.
fn resolve_optional_bits(cells: usize, bits: &str) -> Result<Option<Vec<bool>>, &'static str> {
    if bits.is_empty() {
        return Ok(None);
    }
    Ok(Some(bits_from_base64(cells, bits)?))
}

/// STANDARD base64 of exactly `ceil(cells/8)` bytes.
/// Cell `i = y * width + x` maps to bit `i % 8` (LSB-first) of byte `i / 8`.
/// Unused high bits in the final byte must be zero.
fn packed_bits(cells: usize, bits: &str) -> Result<Vec<u8>, &'static str> {
    let expected_bytes = cells.div_ceil(8);
    let raw = base64::engine::general_purpose::STANDARD
        .decode(bits.as_bytes())
        .map_err(|_| "invalid_layout")?;
    if raw.len() != expected_bytes {
        return Err("invalid_layout");
    }
    let rem = cells % 8;
    if rem != 0 {
        let used_mask = (1u8 << rem) - 1;
        if raw[expected_bytes - 1] & !used_mask != 0 {
            return Err("invalid_layout");
        }
    }
    Ok(raw)
}

fn bits_from_base64(cells: usize, bits: &str) -> Result<Vec<bool>, &'static str> {
    let raw = packed_bits(cells, bits)?;
    let mut out = vec![false; cells];
    for (i, cell) in out.iter_mut().enumerate() {
        *cell = (raw[i / 8] >> (i % 8)) & 1 != 0;
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
