//! Deterministic small-squad battle kernel for native and Wasm frontends.
//! Integer grid only; no JSON, clocks, or floating point.

mod abilities;
mod alert;
mod barracks;
mod bindings;
mod body_frames;
pub mod damage_fire;
pub mod houses;
pub mod smoke;
pub use barracks::{BarracksDoor, BarracksExit, ExitRefusal, Trainee};
pub use body_frames::BodyRates;
mod buildup;
mod control;
mod demolition;
mod detection;
mod diplomacy;
#[cfg(test)]
mod grapple_tests;
pub use diplomacy::TeamDestination;
mod drive;
mod vehicle_column;
pub use drive::WakeSample;
mod drive_stop;
mod effects;
mod engineers;
mod entry;
mod events;
mod factory_exit;
mod field;
mod flow;
mod foot_move;
mod formation;
mod garrison;
mod gates;
mod ground_fire;
mod group;
mod hover;
pub use ground_fire::FixedFire;
pub use group::MemberAction;
mod bridge_path;
mod gattling;
mod ground_path;
pub use ground_path::{CellEdit, TerrainEdit};
mod home_base;
pub use home_base::{BaseSite, HomeBase, mean_cell};
mod damage_response;
mod idle;
mod infantry_end;
mod infantry_fire;
mod infantry_scatter;
mod ingress;
mod ivan;
mod lift;
mod maneuvers;
mod mining;
pub use mining::BerthRelease;
mod motion;
#[cfg(test)]
mod movement;
pub use motion::bearing as map_bearing;
mod air_traffic;
mod jumpjet;

/// Height in leptons at which a climbing airframe becomes an air target.
pub const AIR_TARGET_HEIGHT: u32 = 2 * LEVEL_HEIGHT;
const LEVEL_HEIGHT: u32 = 104;
mod airfield;
mod naval;
mod orders;
mod playable;
mod powers;
mod production;
mod projectiles;
mod relief;
mod repair_fire;
pub use relief::{HelpCall, HelpOffer, HelpOrder};
mod rings;
mod routes;
mod scenario;
pub use damage_response::MissionResponses;
pub use scenario::{Holder, RecruitMission, ScriptTarget};
mod sailing;
mod score;
mod side_rows;
mod sinking;
mod stamp;
pub use score::ScoreEvent;
pub use sinking::SinkingHull;
pub use stamp::SyncStamp;
mod buildable;
mod sorties;
mod stance;
mod structures;
pub use structures::{BaseRefresh, FoundationAccess, SiteAnswer};
mod targeting;
pub use targeting::{ElevationModel, SearchTraits, VhpScan};
mod tasks;
mod transport;
mod turret;

#[cfg(test)]
mod air_tests;

pub use abilities::{
    AbilityGlobals, AbilityPulse, CloakState, CrewTables, DelayedSpawn, DetectProfile,
    DisguiseKind, DisguiseState, HealthBand, LaserProfile, LaserSplit, LaserTrace, MutationJob,
    OverpowerState, PowerCenter, PoweredUnitState, PrismSupport, Q16, RepairGlobals, RepairStatus,
    SurvivorPlan, ThreatGlobals, UnitAbilityBind, VeteranLevel, VeteranRate, VeteranRules,
    VeteranState, ability_bits,
};
pub use airfield::{
    AirEdge, AirfieldSlot, AirliftStage, Airspace, FixedWingProfile, FlightAttitude, Landing,
    Passing,
};
pub use bindings::{LocoBind, SensorBind, StatusBind, UnitAssembly};
pub use control::status::GrapplePose;
pub use control::{
    CombatDamage, ControlChange, ControlLoad, ControlOrders, Overload, SparkProfile, SparkSample,
    Special, WarheadEffects, WarheadHitResult,
};
pub use detection::{RadarEventKind, RadarPulse};
pub use drive::DriveSamples;
pub use entry::{BerthPose, BuildingPulse, BuildingUse};

/// Repair accounts held outside the simulation's human banks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepairAccount {
    CampaignHouse(u32),
    ComputerSeat(u8),
}

/// Resolve ownership at the time of the transaction, before units can be
/// captured or removed. Different campaign houses may share a combat side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EconomyAccount {
    Human(u8),
    External(RepairAccount),
}

impl Battle {
    fn economy_account(&self, i: usize) -> Option<EconomyAccount> {
        let side = self.units[i].side;
        if self.campaign {
            return match self.controlling_house(i) {
                Some(slot) if Some(slot) != self.viewer_house(SIDE_PLAYER) => {
                    Some(EconomyAccount::External(RepairAccount::CampaignHouse(slot)))
                }
                None if side != SIDE_PLAYER => None,
                _ => Some(EconomyAccount::Human(SIDE_PLAYER)),
            };
        }
        Some(if side == SIDE_PLAYER || self.remote_human(side) {
            EconomyAccount::Human(side)
        } else {
            EconomyAccount::External(RepairAccount::ComputerSeat(side))
        })
    }
}

type DebitRepair<'a> = dyn FnMut(RepairAccount, u32) -> bool + 'a;
pub use events::{EventInterest, EventLog, SimPulse};
pub use field::{
    BridgeHead, BridgeKind, BridgePiece, BridgeSite, BridgeSpec, CrateBonuses, CrateGrant,
    CrateRules, DeathSequence, FieldCrate, FieldGlobals, FieldOverlay, FieldSmudge, GasEmitter,
    GasParticleView, GasProfile, GasSample, GroundEffect, LightingState, PowerupKind,
    PowerupWeight, RadSite, RadiationRules, WallMaterial, WallSite, overlay_ids,
};
pub use garrison::{FacilityCue, GarrisonCue, Quarters};
pub use gattling::{SpinProfile, SpinStage};
pub use jumpjet::{InfantryFall, JumpjetProfile, JumpjetStart, WreckPose};
pub use motion::loco::{
    ChronoRules, CrushProfile, CrushTarget, FLAG_BALLOON, FLAG_CRUSH_WALLS, FLAG_CRUSHER,
    FLAG_LANDABLE, FLAG_OMNI_CRUSHER, FLAG_ON_BRIDGE, FLAG_STEP_PENDING, HoverRules, LocoStep,
    LocomotorKind, MoveZone, can_crush, cell_lepton_dist, chrono_delay, drive_accelerate,
    hover_brake_distance, hover_rate,
};
pub use naval::NavalProfile;
pub use orders::{AllianceIntent, GuardAction, OrderBank, OrderEffect};
pub use projectiles::{
    AircraftSight, Ballistics, DamageCue, FireSight, FragmentEffect, FragmentSample, GunMount,
    ImpactTiming, InstantAim, MissileSample, RocketRules, RoundHold, slope_change,
};
pub use projectiles::{
    CrashPayload, FieldSpan, FireConfig, FireParticleSample, FireProfile, SonicSpan,
};
pub use sailing::ShipRules;
pub use sorties::AirLaunch;
pub use stance::{DeploymentChange, DeploymentCue, InfantryDeploy, InfantryStance};
pub use transport::GunnerMode;

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec;
use alloc::vec::Vec;

use crate::map::occupancy::{INFANTRY_SUB_CELLS, TileMap};
use structures::StructureFootprint;
use targeting::TargetingState;

/// Player side.
pub const SIDE_PLAYER: u8 = 0;
/// Enemy side.
pub const SIDE_ENEMY: u8 = 1;
/// Passive ally (campaign). Not player-controlled and not a valid player attack target.
pub const SIDE_ALLY: u8 = 2;
/// Owner of the map's civilians and shelters. It has no vision, player orders or
/// win weight. Its armed units fight on their own.
pub const SIDE_NEUTRAL: u8 = 3;

/// Infantry.
pub const KIND_INFANTRY: u8 = 0;
/// Tank.
pub const KIND_TANK: u8 = 1;
/// Immobile base / structure.
pub const KIND_BASE: u8 = 2;

/// Nominal simulation rate for host pacing (not read from a wall clock).
pub const TICKS_PER_SECOND: u32 = 15;
/// Infantry build duration in ticks (also historical prep length; player is not frozen).
pub const PLAYER_PREP_TICKS: u32 = 45;
/// Enemy active aggression begins after this many ticks from start.
pub const ENEMY_AGGRO_TICKS: u32 = 225;
/// With [`Battle::set_base_ai`], map-wide enemy chase waits at least 15×150 ticks.
pub const BASE_AI_AGGRO_TICKS: u32 = 15 * 150;

/// Surface units, buildings and fixed cells (including water).
pub const TARGETS_GROUND: u8 = 1;
/// Airborne targets.
pub const TARGETS_AIR: u8 = 2;
/// Weapon / unit may engage any target class.
pub const TARGETS_ALL: u8 = TARGETS_GROUND | TARGETS_AIR;
/// Surface units and buildings without permission to fire at a fixed cell.
/// A zero mask remains reserved for disabled weapons.
pub const TARGETS_SURFACE_OBJECT: u8 = 4;

/// One-shot visuals preserve the position at which the event occurred.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CombatVisualKind {
    /// Resolved pickup, after eligibility and award selection.
    CratePickup(PowerupKind),
    /// A producer successfully released a unit.
    UnitCreated,
    /// The unit that completed a production order. Reinforcements, free copies
    /// and units that come into view do not count.
    ProductFinished,
    /// The workers of a lost depot are free. Each crew announces it once.
    WorkersFreed,
    /// Announced when a live unit first observes its earned rank.
    Promoted {
        elite: bool,
    },
    TurretMotion {
        turning: bool,
    },
    ControlTaken {
        previous_side: u8,
    },
    ControlReleased,
    /// The controller's warning is heard once per episode.
    ControlOverload,
    /// A weapon returned hit points to this object.
    Restored,
    /// A hull made lethal contact without a weapon death sequence.
    Crushed,
    /// A vehicle can also have a separate wreck or sinking sequence.
    VehicleCrushed,
    /// The removed wall's overlay slot, captured at ground contact.
    WallCrushed {
        overlay: u16,
    },
    InfantryDeath {
        /// The body can outlive both the unit and its campaign assignment.
        house: Option<u32>,
        code: u8,
        position: [i32; 3],
    },
    /// A stationary ground animation chosen as the body sequence ends.
    InfantryRemains {
        animation: u64,
        type_key: u16,
        variant: u16,
        position: [i32; 3],
    },
    InfantryDeathClip {
        code: u8,
        animation: u64,
        position: [i32; 3],
        sequence: DeathSequence,
    },
    /// The victim and the animation's future infantry can have different owners.
    InfantryMutation {
        owner: u8,
        house: Option<u32>,
        animation: u64,
        position: [i32; 3],
    },
    AirborneInfantryDeath(InfantryFall),
    VehicleDeath,
    ShipSinking,
    /// A disabled craft still in flight. Its descent owns the impact tick.
    CrashStarted,
    CrashImpact,
    /// The wreck outlives its selection, mission and roster entry.
    AirLoss {
        type_key: u16,
    },
    /// Touchdown after the combatant and its metadata have been retired.
    WreckImpact {
        type_key: u16,
    },
    /// One puff of the trail behind a falling aircraft.
    WreckSmoke([i32; 3]),
    /// A projectile can eject fragments without destroying its target.
    ImpactDebris,
    BuildingDeath,
    /// A dying bomber armed a charge on its own body.
    ChargeAttached,
    BridgeBlast,
    /// Loop changes belong to simulation steps, including steps between draws.
    RotaryReport {
        stage: Option<u8>,
        elite: bool,
    },
    BunkerWalls {
        raised: bool,
        vehicle: u32,
    },
    ReactorTransfer {
        entering: bool,
        x: i32,
        y: i32,
    },
    WarpOut([i32; 3]),
    /// Position takes effect immediately. A direct sphere placement
    /// reaches the arrival-ring phase on the next visit.
    WarpArrival {
        position: [i32; 3],
        defer_ring: bool,
    },
    WarpAway,
    ChronoSparkle([i32; 3]),
    ChronoBlast {
        destination: bool,
    },
    Power(PowerPhase),
}

/// Combat credit may come from a power with no live firing unit.
#[derive(Clone, Copy)]
pub struct DamageOwner {
    pub side: u8,
    pub house: Option<u32>,
}

impl From<u8> for DamageOwner {
    fn from(side: u8) -> Self {
        Self { side, house: None }
    }
}

/// How a combatant was lost, which decides what the body sets off.
#[derive(Clone, Copy, Eq, PartialEq)]
enum LossCause {
    /// The death weapon fires, then an attached charge explodes.
    Damage,
    Demolition,
    /// A trigger forces destruction without allowing occupants to escape.
    Forced,
    /// A fall from a bridge into water. Only an attached charge explodes.
    Drowned,
    /// Taken off the map without damage. Nothing explodes.
    Crush,
}

/// Presentation edge on the simulation clock. A delayed sound has its own
/// edge so a batched step cannot skip it or play the start animation again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PowerPhase {
    Curtain,
    Shield,
    ShieldFading,
    Reveal,
    SpyCamera,
    Mutate,
    IonBlast(u64),
    DominatorRise,
    DominatorStrike,
    StormApproaching,
    StormStart,
    StormCloud {
        variant: u16,
        lift: u16,
        animation: u64,
    },
    StormBolt {
        variant: Option<u16>,
        sound: Option<u16>,
        animation: u64,
    },
    StormImpact {
        animation: u64,
    },
    MissileLaunch,
    WarheadIntro,
    Warhead,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CombatVisual {
    pub tick: u32,
    pub target: u32,
    pub x: i32,
    pub y: i32,
    pub deck: u8,
    pub side: u8,
    pub footprint: (i32, i32),
    pub kind: CombatVisualKind,
}

/// Public unit snapshot. Internal orders live only inside [`Battle`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Unit {
    pub id: u32,
    pub side: u8,
    pub x: i32,
    pub y: i32,
    pub hp: i32,
    pub kind: u8,
}

impl Unit {
    /// Locate a unit in an id-sorted slice. Consecutive ids at the front
    /// directly address their slot. Verify it on every lookup so casualties
    /// and reinforcements never require an auxiliary index or invalidation.
    #[inline]
    pub fn index_in_sorted(units: &[Self], id: u32) -> Option<usize> {
        let slot = id.checked_sub(units.first()?.id)? as usize;
        if units.get(slot).is_some_and(|u| u.id == id)
            && (slot == 0 || units[slot - 1].id != id)
            && units.get(slot + 1).is_none_or(|u| u.id != id)
        {
            return Some(slot);
        }
        // Preserve binary search's choice even on duplicate ids.
        units.binary_search_by_key(&id, |u| u.id).ok()
    }
}

/// Secondary / alternate weapon profile (AA, naval special, …).
/// `verses` are millipercent (1000 = 100%) vs armor indices:
/// none, flak, plate, light, medium, heavy, wood, steel, concrete, special_1, special_2.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WeaponSpec {
    /// Target mask. See [`TARGETS_GROUND`], [`TARGETS_SURFACE_OBJECT`] and [`TARGETS_AIR`].
    pub targets: u8,
    pub range_256: i32,
    pub damage: i32,
    pub rof: u16,
    pub verses: [i32; 11],
}

/// Per-unit combat / movement overrides. Bound via [`Battle::configure`]; does not alter HP.
/// Primary fields mirror [`WeaponSpec`]; `secondary` is optional AA / special.
/// `verses` are millipercent (1000 = 100%) vs armor indices:
/// none, flak, plate, light, medium, heavy, wood, steel, concrete, special_1, special_2.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UnitSpec {
    pub max_hp: i32,
    /// Target mask. See [`TARGETS_GROUND`], [`TARGETS_SURFACE_OBJECT`] and [`TARGETS_AIR`].
    pub targets: u8,
    pub range_256: i32,
    pub damage: i32,
    pub rof: u16,
    pub speed: u16,
    pub armor: u8,
    pub verses: [i32; 11],
    pub secondary: Option<WeaponSpec>,
}

/// Borrowed weapon view — no verses array copy.
#[derive(Clone, Copy, Debug)]
struct WeaponRef<'a> {
    targets: u8,
    range_256: i32,
    damage: i32,
    rof: u16,
    verses: &'a [i32; 11],
}

fn primary_weapon(spec: &UnitSpec) -> WeaponRef<'_> {
    WeaponRef {
        targets: spec.targets,
        range_256: spec.range_256,
        damage: spec.damage,
        rof: spec.rof,
        verses: &spec.verses,
    }
}

fn secondary_weapon(spec: &WeaponSpec) -> WeaponRef<'_> {
    WeaponRef {
        targets: spec.targets,
        range_256: spec.range_256,
        damage: spec.damage,
        rof: spec.rof,
        verses: &spec.verses,
    }
}

/// Object targeting is distinct from an order to fire at a fixed cell.
fn targets_match(targets: u8, air: bool) -> bool {
    let domain = if air {
        TARGETS_AIR
    } else {
        TARGETS_GROUND | TARGETS_SURFACE_OBJECT
    };
    targets & domain != 0
}

fn weapon_can_hit(weapon: WeaponRef<'_>, air: bool, armor: u8) -> bool {
    if weapon.damage <= 0 || !targets_match(weapon.targets, air) {
        return false;
    }
    let idx = usize::from(armor.min(10));
    weapon.verses[idx] > 0
}

/// Minimum range gate: Chebyshev×256 < `minimum_256` is too close; equal may fire.
fn weapon_above_minimum(minimum_256: u32, dist_cells: i32) -> bool {
    if minimum_256 == 0 {
        return true;
    }
    i64::from(dist_cells).saturating_mul(256) >= i64::from(minimum_256)
}

fn weapon_below_minimum(minimum_256: u32, dist_cells: i32) -> bool {
    minimum_256 > 0 && i64::from(dist_cells).saturating_mul(256) < i64::from(minimum_256)
}

/// Primary if it can hit; otherwise secondary. Ignores range.
#[cfg(test)]
fn select_weapon(spec: &UnitSpec, air: bool, armor: u8) -> Option<WeaponRef<'_>> {
    select_weapon_pref(spec, air, armor, naval::WeaponSlotPref::Any, false).map(|(_, w)| w)
}

/// Slot-aware pick: `0` primary / `1` secondary. Honours land/naval prefs and `promoted`.
fn select_weapon_pref<'a>(
    spec: &'a UnitSpec,
    air: bool,
    armor: u8,
    pref: naval::WeaponSlotPref,
    promoted: bool,
) -> Option<(u8, WeaponRef<'a>)> {
    select_slot(spec, pref, promoted, |weapon| {
        weapon_can_hit(weapon, air, armor)
    })
}

fn select_slot<'a>(
    spec: &'a UnitSpec,
    pref: naval::WeaponSlotPref,
    promoted: bool,
    accepts: impl Fn(WeaponRef<'a>) -> bool,
) -> Option<(u8, WeaponRef<'a>)> {
    match pref {
        naval::WeaponSlotPref::Forbid => None,
        naval::WeaponSlotPref::Any => {
            let primary = primary_weapon(spec);
            if accepts(primary) {
                return Some((0, primary));
            }
            let secondary = spec.secondary.as_ref()?;
            let weapon = secondary_weapon(secondary);
            if accepts(weapon) {
                Some((1, weapon))
            } else {
                None
            }
        }
        naval::WeaponSlotPref::Primary => {
            let primary = primary_weapon(spec);
            if accepts(primary) {
                Some((0, primary))
            } else {
                None
            }
        }
        naval::WeaponSlotPref::Secondary => {
            if let Some(secondary) = spec.secondary.as_ref() {
                let weapon = secondary_weapon(secondary);
                if accepts(weapon) {
                    Some((1, weapon))
                } else {
                    None
                }
            } else if promoted {
                let primary = primary_weapon(spec);
                if accepts(primary) {
                    Some((0, primary))
                } else {
                    None
                }
            } else {
                None
            }
        }
    }
}

/// The visual outcome is recorded separately from HP loss or splash victims.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ShotContact {
    #[default]
    Fired,
    /// Preserve the intended cell for visibility checks when the arc ends elsewhere.
    Redirected {
        intended_x: i32,
        intended_y: i32,
    },
    Impact,
    Water,
    Nullified,
}

impl ShotContact {
    pub fn is_launch(self) -> bool {
        matches!(self, Self::Fired | Self::Redirected { .. })
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ShotEffect {
    /// Firing type and lifetime sound variant. A secondary visual, such as
    /// a reflected beam, has no independent weapon release.
    pub report: Option<(u16, u16)>,
    /// Rank of the infantryman using an occupied firing port on this release.
    pub occupant_elite: Option<bool>,
    /// Local clock handle for this contact animation. Zero means no timer.
    pub animation_id: u64,
    pub elite: bool,
    /// Zero-based passenger weapon selection, sampled on release.
    pub gunner_mode: Option<u8>,
    /// Zero-based weapon pair and rank captured at release, not at draw time.
    pub rotary_pair: Option<(u8, bool)>,
    /// Per-tick lepton displacement before gravity, and gravity per tick.
    pub arc: Option<[i32; 4]>,
    /// Guided launch or physical contact point relative to the centre of cell (0,0).
    pub projectile_position: Option<[i32; 3]>,
    pub laser: Option<LaserTrace>,
    /// Event-time heights above the local surface, in leptons.
    pub source_air_height: u32,
    pub target_air_height: u32,
    /// Match-local profile. Zero leaves the authored fallback sprite in use.
    pub profile: u32,
    /// Fire-time payload after bonuses, before armor and splash falloff.
    pub damage: i32,
    pub contact: ShotContact,
}

/// One shot fired during the latest simulated combat phase (grid cells; ids).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shot {
    pub from: u32,
    pub to: u32,
    pub x: i32,
    pub y: i32,
    pub tx: i32,
    pub ty: i32,
    /// Fire or impact tick for this event.
    pub tick: u32,
    /// Flight duration in ticks at fire time (0 for instant).
    pub flight: u16,
    /// 0 instant, 1 arcing, 2 homing.
    pub style: u8,
    /// Impact / tracer anim base name (NUL-padded SHP stem).
    pub anim: [u8; 16],
    pub effect: ShotEffect,
    /// Weapon-slot `IsRadBeam` RGB at fire time; `None` when the slot is not a rad beam.
    pub beam: Option<[u8; 3]>,
    /// Fired weapon slot at fire time (`0` primary / `1` secondary). Presentation FLH pick.
    pub slot: u8,
    /// Muzzle facing in yaw32 at fire time (`0` north, CCW). Presentation FLH rotate.
    pub yaw32: u16,
    /// Hull bearing at fire time, independent of the turret swivel.
    pub hull_yaw32: u16,
}

/// One C4 fuse expiry from the latest [`Battle::tick`] (typed demolish source).
/// Campaign / trigger consumers read this instead of forged [`Shot`] rows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Demolition {
    /// Building that reached fuse expiry.
    pub target: u32,
    /// First planter unit id (stable; may already be dead).
    pub attacker: u32,
    /// First planter side at plant time.
    pub owner: u8,
}

/// Default hit points by kind: infantry 100, tank 240, base 800.
pub fn default_hp(kind: u8) -> i32 {
    match kind {
        KIND_TANK => 240,
        KIND_BASE => 800,
        _ => 100,
    }
}

/// Explicit player Move / Attack destination for UI / session queries.
/// Internal auto Guard and idle orders are never exposed here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrderTarget {
    /// A friendly interaction, including entry into a neutral or hostile object.
    /// The navigation cell may be outside the target's footprint.
    Approach {
        target: u32,
    },
    Move {
        x: i32,
        y: i32,
    },
    Attack {
        target: u32,
    },
    AttackGround {
        x: i32,
        y: i32,
    },
    /// A repair weapon follows the firing line without granting hostile orders.
    Repair {
        target: u32,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Order {
    Idle,
    /// The vehicle still owns its cell. Team scripts poll the action themselves.
    Unfold {
        side: u8,
        facing: u8,
        scripted: bool,
    },
    /// Repeated deployment visits, independent of the weapon's reload.
    AreaUnload,
    Move {
        x: i32,
        y: i32,
    },
    /// A live scenery target expires on destruction. Empty ground keeps firing.
    AttackGround {
        x: i32,
        y: i32,
        scenery: bool,
    },
    /// Manual or scripted attack: may chase out of current weapon range.
    Attack {
        target: u32,
    },
    /// A restorative weapon follows a friendly contact. It cannot turn into a
    /// hostile attack when the gunner leaves or the target changes sides.
    Repair {
        target: u32,
    },
    /// Auto hold-fire / local counter only ([`Battle::base_defense`], local retaliate).
    /// Never chases; clears when the target leaves weapon range.
    Guard {
        target: u32,
    },
}

/// Land movement (default).
pub const MOBILITY_LAND: u8 = 0;
/// Naval / water-only movement.
pub const MOBILITY_WATER: u8 = 1;
/// Flight: ignores blocked/water; still rejects void / out-of-map cells.
pub const MOBILITY_FLY: u8 = 2;
/// Amphibious: land (non-blocked) or navigable water.
pub const MOBILITY_AMPHIBIOUS: u8 = 3;

/// Permission to leave the playable mask is independent of who issued the order.
/// Ships on their way to a script waypoint keep to the waters inside the mask.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MoveSource {
    Script,
    DropRally,
    Player,
    Automatic,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OrderReset {
    Replace,
    Stop,
    TeamWait,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ExplicitFire {
    /// A team already accepted a particular repair target.
    ScriptRepair,
    /// A player chose a hostile target. This grants no targeting exception.
    Player,
    /// A forced attack is valid only against the original tactical side.
    Forced(u8),
    /// Ordinary orders from an additional controller use live house relations.
    Shared,
    /// Return fire at an attacker that no automatic search may pick, such as
    /// a map unit in a skirmish.
    Answer,
    /// A team's script named this building. Its owner need not be a combatant.
    Objective,
}

impl ExplicitFire {
    fn stamp(self) -> u32 {
        match self {
            Self::Player => 1,
            Self::Shared => 2,
            Self::Answer => 3,
            Self::Objective => 4,
            Self::ScriptRepair => 5,
            Self::Forced(side) => 6 + u32::from(side),
        }
    }
}

#[derive(Clone, Debug)]
struct Agent {
    /// Stable across id-sorted roster shifts. Reassigned on entry or replacement.
    activation: u64,
    /// Step on which the unit last entered the map, also out of a transport.
    placed: u32,
    /// Map house and the control side at the time of the permanent assignment.
    /// This moves with the unit, including while it is in transport cargo.
    house: Option<(u32, u8)>,
    /// This map owner is allied with every seat of a skirmish.
    common_ally: bool,
    /// Map ownership alone does not commission a facility requiring an engineer.
    commissioned: bool,
    grid_visit_hp: i32,
    computer_repair_disabled: bool,
    computer_repairing: bool,
    scan: targeting::PassiveScan,
    area_slot: Option<u8>,
    area_pending: bool,
    area_profile: Option<Box<stance::AreaProfile>>,
    report_variant: u16,
    catalog_index: Option<u16>,
    gunner: Option<transport::GunnerBind>,
    rider: transport::RiderBind,
    ground_guard: Option<targeting::GroundGuard>,
    building_guard: Option<bindings::BuildingGuard>,
    /// Shared by stationary infantry and grounded jumpjet infantry on Guard.
    sentry_idle: Option<idle::Clock>,
    order: Order,
    cooldown: u16,
    move_cooldown: u16,
    /// No further stride admission after a walk reservation or a fresh area search.
    walk_visited: bool,
    /// Exclusive simulation deadline. Movement resets must not shorten a warp.
    warp_until: u32,
    /// A field has reserved this unit but has not yet placed it.
    chrono_source: bool,
    /// A grip holds the hull. A sonic ejection disables the attacker instead.
    gripped: bool,
    disabled_until: u32,
    /// A parasite resumes its interrupted firing sequence on re-entry.
    reentered: Option<core::num::NonZeroU32>,
    retaliate: bool,
    /// An explicit firing order may name a friendly object. Ownership changes
    /// invalidate that permission. It is never used for autonomous acquisition.
    explicit_fire: Option<ExplicitFire>,
    /// Optional real weapon / armor profile. `None` keeps kind defaults.
    spec: Option<UnitSpec>,
    /// Primary / secondary ballistics. Reset when [`Battle::configure`] rebinds weapons.
    ballistics: [Ballistics; 2],
    /// Movement surface mode: land / water / fly / amphibious.
    mobility: u8,
    speed_class: Option<crate::map::terrain::SpeedClass>,
    /// Armed worker / harvester: skips skirmish map-wide auto-attack.
    worker: bool,
    /// The depot whose door this worker may pass.
    depot: Option<u32>,
    /// Step of the latest cheer. The length of the sequence belongs to the artwork.
    cheered: Option<u32>,
    /// This vehicle changed its ground reservation in the current movement pass.
    ground_handoff: bool,
    /// What an automatic target search reads from the type of this object.
    search: SearchTraits,
    sighting: targeting::Sighting,
    estimate: crate::combat::health::EstimatedHealth,
    air_membership: air_traffic::Membership,
    /// Attack-move / guard / scatter route state (see [`maneuvers`]).
    pub(super) maneuver: maneuvers::Maneuver,
    /// The latest move that the player ordered, and what closes its way.
    way: ground_path::Way,
    /// Mind-control / engineer flags (see [`control`] / [`engineers`]).
    pub(super) special: Special,
    /// Active engineer capture target id, if any.
    pub(super) engineer_target: Option<u32>,
    /// Only a reserved absorber may admit a final stride through its foundation.
    facility_ingress: Option<u32>,
    /// Next walking Capture or Enter visit. Zero outside an active approach.
    ingress_visit: u32,
    /// C4 fuse length in ticks (`None` = not a C4 infantry).
    pub(super) c4_delay: Option<u32>,
    close_range: bool,
    /// Building accepts C4 charges.
    pub(super) can_c4: bool,
    /// Absolute tick when a planted charge detonates (`None` = uncharged).
    /// `Some(0)` still counts as armed (unlike Timer `activeTicks > 0` only).
    pub(super) charge_until: Option<u32>,
    pub(super) charge_flash_until: u32,
    /// First successful planter id while `charge_until` is set.
    pub(super) charge_attacker: Option<u32>,
    /// First successful planter side while `charge_until` is set.
    pub(super) charge_owner: Option<u8>,
    /// Garrison / occupy profile (`None` = ordinary unit).
    pub(super) quarters: Option<Box<Quarters>>,
    /// Active garrison approach target building id, if any.
    pub(super) garrison_target: Option<u32>,
    /// Brace / deploy stash for DeployFire infantry (`None` = ordinary unit).
    stance: Option<Box<stance::Stance>>,
    /// Multi-stage spin-up weapons (`None` = ordinary unit). Cleared on [`Battle::configure`].
    spin: Option<Box<gattling::Spin>>,
    /// In-progress multi-shot burst. Cleared on configure / stance swap.
    burst: projectiles::BurstState,
    /// Transport lift: `[capacity, size_limit, size]`. Default `[0, 1, 1]`.
    pub(super) lift: [u8; 3],
    /// An authored Harvest mission may lack an economy driver.
    waiting_harvest: bool,
    /// Campaign sleep: skips autonomous fire / retaliation until woken or ordered.
    pub(super) sleeping: bool,
    /// Campaign hunt: map-wide seek driven by [`Battle::tick_hunters`].
    pub(super) hunting: bool,
    /// First ground search waits for the team to receive the passenger.
    landing_search: bool,
    /// What the unit still does for a building that called for help.
    relief: relief::Relief,
    /// A vehicle retains a firing position separately from the ordered object.
    /// Shared by area sentries, ground Hunt, directed fire and mobile repair.
    firing_goal: Option<(u16, u16)>,
    /// Land / naval targeting profile ([`NavalProfile`]).
    naval: NavalProfile,
    /// Wing launcher mask: bit0 = primary, bit1 = secondary. Zero = ordinary guns.
    wing_slots: u8,
    wing_command: sorties::WingCommand,
    /// Carrier id while this unit is an active sortie craft; `0` = not a sortie unit.
    sortie_home: u32,
    /// Scaled move cadence (`scale == 0` → legacy periods). See [`motion`].
    pub(super) motion: motion::Motion,
    /// Auto-acquire radius in 1/256 cells. `0` keeps full weapon-range auto detect.
    guard_range_256: i32,
    air_range_bonus_256: i32,
    /// When true, refuse passive auto-acquire of new targets.
    no_passive: bool,
    /// Type rule, independent of contact timers and navigation.
    opportunity_fire: bool,
    distribution: Option<Box<targeting::FireCycle>>,
    /// Independent turret aim (`None` = no facing gate). See [`turret`].
    turret: Option<turret::Turret>,
    /// Hull facing / scripted body turn (`None` = no body-turn binding). See [`turret`].
    body: Option<turret::BodyTurn>,
    /// Construction timing and initial animation state of a structure.
    buildup: Option<buildup::Window>,
    /// The mask exception applies only while the current move is active.
    path_outside: bool,
    /// Relevant only when the current move has a mask exception.
    outside_source: MoveSource,
    /// A reinforcement must enter the playfield before it can depart.
    entered_playfield: bool,
    /// Eligible for a search after entering the current map area. A team
    /// tracking a departure has a separate lifetime from this contact.
    search_entered: bool,
    /// Producer id while this unit is mid war-factory delivery (`None` = normal).
    factory_producer: Option<u32>,
}

impl Agent {
    // The chassis keeps this offset when the mounted weapon changes. Apply it
    // to a selected slot only, never to the weapon data or its minimum range.
    fn target_range(&self, base: i32, air: bool) -> i32 {
        if air && base > 0 && base != i32::MAX {
            base.saturating_add(self.air_range_bonus_256)
        } else {
            base
        }
    }
}

/// Default idle agent (worker unset). Submodules should reuse this constructor.
fn idle_agent() -> Agent {
    Agent {
        activation: 0,
        placed: 0,
        house: None,
        common_ally: false,
        commissioned: false,
        grid_visit_hp: 0,
        computer_repair_disabled: false,
        computer_repairing: false,
        scan: targeting::PassiveScan::new(0),
        report_variant: 0,
        catalog_index: None,
        gunner: None,
        rider: transport::RiderBind::default(),
        ground_guard: None,
        building_guard: None,
        area_slot: None,
        area_pending: false,
        area_profile: None,
        sentry_idle: None,
        order: Order::Idle,
        cooldown: 0,
        move_cooldown: 0,
        walk_visited: false,
        warp_until: 0,
        chrono_source: false,
        gripped: false,
        disabled_until: 0,
        reentered: None,
        retaliate: false,
        explicit_fire: None,
        spec: None,
        ballistics: [Ballistics::default(); 2],
        mobility: MOBILITY_LAND,
        speed_class: None,
        worker: false,
        depot: None,
        cheered: None,
        ground_handoff: false,
        search: SearchTraits::default(),
        sighting: Default::default(),
        estimate: crate::combat::health::EstimatedHealth::default(),
        air_membership: Default::default(),
        maneuver: maneuvers::Maneuver::None,
        way: ground_path::Way::default(),
        special: Special::default(),
        engineer_target: None,
        facility_ingress: None,
        ingress_visit: 0,
        c4_delay: None,
        close_range: false,
        can_c4: false,
        charge_until: None,
        charge_flash_until: 0,
        charge_attacker: None,
        charge_owner: None,
        quarters: None,
        garrison_target: None,
        stance: None,
        spin: None,
        burst: projectiles::BurstState::default(),
        lift: [0, 1, 1],
        waiting_harvest: false,
        sleeping: false,
        relief: relief::Relief::None,
        hunting: false,
        landing_search: false,
        firing_goal: None,
        naval: NavalProfile::default(),
        wing_slots: 0,
        wing_command: sorties::WingCommand::Ready,
        sortie_home: 0,
        motion: motion::Motion::default(),
        guard_range_256: 0,
        air_range_bonus_256: 0,
        no_passive: false,
        opportunity_fire: false,
        distribution: None,
        turret: None,
        body: None,
        buildup: None,
        path_outside: false,
        outside_source: MoveSource::Automatic,
        entered_playfield: false,
        search_entered: false,
        factory_producer: None,
    }
}

/// Kind combat / movement profile.
#[derive(Clone, Copy)]
struct KindStats {
    range: i32,
    damage: i32,
    cooldown: u16,
    move_period: u16,
    mobile: bool,
}

const fn kind_stats(kind: u8) -> KindStats {
    match kind {
        KIND_TANK => KindStats {
            range: 4,
            damage: 28,
            cooldown: 10,
            move_period: 3,
            mobile: true,
        },
        KIND_BASE => KindStats {
            range: 5,
            damage: 20,
            cooldown: 12,
            move_period: 0,
            mobile: false,
        },
        _ => KindStats {
            range: 3,
            damage: 12,
            cooldown: 8,
            move_period: 5,
            mobile: true,
        },
    }
}

/// Campaign object-lifecycle observations for trigger / script consumers.
/// Recorded only while [`Battle::set_campaign`] is enabled; observer clears explicitly.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CampaignEvent {
    /// A vehicle successfully unfolded into a building for this house.
    Unfolded { id: u32, house: Option<u32> },
    /// Successful air-to-surface arrival. The horizontal cell need not change.
    Touchdown { id: u32, x: i32, y: i32 },
    /// Unit entered a building / object (`target` = building, `actor` = entrant).
    Enter { target: u32, actor: u32 },
    /// Successful control attack. Capture the firer's house at discharge,
    /// before later changes of ownership or a passenger's carrier loss.
    Controlled {
        target: u32,
        controller: u32,
        controller_house: Option<u32>,
    },
    /// Unit consumed (engineer capture, etc.) — not ordinary combat death.
    Consumed { id: u32 },
    /// The object has another house. The end of mind control counts as well.
    OwnerChanged { id: u32 },
    /// Building sell completed.
    Sold { id: u32 },
    /// Silent script removal (not combat destroy).
    Deleted { id: u32 },
    /// Real destroy pulse. Non-zero `attacker` is a sourced combat kill (event 7);
    /// `attacker == 0` is source-free removal (events 29 / 48 only — never invent a firer).
    Destroyed { id: u32, attacker: u32 },
}

impl CampaignEvent {
    /// The object whose trigger tag receives the event. A landing belongs to
    /// the tag of the cell.
    pub fn subject(self) -> Option<u32> {
        match self {
            Self::Touchdown { .. } | Self::Unfolded { .. } => None,
            Self::Enter { target, .. } | Self::Controlled { target, .. } => Some(target),
            Self::Consumed { id }
            | Self::OwnerChanged { id }
            | Self::Sold { id }
            | Self::Deleted { id }
            | Self::Destroyed { id, .. } => Some(id),
        }
    }
}

/// Row-major grid battle. Heat-path buffers are reused across ticks.
pub struct Battle {
    width: i32,
    height: i32,
    blocked: Vec<bool>,
    /// Navigable water cells. Used only after [`Battle::set_surfaces`].
    water: Vec<bool>,
    /// Out-of-map / invalid cells. Used only after [`Battle::set_surfaces`].
    voids: Vec<bool>,
    /// Whether optional water/void bitmaps are active (absent → legacy blocked-only).
    surfaces: bool,
    units: Vec<Unit>,
    side_rows: side_rows::SideRows,
    agents: Vec<Agent>,
    chrono: ChronoRules,
    scripted_warps: Vec<effects::ScriptedWarp>,
    tick: u32,
    winner: Option<u8>,
    /// Units that a script team leads, in id order.
    script_members: Vec<u32>,
    /// Campaign / story mission: no auto-win, side-2 allies, periodic enemy push.
    campaign: bool,
    /// Campaign lifecycle events for the current observe window. Empty when not campaign.
    campaign_events: Vec<CampaignEvent>,
    /// Match-hosted skirmish end: `refresh_winner` stays off; only [`Battle::finish_skirmish`].
    skirmish_end_managed: bool,
    // Frozen simulation inputs. Never read local preferences during a match.
    miner_lane_assist: bool,
    ai_exit_assist: bool,
    score_events: Vec<ScoreEvent>,
    mission_kills: u32,
    /// Skirmish hold/defend AI (local fire + delayed map chase). Off by default.
    base_ai: bool,
    drive_stop_radius: u32,
    /// YR-style garrison admission (buildup ready + center playable). Default off.
    strict_garrison: bool,
    production: Option<production::Production>,
    /// Command and sidebar context only. Units, alliances and clocks retain canonical IDs.
    human_side: u8,
    resolving_human_orders: bool,
    human_banks: Vec<(u8, production::Production)>,
    /// Reserved kind-2 footprints by unit id (sorted). Anchor is the unit cell.
    structures: Vec<StructureFootprint>,
    gates: BTreeMap<u32, gates::Gate>,
    construction: buildable::Construction,
    // Ground occupancy: one-based roster index. Zero means empty.
    // A large map can contain more than 65535 independently occupied cells.
    // Land / water / amphibious / buildings share this layer.
    occ: Vec<u32>,
    /// Air occupancy for `MOBILITY_FLY` only: sparse cell → index+1. Empty cells absent.
    air_occ: BTreeMap<usize, u32>,
    /// Only cells with simultaneous overflights need extra marks.
    air_transit: BTreeMap<usize, Vec<u32>>,
    deck_traffic: BTreeMap<usize, bridge_path::DeckCell>,
    hover_fleet: hover::HoverFleet,
    body_clocks: Vec<body_frames::BodyClock>,
    jumpjet_profiles: Vec<JumpjetProfile>,
    scenario_rng: crate::time::scenario::ScenarioRng,
    guard_aa_ticks: Option<u32>,
    missile_safety_altitude: i32,
    rotor_hunt_ticks: Option<u32>,
    ground_hunt: Option<alert::GroundHunt>,
    approach_reset: u32,
    infantry_attack_ticks: Option<u32>,
    sabotage_ticks: u32,
    capture_ticks: u32,
    enter_ticks: u32,
    unload_ticks: u32,
    ground_move_ticks: Option<u32>,
    /// Ids with a building mission or passive search due after mobile actions.
    building_visits: Vec<u32>,
    targeting_delay: u16,
    infantry_guard_ticks: Option<u32>,
    area_guard_ticks: u32,
    guard_mode_stray_256: u32,
    stationary_guard_percent: u8,
    running_cover: bool,
    sticky_ticks: u32,
    area_search_ticks: u16,
    auto_deploy_delay: [u32; diplomacy::SKIRMISH_SIDE_SLOTS],
    /// Sorted (target, observer) ids, populated on a phase's first casualty.
    target_watch: Vec<(u32, u32)>,
    target_watch_ready: bool,
    airfield: airfield::AirTraffic,
    /// Ground marks overwritten during occupancy paint (same-cell stacks). Sparse;
    /// consumed when the covering unit lifts to air so the prior mark can return.
    occ_covered: BTreeMap<usize, u32>,
    /// Sorted one-based holes for a single compaction of stacked occupants.
    removed_marks: Vec<u32>,
    /// Ground arrivals sharing a cell, ordered by roster mark. The last
    /// two marks are also visible to ordinary occupancy and cover queries.
    vehicle_columns: BTreeMap<usize, Vec<u32>>,
    column_drives: BTreeMap<u32, vehicle_column::EntryDrive>,
    path_delay: u32,
    blockage_path_delay: u32,
    column_probe: Option<vehicle_column::Probe>,
    column_visits: Vec<(u32, u32)>,
    /// When set, path/reinforce helpers rebuild occupancy before reading it.
    occ_dirty: bool,
    /// Infantry sub-cell slots for spatial queries (crates / gas / rad / detect).
    /// Kept in sync on birth / move / board / unload / death; never overwrites stayers.
    occ_subs: TileMap,
    /// Evacuees at a surrounded threshold, waiting for an ordinary infantry spot.
    /// Only crowded ground cells have an entry. Values are stable unit ids.
    door_crowds: BTreeMap<usize, Vec<u32>>,
    // BFS scratch
    bfs_seen: Vec<u32>,
    bfs_parent: Vec<i32>,
    bfs_queue: VecDeque<i32>,
    bfs_stamp: u32,
    // per-order scratch
    order_ids: Vec<u32>,
    dests: Vec<(i32, i32)>,
    formation: Vec<formation::Member>,
    shot_buf: Vec<Shot>,
    // Presentation data only. Never consumed by targeting or random streams.
    combat_visuals: Vec<CombatVisual>,
    wrecks: Vec<jumpjet::Wreck>,
    infantry_ends: infantry_end::InfantryEnds,
    sinking: Vec<SinkingHull>,
    death_payloads: BTreeMap<(u16, u8), [Option<CrashPayload>; 2]>,
    deployment_cues: Vec<DeploymentCue>,
    settled_deployments: usize,
    converted: Vec<u32>,
    facility_cues: Vec<FacilityCue>,
    settled_facilities: usize,
    flash_start: Option<u32>,
    loss_profiles: BTreeMap<u16, crate::combat::debris::Profile>,
    losses: BTreeMap<u32, crate::combat::debris::Loss>,
    site_death: u8,
    /// Wing launch requests from the latest combat apply phase (see [`sorties`]).
    launches: Vec<AirLaunch>,
    /// Accepted flight orders outlive changes to the host's navigation.
    wing_missions: BTreeMap<u32, sorties::WingMission>,
    /// In-flight rounds and impact/hit scratch (see [`projectiles::Projectiles`]).
    projectiles: projectiles::Projectiles,
    /// Optional spatial index for weapon-range auto-targeting (absent on empty / huge maps).
    targeting: Option<TargetingState>,
    defense_blocks: Vec<targeting::DefenseBlock>,
    /// Limbo cargo and pending board reservations (see [`transport::Transport`]).
    transport: transport::Transport,
    /// Mind-control links and overload state (see [`control::Control`]).
    control: control::Control,
    /// Reusable reverse-BFS distance field for long-range steps on large maps.
    flow: flow::Field,
    /// Skirmish seat / team tables (see [`diplomacy::Diplomacy`]).
    diplomacy: diplomacy::Diplomacy,
    /// The last change to the buildings of each house, until its owner takes it.
    base_refreshes: Vec<(u8, BaseRefresh)>,
    /// Scratch for rules-ground 8-neighbor steps (see [`ground_path`]).
    ground_path: ground_path::Scratch,
    /// Per-cell ground height (tile.z), row-major. Empty = height checks off.
    ground_levels: Vec<u8>,
    elevation: ElevationModel,
    /// Row-major playable mask (`true` = playable). Empty = unrestricted legacy.
    playable: Vec<bool>,
    /// When set, [`Battle::terrain_passable`] also requires a playable cell.
    /// Scratch for path / formation only — never left on across reinforce / reserve.
    path_playable_gate: bool,
    /// Living kind-2 ids whose eastern footprint column is a walkable bib apron.
    factory_aprons: Vec<u32>,
    /// Walkable foundation cells retain their building ID independently of
    /// ground traffic and roster compaction.
    apron_cells: BTreeMap<usize, u32>,
    /// Sparse in-progress factory vehicle exits (sorted by producer id).
    factory_exits: Vec<factory_exit::FactoryExit>,
    /// Trainees that still hold their producer, in order of birth.
    recruits: barracks::Recruits,
    help: relief::HelpLog,
    /// Sparse active C4 building ids (sorted). Empty → O(1) [`Battle::tick_charges`].
    charges: Vec<u32>,
    /// Fuse-expiry demolitions from the latest tick (compact reuse buffer).
    demolitions: Vec<Demolition>,
    /// Unit ability rows / globals (see [`abilities`]).
    abilities: abilities::Abilities,
    /// Shared sensors, gap, radar, psychic (see [`detection`]).
    detection: detection::Detection,
    /// Building enter / hospital jobs (see [`entry`]).
    entries: entry::Entries,
    /// Map field: radiation, crates, bridges, overlays (see [`field`]).
    field: field::Field,
    damage_fires: damage_fire::DamageFires,
    damage_smoke: smoke::DamageSmoke,
    /// Queued player / script orders (see [`orders`]).
    order_bank: orders::OrderBank,
    /// Typed pulse subscription log (see [`events`]).
    events: events::EventHub,
}

impl Battle {
    /// `blocked` is row-major, index `y * width + x`. Units keep caller HP.
    pub fn new(width: i32, height: i32, units: Vec<Unit>, blocked: Vec<bool>) -> Self {
        Self::new_with_infantry_seed(width, height, units, blocked, None)
    }

    /// Optional skirmish placement seed. The opening draws are local to this
    /// initialization and cannot advance the match's combat or AI streams.
    pub fn new_with_infantry_seed(
        width: i32,
        height: i32,
        units: Vec<Unit>,
        blocked: Vec<bool>,
        seed: Option<u32>,
    ) -> Self {
        Self::new_with_infantry_plan(width, height, units, blocked, seed, &[])
    }

    /// Reserve the validated skirmish spots before drawing for any remaining
    /// soldiers. Map-authored positions bind separately after terrain setup.
    pub fn new_with_infantry_plan(
        width: i32,
        height: i32,
        units: Vec<Unit>,
        blocked: Vec<bool>,
        seed: Option<u32>,
        placements: &[(u32, u8)],
    ) -> Self {
        let cells = if width > 0 && height > 0 {
            (width as usize).saturating_mul(height as usize)
        } else {
            0
        };
        let mut blocked = blocked;
        blocked.resize(cells, false);
        let mut units = units;
        units.sort_by_key(|u| u.id);
        let agents = units.iter().map(|_| idle_agent()).collect();
        let mut battle = Self {
            width: width.max(0),
            height: height.max(0),
            blocked,
            water: vec![false; cells],
            voids: vec![false; cells],
            surfaces: false,
            units,
            side_rows: Default::default(),
            agents,
            chrono: ChronoRules::default(),
            scripted_warps: Vec::new(),
            tick: 0,
            winner: None,
            campaign: false,
            script_members: Vec::new(),
            campaign_events: Vec::new(),
            skirmish_end_managed: false,
            miner_lane_assist: false,
            ai_exit_assist: false,
            score_events: Vec::new(),
            mission_kills: 0,
            base_ai: false,
            drive_stop_radius: 576,
            strict_garrison: false,
            production: None,
            human_side: SIDE_PLAYER,
            resolving_human_orders: false,
            human_banks: Vec::new(),
            structures: Vec::new(),
            gates: BTreeMap::new(),
            construction: Default::default(),
            occ: vec![0; cells],
            air_occ: BTreeMap::new(),
            air_transit: BTreeMap::new(),
            deck_traffic: BTreeMap::new(),
            hover_fleet: Default::default(),
            body_clocks: Vec::new(),
            jumpjet_profiles: Vec::new(),
            scenario_rng: crate::time::scenario::ScenarioRng::new(0),
            guard_aa_ticks: None,
            missile_safety_altitude: Self::DEFAULT_MISSILE_SAFETY_ALTITUDE,
            rotor_hunt_ticks: None,
            ground_hunt: None,
            approach_reset: 1,
            infantry_attack_ticks: None,
            sabotage_ticks: 14,
            capture_ticks: 14,
            enter_ticks: 14,
            unload_ticks: 14,
            ground_move_ticks: None,
            building_visits: Vec::new(),
            targeting_delay: 0,
            infantry_guard_ticks: None,
            area_guard_ticks: 0,
            guard_mode_stray_256: 2 * 256,
            stationary_guard_percent: 110,
            running_cover: false,
            sticky_ticks: 0,
            area_search_ticks: 0,
            auto_deploy_delay: [u32::MAX; diplomacy::SKIRMISH_SIDE_SLOTS],
            target_watch: Vec::new(),
            target_watch_ready: false,
            airfield: airfield::AirTraffic::default(),
            occ_covered: BTreeMap::new(),
            removed_marks: Vec::new(),
            vehicle_columns: BTreeMap::new(),
            column_drives: BTreeMap::new(),
            path_delay: 14,
            blockage_path_delay: 60,
            column_probe: None,
            column_visits: Vec::new(),
            occ_dirty: false,
            occ_subs: TileMap::default(),
            door_crowds: BTreeMap::new(),
            bfs_seen: vec![0; cells],
            bfs_parent: vec![-1; cells],
            bfs_queue: VecDeque::new(),
            bfs_stamp: 1,
            order_ids: Vec::new(),
            dests: Vec::new(),
            formation: Vec::new(),
            shot_buf: Vec::new(),
            combat_visuals: Vec::new(),
            wrecks: Vec::new(),
            infantry_ends: Default::default(),
            sinking: Vec::new(),
            death_payloads: BTreeMap::new(),
            deployment_cues: Vec::new(),
            settled_deployments: 0,
            converted: Vec::new(),
            facility_cues: Vec::new(),
            settled_facilities: 0,
            flash_start: None,
            loss_profiles: BTreeMap::new(),
            losses: BTreeMap::new(),
            site_death: 0,
            launches: Vec::new(),
            wing_missions: BTreeMap::new(),
            projectiles: projectiles::Projectiles::default(),
            defense_blocks: Vec::new(),
            targeting: TargetingState::try_new(width.max(0), height.max(0)),
            transport: transport::Transport::default(),
            control: control::Control::default(),
            flow: flow::Field::default(),
            diplomacy: diplomacy::Diplomacy::default(),
            base_refreshes: Vec::new(),
            ground_path: ground_path::Scratch::default(),
            ground_levels: Vec::new(),
            elevation: ElevationModel::default(),
            playable: Vec::new(),
            path_playable_gate: false,
            factory_aprons: Vec::new(),
            apron_cells: BTreeMap::new(),
            factory_exits: Vec::new(),
            recruits: Vec::new(),
            help: relief::HelpLog::default(),
            charges: Vec::new(),
            demolitions: Vec::new(),
            abilities: abilities::Abilities::default(),
            detection: detection::Detection::default(),
            entries: entry::Entries::default(),
            field: field::Field::default(),
            damage_fires: damage_fire::DamageFires::default(),
            damage_smoke: smoke::DamageSmoke::default(),
            order_bank: orders::OrderBank::default(),
            events: events::new_hub(),
        };
        battle.sync_binding_rows();
        if let Some(last) = battle.units.last() {
            battle.reserve_flight_ids_through(last.id);
        }
        // Opening roster: default loco / ability rows (id 0 is never a living unit).
        let opening: Vec<(u32, u8, u8)> = battle
            .units
            .iter()
            .filter(|u| u.id != 0 && u.hp > 0)
            .map(|u| (u.id, u.side, u.kind))
            .collect();
        for (id, side, kind) in opening {
            let _ = battle.assemble_spawned(id, side, kind);
        }
        battle.rebuild_occupancy();
        battle.assign_infantry_spots(seed, placements);
        battle.refresh_winner();
        battle
    }

    /// After projectile / combat HP drops: decloak and reveal disguise for each wound.
    /// Victim id `0` is skipped (not a living unit). Repeat notifies are idempotent
    /// so the tick may call this once after delayed detonations and again after
    /// instant fire without double-settling cloak / disguise state.
    pub(super) fn abilities_on_combat_wounds(&mut self) {
        self.reveal_wounds_since(0);
    }

    fn reveal_wounds_since(&mut self, start: usize) {
        let n = self.combat_wounds().len();
        for i in start..n {
            let (vid, _, _, _, _, damage) = self.combat_wounds()[i];
            if vid != 0
                && let Some(ui) = self.index_of(vid)
            {
                self.abilities_on_wound(ui, damage);
            }
        }
    }

    /// Bind per-cell ground height (tile.z), row-major `y * width + x`.
    /// Length must equal the battle cell count; otherwise leaves state unchanged.
    pub fn set_ground_levels(&mut self, levels: Vec<u8>) -> bool {
        if levels.len() != self.cell_count() {
            return false;
        }
        if self.ground_levels != levels {
            self.ground_levels = levels;
            self.invalidate_path_caches();
        }
        true
    }

    /// Bind optional water / void bitmaps (row-major, same layout as blocked).
    /// Enables surface-aware passability; without this call, rules stay blocked-only.
    pub fn set_surfaces(&mut self, water: Vec<bool>, voids: Vec<bool>) {
        let cells = self.cell_count();
        self.water = water;
        self.water.resize(cells, false);
        self.voids = voids;
        self.voids.resize(cells, false);
        self.surfaces = true;
        self.invalidate_path_caches();
    }

    /// Set movement mode for a living unit. `mode`: 0 land, 1 water, 2 fly, 3 amphibious.
    /// `KIND_BASE` cannot fly. Cross-layer switches (ground ↔ air) refuse when the
    /// destination is reserved, except for aircraft in transit. Same-layer swaps are allowed.
    pub fn set_mobility(&mut self, id: u32, mode: u8) -> bool {
        if mode > MOBILITY_AMPHIBIOUS {
            return false;
        }
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 || self.agents[i].motion.bridge_fall != 0 {
            return false;
        }
        if self.units[i].kind == KIND_BASE && mode == MOBILITY_FLY {
            return false;
        }
        let old = self.agents[i].mobility;
        if old == mode {
            return true;
        }
        let old_air = old == MOBILITY_FLY;
        let new_air = mode == MOBILITY_FLY;
        if old_air != new_air {
            self.ensure_occupancy();
            let x = self.units[i].x;
            let y = self.units[i].y;
            if !self.terrain_passable(x, y, mode) {
                return false;
            }
            let Some(c) = self.cell_index(x, y) else {
                return false;
            };
            let mark = (i as u32).saturating_add(1);
            let dest = self.layer_mark(c, mode);
            // A lift enters an air column in transit. A docking or landing
            // request still requires exclusive space on its destination layer.
            if dest != 0
                && dest != mark
                && !(new_air && (self.agents[i].motion.jet != 0 || self.carried_by_magnet(id)))
            {
                return false;
            }
            self.invalidate_targeting_index();
            if new_air {
                if self.units[i].kind == KIND_INFANTRY {
                    self.infantry_release_at(id, x, y);
                }
                self.occ_vacate_ground(c, old, mark);
                self.write_bridge_flag(i, false);
                self.set_layer_mark(c, mode, mark);
            } else {
                // Land: vacate air, claim ground (dest conflict already rejected).
                self.occ_vacate_ground(c, old, mark);
                self.set_layer_mark(c, mode, mark);
                self.agents[i].motion.air_height = 0;
                self.agents[i].air_membership = Default::default();
            }
        }
        if old == MOBILITY_WATER && self.agents[i].motion.sail.needs_update() {
            self.agents[i].motion.sail = Default::default();
            self.agents[i].motion.stride = 0;
            self.agents[i].move_cooldown = 0;
        }
        self.agents[i].mobility = mode;
        true
    }

    /// Enable or disable campaign rules. Enabling clears an auto-win from a
    /// player-less setup and disables further automatic winner detection.
    /// Mode switches clear the campaign event buffer (capacity reused).
    pub fn set_campaign(&mut self, enabled: bool) {
        self.campaign = enabled;
        if enabled {
            self.miner_lane_assist = false;
            self.ai_exit_assist = false;
        }
        self.campaign_events.clear();
        if enabled {
            self.winner = None;
        } else {
            self.refresh_winner();
        }
    }

    pub fn is_campaign(&self) -> bool {
        self.campaign
    }

    /// Readable campaign lifecycle events for the current observe window.
    /// Non-campaign battles keep this empty (no growth).
    pub fn campaign_events(&self) -> &[CampaignEvent] {
        &self.campaign_events
    }

    /// Drop observed campaign events while retaining buffer capacity.
    /// Does not run every tick — the consumer calls this after observing.
    pub fn clear_campaign_events(&mut self) {
        self.campaign_events.clear();
    }

    /// Send each lifecycle change to its mode's observer. Skirmish records
    /// only true destruction, never sales, consumption or ownership changes.
    pub fn record_campaign_event(&mut self, event: CampaignEvent) {
        if let CampaignEvent::Destroyed { id, attacker } = event {
            self.note_depot_loss(id, attacker);
        }
        let killer = |b: &Self, attacker| {
            b.index_of(attacker)
                .filter(|_| attacker != 0)
                .map(|i| b.units[i].side)
        };
        if self.campaign {
            if let CampaignEvent::Destroyed { id, attacker } = event {
                self.count_mission_kill(id, killer(self, attacker));
            }
            self.campaign_events.push(event);
        } else if self.skirmish_end_managed
            && let CampaignEvent::Destroyed { id, attacker } = event
        {
            self.score_loss(id, killer(self, attacker));
        }
    }

    /// Enable skirmish base defense / delayed map aggression. Default `false`.
    /// Only non-campaign battles honor this flag.
    pub fn set_base_ai(&mut self, active: bool) {
        self.base_ai = active;
    }

    /// Enable YR-style garrison admission gates. Default `false` (RA2 path).
    /// Intended to be set from the resolved profile before play begins.
    pub fn set_strict_garrison(&mut self, enabled: bool) {
        self.strict_garrison = enabled;
    }

    /// End an active campaign with an explicit winner (`0` player, `1` enemy).
    /// No-op when not in campaign mode or a winner is already set.
    pub fn end_campaign(&mut self, winner: u8) {
        if !self.campaign || self.winner.is_some() {
            return;
        }
        self.winner = Some(winner);
    }

    /// Apply a host-selected routing policy during skirmish setup only.
    pub fn set_miner_lane_assist(&mut self, enabled: bool) {
        if !self.campaign && self.tick == 0 {
            self.miner_lane_assist = enabled;
        }
    }

    pub fn miner_lane_assist(&self) -> bool {
        self.miner_lane_assist
    }

    /// Apply a host-selected building placement policy before the first tick.
    pub fn set_ai_exit_assist(&mut self, enabled: bool) {
        if !self.campaign && self.tick == 0 {
            self.ai_exit_assist = enabled;
        }
    }

    pub fn ai_exit_assist(&self) -> bool {
        self.ai_exit_assist
    }

    /// Hand skirmish win/loss to match settlement. Requires seats configured at tick 0.
    /// Clears any auto pre-judgment and disables per-tick [`Battle::refresh_winner`].
    pub fn manage_skirmish_end(&mut self) {
        if self.campaign || !self.skirmish_configured() || self.tick != 0 {
            return;
        }
        self.winner = None;
        self.skirmish_end_managed = true;
    }

    /// Settle a managed skirmish once (`0` player, `1` enemy). Ignores other values
    /// and refuses overwrite when a winner is already set.
    pub fn finish_skirmish(&mut self, result: u8) {
        if !self.skirmish_end_managed || self.campaign || self.winner.is_some() {
            return;
        }
        if result != SIDE_PLAYER && result != SIDE_ENEMY {
            return;
        }
        self.winner = Some(result);
    }

    /// Bind weapon / armor / movement overrides to a living unit. Does not change current HP.
    pub fn configure(&mut self, id: u32, spec: UnitSpec) -> bool {
        self.configure_catalog_unit(id, None, spec)
    }

    /// Preserve the originating type across a committed form change.
    pub fn configure_catalog_unit(
        &mut self,
        id: u32,
        index: Option<u16>,
        mut spec: UnitSpec,
    ) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        if spec.armor > 10 {
            spec.armor = 10;
        }
        if let Some(index) = index {
            self.agents[i].catalog_index = Some(index);
            // A deployed unit keeps its object id. Keep the existing packed
            // type key (catalog index + 1) in sync with the new form, so a
            // later hit uses its own fire and destruction profiles.
            if let Some(row) = self.abilities.rows.get_mut(i)
                && row.type_key != 0
            {
                row.type_key = index.saturating_add(1);
            }
        }
        self.agents[i].spec = Some(spec);
        // Rebinding weapons drops prior ballistics until configure_ballistics.
        self.agents[i].ballistics = [Ballistics::default(); 2];
        // Morph / rebind also clears spin-up and any committed burst.
        self.agents[i].spin = None;
        self.agents[i].burst = projectiles::BurstState::default();
        // Morph ends scripted body overlay (move / appear share the same clear).
        self.clear_scripted_body(i);
        true
    }

    /// Type capacity, independent of free seats, current orders and vehicle class.
    pub fn passenger_capacity(&self, id: u32) -> u8 {
        self.index_of(id).map_or(0, |i| self.agents[i].lift[0])
    }

    /// Bind transport lift stats on a living unit: capacity, size_limit, own size.
    pub fn configure_lift(&mut self, id: u32, capacity: u8, size_limit: u8, size: u8) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        self.agents[i].lift = [capacity, size_limit, size];
        true
    }

    /// Bind land / naval targeting profile on a living unit.
    pub fn configure_naval(&mut self, id: u32, profile: NavalProfile) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        if self.agents[i].naval.ship != profile.ship {
            self.agents[i].motion.sail = Default::default();
        }
        let mut profile = profile;
        profile.underwater_type |= profile.underwater || profile.dive_enabled();
        self.agents[i].naval = profile;
        true
    }

    /// Bind the unit type's additive reach against airborne targets.
    pub fn configure_air_range_bonus(&mut self, id: u32, bonus_256: i32) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        self.agents[i].air_range_bonus_256 = bonus_256;
        true
    }

    /// Bind auto-acquire guard radius and passive-acquire flag on a living unit.
    /// `range == 0` keeps the prior weapon-range auto-detect distance.
    pub fn configure_guard(&mut self, id: u32, range: u16, no_passive: bool) -> bool {
        self.configure_guard_256(id, i32::from(range) * 256, no_passive)
    }

    pub fn configure_guard_256(&mut self, id: u32, range: i32, no_passive: bool) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        self.agents[i].guard_range_256 = range.max(0);
        self.agents[i].no_passive = no_passive;
        true
    }

    /// Native commands are consumed at the next mission visit. Map placement
    /// order is independent of the id order used for spatial lookups.
    pub fn start_object_visits(&mut self, placements: &[(u32, u8)]) {
        if self.tick != 0 || self.order_bank.next_activation != 0 {
            return;
        }
        self.order_bank.next_activation = 1;
        for &(id, _) in placements {
            if let Some(i) = self.index_of(id)
                && self.agents[i].activation == 0
            {
                self.activate_object(i);
            }
        }
        for i in 0..self.units.len() {
            if self.agents[i].activation == 0 {
                self.activate_object(i);
            }
        }
    }

    /// A unit enters the active order once, including passengers released at
    /// altitude. Synchronous sessions without a visit pass use zero throughout.
    pub fn reserve_object_visit(&mut self) -> u64 {
        let serial = self.order_bank.next_activation;
        if serial != 0 {
            self.order_bank.next_activation += 1;
        }
        serial
    }

    /// Steps since the unit last entered the map: at the start of the match,
    /// from a factory, as a reinforcement or out of a transport. A barrel is
    /// level at zero.
    pub fn placement_age_at(&self, i: usize) -> Option<u32> {
        self.agents
            .get(i)
            .map(|a| self.tick.saturating_sub(a.placed))
    }

    fn activate_object(&mut self, i: usize) {
        // Scripts and factories act within the step that was just counted. A
        // vehicle behind a factory door is first seen one step after others.
        let unseen = u32::from(self.agents[i].factory_producer.is_some());
        self.agents[i].placed = self.tick.saturating_sub(1 + unseen);
        let serial = self.reserve_object_visit();
        if serial != 0 {
            self.agents[i].activation = serial;
            self.link_arrival_visit(self.units[i].id);
        }
    }

    /// A unit retains its report variation for the lifetime of the object.
    pub fn initialize_reports(&mut self, order: &[(u32, u8)]) {
        self.initialize_map_reports(order, &[]);
    }

    /// Creation precedes placement. Even when only a light or a terrain
    /// feature survives placement, it has already drawn its report variant.
    pub fn initialize_map_reports(&mut self, order: &[(u32, u8)], unplaced: &[usize]) {
        self.initialize_map_loadouts(order, unplaced, |_| None);
    }

    /// Loaded aircraft are created with their carrier, before the next
    /// placed unit. They do not occupy a cell until their launch.
    pub fn initialize_map_loadouts(
        &mut self,
        order: &[(u32, u8)],
        unplaced: &[usize],
        mut payload: impl FnMut(u32) -> Option<RocketRules>,
    ) {
        if self.tick != 0 {
            return;
        }
        let mut skipped = unplaced.iter().copied().peekable();
        let mut placed = order.iter();
        for slot in 0..order.len() + unplaced.len() {
            if skipped.next_if_eq(&slot).is_some() {
                self.scenario_rng.next_u32();
            } else if let Some(&(id, _)) = placed.next()
                && let Some(ui) = self.index_of(id)
            {
                self.agents[ui].report_variant = self.scenario_rng.next_u32() as u16;
                if let Some(kind) = payload(id) {
                    self.bind_rails(id, Some(kind));
                }
            }
        }
    }

    /// Continue the setup stream without redrawing construction variants.
    pub fn finish_deployment(
        &mut self,
        rng: crate::time::ScenarioRng,
        reports: &[(u32, u16)],
    ) -> bool {
        if self.tick != 0
            || !reports
                .iter()
                .map(|p| p.0)
                .eq(self.units.iter().map(|u| u.id))
        {
            return false;
        }
        for (agent, &(_, value)) in self.agents.iter_mut().zip(reports) {
            agent.report_variant = value;
        }
        self.scenario_rng = rng;
        true
    }

    pub fn report_index(&self, id: u32, variants: usize) -> Option<usize> {
        usize::from(self.agents[self.index_of(id)?].report_variant).checked_rem(variants)
    }

    /// Operational state of a living building. Powered weapons and working
    /// effects share the grid, drain, scenario switch and charger gates.
    pub fn building_operational(&self, id: u32, needs_engineer: bool) -> Option<bool> {
        self.building_state(id, needs_engineer, Self::weapon_powered)
    }

    /// Supply of a living building's attachments. A drain takes the output of
    /// the victim but does not cut the supply of the victim itself.
    pub fn building_supplied(&self, id: u32, needs_engineer: bool) -> Option<bool> {
        self.building_state(id, needs_engineer, Self::supplied)
    }

    fn building_state(
        &self,
        id: u32,
        needs_engineer: bool,
        powered: impl Fn(&Self, usize) -> bool,
    ) -> Option<bool> {
        let i = self.index_of(id)?;
        let unit = self.units[i];
        if unit.kind != KIND_BASE || unit.hp <= 0 {
            return None;
        }
        Some(
            (!needs_engineer || self.agents[i].commissioned)
                && !self.building_up(i)
                && powered(self, i),
        )
    }

    pub fn units(&self) -> &[Unit] {
        &self.units
    }

    pub fn winner(&self) -> Option<u8> {
        self.winner
    }

    /// Shots executed in the most recent combat phase of [`Battle::tick`].
    pub fn shots(&self) -> &[Shot] {
        &self.shot_buf
    }

    pub fn combat_visuals(&self) -> &[CombatVisual] {
        &self.combat_visuals
    }

    /// Profile keys are assigned once when the match binds its unit types.
    pub fn set_loss_profiles(&mut self, profiles: BTreeMap<u16, crate::combat::debris::Profile>) {
        self.loss_profiles = profiles;
    }

    pub fn combat_loss(&self, id: u32) -> Option<&crate::combat::debris::Loss> {
        self.losses.get(&id)
    }

    pub fn take_combat_losses(&mut self) -> BTreeMap<u32, crate::combat::debris::Loss> {
        core::mem::take(&mut self.losses)
    }

    pub fn vehicle_loss(&self, id: u32) -> Option<&crate::combat::debris::Loss> {
        self.combat_loss(id)
    }

    pub fn take_vehicle_losses(&mut self) -> BTreeMap<u32, crate::combat::debris::Loss> {
        self.take_combat_losses()
    }

    pub fn set_site_death(&mut self, code: u8) {
        self.site_death = code;
    }

    /// Only a lethal damage transition calls this. Removing a unit for
    /// transport, deployment or a scripted departure must not create a wreck.
    fn combat_fell(&mut self, ui: usize, infantry_code: u8) {
        self.combat_fell_by(ui, infantry_code, self.units[ui].side);
    }

    fn combat_fell_by(&mut self, ui: usize, infantry_code: u8, source: impl Into<DamageOwner>) {
        self.record_fall(ui, infantry_code, source, LossCause::Damage);
    }

    fn record_fall(
        &mut self,
        ui: usize,
        infantry_code: u8,
        source: impl Into<DamageOwner>,
        cause: LossCause,
    ) {
        let source = source.into();
        self.expire_combat_target(self.units[ui].id);
        if cause == LossCause::Crush {
            self.take_charge(self.units[ui].id);
        } else if self.release_death_payloads(ui, infantry_code, source, cause) {
            return;
        }
        self.finish_fall(ui, infantry_code, source, cause, None);
    }

    fn finish_fall(
        &mut self,
        ui: usize,
        infantry_code: u8,
        source: DamageOwner,
        cause: LossCause,
        pieces: Option<crate::combat::debris::Loss>,
    ) {
        if let Some(fall) = self.begin_infantry_fall(ui) {
            self.emit_visual(ui, CombatVisualKind::AirborneInfantryDeath(fall));
            return;
        }
        // A parachuting infantryman cannot switch to a ground death
        // sequence. Its explosion occurs at the passenger's live altitude.
        let falling = self.parachuting_at(ui);
        let infantry_code = if falling { 3 } else { infantry_code };
        match self.units[ui].kind {
            KIND_INFANTRY if infantry_code != 0 => {
                let infantry_code = if infantry_code == 9 && !self.can_mutate_infantry(ui) {
                    1
                } else {
                    infantry_code
                };
                // A stride reserves its destination before crossing the cell
                // boundary. Freeze the contact point while the walker exists.
                let (mut position, deck) = self.surface_position_at(ui);
                if falling {
                    position[2] = position[2].saturating_add(
                        i32::try_from(self.agents[ui].motion.air_height).unwrap_or(i32::MAX),
                    );
                }
                let grounded = !falling && !deck && self.agents[ui].motion.bridge_fall < 30;
                let clip = self.emit_death_effect(infantry_code, position, grounded);
                let kind = if infantry_code == 9 {
                    // The animation owns the replacement. Keep its house and
                    // the ground slot even after the dead row is compacted.
                    let u = self.units[ui];
                    let slot = self.unit_sub_cell(u.id).unwrap_or(0);
                    let deck = self.unit_on_bridge(u.id);
                    let animation = self
                        .admit_animation(self.abilities.mutation.anim_duration.saturating_sub(1));
                    let house = source.house.or_else(|| self.viewer_house(source.side));
                    self.abilities.mutation.enqueue_mutation(
                        self.tick,
                        abilities::MutationVictim {
                            id: u.id,
                            animation,
                            owner: source.side,
                            house,
                            x: u.x,
                            y: u.y,
                            sub_cell: slot,
                            on_bridge: deck,
                        },
                    );
                    CombatVisualKind::InfantryMutation {
                        owner: source.side,
                        house,
                        animation,
                        position,
                    }
                } else if let Some((animation, sequence)) = clip {
                    CombatVisualKind::InfantryDeathClip {
                        code: infantry_code,
                        animation,
                        position,
                        sequence,
                    }
                } else {
                    self.start_infantry_end(ui, infantry_code, position, deck);
                    CombatVisualKind::InfantryDeath {
                        house: self.controlling_house(ui),
                        code: infantry_code,
                        position,
                    }
                };
                self.emit_surface_loss(ui, kind, position, deck);
            }
            KIND_TANK => {
                let agent = &self.agents[ui];
                if agent.mobility == MOBILITY_FLY {
                    if agent.naval.missile_spawn {
                        let type_key = self.abilities.rows.get(ui).map_or(0, |row| row.type_key);
                        if agent.naval.rocket_key != 0 && type_key != 0 {
                            let position = self.object_center_256(ui);
                            self.admit_loss_at(type_key, self.units[ui], position);
                            self.emit_surface_loss(
                                ui,
                                CombatVisualKind::AirLoss { type_key },
                                position,
                                false,
                            );
                            self.begin_rocket_crash(ui);
                        }
                        return;
                    }
                    if agent.naval.crash_left != 0 {
                        self.emit_visual(ui, CombatVisualKind::CrashImpact);
                        return;
                    }
                    if agent.naval.crashable && agent.motion.air_height > 0 {
                        self.release_wreck(ui, true);
                        return;
                    }
                }
                let (position, deck) = self.surface_position_at(ui);
                if agent.naval.sinks_on_water && !deck && agent.warp_until <= self.tick {
                    let [x, y, _] = position;
                    let (x, y) = ((x + 128).div_euclid(256), (y + 128).div_euclid(256));
                    let water = match self.terrain_grid().and_then(|grid| grid.get(x, y)) {
                        Some(cell) => cell.land == crate::map::terrain::LandKind::Water,
                        None => self.cell_is_water(x, y),
                    };
                    if water {
                        self.begin_sinking(ui, position);
                        self.emit_surface_loss(ui, CombatVisualKind::ShipSinking, position, false);
                        return;
                    }
                }
                // Resolve the whole loss before visibility filtering. Drawing the
                // wreck, skipping a frame or observing another house cannot
                // change the next combat roll.
                if cause != LossCause::Forced && agent.mobility != MOBILITY_FLY {
                    self.record_vehicle_crew(ui, position, deck);
                }
                self.admit_loss_with_pieces(ui, pieces);
                self.emit_surface_loss(ui, CombatVisualKind::VehicleDeath, position, deck);
            }
            KIND_BASE => {
                // The foundation and type row still exist here. Selling,
                // capturing and packing up never enter the lethal-hit path.
                self.destroy_dock_contacts(ui);
                self.admit_combat_loss(ui);
                self.leave_rubble(ui);
                // Damage that ignores the defenses of a building spares nobody.
                if !matches!(cause, LossCause::Forced | LossCause::Demolition) {
                    self.record_crew_site(ui);
                }
                self.emit_visual(ui, CombatVisualKind::BuildingDeath);
            }
            _ => {}
        }
    }

    fn emit_surface_loss(
        &mut self,
        ui: usize,
        kind: CombatVisualKind,
        [x, y, _]: [i32; 3],
        deck: bool,
    ) {
        let mut unit = self.units[ui];
        unit.x = (x + 128).div_euclid(256);
        unit.y = (y + 128).div_euclid(256);
        self.emit_visual_at(unit, deck, kind);
    }

    fn emit_visual(&mut self, ui: usize, kind: CombatVisualKind) {
        let mut unit = self.units[ui];
        if let CombatVisualKind::WarpOut([x, y, _])
        | CombatVisualKind::WarpArrival {
            position: [x, y, _],
            ..
        } = kind
        {
            unit.x = (x + 128).div_euclid(256);
            unit.y = (y + 128).div_euclid(256);
        }
        self.emit_visual_at(unit, self.unit_on_bridge(unit.id), kind);
    }

    fn emit_visual_at(&mut self, unit: Unit, on_deck: bool, mut kind: CombatVisualKind) {
        let deck = self
            .terrain_grid()
            .and_then(|grid| grid.get(unit.x, unit.y))
            .filter(|cell| {
                if !cell.has_bridge() {
                    return false;
                }
                if on_deck {
                    return true;
                }
                if let CombatVisualKind::AirborneInfantryDeath(fall) = &mut kind {
                    return fall.intercept_deck(cell.bridge_elev);
                }
                false
            })
            .map_or(0, |cell| cell.bridge_elev);
        let footprint = if unit.kind == KIND_BASE {
            self.footprint(unit.id).map_or((1, 1), |f| (f.w, f.h))
        } else {
            (1, 1)
        };
        self.combat_visuals.push(CombatVisual {
            tick: self.tick,
            target: unit.id,
            x: unit.x,
            y: unit.y,
            deck,
            side: unit.side,
            footprint,
            kind,
        });
    }

    /// Mineral processing uses the shared scenario stream. Direction,
    /// appearance and sparkle choices use rejection sampling.
    pub fn mineral_choice(&mut self, last: u32) -> u32 {
        self.scenario_rng.range(0..=last)
    }

    /// Work budgets and queue priorities fold signed draws instead.
    pub fn mineral_batch(&mut self, limit: i32) -> i32 {
        (self.scenario_rng.next_u32() as i32).wrapping_abs() % limit.max(1) + 1
    }

    pub fn mineral_priority(&mut self, renewal: bool) -> i32 {
        let word = self.scenario_rng.next_u32() as i32;
        let delay = if renewal {
            (word % 50).abs()
        } else {
            word.wrapping_abs() % 50
        };
        (self.tick as i32).wrapping_add(delay)
    }

    /// Ground objects inhibit spread from an occupied ore patch. Only
    /// structures also block germination underneath them. Aircraft on the
    /// air layer do not participate.
    pub fn mineral_occupant(&self, x: i32, y: i32) -> Option<u8> {
        self.mineral_ground_unit(x, y).map(|unit| unit.kind)
    }

    /// Ground-layer claim, including the destination of a committed stride.
    pub fn mineral_ground_unit(&self, x: i32, y: i32) -> Option<&Unit> {
        let cell = self.cell_index(x, y)?;
        let index = self.layer_mark(cell, MOBILITY_LAND).checked_sub(1)? as usize;
        self.units.get(index).filter(|unit| unit.hp > 0)
    }

    /// Logical tick counter after construction / steps.
    pub fn tick_count(&self) -> u32 {
        self.tick
    }

    /// Non-cryptographic synchronization check for a local save. The roster
    /// has stable id order. Read a full period of buffered words from a copy
    /// to cover the random stream without changing the next combat draw.
    pub fn save_stamp(&self) -> u64 {
        let mut result = 14_695_981_039_346_656_037u64;
        let mut mix = |word: u32| {
            result = (result ^ u64::from(word)).wrapping_mul(1_099_511_628_211);
        };
        mix(self.tick);
        mix(self.human_credits(SIDE_PLAYER).unwrap_or_default());
        for &(side, _) in &self.human_banks {
            mix(u32::from(side));
            mix(self.human_credits(side).unwrap_or_default());
        }
        for (side, slot, remaining) in self.mission_blackouts() {
            mix(u32::from(side));
            mix(slot);
            mix(remaining);
        }
        if !self.column_drives.is_empty() {
            mix(self.path_delay);
            mix(self.blockage_path_delay);
            for (&id, entry) in &self.column_drives {
                mix(id);
                entry.mix(&mut mix);
            }
        }
        // Keep the baseline stamp unchanged when all extensions are off.
        if self.miner_lane_assist || self.ai_exit_assist {
            mix(u32::from(self.miner_lane_assist) | (u32::from(self.ai_exit_assist) << 1));
        }
        let mut rng = self.scenario_rng.clone();
        for _ in 0..250 {
            mix(rng.next_u32());
        }
        for (ui, (u, a)) in self.units.iter().zip(&self.agents).enumerate() {
            mix(u.id);
            mix((u32::from(a.landing_search && a.hunting) << 17)
                | (u32::from(a.search_entered) << 16)
                | (u32::from(u.side) << 8)
                | u32::from(u.kind));
            mix(u.x as u32);
            mix(u.y as u32);
            mix(u.hp as u32);
            if let Some(value) = a.estimate.value(u.hp) {
                mix(value as u32);
            }
            if let Some((sector, entered)) = a.air_membership.stamp() {
                mix(sector);
                mix(entered);
            }
            if a.search.vhp_scan != VhpScan::None {
                mix(a.search.vhp_scan as u32);
            }
            if let Some(layer) = a.motion.descent {
                mix(a.motion.air_height);
                mix(u32::from(layer == motion::Descent::Tracked)
                    | (u32::from(self.landing_for_deploy(ui)) << 1)
                    | (u32::from(a.hunting) << 2));
            }
            mix((u32::from(a.move_cooldown) << 16) | u32::from(a.cooldown));
            if let Some((until, target)) = a.motion.track.retry {
                mix(until.get());
                mix(target);
            }
            if let Some((dx, dy)) = a.way.arrival_turn {
                mix(u32::from(u16::from_le_bytes([dx as u8, dy as u8])));
            }
            if let Some(until) = a.way.traffic_until {
                mix(until.get());
            }
            if let Some(deadline) = a.area_profile.as_ref().and_then(|area| area.deadline()) {
                mix(deadline);
                mix(u32::from(a.area_pending));
            }
            let words = match a.order {
                Order::Idle => [0, 0, 0],
                Order::Unfold {
                    side,
                    facing,
                    scripted,
                } => [
                    1,
                    (u32::from(side) << 8) | u32::from(facing),
                    u32::from(scripted),
                ],
                Order::Move { x, y } => [
                    2 | (u32::from(a.way.road) << 8) | (u32::from(a.way.group_walk) << 9),
                    x as u32,
                    y as u32,
                ],
                Order::AttackGround { x, y, scenery } => {
                    let kind = if scenery { 8 } else { 3 };
                    [
                        kind | (a.explicit_fire.map_or(0, ExplicitFire::stamp) << 8),
                        x as u32,
                        y as u32,
                    ]
                }
                Order::Attack { target } => {
                    [4, target, a.explicit_fire.map_or(0, ExplicitFire::stamp)]
                }
                Order::Repair { target } => [
                    5,
                    target,
                    u32::from(a.explicit_fire == Some(ExplicitFire::ScriptRepair)),
                ],
                Order::Guard { target } => [6, target, 0],
                Order::AreaUnload => [7, a.scan.visit, 0],
            };
            for word in words {
                mix(word);
            }
        }
        self.stamp_rockets(&mut mix);
        self.stamp_detours(&mut mix);
        self.stamp_traffic_routes(&mut mix);
        self.stamp_allowances(&mut mix);
        if let Some(grid) = self.terrain_grid() {
            for piece in grid.objects() {
                mix(piece.x as u32);
                mix(piece.y as u32);
                mix(piece.hp as u32);
            }
        }
        // The input journal reconstructs live streams and their particle RNG.
        // Validate their future contacts before accepting a restored game.
        let mut stamp = SyncStamp::new(result);
        self.stamp_fire_particles(&mut stamp);
        stamp.finish()
    }

    /// Issue a move for living player mobile units. Enemy IDs and bases ignored.
    pub fn move_to(&mut self, ids: &[u32], x: i32, y: i32) {
        self.move_mobile_group(ids, x, y, None);
    }

    /// A single-unit caller can use the result to attach effects only to an admitted move.
    /// Ordinary moves additionally carry the selection order for formation ties.
    fn move_mobile_group(
        &mut self,
        ids: &[u32],
        x: i32,
        y: i32,
        selection: Option<&[u32]>,
    ) -> bool {
        if self.winner.is_some() {
            return false;
        }
        // Reject i32 extremes that break spiral / neighbor arithmetic.
        if x == i32::MIN || y == i32::MIN || x == i32::MAX || y == i32::MAX {
            return false;
        }
        // Playable-mask destinations: reject without touching existing orders.
        if !self.player_dest_playable(x, y) {
            return false;
        }
        // A mixed formation needs traffic-aware search even after it spreads
        // out. Derive this once from the commanded units, before slot assignment.
        let mut walkers_only = selection.is_some();
        self.order_ids.clear();
        for &id in ids {
            if let Some(i) = self.index_of(id)
                && self.player_controls_at(i)
                && self.accepts_move_destination(i)
                && !self.chrono_frozen(i)
                && !self.deployment_blocks_move(i)
                && !self.infantry_holds_ground_at(i)
            {
                walkers_only = walkers_only && self.is_walking_infantry(i);
                self.order_ids.push(id);
            }
        }
        self.order_ids.sort_unstable();
        self.order_ids.dedup();
        if self.order_ids.is_empty() {
            return false;
        }
        let goals = self.group_goals((x, y), selection.is_some());
        if self.order_ids.is_empty() {
            return false;
        }
        let group_walk = walkers_only && self.order_ids.len() > 1;
        for &id in &self.order_ids {
            self.projectiles.release_fire_link(id);
        }
        self.cancel_boarding_for_orders();
        self.cancel_engineer_for_orders();
        if goals.is_empty() {
            self.send_group((x, y), (x, y), selection, group_walk);
            return true;
        }
        let admitted = core::mem::take(&mut self.order_ids);
        for part in goals.chunk_by(|a, b| a.0 == b.0) {
            self.order_ids.clear();
            self.order_ids.extend(part.iter().map(|&(_, id)| id));
            self.send_group(part[0].0, (x, y), selection, group_walk);
        }
        self.order_ids = admitted;
        true
    }

    /// Goals of the units in `order_ids`, ordered by goal and id, or nothing
    /// if all of them go to the ordered cell. Units without a goal drop out.
    fn group_goals(&mut self, goal: (i32, i32), surface_order: bool) -> Vec<((i32, i32), u32)> {
        let mut ids = core::mem::take(&mut self.order_ids);
        let mut search = ground_path::GoalSearch::default();
        let count = ids.len();
        let mut goals = Vec::new();
        ids.retain(|&id| {
            let Some(cell) = self
                .index_of(id)
                .and_then(|i| self.reachable_goal(i, goal, &mut search, surface_order))
            else {
                return false;
            };
            // The common case needs just the admitted IDs. Start recording
            // the suffix at the first unit diverted to a different cell.
            if goals.is_empty() {
                if cell == goal {
                    return true;
                }
                goals.reserve(count);
            }
            goals.push((cell, id));
            true
        });
        if !goals.is_empty() {
            let prefix = ids.len() - goals.len();
            goals.extend(ids[..prefix].iter().map(|&id| (goal, id)));
            goals.sort_unstable();
        }
        self.order_ids = ids;
        goals
    }

    /// Only a new Move mission owns the hover after arrival. Short
    /// centering routes issued by Stop or Guard keep their own mission.
    fn assign_move_mission(&mut self, i: usize, x: i32, y: i32) {
        // An interrupted centering leg must never make the new flight
        // interruptible by a guard's counterattack.
        if self.agents[i].motion.jet != 0
            && self.agents[i]
                .ground_guard
                .is_some_and(targeting::GroundGuard::centering)
        {
            self.agents[i].ground_guard = None;
        }
        self.agents[i].scan.hover_move = self.agents[i].motion.jet != 0
            && self.units[i].kind != KIND_INFANTRY
            && self.jet_profile(i).balloon_hover;
        self.agents[i].order = Order::Move { x, y };
        self.agents[i].retaliate = false;
    }

    /// Give slots around one goal to the units in `order_ids` and start them.
    /// The player has named the cell `ordered`.
    fn send_group(
        &mut self,
        (x, y): (i32, i32),
        ordered: (i32, i32),
        selection: Option<&[u32]>,
        group_walk: bool,
    ) {
        // The visible road is the target even when the unit starts at the
        // height of the underpass. Ground-only formation rays have no layer.
        let bridge_order = selection.is_some()
            && self
                .cell_index(x, y)
                .is_some_and(|cell| self.high_deck_at(cell));
        self.with_path_playable_gate(true, |b| {
            if !selection.is_some_and(|order| b.assign_formation(x, y, order)) {
                b.assign_move_slots(x, y, bridge_order);
            }
        });
        for n in 0..self.order_ids.len() {
            let id = self.order_ids[n];
            if let Some(i) = self.index_of(id) {
                let (dx, dy) = self.dests[n];
                // A new route can replace a pending landing, never a deployed post.
                self.leave_stance(i);
                self.accept_move_facing(i);
                self.assign_move_mission(i, dx, dy);
                self.agents[i].path_outside = false;
                self.agents[i].outside_source = MoveSource::Player;
                self.start_move_maneuver(i, selection.is_some());
                self.mark_way(i, ordered);
                self.agents[i].way.group_walk =
                    group_walk && self.agents[i].maneuver == maneuvers::Maneuver::WalkMove;
                self.agents[i].way.road = bridge_order
                    && self.agents[i].mobility == MOBILITY_LAND
                    && self
                        .cell_index(dx, dy)
                        .is_some_and(|cell| self.high_deck_at(cell));
            }
        }
    }

    /// Same ownership, weapon and target gates as an immediate player attack.
    pub fn can_player_attack(&self, ids: &[u32], target: u32) -> bool {
        let Some(ti) = self.index_of(target) else {
            return false;
        };
        self.winner.is_none()
            && self.units[ti].hp > 0
            && ids.iter().any(|&id| {
                self.index_of(id).is_some_and(|i| {
                    self.player_controls_at(i)
                        && self.hostile_contact(i, ti)
                        && self.agents[i].motion.bridge_fall == 0
                        && self.accepts_player_attack(i, ti)
                })
            })
    }

    /// Issue an attack for living player units. Ignores enemy IDs and invalid targets.
    pub fn attack(&mut self, ids: &[u32], target: u32) {
        self.order_ids.clear();
        if self.winner.is_some() {
            return;
        }
        let Some(ti) = self.index_of(target) else {
            return;
        };
        if !self.units[ti].has_combat_position() {
            return;
        }
        for &id in ids {
            if let Some(i) = self.index_of(id)
                && self.player_controls_at(i)
                && self.agents[i].motion.bridge_fall == 0
                && self.hostile_contact(i, ti)
            {
                self.order_ids.push(id);
            }
        }
        self.order_ids.sort_unstable();
        self.order_ids.dedup();
        // Keep only units that can engage or C4-pair: invalid engage must not cancel
        // board/capture or clobber an active move. Reuse `order_ids` in place.
        let mut engaged = core::mem::take(&mut self.order_ids);
        engaged.retain(|&id| {
            self.index_of(id)
                .is_some_and(|i| self.accepts_player_attack(i, ti))
        });
        self.order_ids = engaged;
        if self.order_ids.is_empty() {
            return;
        }
        // cancel_capture idles — must run before assigning Attack.
        self.cancel_boarding_for_orders();
        self.cancel_engineer_for_orders();
        // Index walk: cancel only the body field (no &order_ids + &mut self).
        for n in 0..self.order_ids.len() {
            let id = self.order_ids[n];
            if let Some(i) = self.index_of(id) {
                turret::cancel_body_turning(&mut self.agents[i].body);
                if self.cancel_drain(i, Some(target)) {
                    continue;
                }
                self.assign_explicit_attack(i, target);
                self.agents[i].explicit_fire =
                    Some(if self.campaign && self.units[i].side != SIDE_PLAYER {
                        ExplicitFire::Shared
                    } else {
                        ExplicitFire::Player
                    });
                self.mark_way(i, (self.units[ti].x, self.units[ti].y));
            }
        }
    }

    // Normal, forced and scripted attacks enter the same mission. An
    // autonomous response may instead retain a guard's pending deadline.
    fn assign_explicit_attack(&mut self, i: usize, target: u32) {
        let target = self.attack_subject(i, target);
        self.assign_attack_order(i, Order::Attack { target });
    }

    fn assign_attack_order(&mut self, i: usize, order: Order) {
        if self.is_walking_infantry(i) {
            self.agents[i].scan.visit = self.tick.saturating_add(1);
        }
        // A parked craft waits for its next guard visit, and a craft that
        // turns in place does not fly. An attack ends both, like a move.
        if self.agents[i].motion.jet != 0
            && matches!(order, Order::Attack { .. } | Order::AttackGround { .. })
        {
            self.accept_move_facing(i);
            self.agents[i].motion.parked_guard = false;
        }
        let agent = &mut self.agents[i];
        if agent.wing_slots != 0
            && agent.order != order
            && matches!(order, Order::Attack { .. } | Order::AttackGround { .. })
        {
            agent.wing_command = sorties::WingCommand::Queued;
        }
        agent.order = order;
        agent.explicit_fire = None;
        agent.firing_goal = None;
        agent.retaliate = false;
        agent.path_outside = false;
        agent.maneuver = maneuvers::Maneuver::None;
    }

    /// Lend `order_ids` to boarding cancel without cloning the Vec.
    /// Also clears each unit's `garrison_target` while the slice is borrowed.
    /// Explicit order recipients drop campaign sleep / hunt flags here.
    pub(super) fn cancel_boarding_for_orders(&mut self) {
        self.reset_order_context(OrderReset::Replace);
    }

    fn reset_order_context(&mut self, reset: OrderReset) {
        let stopping = reset != OrderReset::Replace;
        self.target_watch_ready = false;
        let ids = core::mem::take(&mut self.order_ids);
        self.cancel_boarding(&ids);
        self.cancel_entry(&ids);
        self.cancel_unit_orders(&ids);
        if !stopping {
            self.cancel_unloading(&ids);
        }
        for &id in &ids {
            // A replacement order can change the formation without changing
            // the destination. Retained group paths belong to the old order.
            let index = self.index_of(id);
            if index.is_some_and(|i| self.agents[i].way.group_walk)
                || self.has_traffic_route(id)
                || self.has_passing_detour(id)
            {
                self.ground_path.discard_route(id);
            }
            if let Some(i) = index {
                self.agents[i].way.group_walk = false;
                self.agents[i].garrison_target = None;
                self.agents[i].ingress_visit = 0;
                // Stop cancels navigation. An idle sleeper has no navigation
                // to cancel and keeps its mission until given a new one.
                if !stopping || self.agents[i].order != Order::Idle {
                    self.agents[i].sleeping = false;
                }
                self.agents[i].hunting = false;
                self.agents[i].landing_search = false;
                self.agents[i].relief.replace();
                self.agents[i].firing_goal = None;
                self.agents[i].motion.track.retry = None;
                self.agents[i].way.traffic_until = None;
                self.agents[i].way.arrival_turn = None;
                self.agents[i].motion.parked_guard = false;
                self.agents[i].motion.guard_station = None;
                self.agents[i].motion.mining_approach = 0;
                // A team wait pauses the script. A balloon holding its
                // waypoint still uses Move's damage response until a new
                // mission (including an explicit Stop or Guard) replaces it.
                let a = &mut self.agents[i];
                if reset == OrderReset::TeamWait && a.outside_source == MoveSource::Script {
                    a.scan.clear_contact();
                } else {
                    a.scan.ordered();
                }
                self.reset_column_wait(id);
                if stopping {
                    self.projectiles.release_fire_link(id);
                    self.agents[i].wing_command = sorties::WingCommand::Ready;
                    self.stop_ground_track(i);
                    self.stop_drive_mission(i);
                    // Only the accepted hangar request owns a virtual reload.
                    // Stopping a ship's ordinary gun must not rearm it.
                    if self.agents[i].wing_slots != 0 && self.wing_missions.remove(&id).is_some() {
                        self.agents[i].cooldown = 0;
                    }
                }
                // Returning to the post is part of the watch. Stop clears
                // navigation and contact but preserves its post and clocks.
                let keep_watch = stopping
                    && (self.agents[i].order == Order::Idle
                        || self.walking_to_post(i)
                        || (matches!(self.agents[i].order, Order::Guard { .. })
                            && self.is_area_watch(i)));
                if keep_watch {
                    self.stop_hover_patrol(i);
                } else {
                    self.interrupt_watch(i);
                }
            }
        }
        self.order_ids = ids;
    }

    /// Lend `order_ids` to engineer-capture cancel without cloning the Vec.
    pub(super) fn cancel_engineer_for_orders(&mut self) {
        let ids = core::mem::take(&mut self.order_ids);
        self.cancel_capture(&ids);
        self.order_ids = ids;
    }

    /// Campaign script move for one side. Allies / enemies / player may move;
    /// rejects non-campaign, ended battles, out-of-bounds cells, and i32 extremes.
    pub fn script_move(&mut self, side: u8, ids: &[u32], x: i32, y: i32) {
        if !self.campaign || self.winner.is_some() {
            return;
        }
        self.issue_side_move(side, ids, x, y, MoveSource::Script);
    }

    /// Skirmish AI move for living enemy mobile units. Rejects campaign battles,
    /// ended battles, out-of-bounds cells, i32 extremes, and non-enemy ids.
    /// Wrapper around [`Battle::ai_move_for`] for the first computer seat.
    pub fn ai_move(&mut self, ids: &[u32], x: i32, y: i32) {
        self.ai_move_for(SIDE_ENEMY, ids, x, y);
    }

    /// Mark a living unit as an armed worker (skips skirmish map-wide auto-attack).
    /// Missing or dead ids are ignored; player orders are unaffected.
    pub fn set_worker(&mut self, id: u32, enabled: bool) {
        let Some(i) = self.index_of(id) else {
            return;
        };
        if self.units[i].hp <= 0 {
            return;
        }
        self.agents[i].worker = enabled;
    }

    /// Set what automatic searches read from the type of a living unit.
    /// Manual attack, script attack, engineer capture, and script sell are unaffected.
    /// Returns `false` for missing or dead ids.
    pub fn configure_search(&mut self, id: u32, traits: SearchTraits) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        self.agents[i].search = traits;
        true
    }

    /// Shared move dispatch for [`script_move`] / [`ai_move`].
    ///
    /// Campaign script moves may leave the playable mask (`path_outside`); skirmish
    /// AI moves keep the gated formation / path rules when a mask is bound.
    fn issue_side_move(&mut self, side: u8, ids: &[u32], x: i32, y: i32, source: MoveSource) {
        if x == i32::MIN || y == i32::MIN || x == i32::MAX || y == i32::MAX {
            return;
        }
        if !self.in_bounds(x, y) {
            return;
        }
        self.order_ids.clear();
        for &id in ids {
            if let Some(i) = self.index_of(id) {
                let u = self.units[i];
                if u.side == side && u.has_combat_position() && self.unit_mobile(i) {
                    self.order_ids.push(id);
                }
            }
        }
        self.commit_side_move(x, y, source);
    }

    fn commit_side_move(&mut self, x: i32, y: i32, source: MoveSource) {
        self.order_ids.sort_unstable();
        self.order_ids.dedup();
        if self.order_ids.is_empty() {
            return;
        }
        self.cancel_boarding_for_orders();
        self.cancel_engineer_for_orders();
        // Campaign script: full map. Skirmish AI: respect playable when masked.
        let allow_outside = self.campaign;
        // A script moves the team toward one waypoint. Each locomotor
        // resolves occupancy at arrival, including shared infantry spots.
        // Losing a member must not remove the waypoint from the order.
        let waypoint = matches!(source, MoveSource::Script | MoveSource::DropRally);
        if !waypoint {
            self.with_path_playable_gate(!allow_outside, |b| b.assign_move_destinations(x, y));
        }
        for n in 0..self.order_ids.len() {
            let id = self.order_ids[n];
            if let Some(i) = self.index_of(id) {
                let (dx, dy) = if waypoint { (x, y) } else { self.dests[n] };
                // script_move / ai_move: braced units undeploy on a valid move order.
                self.leave_stance(i);
                self.interrupt_watch(i);
                turret::cancel_body_turning(&mut self.agents[i].body);
                self.assign_move_mission(i, dx, dy);
                self.agents[i].path_outside = allow_outside;
                self.agents[i].outside_source = source;
                self.agents[i].maneuver = maneuvers::Maneuver::None;
            }
        }
    }

    /// Scripted groups retain their own house declarations.
    pub fn script_attack(&mut self, side: u8, ids: &[u32], target: u32) {
        self.script_attack_target(side, ids, ScriptTarget::Contact(target));
    }

    pub fn script_attack_target(&mut self, side: u8, ids: &[u32], target: ScriptTarget) {
        if !self.campaign || self.winner.is_some() {
            return;
        }
        let Some(ti) = self.index_of(target.id()) else {
            return;
        };
        if !self.units[ti].has_combat_position() {
            return;
        }
        self.issue_team_attack(side, ids, target, ti);
    }

    fn issue_team_attack(&mut self, side: u8, ids: &[u32], target: ScriptTarget, ti: usize) {
        self.order_ids.clear();
        for &id in ids {
            if let Some(i) = self.index_of(id) {
                let u = self.units[i];
                // A script's attack line leaves members that are walking into a
                // building to finish their visit.
                if u.side == side
                    && u.has_combat_position()
                    && self.script_weapon_target(i, ti, target)
                    && !(self.campaign && self.entering_structure(i))
                {
                    self.order_ids.push(id);
                }
            }
        }
        self.order_ids.sort_unstable();
        self.order_ids.dedup();
        if self.order_ids.is_empty() {
            return;
        }
        self.cancel_boarding_for_orders();
        // Index walk: cancel only the body field (no &order_ids + &mut self).
        for n in 0..self.order_ids.len() {
            let id = self.order_ids[n];
            if let Some(i) = self.index_of(id) {
                turret::cancel_body_turning(&mut self.agents[i].body);
                self.interrupt_watch(i);
                if self.script_hostile_fire(i, ti, target) {
                    self.assign_explicit_attack(i, target.id());
                } else {
                    let target = target.id();
                    self.assign_attack_order(i, Order::Repair { target });
                    self.agents[i].explicit_fire = Some(ExplicitFire::ScriptRepair);
                }
            }
        }
    }

    /// Campaign script stop for living units of `side`.
    pub fn script_stop(&mut self, side: u8, ids: &[u32]) {
        if !self.campaign || self.winner.is_some() {
            return;
        }
        self.issue_team_stop(side, ids);
    }

    /// Dissolving the team does not revoke the individual landing routes.
    pub fn disband_team(&mut self, side: u8, ids: &[u32]) {
        if self.campaign && self.winner.is_none() {
            self.reset_team_orders(side, ids, false, true);
        }
    }

    /// A timed script guard replaces navigation with local sentry duty.
    /// The team owns the countdown, each member owns its weapon and scan.
    pub fn script_guard(&mut self, side: u8, ids: &[u32]) {
        if !self.campaign || self.winner.is_some() {
            return;
        }
        self.reset_team_orders(side, ids, true, false);
    }

    fn issue_team_stop(&mut self, side: u8, ids: &[u32]) {
        self.reset_team_orders(side, ids, false, false);
    }

    fn reset_team_orders(&mut self, side: u8, ids: &[u32], guard: bool, disband: bool) {
        self.order_ids.clear();
        for &id in ids {
            if let Some(i) = self.index_of(id) {
                let u = self.units[i];
                if u.side == side && u.has_combat_position() && !(disband && self.drop_rally_at(i))
                {
                    self.order_ids.push(id);
                }
            }
        }
        self.order_ids.sort_unstable();
        self.order_ids.dedup();
        if self.order_ids.is_empty() {
            return;
        }
        self.reset_order_context(if guard {
            OrderReset::TeamWait
        } else {
            OrderReset::Stop
        });
        self.cancel_engineer_for_orders();
        let n = self.order_ids.len();
        for k in 0..n {
            let id = self.order_ids[k];
            if let Some(i) = self.index_of(id) {
                self.agents[i].waiting_harvest = false;
                // A scripted mission replacement explicitly releases Sleep.
                self.agents[i].sleeping = false;
                turret::cancel_body_turning(&mut self.agents[i].body);
                self.agents[i].order = Order::Idle;
                self.agents[i].retaliate = false;
                self.agents[i].path_outside = false;
                self.clear_maneuver(i);
                self.settle_hover(i);
                if guard && self.can_watch_area(i) && !self.agents[i].worker {
                    // Stop can silence a hovering sentry. A team on guard
                    // remains able to engage even after its script expires.
                    self.agents[i].scan.hover_stopped = false;
                    if let Some(rate) = self.infantry_guard_ticks {
                        self.agents[i].ground_guard =
                            Some(targeting::GroundGuard::scripted(rate, self.agents[i].order));
                        if !self.infantry_flight_leg(i) {
                            self.agents[i].scan.visit = self.tick.saturating_add(1);
                        }
                        self.set_sentry_post(i, None);
                    }
                }
            }
        }
    }

    /// Whether the unit currently holds an idle order (`false` if missing).
    pub fn order_idle(&self, id: u32) -> bool {
        match self.index_of(id) {
            Some(i) => matches!(self.agents[i].order, Order::Idle),
            None => false,
        }
    }

    /// Whether a computer house can give the unit a task. A guard on its way
    /// to a post has none.
    pub fn free_for_task(&self, id: u32) -> bool {
        self.index_of(id)
            .is_some_and(|i| self.agents[i].order == Order::Idle || self.walking_to_post(i))
    }

    /// A demolition approach is still an attack command for a mixed squad.
    pub fn approaches_for_demolition(&self, id: u32, target: u32) -> bool {
        self.attack_pointer(&[id], target) == Some(MemberAction::Sabotage)
    }

    /// Read-only explicit living-player Move / Attack target.
    ///
    /// Returns the scattered Move cell or Attack target id actually stored on the
    /// agent. Idle, auto Guard, non-player, dead, ended battles, missing ids, and
    /// Attack orders whose target is missing or dead yield `None`. Does not mutate.
    pub fn player_order_target(&self, id: u32) -> Option<OrderTarget> {
        if self.winner.is_some() {
            return None;
        }
        let i = self.index_of(id)?;
        if !self.player_controls_at(i) {
            return None;
        }
        match self.agents[i].order {
            Order::Move { .. } if self.agents[i].maneuver == maneuvers::Maneuver::GuardMove => {
                self.commanded_post(i)
            }
            Order::Move { .. }
                if matches!(
                    self.agents[i].maneuver,
                    maneuvers::Maneuver::C4Retreat { .. }
                ) =>
            {
                None
            }
            Order::Attack { .. } if self.agents[i].maneuver == maneuvers::Maneuver::C4Planted => {
                None
            }
            Order::Move { x, y } => Some(OrderTarget::Move { x, y }),
            Order::AttackGround { x, y, .. } => Some(OrderTarget::AttackGround { x, y }),
            Order::Repair { target } => {
                let ti = self.index_of(target)?;
                self.repair_weapon(i, ti)
                    .map(|_| OrderTarget::Repair { target })
            }
            Order::Attack { target } => {
                let ti = self.index_of(target)?;
                if !self.units[ti].has_combat_position() {
                    return None;
                }
                if self.c4_pair(i, ti) {
                    return Some(OrderTarget::Approach { target });
                }
                Some(OrderTarget::Attack { target })
            }
            Order::Idle | Order::AreaUnload | Order::Unfold { .. } | Order::Guard { .. } => None,
        }
    }

    /// Resolve the active object reservation before consulting the path order.
    /// A stationary unit at a door may still be waiting to enter.
    pub fn player_interaction_target(&self, id: u32) -> Option<u32> {
        let i = self.index_of(id)?;
        if self.winner.is_some() || !self.player_controls_at(i) {
            return None;
        }
        let a = &self.agents[i];
        a.engineer_target
            .or(a.garrison_target)
            .or_else(|| self.boarding_destination(id))
            .or_else(|| self.entry_destination(id))
    }

    /// Advance one deterministic simulation tick.
    pub fn tick(&mut self) {
        self.tick_with_environment(|_| {});
    }

    /// Run scheduled world effects after opening this step's event buffers.
    /// A unit destroyed in this phase cannot move or fire later in the step.
    pub fn tick_with_environment(&mut self, apply: impl FnOnce(&mut Self)) {
        self.tick_with_sight(&|_, _, _| true, apply);
    }

    /// Exploration comes from the previous completed world step. Camera,
    /// selection and interpolation never participate in target acquisition.
    pub fn tick_with_sight(
        &mut self,
        explored: &dyn Fn(u8, i32, i32) -> bool,
        apply: impl FnOnce(&mut Self),
    ) {
        self.tick_with_accounts(explored, |world| {
            apply(world);
            |_, _| false
        });
    }

    /// The environment borrows the live ledgers after processing arrivals.
    /// Debit only at a due repair visit, in simulation order, before healing.
    pub fn tick_with_accounts<F: FnMut(RepairAccount, u32) -> bool>(
        &mut self,
        explored: &dyn Fn(u8, i32, i32) -> bool,
        apply: impl FnOnce(&mut Self) -> F,
    ) {
        if self.winner.is_none() {
            let frame = self.tick;
            self.run_tick_tasks(explored, apply);
            // A refresh inside the object pass belongs to the frame being
            // processed. Orders between passes use the completed step count.
            for (_, refresh) in &mut self.base_refreshes {
                if refresh.tick == self.tick {
                    refresh.tick = frame;
                }
            }
        }
    }

    fn tick_cooldowns(&mut self) {
        if self.visit_contact_clocks() {
            return;
        }
        for ui in 0..self.agents.len() {
            if !self.missed_contact_visit(self.units[ui].id) {
                self.tick_agent_clock(ui);
            }
        }
    }

    fn tick_agent_clock(&mut self, ui: usize) {
        self.agents[ui].estimate.visit(self.units[ui].hp, self.tick);
        if !self.agents[ui].search_entered && self.has_playable_mask() {
            self.agents[ui].search_entered = self.reached_search_area(ui);
        }
        if self.units[ui].kind == KIND_BASE {
            self.visit_grid_site(ui);
            self.observe_building_fire(ui);
            self.visit_gate(ui);
        }
        if let Some(turret) = &mut self.agents[ui].turret
            && let Some(turning) = turret.motion_edge(self.units[ui].kind == KIND_BASE)
            && self.units[ui].hp > 0
        {
            self.emit_visual(ui, CombatVisualKind::TurretMotion { turning });
        }
        let deferred = self.deferred_crew_stride(ui);
        self.agents[ui].walk_visited = deferred;
        if self.agents[ui].wing_slots != 0 {
            self.agents[ui].wing_command.admit();
        }
        self.visit_foot_attack_mission(ui);
        // Stride age depends on move_cooldown. Sample before spending it.
        self.remember_drive_target(ui);
        if self.agents[ui].move_cooldown > 0 || self.agents[ui].motion.ramp_history.is_some() {
            self.remember_drive_surface(ui);
        }
        let a = &mut self.agents[ui];
        // Spend last step's impulse before a new contact can be committed.
        a.motion.rock.advance();
        a.ground_handoff = false;
        if a.cooldown > 0 {
            a.cooldown -= 1;
        }
        if !deferred {
            self.advance_move_clock(ui);
        }
    }

    fn advance_move_clock(&mut self, ui: usize) {
        let a = &mut self.agents[ui];
        if a.move_cooldown > 0 {
            a.move_cooldown -= 1;
            if let Some(walk) = &mut a.motion.walk {
                walk.advance();
                if a.move_cooldown == 0 {
                    let unit = &self.units[ui];
                    walk.land(a.order, (unit.x, unit.y));
                }
            }
            if a.motion.wall_crossing {
                self.check_wall_crossing(ui);
            }
        }
    }

    /// Local hold-fire for combatants when [`Battle::set_base_ai`] is on.
    /// Keeps Move orders; only Idle armed non-workers pick in-range hostiles.
    /// Without skirmish AI (or in campaign), player defense bases with real weapons
    /// and braced infantry still self-defend; campaign turret tanks with a bound
    /// primary may also local-guard. Other units keep the base_ai gate.
    fn base_defense(&mut self) {
        // Spread-out mission clocks make only a fraction of the roster
        // due per step. The estimate affects scheduling alone.
        let expected = self.units.len() / usize::from(self.targeting_delay.max(1));
        if self.base_ai && !self.campaign && rera21_parallel::split_roster(expected) {
            let mut blocks = core::mem::take(&mut self.defense_blocks);
            rera21_parallel::for_each_chunk(self.units.len(), &mut blocks, |range, block| {
                block.observe(self, range);
            });
            for block in &blocks {
                self.apply_defense(block.rows(), Some(block));
            }
            self.defense_blocks = blocks;
        } else {
            self.apply_defense(0..self.units.len(), None);
        }
    }

    fn apply_defense(
        &mut self,
        rows: core::ops::Range<usize>,
        block: Option<&targeting::DefenseBlock>,
    ) {
        let full_base_ai = self.base_ai && !self.campaign;
        for ui in rows {
            let agent = &self.agents[ui];
            if self.targeting_delay != 0
                && agent.order == Order::Idle
                && agent.scan.waiting_for_guard(
                    self.tick,
                    self.units[ui].kind == KIND_BASE || agent.building_guard.is_some(),
                )
            {
                continue;
            }
            // Noncombat service missions run even without autonomous targeting.
            if self.agents[ui].building_guard.is_some() && !self.has_weapon(ui) {
                if self.tick >= self.agents[ui].scan.visit {
                    self.building_visits.push(self.units[ui].id);
                }
                continue;
            }
            let side = self.units[ui].side;
            // An authored defense follows its house's treaties even if
            // the map groups it under an allied or neutral display side.
            let house_defense = self.campaign
                && matches!(side, SIDE_ALLY | SIDE_NEUTRAL)
                && self.units[ui].kind == KIND_BASE
                && self.controlling_house(ui).is_some();
            if !self.is_combatant(side) && !house_defense {
                continue;
            }
            if self.units[ui].hp <= 0 || self.agents[ui].worker {
                continue;
            }
            if self.agents[ui].sleeping || self.timed_hunter(ui) {
                continue;
            }
            if self.units[ui].kind == KIND_BASE
                && matches!(
                    self.agents[ui].order,
                    Order::Guard { .. } | Order::Attack { .. }
                )
            {
                self.check_interceptor_supply(ui);
                // The target may walk out of reach during a turn or reload.
                // A fixed mount cannot convert the order into an approach.
                if let Order::Attack { target } | Order::Guard { target } = self.agents[ui].order
                    && self.weapon_powered(ui)
                    && !self.building_up(ui)
                    && self
                        .index_of(target)
                        .is_none_or(|ti| !self.attack_order_allowed(ui, ti))
                {
                    self.release_weapon_contact(ui);
                    let agent = &mut self.agents[ui];
                    agent.explicit_fire = None;
                    agent.scan.ordered();
                    agent.scan.visit = self.tick.saturating_add(1);
                }
            }
            if !matches!(self.agents[ui].order, Order::Idle) {
                continue;
            }
            if !full_base_ai {
                // Player turrets / psychic bases and deployed infantry still guard.
                // Campaign-only: idle land tanks with a turret and rules-bound
                // primary may local-guard. Bare sim (no campaign / no base_ai)
                // must not re-lock Stop / Idle / fog seeds via this path.
                // Unbound units must not auto-fire with kind-default synthetic guns.
                // TODO(compat): full passive gate also checks opportunity-fire task
                // locks, ammo / manual-reload, and mission commit; wire when those
                // fields exist on Agent.
                // TODO(compat): campaign infantry and non-turret units still need
                // full mission / target gates (including default ThreatPosed) before
                // joining this passive path; current KIND_TANK+turret filter is a
                // temporary turret-chain slice, not the complete mechanism.
                let local_guard = (side == SIDE_PLAYER || self.remote_human(side) || house_defense)
                    && (self.is_braced(ui)
                        || (self.units[ui].kind == KIND_BASE
                            && (self.control_primary(&self.agents[ui])
                                || self.agents[ui].spec.is_some()))
                        || self.player_bound_ground_guard(ui));
                if !local_guard {
                    continue;
                }
            }
            if !self.has_weapon(ui) && !self.mends(ui) {
                continue;
            }
            // Finite mind-control slots: skip auto retarget when already full.
            if self.control_primary(&self.agents[ui]) && !self.control_can_auto_acquire(ui) {
                continue;
            }
            if self.schedule_building_visit(ui) {
                continue;
            }
            if let Some(target) = self.passive_target_in(ui, block) {
                self.agents[ui].order = Order::Guard { target };
            }
        }
    }

    /// Campaign player land tank with turret and a configured valid primary.
    /// Excludes air, water, buildings, infantry, non-turret vehicles, and unbound
    /// kind-default synthetics. Bare non-campaign / non-base_ai sim stays out.
    fn player_bound_ground_guard(&self, ui: usize) -> bool {
        if !self.campaign {
            return false;
        }
        let mobility = self.agents[ui].mobility;
        if mobility == MOBILITY_FLY || mobility == MOBILITY_WATER {
            return false;
        }
        if self.units[ui].kind != KIND_TANK {
            return false;
        }
        if self.agents[ui].turret.is_none() {
            return false;
        }
        match self.agents[ui].spec.as_ref() {
            Some(spec) => {
                spec.damage > 0
                    && spec.targets != 0
                    && (spec.range_256 == i32::MAX || spec.range_256 > 0)
            }
            None => false,
        }
    }

    fn enemy_aggression(&mut self) {
        if self.campaign {
            // Campaign: only answer when a player enters local weapon range. No map-wide pulse.
            for ei in 0..self.units.len() {
                if self.units[ei].side != SIDE_ENEMY || self.units[ei].hp <= 0 {
                    continue;
                }
                if self.agents[ei].sleeping || self.timed_hunter(ei) {
                    continue;
                }
                if !matches!(self.agents[ei].order, Order::Idle) {
                    continue;
                }
                if !self.has_weapon(ei) {
                    continue;
                }
                if self.control_primary(&self.agents[ei]) && !self.control_can_auto_acquire(ei) {
                    continue;
                }
                if self.schedule_building_visit(ei) {
                    continue;
                }
                if let Some(target) = self.passive_target(ei)
                    && let Some(ti) = self.index_of(target)
                    && self.can_engage_target(ei, ti)
                {
                    self.agents[ei].order = Order::Attack { target };
                }
            }
            return;
        }
        // A configured skirmish has an owner for recruitment, defence
        // and attack orders. A second timer here would steal its idle units.
        if self.base_ai && self.skirmish_configured() {
            return;
        }
        // Standalone battles without a seat planner retain the legacy driver.
        let aggro_delay = if self.base_ai {
            BASE_AI_AGGRO_TICKS
        } else {
            ENEMY_AGGRO_TICKS
        };
        if self.tick <= aggro_delay {
            return;
        }
        for ei in 0..self.units.len() {
            let side = self.units[ei].side;
            if !self.is_combatant(side)
                || side == SIDE_PLAYER
                || self.remote_human(side)
                || self.units[ei].hp <= 0
            {
                continue;
            }
            if self.agents[ei].worker {
                continue;
            }
            if self.agents[ei].sleeping {
                continue;
            }
            if !matches!(self.agents[ei].order, Order::Idle) {
                continue;
            }
            if !self.has_weapon(ei) {
                continue;
            }
            if self.control_primary(&self.agents[ei]) && !self.control_can_auto_acquire(ei) {
                continue;
            }
            // Base AI: buildings stay local; only mobile combat units map-chase.
            if self.base_ai && !self.unit_mobile(ei) {
                continue;
            }
            let ex = self.units[ei].x;
            let ey = self.units[ei].y;
            let Some(target) = self.nearest_hostile_living(side, ex, ey, Some(ei)) else {
                continue;
            };
            self.agents[ei].order = Order::Attack { target };
        }
    }

    fn player_retaliation(&mut self) {
        for pi in 0..self.units.len() {
            if (self.units[pi].side != SIDE_PLAYER && !self.remote_human(self.units[pi].side))
                || self.units[pi].hp <= 0
            {
                continue;
            }
            if !self.agents[pi].retaliate {
                continue;
            }
            if self.agents[pi].sleeping {
                self.agents[pi].retaliate = false;
                continue;
            }
            if !matches!(self.agents[pi].order, Order::Idle) {
                self.agents[pi].retaliate = false;
                continue;
            }
            if !self.has_weapon(pi) {
                self.agents[pi].retaliate = false;
                continue;
            }
            if self.control_primary(&self.agents[pi]) && !self.control_can_auto_acquire(pi) {
                self.agents[pi].retaliate = false;
                continue;
            }
            // The hit itself may name an attacker that is out of the unit's
            // power. Then only a contact in reach takes it from its post.
            if let Some(target) = self.nearest_hostile_in_weapon_range(pi) {
                self.agents[pi].order = Order::Guard { target };
            }
            self.agents[pi].retaliate = false;
        }
    }

    #[cfg(test)]
    fn resolve_movement(&mut self) {
        self.resolve_movement_with_accounts(&mut |_, _| false);
    }

    fn resolve_movement_with_accounts(&mut self, debit: &mut DebitRepair<'_>) {
        // Occupancy is maintained across moves; rebuild only when marked dirty.
        self.ensure_occupancy();
        self.release_serviced_vehicles();
        if self.vehicle_columns.is_empty() {
            self.begin_march_batch();
            self.resolve_movers_with_accounts(0..self.units.len(), false, debit);
            self.end_march_batch();
            return;
        }
        // Snapshot the visit permutation before the first reservation
        // mutates the column. Members compete head first for their first
        // stride, retaining every unrelated unit's visit and every clock.
        let mut visits = core::mem::take(&mut self.column_visits);
        for members in self.vehicle_columns.values() {
            // Each reinforcement enters head first. Earlier waves depart
            // before the next action delivered at the same entrance.
            for wave in members.chunk_by(|&a, &b| self.column_wave(a) == self.column_wave(b)) {
                visits.extend(wave.iter().copied().zip(wave.iter().rev().copied()));
            }
        }
        visits.sort_unstable();
        let mut next = 0;
        for &(slot, mark) in &visits {
            self.resolve_movers_with_accounts(next..slot as usize - 1, false, debit);
            self.resolve_movers_with_accounts(mark as usize - 1..mark as usize, false, debit);
            next = slot as usize;
        }
        self.resolve_movers_with_accounts(next..self.units.len(), false, debit);
        visits.clear();
        self.column_visits = visits;
    }

    // An immediate locomotor visit reserves a sub-cell during the mission,
    // before its next deadline is drawn. Both paths share collision checks,
    // bridge membership, occupation, route advancement and stride timing.
    fn resolve_movers(&mut self, movers: core::ops::Range<usize>, immediate: bool) {
        self.resolve_movers_with_accounts(movers, immediate, &mut |_, _| false);
    }

    fn resolve_movers_with_accounts(
        &mut self,
        movers: core::ops::Range<usize>,
        immediate: bool,
        debit: &mut DebitRepair<'_>,
    ) {
        for ui in movers {
            if core::mem::take(&mut self.agents[ui].walk_visited)
                || self.units[ui].hp <= 0
                || self.offline_at(ui)
                || self.chrono_frozen(ui)
                || self.missed_contact_visit(self.units[ui].id)
            {
                continue;
            }
            if self.agents[ui].mobility == MOBILITY_FLY
                && self.advance_fixed_wing_with_accounts(ui, debit)
            {
                continue;
            }
            if !self.unit_mobile(ui) {
                continue;
            }
            // War-factory delivery drives its own lane steps; keep any player order.
            if self.factory_delivering(ui) {
                continue;
            }
            if self.has_hover_travel(ui) && self.advance_hover(ui) {
                continue;
            }
            if self.agents[ui].motion.sail.needs_update() && self.advance_ship(ui) {
                continue;
            }
            // Hovercraft and variable-speed drives have paid for this step.
            self.arrive_crush_stride(ui);
            if self.agents[ui].stance.is_some()
                && self.transitioning_on_foot(ui)
                && !self.continuing_foot_approach(ui)
            {
                continue;
            }
            // Keep the mission interval and destination sub-cell choices
            // adjacent in the object visit, even when orders overlap.
            if self.agents[ui].maneuver == maneuvers::Maneuver::WalkMove {
                self.visit_walk_move(ui);
            }
            if self.agents[ui].ingress_visit != 0 && !self.visit_ingress(ui) {
                continue;
            }
            let exit = self.advance_drive_path(ui);
            // A spontaneous scatter can reserve the next walking spot on
            // arrival. The walk update was spent reaching this spot, so only
            // a later visit may advance the next stride. A queued movement
            // order, including a directed escape, waits for its normal turn.
            let arrived = self.tick != 0 && self.agents[ui].motion.walk_arrival == self.tick;
            let reserve_only =
                arrived && immediate && self.agents[ui].maneuver == maneuvers::Maneuver::GuardMove;
            if self.waiting_for_drive_turn(ui)
                || self.agents[ui].move_cooldown > 0
                || (arrived && !reserve_only)
            {
                continue;
            }
            if self.agents[ui].motion.track.retry.is_some() {
                if self.approach_waiting(ui) {
                    continue;
                }
                self.agents[ui].motion.track.retry = None;
            }
            if self.agents[ui].motion.jet != 0 && self.advance_rotor_move(ui) {
                continue;
            }
            if self.agents[ui].motion.jet != 0 && !self.jumpjet_can_travel(ui) {
                continue;
            }
            let station = if self.agents[ui].motion.parked_guard {
                self.jumpjet_station(ui)
            } else {
                None
            };
            let mut coasting = false;
            let mut immediate_walk = immediate && !reserve_only;
            let goal = match self.agents[ui].order {
                _ if station.is_some() => station,
                _ if exit.is_some() => exit,
                Order::Move { x, y } => Some((x, y)),
                Order::Guard { target } if self.is_area_watch(ui) && self.mends(ui) => {
                    self.repair_destination(ui, target)
                }
                Order::Attack { target } | Order::Guard { target } => {
                    let guard = matches!(self.agents[ui].order, Order::Guard { .. });
                    let braced = self.is_braced(ui);
                    let Some(ti) = self.index_of(target) else {
                        self.drop_attack_target(ui);
                        continue;
                    };
                    if !self.units[ti].has_combat_position() {
                        self.drop_attack_target(ui);
                        continue;
                    }
                    if guard && self.mends(ui) {
                        self.agents[ui].firing_goal = None;
                        if !self.mends_from_here(ui, ti) {
                            self.agents[ui].order = Order::Idle;
                        }
                        continue;
                    }
                    if !guard && self.c4_pair(ui, ti) {
                        // Explicit sabotage uses its own entry route, independent of weapon range.
                        let Some(goal) = self.c4_goal(ui, ti) else {
                            continue;
                        };
                        // Only the successful nearby scatter processes its
                        // new destination immediately. Later strides and
                        // directed scatters use normal movement admission.
                        immediate_walk = matches!(
                            self.agents[ui].maneuver,
                            maneuvers::Maneuver::C4Retreat {
                                leg: maneuvers::C4Leg::Sabotage,
                                ..
                            }
                        );
                        Some(goal)
                    } else if !guard && self.charge_weapon_vs(ui, ti) {
                        if !self.charge_action_ready(ui, ti) {
                            self.clear_maneuver(ui);
                            self.agents[ui].order = Order::Idle;
                            continue;
                        }
                        if braced {
                            self.agents[ui].order = Order::Idle;
                            continue;
                        }
                        match self.ivan_chase_goal(ui, ti) {
                            Some(goal) => Some(goal),
                            None => continue,
                        }
                    } else {
                        // Mind-control / team flip: drop chase when the target is no longer hostile.
                        if !self.combat_may_target(ui, ti) && !self.directed_fire(ui, ti) {
                            self.drop_attack_target(ui);
                            continue;
                        }
                        if !self.can_engage_target(ui, ti) {
                            if !self.finish_boarding_approach(ui, ti) {
                                self.drop_attack_target(ui);
                            }
                            continue;
                        }
                        let dist = chebyshev(
                            self.units[ui].x,
                            self.units[ui].y,
                            self.units[ti].x,
                            self.units[ti].y,
                        );
                        if self.in_attack_range(ui, ti, dist)
                            && (braced
                                || self
                                    .pending_hunt_drive(ui, ti, self.agents[ui].firing_goal)
                                    .is_none())
                        {
                            if !self.timed_ground_hunter(ui) && !self.at_guard_firing_cell(ui) {
                                self.agents[ui].firing_goal = None;
                            }
                            if guard || braced || !self.jumpjet_coasts(ui, ti, dist) {
                                continue;
                            }
                            coasting = true;
                        }
                        // Already inside minimum range: stop advancing (do not chase closer).
                        // The attack on an obstacle starts there and has to back off.
                        if self.below_weapon_minimum(ui, ti, dist) && !self.breaches(ui) {
                            continue;
                        }
                        if !guard && !braced && self.abandon_unreachable(ui, ti) {
                            continue;
                        }
                        let patrol = guard && self.is_area_watch(ui) && !braced;
                        if patrol && self.hover_patrol(ui) {
                            // The flight controller owns the route between mission visits.
                            continue;
                        }
                        // A vehicle on passive watch checks reach at the next
                        // search. It can keep tracking without chasing or firing.
                        if guard && !patrol && self.targeting_delay != 0 && self.is_ground_drive(ui)
                        {
                            continue;
                        }
                        if !guard && braced && self.can_pack_for_mission(ui) {
                            self.leave_stance(ui);
                            continue;
                        }
                        if self.agents[ui].close_range
                            && !braced
                            && (!guard || patrol)
                            && self.step_within_reach(ui, ti, immediate_walk)
                        {
                            continue;
                        }
                        if patrol {
                            if self.agents[ui].firing_goal.is_none()
                                && self.guard_plans_drive(ui, ti)
                            {
                                continue;
                            }
                            self.area_destination(ui, ti)
                        } else if braced || (guard && !self.can_leave_underpass(ui, ti)) {
                            self.agents[ui].order = Order::Idle;
                            continue;
                        } else if self.timed_ground_hunter(ui)
                            || matches!(
                                self.agents[ui].maneuver,
                                maneuvers::Maneuver::WaypointReply { .. }
                            )
                        {
                            self.agents[ui]
                                .firing_goal
                                .map(|(x, y)| (i32::from(x), i32::from(y)))
                        } else {
                            self.ordered_firing_destination(ui, ti)
                        }
                    }
                }
                Order::Repair { target } => self.repair_destination(ui, target),
                Order::AttackGround { x, y, scenery } => {
                    if scenery && !self.has_scenery(x, y) {
                        self.release_weapon_contact(ui);
                        continue;
                    }
                    self.ground_firing_destination(ui, x, y)
                }
                Order::Unfold {
                    side,
                    facing,
                    scripted,
                } => {
                    if self.units[ui].side != side || self.is_controlled(self.units[ui].id) {
                        self.agents[ui].order = Order::Idle;
                    } else if !scripted {
                        self.order_bank.unfold_ready.push(self.units[ui].id);
                    } else if self.face_for_unfold(ui, facing) {
                        self.agents[ui].order = Order::Idle;
                    }
                    continue;
                }
                Order::Idle | Order::AreaUnload => None,
            };
            let Some((gx, gy)) = goal else {
                if self.breaches(ui) {
                    self.end_order(ui);
                }
                continue;
            };
            let ux = self.units[ui].x;
            let uy = self.units[ui].y;
            if ux == gx && uy == gy && !self.below_road_goal(ui) {
                if matches!(self.agents[ui].order, Order::Move { .. })
                    && !matches!(
                        self.agents[ui].maneuver,
                        maneuvers::Maneuver::C4Retreat { .. }
                    )
                {
                    self.finish_hunt_drive(ui);
                    self.agents[ui].order = Order::Idle;
                    self.agents[ui].path_outside = false;
                    self.clear_maneuver(ui);
                }
                continue;
            }
            let uid = self.units[ui].id;
            let internal = self.naval_waypoint_inside(ui);
            if internal && self.with_path_playable_gate(true, |b| b.waterway_closed(ui, gx, gy)) {
                continue;
            }
            let restrict = internal
                || !(self.agents[ui].path_outside
                    && matches!(self.agents[ui].order, Order::Move { .. }));
            if self.agents[ui].motion.kind == LocomotorKind::Chrono as u8 {
                let rules = self.chrono;
                self.with_path_playable_gate(restrict, |battle| {
                    battle.chrono_move_to(uid, gx, gy, rules, false)
                });
                continue;
            }
            // The last stride reserves a seat before selecting an interior
            // spot. A queued walker waits on its own side of the building.
            if let Some(target) = self.agents[ui].garrison_target
                && self.wait_for_shelter_seat(ui, target)
            {
                continue;
            }
            // Scaled building ingress: step onto the target footprint without
            // rewriting shared path helpers; ignore only the reserved building's mark.
            let board = self.boarding_step(ui, (gx, gy));
            if matches!(board, Some(transport::BoardingStep::Wait)) {
                continue;
            }
            let boarding_deck = match board {
                Some(transport::BoardingStep::Enter { deck }) => Some(deck),
                _ => None,
            };
            if !self.column_drives.is_empty() && self.column_waiting(uid, (gx, gy)) {
                continue;
            }
            self.ground_path.obstacle = None;
            let mut following = false;
            let mut passing = false;
            let (stepped, entering) = self.with_path_playable_gate(restrict, |b| {
                if let Some(transport::BoardingStep::Approach(x, y)) = board {
                    return (b.next_step_ungated(ux, uy, x, y, uid), false);
                }
                if boarding_deck.is_some() {
                    return (Some((gx, gy)), false);
                }
                if let Some(step) = station {
                    return (Some(step), false);
                }
                if let Some(step) = exit {
                    return (Some(step), false);
                }
                if let Some(target) = b.agents[ui].facility_ingress {
                    return b.facility_step(ui, target, &mut immediate_walk);
                }
                if let Some(target) = b.agents[ui].engineer_target
                    && let Some(step) = b.service_approach_step(ui, target)
                {
                    return (Some(step), false);
                }
                match b.building_ingress_step(ui) {
                    Some(n) => (Some(n), true),
                    None => {
                        b.column_probe = b.drive_probe(ui);
                        passing = b.probing_pass();
                        following = matches!(b.column_probe, Some(vehicle_column::Probe::Move(_)));
                        let step = b.next_step_ungated(ux, uy, gx, gy, uid);
                        b.column_probe = None;
                        (step, false)
                    }
                }
            });
            if let Some((nx, ny)) = stepped {
                if passing {
                    self.wait_for_leader(ui);
                    continue;
                }
                let (dx, dy) = routes::cell_step_delta((ux, uy), (nx, ny));
                let to = self.cell_index(nx, ny);
                // A follower may turn while waiting. Once aligned, let the
                // leader release its reservation before preparing a stride.
                if following
                    && let Some(cell) = to
                    && self.following_blocked(ui, cell, (dx, dy))
                    && !self.loco_facing_blocks(ui, dx, dy)
                {
                    // A turn in place can outlast the opening chosen at
                    // handoff. Recheck the route on the first blocked visit.
                    let turned = self.occ[cell] != 0
                        && self.agents[ui].way.traffic_until.is_none()
                        && self.agents[ui].motion.track.handoff_tick < self.tick;
                    if turned && self.has_traffic_route(uid) {
                        self.ground_path.discard_route(uid);
                    }
                    let retry = self.retry_blocked_pass(uid) && turned;
                    self.with_path_playable_gate(restrict, |b| {
                        b.replan_traffic_handoff(ui, (gx, gy), retry);
                    });
                    self.wait_for_leader(ui);
                    continue;
                }
                if self.agents[ui].way.arrival_turn.is_some()
                    && self.finish_blocked_turn(ui, (dx, dy), (gx, gy))
                {
                    continue;
                }
                // DriveLocomotor: hold the cell until the bound hull faces the step.
                // Hovering sentries can strafe while facing their target.
                if station.is_none() && !self.prepare_drive_step(ui, dx, dy) {
                    if self.following_ground_step() == Some((gx, gy))
                        && self.fixed_ground_drive(ui)
                        && self.directed_move(ui)
                        && !self.unit_on_bridge(uid)
                    {
                        self.agents[ui].way.arrival_turn = Some((dx as i8, dy as i8));
                    }
                    self.defer_blocked_approach(ui, (gx, gy));
                    continue;
                }
                let from = self.cell_index(ux, uy);
                if self.agents[ui].firing_goal.is_some()
                    && let Some(cell) = to
                    && let Some(oi) = self.occ[cell].checked_sub(1)
                    && !(self.last_path_on_bridge() && self.high_deck_at(cell))
                    && self.is_ground_drive(ui)
                    && self.firing_traffic(ui, oi as usize)
                {
                    continue;
                }
                if !self.column_drives.is_empty()
                    && let Some(cell) = to
                    && self.wait_for_column_traffic(ui, cell, (gx, gy))
                {
                    continue;
                }
                let infantry = self.units[ui].kind == KIND_INFANTRY
                    && self.agents[ui].mobility != MOBILITY_FLY;
                // Only a ground path produces an arrival layer. Direct doorway
                // and aircraft steps must never inherit another mover's result.
                let on_bridge = boarding_deck.unwrap_or_else(|| {
                    !entering
                        && exit.is_none()
                        && station.is_none()
                        && self.agents[ui].mobility != MOBILITY_FLY
                        && self.last_path_on_bridge()
                        && self
                            .terrain_grid()
                            .and_then(|g| g.get(nx, ny))
                            .is_some_and(|c| c.has_bridge())
                });
                let ordinary =
                    !entering && exit.is_none() && station.is_none() && boarding_deck.is_none();
                // A soldier who enters the gate itself, to blow it up or to
                // repair it, steps onto the closed gate.
                let gate = to
                    .filter(|&cell| !entering && (!on_bridge || !self.high_deck_at(cell)))
                    .and_then(|cell| self.request_gate(ui, cell));
                if gate == Some(false) {
                    continue;
                }
                let walk = if self.is_walking_infantry(ui) {
                    let Some(leg) =
                        self.walking_leg(ui, (nx, ny), on_bridge, boarding_deck.is_some())
                    else {
                        continue;
                    };
                    Some(leg)
                } else {
                    None
                };
                // Both edges of a rolling turn can enter a prize cell. The
                // walker must also have obtained an actual landing spot.
                if (ordinary || exit.is_some())
                    && !on_bridge
                    && self.agents[ui].mobility != MOBILITY_FLY
                    && self.crate_stops_stride(ui, nx, ny)
                {
                    let motion = &mut self.agents[ui].motion;
                    motion.track = Default::default();
                    motion.pace = 0;
                    motion.carry = 0;
                    motion.flags &= !FLAG_STEP_PENDING;
                    continue;
                }
                let on_ground = ordinary && !on_bridge;
                let wall_leg = self.prepare_wall_leg(ui, (nx, ny), on_ground);
                if !entering && exit.is_none() && !wall_leg {
                    self.admit_drive_bend(ui, (nx, ny));
                }
                // Release from-sub before vacating the layer mark so stayers promote.
                if infantry {
                    self.infantry_release_at(uid, ux, uy);
                }
                if let (Some(f), Some(t)) = (from, to) {
                    let mode = self.agents[ui].mobility;
                    let mark = (ui as u32).saturating_add(1);
                    if f != t
                        && self.units[ui].kind == KIND_TANK
                        && matches!(mode, MOBILITY_LAND | MOBILITY_AMPHIBIOUS)
                    {
                        self.agents[ui].ground_handoff = true;
                        if self.layer_mark(f, mode) == mark
                            && !self.vehicle_columns.contains_key(&f)
                        {
                            self.order_bank.vacated_ground.push((f, uid));
                        }
                    }
                    let upper = on_bridge && self.high_deck_at(t);
                    let (crush, probe) = if !infantry && mode != MOBILITY_FLY && !entering {
                        if self.deck_mark(t, upper) == 0 {
                            let profile = self.unit_crush_profile(ui);
                            (false, profile.crusher || profile.omni_crusher)
                        } else {
                            (self.can_crush_cell(ui, t, upper), false)
                        }
                    } else {
                        (false, false)
                    };
                    let wall = on_ground && self.can_crush_wall_at(ui, nx, ny);
                    self.agents[ui].motion.crush_layer = (crush || wall).then_some(upper);
                    self.agents[ui].motion.crush_probe = (probe && !wall).then_some(upper);
                    self.occ_vacate_ground(f, mode, mark);
                    if boarding_deck.is_some() {
                        // The host keeps its solid mark. Only the passenger's
                        // sub-cell is reserved during the last walking stride.
                    } else if upper {
                        let deck = self.deck_traffic.entry(t).or_default();
                        if crush {
                            deck.covered = deck.id;
                        }
                        deck.id = uid;
                    } else {
                        let cur = self.layer_mark(t, mode);
                        let soft_inf = cur != 0
                            && cur != mark
                            && infantry
                            && self.mark_is_living_infantry(cur);
                        let soft_shelter =
                            cur != 0 && cur != mark && self.building_ingress_covers_mark(ui, cur);
                        let crew_door = cur != 0
                            && cur != mark
                            && infantry
                            && self
                                .depot_on(t)
                                .is_some_and(|depot| self.crew_may_cross(depot, t, uid));
                        let driveway = cur != 0
                            && cur != mark
                            && !infantry
                            && self.vehicle_lane((cur - 1) as usize, t, uid);
                        if crush
                            || soft_inf
                            || soft_shelter
                            || crew_door
                            || driveway
                            || gate == Some(true)
                        {
                            // Keep prior infantry / target shelter under cover.
                            self.occ_covered.entry(t).or_insert(cur);
                        }
                        self.set_layer_mark(t, mode, mark);
                    }
                }
                self.write_bridge_flag(ui, on_bridge);
                if self.agents[ui].motion.jet != 0 {
                    // A zero-rate heading change can bypass the ground turn hook.
                    self.agents[ui].motion.from_x = ux as i16;
                    self.agents[ui].motion.from_y = uy as i16;
                }
                self.units[ui].x = nx;
                self.units[ui].y = ny;
                self.agents[ui].way.traffic_until = None;
                self.agents[ui].way.arrival_turn = None;
                // Claim destination sub-cell before on_cell_entered (path tiles sync).
                if infantry {
                    let _ = self.infantry_claim_at(uid, nx, ny, walk.map(|leg| leg.spot));
                }
                if station.is_none() {
                    self.note_turret_body_step(ui, dx, dy);
                }
                if walk.is_some()
                    || self.agents[ui].facility_ingress.is_some()
                    || self.has_traffic_route(uid)
                {
                    self.consume_ground_step(ui);
                }
                self.agents[ui].move_cooldown = match walk {
                    Some(leg) => self.commit_walk(ui, leg, immediate_walk, (nx, ny) != (gx, gy)),
                    None => self.commit_travel_stride(ui, dx != 0 && dy != 0, coasting),
                };
                if self.agents[ui].motion.wall_crossing {
                    self.check_wall_crossing(ui);
                }
                self.arrive_crush_stride(ui);
                if !self.has_hover_travel(ui)
                    && !self.agents[ui].motion.sail.underway()
                    && !matches!(
                        self.agents[ui].maneuver,
                        maneuvers::Maneuver::C4Retreat { .. } | maneuvers::Maneuver::WalkMove
                    )
                    && matches!(self.agents[ui].order, Order::Move { x, y } if x == nx && y == ny)
                    && !self.finishing_hunt_drive(ui)
                {
                    self.agents[ui].order = Order::Idle;
                    self.agents[ui].path_outside = false;
                    // The last cell is reserved before its visible stride
                    // ends. Preserve a running bend through that last stride.
                    if self.is_ground_drive(ui) {
                        self.agents[ui].maneuver = maneuvers::Maneuver::None;
                    } else {
                        self.clear_maneuver(ui);
                    }
                }
            } else if let Some(ti) = self.ground_path.obstacle.take() {
                self.attack_obstacle(ui, ti, (gx, gy));
            } else if matches!(self.agents[ui].order, Order::Move { .. }) {
                // A reserved contact cannot settle in a formation slot.
                if self.agents[ui].facility_ingress.is_some() {
                    continue;
                }
                let ordered = self.follows_order(ui);
                let (open, closed) = self.with_path_playable_gate(restrict, |b| {
                    let open = b.nearest_open_toward(gx, gy, uid);
                    let closed = if ordered {
                        b.closed_order(ui, open.unwrap_or((gx, gy)))
                    } else {
                        b.sealed_water_order(ui, gx, gy)
                    };
                    (open, closed)
                });
                if closed && ordered {
                    self.end_order(ui);
                    continue;
                }
                // The goal lies behind a structure. A place near it in a
                // straight line is on the wrong side.
                if ordered && self.waits_at_structure(ui) {
                    continue;
                }
                // Unreachable / blocked: settle near the order cell; keep far Move
                // and all Attack/Guard for retry. Temporary far blocks must not drop orders.
                let on_open = closed || open == Some((ux, uy));
                let dist = chebyshev(ux, uy, gx, gy);
                let driving = self.is_ground_drive(ui);
                if driving && self.wait_for_friendly_traffic(ui, gx, gy) {
                    // A search with no path head must respect the same
                    // traffic deadline as a blocked first step.
                    if !self.directed_move(ui) {
                        continue;
                    }
                    if self.may_wait_for_leader(ui) {
                        self.wait_for_leader(ui);
                        continue;
                    }
                }
                let near = if driving {
                    self.drive_can_settle(ui, gx, gy)
                } else {
                    dist <= 4
                };
                if !near
                    && ordered
                    && self.fixed_ground_drive(ui)
                    && self.with_path_playable_gate(restrict, |b| {
                        b.request_drive_clearance(ui, (gx, gy))
                    })
                {
                    continue;
                }
                // A blocked drive already within the stopping radius is
                // complete. Picking another slot first can send it around
                // the entire group to reach the opposite side.
                let settle_here = driving && ordered && near;
                if !on_open && !settle_here && dist <= 7 && !self.finishing_hunt_drive(ui) {
                    let slot = self.with_path_playable_gate(restrict, |b| {
                        b.nearby_slot((ux, uy), (gx, gy), uid)
                    });
                    if let Some((sx, sy)) = slot {
                        self.agents[ui].order = Order::Move { x: sx, y: sy };
                        continue;
                    }
                }
                if (on_open && !driving) || near {
                    self.agents[ui].order = Order::Idle;
                    self.agents[ui].path_outside = false;
                    self.clear_maneuver(ui);
                }
            }
        }
    }

    /// Only uninterrupted aim on the same target advances the action.
    /// The combat pass takes the prior request before testing eligibility.
    fn infantry_release_ready(
        &mut self,
        ui: usize,
        target: u32,
        prior: (u32, u32),
        delay: u16,
    ) -> bool {
        Self::infantry_fireup_ready(&mut self.agents[ui].scan, self.tick, target, prior, delay)
    }

    fn infantry_fireup_ready(
        scan: &mut targeting::PassiveScan,
        tick: u32,
        target: u32,
        prior: (u32, u32),
        delay: u16,
    ) -> bool {
        let due = if prior.0 == target && prior.1 >= tick {
            prior.1
        } else {
            tick.saturating_add(u32::from(delay))
        };
        scan.firing_at_id = target;
        scan.fire_at = due;
        due == tick
    }

    fn collect_shot(&mut self, ui: usize, to: u32, tx: i32, ty: i32) {
        self.shot_buf.push(Shot {
            effect: Default::default(),
            from: self.units[ui].id,
            to,
            x: self.units[ui].x,
            y: self.units[ui].y,
            tx,
            ty,
            tick: self.tick,
            flight: 0,
            style: 0,
            anim: [0; 16],
            beam: None,
            slot: 0,
            yaw32: 0,
            hull_yaw32: 0,
        });
    }

    /// Complete one weapon visit in scenario order. The pending projectile
    /// remains in the normal impact queue. The main pass handles other actors.
    fn visit_weapon_release(&mut self, ui: usize) {
        if self.agents[ui].scan.visited_release || self.missed_contact_visit(self.units[ui].id) {
            return;
        }
        self.check_bursts_in(ui..ui + 1);
        self.advance_spin_in(ui..ui + 1);
        self.aim_weapons_in(ui..ui + 1);
        let prior = self.shot_buf.len();
        self.collect_actor_shot(ui);
        self.fire_collected_shots(prior);
        self.agents[ui].scan.visited_release = true;
    }

    fn resolve_combat(&mut self) {
        // Collect remaining requests in id order without dispatching twice.
        let prior = self.shot_buf.len();
        for ui in 0..self.units.len() {
            if core::mem::take(&mut self.agents[ui].scan.visited_release) {
                continue;
            }
            self.collect_actor_shot(ui);
        }
        self.fire_collected_shots(prior);
        self.expire_prism_charges();
    }

    fn collect_actor_shot(&mut self, ui: usize) {
        // A lost target, disabled unit or failed aim check interrupts the action.
        let (previous_action, previous_slot) = if self.units[ui].kind == KIND_INFANTRY {
            let scan = &mut self.agents[ui].scan;
            let action = (
                core::mem::take(&mut scan.firing_at_id),
                core::mem::take(&mut scan.fire_at),
            );
            (action, scan.discharge_slot.take())
        } else {
            ((0, 0), None)
        };
        if self.units[ui].hp <= 0
            || self.agents[ui].motion.bridge_fall != 0
            || self.parachuting_at(ui)
        {
            return;
        }
        if self.offline_at(ui) || self.chrono_frozen(ui) || self.grip_blocks_action(ui) {
            return;
        }
        if self.agents[ui].motion.jet != 0 && self.changing_deployment(ui) {
            return;
        }
        if self.agents[ui].stance.is_some()
            && self.transitioning_on_foot(ui)
            && !(self.is_braced(ui) && matches!(self.agents[ui].order, Order::Guard { .. }))
        {
            return;
        }
        // Frenzy overrides passive house orders for its duration.
        let passive = match self.units[ui].side {
            SIDE_ALLY => !self.campaign || self.controlling_house(ui).is_none(),
            SIDE_NEUTRAL => !self.map_owner_fights(ui),
            _ => false,
        };
        if passive && !self.is_berserk(self.units[ui].id) {
            return;
        }
        // Delivering factory products skip opportunity / ordered fire.
        if self.factory_delivering(ui) {
            return;
        }
        let flight_infantry =
            self.units[ui].kind == KIND_INFANTRY && self.agents[ui].motion.jet != 0;
        if self.agents[ui].area_pending {
            if self.area_winding_up(ui) {
                return;
            }
            self.agents[ui].area_pending = false;
            if self.agents[ui].cooldown == 0 && self.agents[ui].area_slot.is_some() {
                let u = self.units[ui];
                self.collect_shot(ui, u.id, u.x, u.y);
            }
            return;
        }
        // The timed area action owns the whole stance, including the interval
        // after its pulse. The primary weapon resumes once the stance ends.
        if self.timed_area_deployed(ui) {
            return;
        }
        // A walker answering a hit on a scripted march still has to plant
        // its feet. Weapons capable of firing on the move are unaffected.
        let a = &self.agents[ui];
        if a.move_cooldown != 0
            && !a.opportunity_fire
            && matches!(a.maneuver, maneuvers::Maneuver::WaypointReply { .. })
            && self.is_walking_infantry(ui)
        {
            return;
        }
        let target = match self.weapon_order(ui) {
            // A reservation is not a firing position until the walker arrives.
            Order::Guard { .. }
                if self.agents[ui].move_cooldown != 0
                    && self.is_walking_infantry(ui)
                    && !self.agents[ui].opportunity_fire =>
            {
                return;
            }
            Order::AttackGround { x, y, scenery } => {
                if scenery && !self.has_scenery(x, y) {
                    self.release_weapon_contact(ui);
                    return;
                }
                self.collect_ground_shot(ui, x, y, previous_action, previous_slot);
                return;
            }
            Order::Attack { target } | Order::Guard { target } | Order::Repair { target } => target,
            _ => return,
        };
        let Some(ti) = self.index_of(target) else {
            self.release_weapon_contact(ui);
            return;
        };
        if !self.units[ti].has_combat_position() {
            self.release_weapon_contact(ui);
            return;
        }
        // Sustained actions own one live channel. Re-firing creates duplicate
        // effects and a second projectile while the first is still tracking.
        if self.holding_magnet(self.units[ui].id, target)
            || self.temporal_target(self.units[ui].id) == Some(target)
            || self
                .drain_links()
                .any(|link| link == (self.units[ui].id, target))
        {
            return;
        }
        // Restorative fire has an independent relation and ammunition gate.
        if self.mending(ui) {
            if self.repair_fire_ready(ui, ti) {
                let (tx, ty) = (self.units[ti].x, self.units[ti].y);
                self.collect_shot(ui, target, tx, ty);
            }
            return;
        }
        // Explicit Attack C4: plant before the neutral / hostile fire gate; Guard never plants.
        // This includes the empty buildings of a map owner that is no ally.
        if matches!(self.agents[ui].order, Order::Attack { .. }) && self.c4_pair(ui, ti) {
            self.plant_c4(ui, ti);
            return;
        }
        // A contact charge is an explicit utility order. It has no flight
        // time and does not deal the weapon's nominal impact damage.
        if matches!(self.agents[ui].order, Order::Attack { .. }) && self.charge_weapon_vs(ui, ti) {
            if !self.charge_action_ready(ui, ti) {
                self.clear_maneuver(ui);
                self.release_weapon_contact(ui);
            } else if self.agents[ui].cooldown == 0
                && self.ivan_in_range(ui, ti)
                && self.turret_may_fire(ui, ti)
                && self.body_may_fire(ui, ti)
                && let Some((slot, weapon)) = self.select_engage_weapon(ui, ti)
            {
                let rof = weapon.rof;
                if self.units[ui].kind == KIND_INFANTRY {
                    let delay = self.agents[ui].ballistics[usize::from(slot)].contact_fire_up;
                    if !self.infantry_release_ready(ui, target, previous_action, delay) {
                        return;
                    }
                }
                self.warhead_hit(ui, ti, 0, slot, None);
                if self.agents[ui].special.engineer {
                    self.release_weapon_contact(ui);
                    self.clear_maneuver(ui);
                }
                self.agents[ui].cooldown = rof;
            }
            return;
        }
        // Explicit orders against a neutral structure do not make its
        // owner a combatant. Stop as soon as the building joins our side.
        if !self.combat_may_target(ui, ti) && !self.directed_fire(ui, ti) {
            self.release_weapon_contact(ui);
            return;
        }
        // Timed charge: refuse a second plant on an already-armed target.
        if self.ivan_weapon_vs(ui, ti) && self.has_ivan_charge(self.units[ti].id) {
            self.release_weapon_contact(ui);
            return;
        }
        if !self.has_weapon(ui) {
            return;
        }
        if self.units[ui].kind == KIND_BASE && !self.visit_mount(ui, target) {
            return;
        }
        if self.agents[ui].cooldown > 0 {
            return;
        }
        if !self.can_engage_target(ui, ti) {
            if !self.finish_boarding_approach(ui, ti) {
                self.release_weapon_contact(ui);
            }
            return;
        }
        let in_range = if self.ivan_weapon_vs(ui, ti) {
            self.ivan_in_range(ui, ti)
        } else {
            let dist = chebyshev(
                self.units[ui].x,
                self.units[ui].y,
                self.units[ti].x,
                self.units[ti].y,
            );
            self.in_attack_range(ui, ti, dist)
        };
        if !in_range || self.entering_firing_position(ui, ti) {
            return;
        }
        // Aim gates before turn: turret barrel, or hull when no turret is bound.
        if !self.turret_may_fire(ui, ti) || !self.body_may_fire(ui, ti) {
            return;
        }
        // Only the launch slot bypasses the normal action and damage gates.
        // A unit carrying a marker still fires its gun on its own action frame.
        let agent = &self.agents[ui];
        let control = self.control_primary(agent);
        let (slot, damage) = if control {
            (0, 0)
        } else {
            self.slot_damage(ui, ti)
        };
        if agent.wing_slots & (1 << slot) == 0 {
            if !control && (damage <= 0 || self.stream_blocks_weapon(ui, slot)) {
                return;
            }
            if self.units[ui].kind == KIND_BASE
                && !self.prepare_building_fire(ui, abilities::FireTarget::Unit(target), slot)
            {
                return;
            }
            if self.units[ui].kind == KIND_INFANTRY
                && !flight_infantry
                && self.agents[ui].mobility != MOBILITY_FLY
                && !self.ground_infantry_ready(ui, target, slot, previous_action, previous_slot)
            {
                return;
            }
        }
        if self.agents[ui].mobility == MOBILITY_FLY && !self.fixed_wing_can_fire(ui) {
            return;
        }
        if flight_infantry && !self.flight_infantry_ready(ui, target, previous_action) {
            return;
        }
        self.collect_weapon_shot(ui, slot, target, self.units[ti].x, self.units[ti].y);
    }

    fn fire_collected_shots(&mut self, prior: usize) {
        // fire_shot owns cooldown, damage, and retaliation / counter-fire.
        // Compact in place: keep only shots that actually fired (w <= s).
        let n = self.shot_buf.len();
        let mut w = prior;
        for s in prior..n {
            // A support pulse already consumed its slot in the charge pass.
            // Preserve it without treating the friendly tower as a target.
            if self.shot_buf[s]
                .effect
                .laser
                .is_some_and(|ray| ray.support_height.is_some())
            {
                if w != s {
                    self.shot_buf[w] = self.shot_buf[s];
                }
                w += 1;
                continue;
            }
            let from_id = self.shot_buf[s].from;
            let to_id = self.shot_buf[s].to;
            let Some(ai) = self.index_of(from_id) else {
                continue;
            };
            if to_id == from_id && self.agents[ai].area_slot.is_some() {
                if self.enqueue_area(s, w, ai) {
                    if w != s {
                        self.shot_buf[w] = self.shot_buf[s];
                    }
                    w += 1;
                }
                continue;
            }
            if to_id == 0 && matches!(self.agents[ai].order, Order::AttackGround { .. }) {
                if self.agents[ai].cooldown == 0 && self.enqueue_aim(s, w, ai, None) {
                    if self.agents[ai].mobility == MOBILITY_FLY {
                        self.fixed_wing_fired(ai, None);
                    }
                    self.note_turret_fire(ai);
                    self.rotate_garrison(ai);
                    if w != s {
                        self.shot_buf[w] = self.shot_buf[s];
                    }
                    w += 1;
                }
                continue;
            }
            let Some(ti) = self.index_of(to_id) else {
                continue;
            };
            if self.units[ai].hp <= 0
                || self.units[ti].hp <= 0
                || self.agents[ai].motion.bridge_fall != 0
                || self.agents[ti].motion.bridge_fall != 0
            {
                continue;
            }
            // Mind-control may flip sides mid-phase; berserk / AttackFriendlies still fire.
            // A nearby prism may already have consumed this tower's cooldown.
            if self.agents[ai].cooldown != 0 {
                continue;
            }
            // A repair was admitted under its own relation. It never
            // falls back to a weapon that harms the ally it names.
            let repair = self.mending(ai);
            if !repair && !self.combat_may_target(ai, ti) && !self.directed_fire(ai, ti) {
                continue;
            }
            // A valid launch consumes the intent before direct-damage filtering.
            if self.try_air_launch(ai, ti)
                || (!repair
                    && !self.control_primary(&self.agents[ai])
                    && self.hit_damage(ai, ti) <= 0)
            {
                continue;
            }
            if self.enqueue_shot(s, w, ai, ti) {
                // Distribution applies to each confirmed release, including
                // the first round of a burst. A lost lock cancels its tail
                // through the same reload path as any other interruption.
                if self.agents[ai].distribution.is_some() {
                    self.finish_distributed_shot(ai, to_id);
                }
                self.agents[ai].scan.note_interceptor_release(self.tick);
                self.note_turret_fire(ai);
                if self.agents[ai].mobility == MOBILITY_FLY {
                    self.fixed_wing_fired(ai, Some(ti));
                }
                self.rotate_garrison(ai);
                if w != s {
                    self.shot_buf[w] = self.shot_buf[s];
                }
                w += 1;
            }
        }
        // Auxiliary rays are emitted by confirmed shots after the original
        // candidate list. Keep them out of weapon dispatch and compaction.
        if w < n {
            let extra = self.shot_buf.len() - n;
            self.shot_buf.copy_within(n.., w);
            self.shot_buf.truncate(w + extra);
        }
    }

    fn cull_dead(&mut self) {
        // Resolve splash deaths while every unit still owns its cells.
        self.resolve_lost_attachments();
        self.prune_building_fires();
        if self.occ_dirty {
            // Dirty grid: compact first, then one full paint (indices may be stale).
            self.prune_dead_structures();
            self.compact_living_units(false);
            self.clear_stale_attack_orders();
            self.rebuild_occupancy();
            if !self.door_crowds.is_empty() {
                self.reseed_infantry_subs();
            }
            self.abilities_clear_kill_awards();
            return;
        }
        // Clear dead cells while footprints are still recorded; then remap survivors.
        for i in 0..self.units.len() {
            if self.units[i].hp <= 0 {
                self.occ_clear_unit_cells(i);
            }
        }
        self.prune_dead_structures();
        self.compact_living_units(true);
        self.clear_stale_attack_orders();
        self.abilities_clear_kill_awards();
    }

    /// Stable in-place compact (preserves id order). When `remap_occ`, rewrite marks for shifted indices.
    fn compact_living_units(&mut self, remap_occ: bool) {
        self.abilities.ensure_len(self.units.len());
        self.removed_marks.clear();
        // Forget subsystem rows while dead units are still indexed.
        for i in 0..self.units.len() {
            if self.units[i].hp <= 0 {
                let id = self.units[i].id;
                if self.units[i].kind == KIND_BASE {
                    // Dirty occupancy skips occ_clear_unit_cells. Even a
                    // building without a registered footprint held its anchor.
                    if !remap_occ {
                        self.invalidate_structure_paths();
                    }
                    self.dirty_grid(i);
                    self.note_base_refresh(self.units[i].side, None);
                }
                self.detach_deployment(i);
                self.forget_unit_systems(id);
                if remap_occ && !self.occ_covered.is_empty() {
                    self.removed_marks.push(i as u32 + 1);
                }
            }
        }
        let mut w = 0;
        for i in 0..self.units.len() {
            if self.units[i].hp > 0 {
                if w != i {
                    if remap_occ {
                        self.occ_remap_surface(i, i as u32 + 1, w as u32 + 1);
                    }
                    self.units[w] = self.units[i];
                    // Agent is Clone-only (stance Box); swap avoids cloning the stash.
                    self.agents.swap(w, i);
                    self.abilities.rows.swap(w, i);
                }
                w += 1;
            }
        }
        if w < self.units.len() {
            self.side_rows.invalidate();
            self.invalidate_targeting_index();
            // Clearing dead cells already promoted any occupants underneath.
            // Shift the remaining marks once, regardless of the number of survivors.
            if !self.removed_marks.is_empty() {
                for mark in self.occ_covered.values_mut() {
                    *mark -= self.removed_marks.partition_point(|&dead| dead < *mark) as u32;
                }
                self.removed_marks.clear();
            }
        }
        self.units.truncate(w);
        self.agents.truncate(w);
        self.abilities.rows.truncate(w);
    }

    fn clear_stale_attack_orders(&mut self) {
        // Scripted removals and non-combat deaths bypass the combat expiry
        // notification. Include buildings waiting for their guard visit.
        self.target_watch_ready = false;
        for i in 0..self.agents.len() {
            let missing = |id| {
                !self
                    .units
                    .binary_search_by_key(&id, |u| u.id)
                    .is_ok_and(|ti| self.units[ti].has_combat_position())
            };
            let a = &mut self.agents[i];
            if a.escorted_object().is_some_and(missing) {
                a.detach_escort();
            }
            if !a.scan.tracking(a.order).is_some_and(missing) {
                continue;
            }
            // Boarding removes the object, not a hunter's destination or
            // the navigation order behind an opportunity shot.
            if matches!(a.order, Order::Attack { .. } | Order::Guard { .. }) {
                self.drop_attack_target(i);
                self.agents[i].firing_goal = None;
            }
            let scan = &mut self.agents[i].scan;
            if self.targeting_delay == 0 {
                scan.ordered();
            } else {
                scan.lost(self.tick, &mut self.scenario_rng);
            }
        }
    }

    fn refresh_winner(&mut self) {
        if self.campaign || self.skirmish_end_managed {
            return;
        }
        // TODO(compat): whole-team living scan is a temporary fallback for
        // independent no-rules / unconfigured skirmish only; must not settle
        // fully configured matches (use manage_skirmish_end + finish_skirmish).
        let mut player = false;
        let mut enemy = false;
        for (i, u) in self.units.iter().enumerate() {
            if u.hp <= 0 || u.side == SIDE_NEUTRAL || self.rocket_aircraft_at(i) {
                continue;
            }
            if self.skirmish_configured() {
                // Player's whole team vs any living hostile owner; output still 0/1.
                if u.side == SIDE_PLAYER || self.allied(SIDE_PLAYER, u.side) {
                    player = true;
                } else if self.hostile(SIDE_PLAYER, u.side) {
                    enemy = true;
                }
            } else {
                match u.side {
                    SIDE_PLAYER => player = true,
                    SIDE_ENEMY => enemy = true,
                    // SIDE_ALLY / unknown sides do not decide legacy skirmish wins.
                    _ => {}
                }
            }
        }
        self.winner = match (player, enemy) {
            (true, false) => Some(SIDE_PLAYER),
            (false, true) => Some(SIDE_ENEMY),
            _ => None,
        };
    }

    fn assign_move_destinations(&mut self, x: i32, y: i32) {
        self.assign_move_slots(x, y, false);
    }

    fn assign_move_slots(&mut self, x: i32, y: i32, bridge_order: bool) {
        self.dests.clear();
        self.dests.resize(self.order_ids.len(), (x, y));
        // Use live occupancy + this-order claims only (no full-map bool clone).
        self.ensure_occupancy();
        // Ground claims stamp bfs_seen. Fly uses one exclusive cursor, which walks
        // cells monotonically without repeats, so no sparse air_claimed list.
        self.begin_cell_search();
        let stamp = self.bfs_stamp;
        // No allocation for formations that never claim elevated cells.
        let mut upper_claims = alloc::collections::BTreeSet::new();
        // A cell passed over by one class may be open to the next. Keep a
        // monotone cursor per terrain capability and layer, sharing claims.
        const WALL_PROFILES: usize = crate::map::terrain::WallPass::All as usize + 1;
        const PROFILES: usize =
            (crate::map::terrain::SpeedClass::Winged as usize + 1) * 2 * WALL_PROFILES;
        // Hover drives can share speed tables with other amphibious units,
        // but always choose the same floor regardless of approach.
        let mut rings: [Option<rings::Rings>; 6 * PROFILES + 1] =
            [const { None }; 6 * PROFILES + 1];
        let detailed = self.terrain_grid().is_some();
        let high_goal = self
            .cell_index(x, y)
            .is_some_and(|cell| self.high_deck_at(cell));
        for n in 0..self.order_ids.len() {
            let id = self.order_ids[n];
            let ui = self.index_of(id);
            let mode = ui
                .map(|i| {
                    if self.agents[i].motion.jet != 0 {
                        MOBILITY_FLY
                    } else {
                        self.agents[i].mobility
                    }
                })
                .unwrap_or(MOBILITY_LAND);
            let air = mode == MOBILITY_FLY;
            let mover = ui.filter(|_| detailed && !air).map(|i| {
                let mut facts = self.ground_mover_at(id, mode, Some(i));
                facts.deck_goal = bridge_order && mode == MOBILITY_LAND;
                (i, facts)
            });
            let profile = mover.map_or(0, |(_, m)| {
                (m.speed as usize * 2 + m.infantry as usize) * WALL_PROFILES
                    + m.crush_walls as usize
            });
            let elevated = high_goal
                && matches!(mode, MOBILITY_LAND | MOBILITY_AMPHIBIOUS)
                && self
                    .move_surface_at(x, y, mode, mover)
                    .is_some_and(|(_, deck)| deck);
            let hover = mover.is_some_and(|(ui, _)| self.is_hovercraft(ui));
            let zone = mover.and_then(|(ui, _)| self.goal_zone(ui, (x, y)));
            let slot = match mode {
                MOBILITY_FLY => 6 * PROFILES,
                _ if hover => 5 * PROFILES + profile,
                MOBILITY_WATER => 4 * PROFILES + profile,
                MOBILITY_AMPHIBIOUS => (2 + elevated as usize) * PROFILES + profile,
                _ => elevated as usize * PROFILES + profile,
            };
            let mut upper = false;
            let cursor =
                rings[slot].get_or_insert_with(|| rings::Rings::new(x, y, self.width, self.height));
            let cell = cursor.find(|&(cx, cy)| {
                let Some((i, deck)) = self.move_surface_at(cx, cy, mode, mover) else {
                    return false;
                };
                upper = deck && self.high_deck_at(i);
                if zone.is_some_and(|zone| !self.slot_in_zone((cx, cy), deck, zone)) {
                    return false;
                }
                // Keep the group on the clicked level. Adjacent land at a
                // bridge entrance can still take a slot beside the deck.
                if (hover || (elevated && bridge_order))
                    && upper != elevated
                    && let Some(grid) = self.terrain_grid()
                    && let Some(center) = grid.get(x, y)
                    && center
                        .height(elevated)
                        .abs_diff(grid.cells()[i].height(deck))
                        >= 2
                {
                    return false;
                }
                let claimed = if upper {
                    upper_claims.contains(&i)
                } else {
                    !air && self.bfs_seen[i] == stamp
                };
                !claimed
                    && (!self.assign_cell_blocked(i, mode, upper, &[])
                        || ui.is_some_and(|ui| self.can_crush_cell(ui, i, upper))
                        || ui.is_some_and(|ui| {
                            self.uses_infantry_spots(ui)
                                && self.walk_cell_open(i, upper, id, self.units[ui].side)
                        }))
            });
            if let Some(cell) = cell {
                if !air && let Some(i) = self.cell_index(cell.0, cell.1) {
                    if upper {
                        upper_claims.insert(i);
                    } else {
                        self.bfs_seen[i] = stamp;
                    }
                }
                self.dests[n] = cell;
            } else {
                self.dests[n] = (x, y);
            }
        }
    }

    /// Spiral search: skip cells held by non-movers (same layer) or already claimed this order.
    fn first_free_spiral_for_claim(
        &self,
        x: i32,
        y: i32,
        mode: u8,
        claimed: &[usize],
    ) -> Option<(i32, i32)> {
        rings::Rings::new(x, y, self.width, self.height).find(|&(cx, cy)| {
            let Some((i, deck)) = self.move_surface(cx, cy, mode, None) else {
                return false;
            };
            !self.assign_cell_blocked(i, mode, deck && self.high_deck_at(i), claimed)
        })
    }

    /// Blocked for destination assignment if claimed this call, or occupied by a
    /// non-mover on the same mobility layer (air vs ground are independent).
    fn assign_cell_blocked(&self, cell: usize, mode: u8, upper: bool, claimed: &[usize]) -> bool {
        if claimed.contains(&cell) {
            return true;
        }
        let occ = if upper {
            self.deck_mark(cell, true)
        } else {
            self.layer_mark(cell, mode)
        };
        if occ == 0 {
            return false;
        }
        let oi = (occ as usize).saturating_sub(1);
        if oi >= self.units.len() || self.units[oi].hp <= 0 {
            // Stale mark: treat as blocked so we do not stack on garbage.
            return true;
        }
        if mode == MOBILITY_FLY
            && self.air_transit.get(&cell).is_some_and(|stack| {
                stack.iter().any(|&mark| {
                    self.order_ids
                        .binary_search(&self.units[mark as usize - 1].id)
                        .is_err()
                })
            })
        {
            return true;
        }
        // Movers in this order vacate; their cells stay free for reassignment.
        self.order_ids.binary_search(&self.units[oi].id).is_err()
    }

    fn begin_cell_search(&mut self) {
        self.bfs_stamp = self.bfs_stamp.wrapping_add(1);
        if self.bfs_stamp == 0 {
            self.bfs_seen.fill(0);
            self.bfs_stamp = 1;
        }
    }

    /// Both a displacement request and its eventual movement must agree
    /// on whether a diagonal edge is a valid first step.
    fn uses_ground_edges(&self, ui: usize, x: i32, y: i32) -> bool {
        let agent = &self.agents[ui];
        agent.mobility != MOBILITY_FLY
            && (agent.motion.scale > 0
                || self.terrain_grid().is_some()
                || (self.units[ui].kind == KIND_INFANTRY
                    && self
                        .cell_index(x, y)
                        .is_some_and(|c| self.occ_covered.contains_key(&c))))
    }

    fn next_step_ungated(
        &mut self,
        sx: i32,
        sy: i32,
        gx: i32,
        gy: i32,
        self_id: u32,
    ) -> Option<(i32, i32)> {
        // A lead vehicle may briefly reserve our destination. Plan to the
        // point itself and let the stride recheck the head.
        if let Some(probe) = self.column_probe
            && let Some(cell) = self.cell_index(gx, gy)
            && let Some(oi) = self.occ[cell].checked_sub(1)
            && match probe {
                vehicle_column::Probe::Firing(ui) => self.firing_traffic(ui, oi as usize),
                vehicle_column::Probe::Move(ui) => self.move_traffic(ui, oi as usize),
                vehicle_column::Probe::Entry(_)
                | vehicle_column::Probe::Clearance(_)
                | vehicle_column::Probe::Passing
                | vehicle_column::Probe::Overtake { .. } => false,
            }
        {
            return self.ground_step((sx, sy), (gx, gy), self_id);
        }
        // Goal may be occupied by the chase target; stand on nearest reachable open cell.
        let goal = self
            .nearest_open_toward(gx, gy, self_id)
            .unwrap_or((gx, gy));
        let goal = if goal != (gx, gy) {
            self.mining_approach(self_id, (sx, sy), (gx, gy))
                .unwrap_or(goal)
        } else {
            goal
        };
        let mover = self.index_of(self_id);
        if (sx, sy) == goal && !mover.is_some_and(|ui| self.below_road_goal(ui)) {
            return None;
        }
        if let Some(ui) = mover
            && self.uses_ground_edges(ui, sx, sy)
        {
            return self.ground_step((sx, sy), goal, self_id);
        }
        let manh = (goal.0 - sx).abs() + (goal.1 - sy).abs();
        if manh >= 8
            && let Some(step) = self.monotone_step((sx, sy), goal, self_id)
        {
            return Some(step);
        }
        if manh >= 80
            && self.cell_count() >= 65536
            && let Some(result) = self.field_step((sx, sy), goal, self_id)
        {
            return result;
        }
        let start = self.cell_index(sx, sy)?;
        let goal_i = self.cell_index(goal.0, goal.1)?;
        // Medium+ maps (4096+): prove sealed pockets before a full BFS flood.
        if self.cell_count() >= 4096 && self.sealed_goal(start, goal_i, self_id) {
            return self.greedy_step(sx, sy, goal.0, goal.1, self_id);
        }
        self.begin_cell_search();
        self.bfs_queue.clear();
        self.bfs_seen[start] = self.bfs_stamp;
        self.bfs_parent[start] = -1;
        self.bfs_queue.push_back(start as i32);
        let mode = self.mobility_of(self_id);
        let mut found = false;
        while let Some(cur) = self.bfs_queue.pop_front() {
            let cur_u = cur as usize;
            if cur_u == goal_i {
                found = true;
                break;
            }
            let (cx, cy) = self.cell_xy(cur_u);
            for (nx, ny) in neighbors4(cx, cy) {
                if !self.terrain_passable(nx, ny, mode) {
                    continue;
                }
                let ni = self.cell_index(nx, ny).unwrap();
                if self.bfs_seen[ni] == self.bfs_stamp {
                    continue;
                }
                let occ = self.layer_mark(ni, mode);
                if occ != 0 {
                    let oi = (occ - 1) as usize;
                    if oi < self.units.len()
                        && self.units[oi].id != self_id
                        && !self.gate_route(oi, self_id)
                    {
                        continue;
                    }
                }
                self.bfs_seen[ni] = self.bfs_stamp;
                self.bfs_parent[ni] = cur;
                self.bfs_queue.push_back(ni as i32);
            }
        }
        if !found {
            // Try any progress toward goal among free neighbors.
            return self.greedy_step(sx, sy, goal.0, goal.1, self_id);
        }
        // Walk parent chain back to the step after start.
        let mut cur = goal_i as i32;
        let mut prev = self.bfs_parent[goal_i];
        while prev >= 0 && prev != start as i32 {
            cur = prev;
            prev = self.bfs_parent[cur as usize];
        }
        if prev != start as i32 {
            return None;
        }
        Some(self.cell_xy(cur as usize))
    }

    /// Shared unreachable fallback (sealed_goal / BFS !found): only NESW neighbors
    /// that strictly cut `(chebyshev, manhattan)` toward the pathing goal.
    /// Equal-distance picks caused peripheral left/right sway in tight formations.
    fn greedy_step(&self, sx: i32, sy: i32, gx: i32, gy: i32, self_id: u32) -> Option<(i32, i32)> {
        let cur = (
            chebyshev(sx, sy, gx, gy),
            (gx - sx).abs().saturating_add((gy - sy).abs()),
        );
        let mut best: Option<((i32, i32), (i32, i32))> = None;
        for (nx, ny) in neighbors4(sx, sy) {
            if !self.passable_for(nx, ny, self_id) {
                continue;
            }
            let key = (
                chebyshev(nx, ny, gx, gy),
                (gx - nx).abs().saturating_add((gy - ny).abs()),
            );
            if key >= cur {
                continue;
            }
            let better = match best {
                None => true,
                Some((bk, (bx, by))) => key < bk || (key == bk && (ny, nx) < (by, bx)),
            };
            if better {
                best = Some((key, (nx, ny)));
            }
        }
        best.map(|(_, p)| p)
    }

    fn nearest_open_toward(&self, gx: i32, gy: i32, self_id: u32) -> Option<(i32, i32)> {
        // Rings order is dy-then-dx, so the first passable cell per ring matches
        // the legacy min-(cy, cx) pick without a second scan.
        rings::Rings::new(gx, gy, self.width, self.height)
            .find(|&(cx, cy)| self.passable_for(cx, cy, self_id))
    }

    fn passable_for(&self, x: i32, y: i32, self_id: u32) -> bool {
        let ui = self.index_of(self_id);
        let mode = ui.map_or(MOBILITY_LAND, |i| self.agents[i].mobility);
        let mover = ui.map(|i| (i, self.ground_mover_at(self_id, mode, Some(i))));
        let Some((i, deck)) = self.move_surface_at(x, y, mode, mover) else {
            return false;
        };
        let upper = deck && self.high_deck_at(i);
        if let Some(ui) = ui
            && self.uses_infantry_spots(ui)
        {
            return self.walk_cell_open(i, upper, self_id, self.units[ui].side);
        }
        let occ = if upper {
            self.deck_mark(i, true)
        } else {
            self.layer_mark(i, mode)
        };
        if occ == 0 {
            return true;
        }
        let oi = (occ - 1) as usize;
        oi < self.units.len()
            && (self.units[oi].id == self_id
                || self.vehicle_lane(oi, i, self_id)
                || ui.is_some_and(|ui| self.can_crush_cell(ui, i, upper)))
    }

    fn mobility_of(&self, id: u32) -> u8 {
        self.index_of(id)
            .map(|i| self.agents[i].mobility)
            .unwrap_or(MOBILITY_LAND)
    }

    /// Terrain-only check (no occupancy). Without surfaces, matches legacy blocked rules.
    ///
    /// When [`Battle::path_playable_gate`] is set and a mask is bound, unplayable cells
    /// fail here so path / formation / chase share one rule without rewriting physical
    /// terrain. Reinforce, reserve, and ungated script paths leave the gate clear.
    pub(super) fn terrain_passable(&self, x: i32, y: i32, mode: u8) -> bool {
        let Some(i) = self.cell_index(x, y) else {
            return false;
        };
        self.terrain_passable_at(i, mode)
    }

    /// Terrain-only check for a verified in-bounds cell index (no occupancy).
    /// Preserves playable-gate, surfaces/void, water, and blocked semantics of
    /// [`Battle::terrain_passable`]; callers must already have a legal index.
    #[inline]
    pub(super) fn terrain_passable_at(&self, i: usize, mode: u8) -> bool {
        if self.path_playable_gate && !self.playable.is_empty() && !self.playable[i] {
            return false;
        }
        if self.surfaces && self.voids[i] {
            // Flight and every other mode reject map-exterior / invalid cells.
            return false;
        }
        match mode {
            MOBILITY_WATER => {
                if self.surfaces {
                    self.water[i]
                } else {
                    !self.blocked[i]
                }
            }
            MOBILITY_FLY => true,
            MOBILITY_AMPHIBIOUS => {
                if self.surfaces {
                    self.water[i] || !self.blocked[i]
                } else {
                    !self.blocked[i]
                }
            }
            _ => {
                // Land (default).
                if self.blocked[i] {
                    return false;
                }
                if self.surfaces && self.water[i] {
                    return false;
                }
                true
            }
        }
    }

    fn nearest_living(&self, attacker: usize, side: u8, x: i32, y: i32) -> Option<u32> {
        let mut best: Option<(i32, u32)> = None;
        for (ui, u) in self.units.iter().enumerate() {
            if u.side != side || u.hp <= 0 {
                continue;
            }
            if !self.acquisition_candidate(attacker, ui)
                || !self.can_engage_target(attacker, ui)
                || !self.worth_firing_at(attacker, ui)
                || !self.auto_target_visible(attacker, ui)
            {
                continue;
            }
            let d = chebyshev(x, y, u.x, u.y);
            let better = match best {
                None => true,
                Some((bd, bid)) => d < bd || (d == bd && u.id < bid),
            };
            if better {
                best = Some((d, u.id));
            }
        }
        best.map(|(_, id)| id)
    }

    fn nearest_living_in_weapon_range(&mut self, attacker: usize, side: u8) -> Option<u32> {
        if attacker >= self.agents.len() {
            return None;
        }
        // The shared resolver checks eligibility and guard reach against
        // physical positions. Do not retest against reserved path cells.
        targeting::acquire_in_range(self, attacker, side)
    }

    fn has_weapon(&self, ui: usize) -> bool {
        // A disarm tool must never participate in automatic fire.
        if self.parachuting_at(ui) || self.agents[ui].special.engineer {
            return false;
        }
        if self.control_primary(&self.agents[ui]) {
            return true;
        }
        match self.agents[ui].spec.as_ref() {
            Some(spec) => {
                let primary_ok = spec.damage > 0
                    && spec.targets != 0
                    && (spec.range_256 == i32::MAX || spec.range_256 > 0);
                let secondary_ok = spec.secondary.is_some_and(|s| {
                    s.damage > 0 && s.targets != 0 && (s.range_256 == i32::MAX || s.range_256 > 0)
                });
                primary_ok || secondary_ok
            }
            None => true,
        }
    }

    /// Whether `attacker` has a selected weapon that can hit `target` (range ignored).
    /// Unpowered player buildings fail here so auto-acquire / new fire cannot pierce;
    /// already-launched projectiles are unaffected. Kind-2 units still inside buildup
    /// are gated the same way (alert / auto / manual).
    fn can_engage_target(&self, attacker: usize, target: usize) -> bool {
        self.can_designate_target(attacker, target, false)
    }

    fn can_designate_target(&self, attacker: usize, target: usize, forced: bool) -> bool {
        if attacker >= self.units.len() || target >= self.units.len() {
            return false;
        }
        // Retaliation also queries weapon compatibility for a death blast.
        // A launched actor, however, has no map position for weapon selection.
        if self.units[target].in_parasite_limbo()
            || !self.can_aim_during_erasure(attacker, target)
            || !self.contact_layer_allowed(attacker, target)
            || self.parachuting_at(attacker)
            || self.grip_blocks_tracking(attacker)
            || self.agents[attacker].motion.bridge_fall != 0
            || self.carried_by_magnet(self.units[attacker].id)
            || self.agents[target].motion.bridge_fall != 0
            || self.factory_delivering(attacker)
        {
            return false;
        }
        if self.building_up(attacker) {
            return false;
        }
        if !self.weapon_powered(attacker) {
            return false;
        }
        if self.agents[attacker].special.engineer {
            return false;
        }
        if self.control_primary(&self.agents[attacker]) {
            // A forced order can designate a compatible friendly or immune
            // object. Acquisition and release still require a valid victim.
            if forced && (self.same_owner(attacker, target) || self.agents[target].special.immune) {
                return !self.is_controlled(self.units[attacker].id)
                    && self.primary_can_hit_target(attacker, target);
            }
            return self.control_eligible(attacker, target);
        }
        match self.agents[attacker].spec.as_ref() {
            Some(_) => self.select_engage_weapon(attacker, target).is_some(),
            None => true,
        }
    }

    /// Movement can reserve an air cell before the target clears two
    /// terrain levels. Keep that reservation independent of weapon selection.
    fn air_target(&self, ui: usize) -> bool {
        let a = &self.agents[ui];
        if a.naval.rocket_key != 0 {
            return self.rocket_is_high(ui);
        }
        if a.motion.descent.is_some() {
            return a.motion.air_height >= AIR_TARGET_HEIGHT;
        }
        a.mobility == MOBILITY_FLY
            && (a.motion.air_height >= AIR_TARGET_HEIGHT
                || (a.motion.jet == 0 && self.airfield.yaw(self.units[ui].id).is_none()))
    }

    /// The current weapon of a placed defense. Read the live profile because
    /// promotion and spin stages can replace it after construction.
    pub fn current_weapon_range_256(&self, id: u32) -> Option<i32> {
        let i = self.index_of(id)?;
        let agent = &self.agents[i];
        if let Order::Guard { target } | Order::Attack { target } = agent.order
            && let Some(t) = self.index_of(target)
            && let Some((_, weapon, _)) = self.select_base_weapon(i, t)
        {
            return Some(weapon.range_256);
        }
        Some(agent.spec.as_ref()?.range_256)
    }

    /// Unified weapon pick: `(slot, weapon)` with air / land / naval gates.
    /// Air keeps the legacy AA primary→secondary path; land/sea prefs otherwise.
    fn select_engage_weapon(&self, ai: usize, ti: usize) -> Option<(u8, WeaponRef<'_>)> {
        let (slot, mut weapon, air) = self.select_base_weapon(ai, ti)?;
        let agent = &self.agents[ai];
        if !self.supports_payload(agent, slot, &agent.ballistics[usize::from(slot)]) {
            return None;
        }
        if self.abilities.rows[ai].psychedelic_slots & (1 << slot) != 0
            && self.status_immune_psionics(self.units[ti].id)
        {
            return None;
        }
        let combat = (&self.abilities.rows[ai], agent);
        if self.bunker_bars_weapon(ti, combat, slot, weapon.range_256) {
            return None;
        }
        weapon.range_256 = self.agents[ai].target_range(weapon.range_256, air);
        self.bunker_weapon(ai, &mut weapon)
            .then_some((slot, weapon))
    }

    // Projectile dispersion uses the authored range even when the shooter
    // gets additional reach against the selected target.
    fn select_base_weapon(&self, ai: usize, ti: usize) -> Option<(u8, WeaponRef<'_>, bool)> {
        let candidate = self.candidate_weapon(ai, ti)?;
        self.can_launch_parasite(ai, ti, candidate.0)
            .then_some(candidate)
    }

    /// Charge can supply power to a building independently of whether its
    /// loadout includes a stronger weapon.
    fn overpowered_secondary(&self, ui: usize, spec: &UnitSpec) -> bool {
        spec.secondary.is_some() && self.abilities.rows[ui].overpower.is_overpowered()
    }

    fn candidate_weapon(&self, ai: usize, ti: usize) -> Option<(u8, WeaponRef<'_>, bool)> {
        let spec = self.agents.get(ai)?.spec.as_ref()?;
        if ti >= self.units.len() {
            return None;
        }
        let air = self.air_target(ti) && !self.holding_magnet(self.units[ai].id, self.units[ti].id);
        let armor = self.agents[ti].spec.map(|s| s.armor).unwrap_or(0);
        let pref = if self.can_supply_charge(ai, ti) || self.overpowered_secondary(ai, spec) {
            naval::WeaponSlotPref::Secondary
        } else if self.abilities.rows[ai].electric_charger {
            naval::WeaponSlotPref::Primary
        } else if self.agents[ai].ballistics[1].designate {
            // A secondary airstrike replaces direct fire only against a
            // demolition target that does not gather its own resources.
            let target = &self.agents[ti];
            if self.units[ti].kind == KIND_BASE
                && target.can_c4
                && !target
                    .quarters
                    .as_ref()
                    .is_some_and(|q| q.gathering_destination)
            {
                naval::WeaponSlotPref::Secondary
            } else {
                naval::WeaponSlotPref::Primary
            }
        } else if self.units[ti].kind == KIND_BASE && self.is_drain_weapon(self.units[ai].id, 1) {
            // A sustained ray occupies the secondary weapon. Other contacts
            // can still be engaged with the primary from the current station.
            if self.drainable_target(ti)
                && self
                    .drain_target(self.units[ai].id)
                    .is_none_or(|id| id == self.units[ti].id)
            {
                naval::WeaponSlotPref::Secondary
            } else {
                naval::WeaponSlotPref::Primary
            }
        } else {
            self.weapon_preference(ai, ti, air)
        };
        let (slot, weapon) =
            select_weapon_pref(spec, air, armor, pref, self.agents[ai].naval.promoted)?;
        Some((slot, weapon, air))
    }

    fn weapon_preference(&self, ai: usize, ti: usize, air: bool) -> naval::WeaponSlotPref {
        self.agent_weapon_preference(&self.agents[ai], ti, air)
    }

    fn agent_weapon_preference(
        &self,
        attacker: &Agent,
        ti: usize,
        air: bool,
    ) -> naval::WeaponSlotPref {
        if air {
            // Fast path: airborne targets ignore land/naval taboos.
            naval::WeaponSlotPref::Any
        } else if self.is_water_target(ti) {
            let target = &self.agents[ti];
            // The anti-ship slot is a preference between viable warheads.
            // Armor immunity takes precedence over the target's hull type.
            if attacker.naval.sea == 4
                && let Some(spec) = &attacker.spec
                && let Some(other) = &spec.secondary
            {
                let armor = target
                    .spec
                    .as_ref()
                    .map_or(0, |s| usize::from(s.armor.min(10)));
                if other.targets == 0 || other.verses[armor] == 0 {
                    return naval::WeaponSlotPref::Primary;
                }
                if spec.verses[armor] == 0 {
                    return naval::WeaponSlotPref::Secondary;
                }
            }
            naval::sea_slot(
                &attacker.naval,
                &target.naval,
                self.units[ti].kind == KIND_BASE,
            )
        } else {
            // Default land=0 → Any (same as legacy select_weapon).
            naval::land_slot(attacker.naval.land)
        }
    }

    /// A low aircraft or amphibious unit uses the surface under it. A bridge
    /// deck is land even when the underlying cell contains water.
    fn is_water_target(&self, ti: usize) -> bool {
        let naval = &self.agents[ti].naval;
        if naval.underwater || naval.naval || naval.floats {
            return true;
        }
        let mobility = self.agents[ti].mobility;
        if mobility == MOBILITY_WATER {
            return true;
        }
        if mobility == MOBILITY_AMPHIBIOUS || (mobility == MOBILITY_FLY && !self.air_target(ti)) {
            let u = &self.units[ti];
            return self.agents[ti].motion.flags & FLAG_ON_BRIDGE == 0
                && self.cell_is_water(u.x, u.y);
        }
        false
    }

    fn cell_is_water(&self, x: i32, y: i32) -> bool {
        if !self.surfaces {
            return false;
        }
        self.cell_index(x, y)
            .map(|i| self.water[i])
            .unwrap_or(false)
    }

    /// Selected-weapon range check. No-spec units keep kind default ranges.
    /// Mind-control primaries (`capacity > 0`) use the bound primary range even when
    /// damage has already been copied into [`Special::capacity`].
    /// Capacity controllers also require [`Battle::control_eligible`] so spatial /
    /// scan nearest-target skips immune or otherwise invalid victims.
    /// Unpowered player buildings are out of range for acquire / engage gates.
    /// Kind-2 units still inside buildup are likewise out of range.
    /// Uses the selected weapon index's [`Ballistics::minimum_256`] (equal distance may fire).
    pub fn in_attack_range(&self, attacker: usize, target: usize, dist_cells: i32) -> bool {
        if attacker >= self.units.len() || target >= self.units.len() {
            return false;
        }
        if self.control_primary(&self.agents[attacker]) && !self.control_eligible(attacker, target)
        {
            return false;
        }
        self.designated_weapon_reaches(attacker, target, dist_cells)
    }

    /// Physical reach after the order has passed target designation.
    fn designated_weapon_reaches(&self, attacker: usize, target: usize, dist_cells: i32) -> bool {
        if self.building_up(attacker) {
            return false;
        }
        if !self.weapon_powered(attacker) {
            return false;
        }
        let agent = &self.agents[attacker];
        let control = self.control_primary(agent);
        let Some(spec) = &agent.spec else {
            let gun = agent.ballistics[0];
            return dist_cells <= kind_stats(self.units[attacker].kind).range
                && weapon_above_minimum(gun.minimum_256, dist_cells)
                && (control || self.has_clear_shot(attacker, target, gun));
        };
        let (slot, weapon) = if control {
            (0, primary_weapon(spec))
        } else if let Some(selected) = self.select_engage_weapon(attacker, target) {
            selected
        } else {
            return false;
        };
        if !control && self.drain_station(attacker, target, slot).is_some() {
            return agent.mobility == MOBILITY_FLY && self.on_shelter_footprint(attacker, target);
        }
        let gun = &agent.ballistics[usize::from(slot)];
        if gun.cell_rangefinding && self.is_walking_infantry(attacker) && agent.move_cooldown != 0 {
            return false;
        }
        if agent.motion.air_height != 0 && (agent.motion.jet != 0 || self.air_target(attacker)) {
            let (distance, footprint) = self.jet_range(attacker, target, gun.cell_rangefinding);
            let range = weapon.range_256.max(0) as u64 + if gun.style == 1 { 0 } else { footprint };
            return weapon.range_256 > 0
                && (weapon.range_256 == i32::MAX || distance < (range + 1).saturating_pow(2))
                && distance >= u64::from(gun.minimum_256).pow(2);
        }
        self.weapon_reach(attacker, target, gun.cell_rangefinding)
            .allows_gun(weapon.range_256, gun, &self.elevation)
            && self.has_clear_shot(attacker, target, *gun)
    }

    fn selected_ballistics(&self, attacker: usize, target: usize) -> Option<&Ballistics> {
        let agent = &self.agents[attacker];
        let slot = if !self.control_primary(agent) && agent.spec.is_some() {
            usize::from(self.select_engage_weapon(attacker, target)?.0)
        } else {
            0
        };
        Some(&agent.ballistics[slot])
    }

    fn selected_ballistics_minimum(&self, attacker: usize, target: usize) -> u32 {
        self.selected_ballistics(attacker, target)
            .map_or(0, |gun| gun.minimum_256)
    }

    /// Use the same distance and endpoint as the selected weapon's fire gate.
    fn below_weapon_minimum(&self, attacker: usize, target: usize, dist_cells: i32) -> bool {
        if attacker >= self.units.len() || target >= self.units.len() {
            return false;
        }
        let Some(gun) = self.selected_ballistics(attacker, target) else {
            return false;
        };
        let minimum = gun.minimum_256;
        if minimum == 0 {
            return false;
        }
        let agent = &self.agents[attacker];
        if agent.motion.air_height != 0 && (agent.motion.jet != 0 || self.air_target(attacker)) {
            return self.jet_range(attacker, target, gun.cell_rangefinding).0
                < u64::from(minimum).pow(2);
        }
        if agent.spec.is_some() {
            return self
                .weapon_reach(attacker, target, gun.cell_rangefinding)
                .below_minimum(minimum);
        }
        weapon_below_minimum(minimum, dist_cells)
    }

    /// A building that explicitly rejects demolition takes at least one
    /// point from a positive hit that its armor would otherwise round away.
    fn armor_damage(&self, ti: usize, raw: i32, verse: i32) -> i32 {
        let amount = mul_millipercent(raw, verse);
        if amount == 0
            && raw > 0
            && verse > 0
            && self.units[ti].kind == KIND_BASE
            && self.agents[ti]
                .quarters
                .as_ref()
                .is_some_and(|q| q.resists_demolition)
        {
            1
        } else {
            amount
        }
    }

    fn hit_damage(&self, ai: usize, ti: usize) -> i32 {
        self.slot_damage(ai, ti).1
    }

    fn slot_damage(&self, ai: usize, ti: usize) -> (u8, i32) {
        let (slot, raw) = if self.agents[ai].spec.is_some() {
            let Some((slot, weapon)) = self.select_engage_weapon(ai, ti) else {
                return (0, 0);
            };
            let armor = self.agents[ti]
                .spec
                .as_ref()
                .map_or(0, |s| usize::from(s.armor.min(10)));
            // A stream's projected direct hit is always zero. Once the slot
            // passed its Verses gate, child damage is decided at contact.
            if self.agents[ai].ballistics[usize::from(slot)].fire_profile != 0 {
                return (slot, weapon.damage);
            }
            (
                slot,
                self.armor_damage(ti, weapon.damage, weapon.verses[armor]),
            )
        } else {
            (0, kind_stats(self.units[ai].kind).damage)
        };
        if raw <= 0 {
            return (slot, 0);
        }
        // Fire gate uses firer FIREPOWER only; STRONGER applies at detonation.
        (slot, self.veteran_damage_at(ai).apply(raw))
    }

    fn unit_mobile(&self, ui: usize) -> bool {
        !self.parachuting_at(ui) && self.accepts_move_destination(ui)
    }

    // A falling passenger may hold a destination before its locomotor can step.
    fn accepts_move_destination(&self, ui: usize) -> bool {
        if self.offline_at(ui)
            || self.grip_blocks_action(ui)
            // A lifted hull has one movement controller through touchdown.
            // Scripted missions and computer orders share this check.
            || (self.agents[ui].mobility == MOBILITY_FLY && self.carried_by_magnet(self.units[ui].id))
            || self.agents[ui].motion.bridge_fall != 0
            || self.bunker_vehicle_link(ui).is_some()
        {
            return false;
        }
        if self.agents[ui].motion.jet != 0 {
            return self.jumpjet_profiles[self.agents[ui].motion.jet as usize - 1].speed != 0;
        }
        match self.agents[ui].spec {
            Some(spec) => spec.speed > 0,
            None => kind_stats(self.units[ui].kind).mobile,
        }
    }

    fn unit_move_period(&self, ui: usize) -> u16 {
        match self.agents[ui].spec {
            Some(spec) => {
                let mut speed = spec.speed;
                if speed > 0 {
                    speed = self.veteran_speed_at(ui).apply_u16(speed);
                }
                20u16.checked_div(speed).map(|p| p.max(1)).unwrap_or(0)
            }
            None => kind_stats(self.units[ui].kind).move_period,
        }
    }

    pub(super) fn unit_max_hp(&self, ui: usize) -> i32 {
        match self.agents[ui].spec {
            Some(spec) => spec.max_hp.max(0),
            None => default_hp(self.units[ui].kind),
        }
    }

    /// First free cell via terrain mode + occupancy. No map clone.
    pub(super) fn first_free_spiral_open(&self, x: i32, y: i32) -> Option<(i32, i32)> {
        self.first_free_spiral_open_for(x, y, MOBILITY_LAND)
    }

    /// First free cell for a mobility mode (reinforce / spawn).
    pub(super) fn first_free_spiral_open_for(
        &self,
        x: i32,
        y: i32,
        mode: u8,
    ) -> Option<(i32, i32)> {
        rings::Rings::new(x, y, self.width, self.height).find(|&(cx, cy)| {
            if !self.terrain_passable(cx, cy, mode) {
                return false;
            }
            let i = self.cell_index(cx, cy).unwrap();
            self.layer_mark(i, mode) == 0
        })
    }

    pub(super) fn ensure_occupancy(&mut self) {
        if self.occ_dirty {
            self.rebuild_occupancy();
            self.reseed_infantry_subs();
        }
    }

    /// Ensure `occ_subs` matches battle dimensions (lazy for empty maps).
    pub(crate) fn ensure_occ_subs(&mut self) {
        let w = self.width.max(0) as u16;
        let h = self.height.max(0) as u16;
        if self.occ_subs.width() != w || self.occ_subs.height() != h {
            self.occ_subs.resize(w, h);
        }
    }

    /// Claim a free infantry sub-cell for `id` at `(x,y)`. Never overwrites another id.
    /// Also mirrors into path soft-occupancy via [`Battle::occupy_sub_cell`].
    pub(crate) fn infantry_claim_at(
        &mut self,
        id: u32,
        x: i32,
        y: i32,
        preferred: Option<u8>,
    ) -> Option<u8> {
        if id == 0 {
            return None;
        }
        let pref = preferred.unwrap_or(INFANTRY_SUB_CELLS[0]);
        let cell = self.cell_index(x, y)?;
        let upper = self.high_deck_at(cell) && self.unit_on_bridge(id);
        let object_mask = if upper {
            None
        } else {
            self.terrain_object_mask(x, y)
        };
        let sub = {
            let slots = if upper {
                &mut self.deck_traffic.entry(cell).or_default().slots
            } else {
                self.ensure_occ_subs();
                self.occ_subs.sub_slots_mut(x, y)?
            };
            // Same id refreshing its slot is allowed; pick_free / occupy refuse others.
            if let Some(existing) = (0u8..=4).find(|&s| slots.get(s) == Some(id)) {
                existing
            } else {
                let sub = slots.pick_ground(pref, object_mask)?;
                if !slots.occupy(sub, id) {
                    return None;
                }
                sub
            }
        };
        // Upper traffic owns its own slots; never mirror them onto the floor.
        if !upper {
            let _ = self.occupy_sub_cell(x, y, sub, id);
        }
        let _ = self.set_unit_sub_cell(id, sub);
        Some(sub)
    }

    /// Release every sub-cell held by `id` at `(x,y)` (spatial + path tiles).
    pub(crate) fn infantry_release_at(&mut self, id: u32, x: i32, y: i32) {
        if id == 0 {
            return;
        }
        if !self.deck_traffic.is_empty()
            && self
                .cell_index(x, y)
                .and_then(|c| self.deck_traffic.get_mut(&c))
                .is_some_and(|d| d.slots.release_id(id))
        {
            return;
        }
        self.ensure_occ_subs();
        if let Some(slots) = self.occ_subs.sub_slots_mut(x, y) {
            let _ = slots.release_id(id);
        }
        for sub in 0u8..=4 {
            let _ = self.release_sub_cell(x, y, sub, id);
        }
        if !self.door_crowds.is_empty() {
            self.leave_crowded_door(id, x, y);
        }
    }

    fn terrain_object_mask(&self, x: i32, y: i32) -> Option<u8> {
        let cell = self.terrain_grid()?.get(x, y)?;
        cell.terrain_object.then_some(cell.occupy_bits)
    }

    /// Whether a free infantry sub-cell exists at `(x,y)` (for soft unload / birth).
    pub(crate) fn infantry_sub_free_at(&mut self, x: i32, y: i32) -> bool {
        self.ensure_occ_subs();
        self.occ_subs.sub_slots(x, y).is_some_and(|s| {
            s.pick_ground(INFANTRY_SUB_CELLS[0], self.terrain_object_mask(x, y))
                .is_some()
        })
    }

    /// Assign authored positions after surface and mobility binding. Vacate all
    /// provisional spots first, so a later actor cannot block an earlier swap.
    pub fn seed_infantry_spots(&mut self, placements: &[(u32, u8)]) {
        if self.tick != 0 {
            return;
        }
        // Skirmish spots were reserved before the bridge layers existed.
        // Reapply both sets of preferences where a deck spans an underpass.
        let needs_spot = |battle: &Self, u: Unit| {
            battle.campaign
                || u.side == SIDE_NEUTRAL
                || battle
                    .terrain_grid()
                    .and_then(|grid| grid.get(u.x, u.y))
                    .is_some_and(|cell| cell.is_high_bridge())
        };
        for &(id, raw) in placements {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            let u = self.units[i];
            if !needs_spot(self, u) {
                continue;
            }
            if raw <= 4
                && u.hp > 0
                && u.kind == KIND_INFANTRY
                && self.agents[i].mobility != MOBILITY_FLY
            {
                self.infantry_release_at(id, u.x, u.y);
            }
        }
        for &(id, raw) in placements {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            let u = self.units[i];
            if !needs_spot(self, u) {
                continue;
            }
            if raw > 4 || u.hp <= 0 || u.kind != KIND_INFANTRY {
                continue;
            }
            if self.agents[i].motion.jet != 0 {
                self.seed_jumpjet_spot(id, raw);
            } else if self.agents[i].mobility != MOBILITY_FLY {
                let requested = if raw <= 1 { 0 } else { raw };
                self.infantry_claim_at(id, u.x, u.y, Some(requested));
            }
        }
    }

    /// Rebuild the sub-cell table in stable unit order.
    pub(crate) fn reseed_infantry_subs(&mut self) {
        self.assign_infantry_spots(None, &[]);
    }

    fn assign_infantry_spots(&mut self, seed: Option<u32>, placements: &[(u32, u8)]) {
        let mut draws = seed.map(crate::time::random::Random::from_seed);
        self.ensure_occ_subs();
        let roster: Vec<(u32, i32, i32)> = self
            .units
            .iter()
            .zip(&self.agents)
            .filter(|(u, a)| {
                u.hp > 0
                    && u.kind == KIND_INFANTRY
                    && u.id != 0
                    && a.mobility != MOBILITY_FLY
                    && a.motion.bridge_fall == 0
            })
            .map(|(u, _)| (u.id, u.x, u.y))
            .collect();
        // Drop prior path + spatial claims at current anchors before re-assign.
        for &(id, x, y) in &roster {
            for sub in 0u8..=4 {
                let _ = self.release_sub_cell(x, y, sub, id);
            }
        }
        self.occ_subs.clear_dynamic();
        for deck in self.deck_traffic.values_mut() {
            deck.slots = Default::default();
        }
        // Planned positions must take precedence even when the first unit in
        // ID order has no preference and would otherwise claim a reserved spot.
        for &(id, spot) in placements {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            let u = self.units[i];
            if u.side != SIDE_NEUTRAL && u.kind == KIND_INFANTRY && u.hp > 0 {
                self.infantry_claim_at(id, u.x, u.y, Some(spot));
            }
        }
        let waiting = core::mem::take(&mut self.door_crowds);
        for (id, x, y) in roster {
            if !placements.is_empty() && self.unit_sub_cell(id).is_some() {
                continue;
            }
            if !waiting.is_empty()
                && let Some(cell) = self.cell_index(x, y)
                && waiting.get(&cell).is_some_and(|ids| ids.contains(&id))
            {
                continue;
            }
            let preferred = if let Some(rng) = draws.as_mut() {
                // Start from one of four quadrants. Skip the top quadrant
                // and cycle past occupied infantry spots.
                let first = rng.range_inclusive(0, 3) as u8;
                let slots = if self.unit_on_bridge(id) {
                    self.cell_index(x, y)
                        .and_then(|cell| self.deck_traffic.get(&cell))
                        .map(|d| &d.slots)
                } else {
                    None
                };
                slots
                    .or_else(|| self.occ_subs.sub_slots(x, y))
                    .and_then(|slots| {
                        (0..4)
                            .map(|delta| 1 + (first + delta) % 4)
                            .find(|&spot| INFANTRY_SUB_CELLS.contains(&spot) && slots.is_free(spot))
                    })
            } else {
                self.unit_sub_cell(id)
            };
            let _ = self.infantry_claim_at(id, x, y, preferred);
        }
        // Existing spot holders take precedence over a crowded doorway even
        // when their ids sort after the soldiers waiting at its centre.
        for (cell, ids) in waiting {
            let (x, y) = self.cell_xy(cell);
            for id in ids {
                if let Some(i) = self.index_of(id)
                    && self.units[i].hp > 0
                    && (self.units[i].x, self.units[i].y) == (x, y)
                    && self.agents[i].mobility != MOBILITY_FLY
                    && self.infantry_claim_at(id, x, y, None).is_none()
                {
                    self.door_crowds.entry(cell).or_default().push(id);
                }
            }
        }
    }

    /// Vacate a ground/air mark without wiping co-located infantry stayers.
    fn occ_vacate_ground(&mut self, cell: usize, mode: u8, leaving_mark: u32) {
        if mode == MOBILITY_FLY {
            self.release_air_mark(cell, leaving_mark);
            return;
        }
        if !self.deck_traffic.is_empty() && self.vacate_upper(cell, leaving_mark) {
            return;
        }
        if !self.column_drives.is_empty()
            && let Some(u) = leaving_mark
                .checked_sub(1)
                .and_then(|m| self.units.get(m as usize))
        {
            self.column_drives.remove(&u.id);
        }
        if !self.vehicle_columns.is_empty()
            && let Some(members) = self.vehicle_columns.get_mut(&cell)
            && let Ok(pos) = members.binary_search(&leaving_mark)
        {
            members.remove(pos);
            let count = members.len();
            self.occ[cell] = members[count - 1];
            if count == 1 {
                self.vehicle_columns.remove(&cell);
                self.occ_covered.remove(&cell);
            } else {
                self.occ_covered.insert(cell, members[count - 2]);
            }
            return;
        }
        if self.layer_mark(cell, mode) != leaving_mark {
            if self.occ_covered.get(&cell).copied() == Some(leaving_mark) {
                self.occ_covered.remove(&cell);
            }
            return;
        }
        if let Some(promoted) = self.promote_sub_occupant_mark(cell) {
            if self.occ_covered.get(&cell) == Some(&promoted) {
                self.occ_covered.remove(&cell);
            }
            self.set_layer_mark(cell, mode, promoted);
            return;
        }
        if let Some(prev) = self.occ_covered.remove(&cell) {
            self.set_layer_mark(cell, mode, prev);
        } else {
            self.set_layer_mark(cell, mode, 0);
        }
    }

    /// First living infantry still on `cell` via `occ_subs` → layer mark (index+1).
    fn promote_sub_occupant_mark(&self, cell: usize) -> Option<u32> {
        let (x, y) = self.cell_xy(cell);
        let slots = self.occ_subs.sub_slots(x, y)?;
        let mut best: Option<u32> = None;
        for &id in slots.slots() {
            if id == 0 {
                continue;
            }
            let Some(ui) = self.index_of(id) else {
                continue;
            };
            let u = &self.units[ui];
            if u.hp <= 0 || u.kind != KIND_INFANTRY || u.x != x || u.y != y {
                continue;
            }
            let better = match best {
                None => true,
                Some(b) => id < b,
            };
            if better {
                best = Some(id);
            }
        }
        best.and_then(|id| self.index_of(id))
            .map(|ui| (ui as u32).saturating_add(1))
    }

    #[inline]
    pub(crate) fn mark_is_living_infantry(&self, mark: u32) -> bool {
        if mark == 0 {
            return false;
        }
        let ui = mark.saturating_sub(1) as usize;
        self.units
            .get(ui)
            .is_some_and(|u| u.hp > 0 && u.kind == KIND_INFANTRY)
    }

    /// Read occupancy mark for `mode`'s layer (`0` = empty). Air uses sparse map.
    #[inline]
    pub(super) fn layer_mark(&self, cell: usize, mode: u8) -> u32 {
        if mode == MOBILITY_FLY {
            self.air_occ.get(&cell).copied().unwrap_or(0)
        } else if cell < self.occ.len() {
            self.occ[cell]
        } else {
            0
        }
    }

    /// Write occupancy mark for `mode`'s layer. Air zero releases the leading occupant.
    #[inline]
    pub(super) fn set_layer_mark(&mut self, cell: usize, mode: u8, mark: u32) {
        if mode == MOBILITY_FLY {
            if mark == 0 {
                if let Some(&prior) = self.air_occ.get(&cell) {
                    self.release_air_mark(cell, prior);
                }
            } else {
                self.claim_air_mark(cell, mark);
            }
        } else if cell < self.occ.len() {
            self.occ[cell] = mark;
        }
    }

    /// After inserting a unit at `pos`, bump shifted indices and write the new cell.
    /// Append (common): only the new cell; middle insert remaps later units' footprints only.
    pub(super) fn occ_note_insert(&mut self, pos: usize, x: i32, y: i32) {
        let pos_u = pos as u32;
        self.occ_shift_for_insert(pos);
        if let Some(c) = self.cell_index(x, y) {
            let mode = self.unit_occ_mode(pos);
            self.set_layer_mark(c, mode, pos_u.saturating_add(1));
        }
        self.occ_dirty = false;
        // Fixed KIND_BASE walls feed the distance field; mobile inserts leave it warm.
        if self.units.get(pos).is_some_and(|u| u.kind == KIND_BASE) {
            self.flow.invalidate();
            self.block_marches(x, y, 1, 1);
        }
        self.on_unit_row_insert(pos);
    }

    /// Layer used for a unit's own occupancy (buildings always ground).
    #[inline]
    fn unit_occ_mode(&self, ui: usize) -> u8 {
        if self.units.get(ui).is_some_and(|u| u.kind == KIND_BASE) {
            MOBILITY_LAND
        } else {
            self.agents
                .get(ui)
                .map(|a| a.mobility)
                .unwrap_or(MOBILITY_LAND)
        }
    }

    /// Clear occupancy marks for unit index `ui` (anchor or reserved footprint).
    fn occ_clear_unit_cells(&mut self, ui: usize) {
        let u = self.units[ui];
        let base_wall = u.kind == KIND_BASE;
        let mark = (ui as u32).saturating_add(1);
        // Death / embark: drop this id's sub-cell before vacating so stayers promote.
        if u.kind == KIND_INFANTRY {
            self.infantry_release_at(u.id, u.x, u.y);
        }
        if let Some(fp) = self.footprint(u.id) {
            let mut dy = 0;
            while dy < fp.h {
                let mut dx = 0;
                while dx < fp.w {
                    let cx = u.x.saturating_add(dx);
                    let cy = u.y.saturating_add(dy);
                    if let Some(c) = self.cell_index(cx, cy) {
                        if dx == fp.w - 1 && self.apron_cells.get(&c) == Some(&u.id) {
                            self.release_apron_cell(c, cx, cy, u.id);
                        }
                        self.occ_vacate_ground(c, MOBILITY_LAND, mark);
                    }
                    dx = dx.saturating_add(1);
                }
                dy = dy.saturating_add(1);
            }
        } else if let Some(c) = self.cell_index(u.x, u.y) {
            let mode = self.unit_occ_mode(ui);
            self.occ_vacate_ground(c, mode, mark);
        }
        // Building death / footprint release only; ordinary movers keep the field.
        if base_wall {
            self.invalidate_structure_paths();
        }
    }

    /// A middle insertion shifts a suffix of one-based marks. Traverse
    /// stacked predecessors only once, independently of the shifted rows.
    fn occ_shift_for_insert(&mut self, pos: usize) {
        let n = self.units.len();
        if pos + 1 >= n {
            return;
        }
        for mark in self.occ_covered.values_mut() {
            if (*mark as usize) > pos && (*mark as usize) < n {
                *mark += 1;
            }
        }
        for j in (pos + 1..n).rev() {
            self.occ_remap_surface(j, j as u32, j as u32 + 1);
        }
    }

    fn occ_remap_surface(&mut self, ui: usize, old_mark: u32, new_mark: u32) {
        let u = self.units[ui];
        if u.kind == KIND_BASE
            && let Some(fp) = self.footprint(u.id)
        {
            let mut dy = 0;
            while dy < fp.h {
                let mut dx = 0;
                while dx < fp.w {
                    let cx = u.x.saturating_add(dx);
                    let cy = u.y.saturating_add(dy);
                    if let Some(c) = self.cell_index(cx, cy)
                        && self.layer_mark(c, MOBILITY_LAND) == old_mark
                    {
                        self.set_layer_mark(c, MOBILITY_LAND, new_mark);
                    }
                    dx = dx.saturating_add(1);
                }
                dy = dy.saturating_add(1);
            }
        } else if let Some(c) = self.cell_index(u.x, u.y) {
            let mode = self.unit_occ_mode(ui);
            if mode == MOBILITY_FLY {
                if let Some(mark) = self.air_occ.get_mut(&c).filter(|m| **m == old_mark) {
                    *mark = new_mark;
                } else if let Some(stack) = self.air_transit.get_mut(&c)
                    && let Ok(pos) = stack.binary_search(&old_mark)
                {
                    stack[pos] = new_mark;
                }
            } else {
                if let Some(members) = self.vehicle_columns.get_mut(&c)
                    && let Ok(pos) = members.binary_search(&old_mark)
                {
                    members[pos] = new_mark;
                }
                if self.layer_mark(c, mode) == old_mark {
                    self.set_layer_mark(c, mode, new_mark);
                }
            }
        }
    }

    fn rebuild_occupancy(&mut self) {
        self.rebuild_occupancy_with_structures();
    }

    fn cell_count(&self) -> usize {
        if self.width > 0 && self.height > 0 {
            (self.width as usize).saturating_mul(self.height as usize)
        } else {
            0
        }
    }

    fn index_of(&self, id: u32) -> Option<usize> {
        Unit::index_in_sorted(&self.units, id)
    }

    fn in_bounds(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.width && y < self.height
    }

    fn cell_index(&self, x: i32, y: i32) -> Option<usize> {
        if !self.in_bounds(x, y) {
            return None;
        }
        Some((y as usize) * (self.width as usize) + (x as usize))
    }

    fn cell_xy(&self, index: usize) -> (i32, i32) {
        let w = self.width as usize;
        if w == 0 {
            return (0, 0);
        }
        ((index % w) as i32, (index / w) as i32)
    }
}

/// Ballistic, aircraft and weapon distances keep the leading bit and
/// thirteen fractional bits before taking the integer square root.
/// Range checks can compare squares directly, including at a cell boundary.
fn range_square(square: u64) -> u64 {
    let shift = (u64::BITS - square.leading_zeros()).saturating_sub(14);
    (square >> shift) << shift
}

fn chebyshev(ax: i32, ay: i32, bx: i32, by: i32) -> i32 {
    (ax - bx).abs().max((ay - by).abs())
}

/// `damage * verse / 1000` with saturating i64 math (verse is millipercent).
fn mul_millipercent(damage: i32, verse: i32) -> i32 {
    let v = i64::from(damage).saturating_mul(i64::from(verse)) / 1000;
    if v > i64::from(i32::MAX) {
        i32::MAX
    } else if v < i64::from(i32::MIN) {
        i32::MIN
    } else {
        v as i32
    }
}

fn neighbors4(x: i32, y: i32) -> [(i32, i32); 4] {
    // Stable neighbor order: N, E, S, W.
    [(x, y - 1), (x + 1, y), (x, y + 1), (x - 1, y)]
}

#[cfg(test)]
mod tests;
