//! Delayed and area ballistics for [`Battle`] combat.
//! Parent owns `Agent::ballistics`, `Agent::burst`, `Battle::projectiles`, Shot field wiring,
//! and tick order (`tick_bursts` before `tick_spin` / `resolve_combat`).
//!
//! Special warheads run through [`Battle::warhead_hit`] before ordinary HP splash.
//! Wall / bridge terrain damage, mid-path collision, and shrapnel splits bind via
//! [`Battle::configure_impact`] (kept off [`Ballistics`] so rules loaders stay stable).
//! DrainWeapon attaches via [`Battle::configure_drain_weapon`] + [`Battle::drain_attach`]
//! on fire (no ordinary HP). Cloak / disguise gates use [`Battle::auto_target_visible`].

use alloc::{collections::BTreeMap, sync::Arc, vec::Vec};

use crate::combat::{ImpactCollision, ImpactProfile};
mod animation;
mod boarding;
mod clusters;
mod death;
mod disk;
mod escapes;
mod fragments;
pub use animation::ImpactTiming;
pub use fragments::{FragmentEffect, FragmentSample};
mod arc;
pub(super) mod guidance;
mod magnetic;
pub use magnetic::FieldSpan;
mod fire;
mod rocket;
mod sonic;
pub use fire::{FireConfig, FireParticleSample, FireProfile};
pub use rocket::RocketRules;
pub use sonic::SonicSpan;
mod lead;
mod terrain;
pub use arc::GunMount;
pub use guidance::MissileSample;
pub(super) use guidance::{SCALE as WAVE_SCALE, bearing as mount_bearing, phase_wave};
mod reflections;
mod scatter;
mod tilt;
pub use tilt::slope_change;
// ImpactProfile lives in public `combat` so callers need no battle.rs re-export.

use super::{
    Battle, MOBILITY_FLY, MOBILITY_LAND, Order, SIDE_PLAYER, Shot, ShotContact, ShotEffect,
    TARGETS_ALL, VeteranRate, WeaponRef, kind_stats, mul_millipercent, targets_match,
};

/// Prepared once per type, mount and rank, independent of artwork.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrashPayload {
    pub effects: super::WarheadEffects,
    pub radiation: Option<(u16, u16)>,
    /// Invisible projectiles scatter only their impact image.
    pub inviso: bool,
    pub blast: crate::combat::debris::Blast,
    pub impact_id: u32,
    pub anim: [u8; 16],
}

/// What a weapon puts into one shot.
pub(super) struct ShotPayload {
    /// Weapon slot that profiles and presentation refer to.
    slot: u8,
    ballistics: Ballistics,
    range_256: i32,
    damage: i32,
    verses: [i32; 11],
    rof: u16,
    targets: u8,
}

impl ShotPayload {
    pub(super) fn new(slot: u8, ballistics: Ballistics, weapon: WeaponRef<'_>) -> Self {
        Self {
            slot,
            ballistics,
            range_256: weapon.range_256,
            damage: weapon.damage,
            verses: *weapon.verses,
            rof: weapon.rof,
            targets: weapon.targets,
        }
    }
}

/// One shot that leaves its weapon in this step.
struct Launch {
    /// Row in the shot buffer.
    index: usize,
    /// Row that the shot keeps after refused shots have been removed.
    output: usize,
    /// Unit that releases the shot. It is the carrier when a passenger fires.
    shooter: usize,
    target: Option<usize>,
    /// Cell that the shot is aimed at, with or without a target.
    cell: (i32, i32),
    /// The emitting body's ground or deck layer for a self-cell shot.
    area_deck: Option<bool>,
    /// Cargo row of the firing passenger.
    rider: Option<usize>,
}

/// Visit the centre first, then the newly exposed rows of each spread
/// ring. Only the first north row runs from east to west. Derive this key
/// from the body cell because occupancy can already hold the next stride.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
struct BlastCell {
    ring: u32,
    row: i32,
    column: i32,
}

impl BlastCell {
    fn new(dx: i32, dy: i32) -> Self {
        let (x, y) = (dx.unsigned_abs(), dy.unsigned_abs());
        let ring = x.max(y) + x.min(y) / 2;
        let column = if ring == 1 && dy == -1 { -dx } else { dx };
        Self {
            ring,
            row: dy,
            column,
        }
    }
}

/// One entry per occupied foundation cell or moving body. Within a cell
/// mobile objects join at the head and the foundation closes the list.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
struct BlastReceiver {
    surface_pass: bool,
    cell: BlastCell,
    layer: u8,
    arrival: u32,
    activation: u64,
    id: u32,
    distance: u32,
}

#[derive(Clone, Copy)]
struct BlastSite {
    x: i32,
    y: i32,
    point: Option<[i32; 3]>,
    radius: u32,
    upper: bool,
    raised: bool,
    wave: bool,
}

/// How an invisible round resolves its first movement at the aim point.
#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
pub enum InstantAim {
    #[default]
    Direct,
    Inaccurate,
    Proximity,
    ArmedProximity,
}

/// Instant / arcing / homing profile bound via [`Battle::configure_ballistics`].
/// `style`: 0 instant, 1 arc, 2 homing. Distances use 256-fixed cells; `edge_1000` is millipercent.
/// `burst` 0/1 = single shot. Longer volleys use the full configured shot count.
/// `burst_delays[i]` is the cooldown after shot `i+1`. Additional intervals are
/// bound by [`Battle::configure_burst_tail`]. Zero draws a 3..=5 tick delay from the scenario.
/// `minimum_256`: Minimum distance in leptons, inclusive. `launch_ticks`: prep before travel;
/// when positive, aim like style 1 at the launch-time ground cell.
/// `acceleration_q8`: missile accel in 1/256 lepton/tick²; 0 = no ramp (immediate speed cap).
/// `beam`: weapon-slot `IsRadBeam` RGB (independent of `RadLevel`); `None` = no beam tracer.
#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
pub struct Ballistics {
    /// Release the current target after a discharge, independently of warhead type.
    pub fire_once: bool,
    /// Release deals lethal damage to the firing unit instead of launching a round.
    pub suicide: bool,
    /// The firing unit leaves play with the projectile until contact.
    pub limbo_launch: bool,
    /// A committed shot exposes the real body without changing the stored terrain.
    pub disguise_flash_ticks: u16,
    pub terrain_fire: bool,
    /// Infantry object attacks can advertise demolition while still firing a weapon.
    pub sabotage_cursor: bool,
    /// Infantry use the airstrike pointer on eligible buildings.
    pub mig_attack_cursor: bool,
    /// Measure from the firer's cell centre while retaining the target's actual position.
    pub cell_rangefinding: bool,
    /// Ground infantry action frames before a contact weapon is released.
    pub contact_fire_up: u16,
    /// Image discharge stage for this weapon slot, standing and prone.
    /// Animation strip selection is resolved at bind time.
    pub infantry_discharge: [i16; 2],
    pub subject_to_elevation: bool,
    pub subject_to_cliffs: bool,
    pub subject_to_walls: bool,
    /// A launcher chooses wall targets using its own warhead. The spawned
    /// payload retains its separate Wall and Wood flags for the actual hit.
    pub launcher_wall: Option<(bool, bool)>,
    pub wall: bool,
    pub wall_absolute: bool,
    pub wood: bool,
    /// Vertical acceleration of shells or the first drop of an invisible round.
    pub gravity: u16,
    /// A vertical release uses the socket's XY and detonates above this height.
    /// It retains ordinary (non-artillery) target reach before release.
    pub drop_ceiling: Option<i32>,
    /// Use the projected unit launch vector for a voxel payload.
    pub voxel_drop: bool,
    pub instant: InstantAim,
    pub inviso: bool,
    /// Ordinary rounds iterate Cluster, including the default single burst.
    /// Airburst and direct weapon effects use one separate detonation.
    pub cluster: Option<u32>,
    /// Nonzero on self-propelled guided rounds, in 256ths of a turn.
    pub turn: u8,
    /// Preserve launch height while steering in the horizontal plane.
    pub level: bool,
    /// Delay before the proximity fuse can trigger, in combat ticks.
    pub arm: u16,
    pub mount: GunMount,
    /// One-based optical weapon id; zero uses ordinary projectile presentation.
    pub laser_id: u32,
    pub style: u8,
    pub speed_256: u16,
    pub spread_256: u16,
    pub edge_1000: u16,
    pub affects_allies: bool,
    pub anim: [u8; 16],
    /// One-based warhead key carried by the actual weapon, independent of its host.
    pub payload_id: u32,
    /// Index into the owning match's presentation table. Zero is unconfigured.
    pub impact_id: u32,
    /// One-based index of the weapon's own firing animation list.
    pub muzzle_id: u32,
    pub burst: u8,
    pub burst_delays: [u8; 7],
    pub minimum_256: u32,
    pub launch_ticks: u16,
    pub rocket: Option<RocketRules>,
    pub designate: bool,
    /// This weapon can fire while submerged or cloaked.
    pub silent_fire: bool,
    /// True when the weapon suppresses disclosure to the target house.
    pub concealed_fire: bool,
    /// No hull alignment required for this particular weapon slot.
    pub omni_fire: bool,
    /// The weapon cannot release while its carrier is in transit.
    pub stationary_fire: bool,
    /// A wave with zero ambient damage still travels and refracts the surface.
    pub sonic_damage: Option<i32>,
    /// The shot opens a spark, flame or rail stream at the muzzle.
    pub particle_stream: bool,
    /// One-based fire system profile. Its particles own damage, even if its
    /// shot happens to specify a nonzero strength.
    pub fire_profile: u32,
    /// This shot cannot reserve projected damage. This flag never changes
    /// aim, guidance, physical scatter or the eventual damage at impact.
    pub uncertain_hit: bool,
    /// The shot opens a magnetic field that lasts as long as the order.
    pub magnetic: bool,
    pub acceleration_q8: u16,
    /// Fire-tracer RGB when the bound weapon slot has `IsRadBeam`; else `None`.
    pub beam: Option<[u8; 3]>,
}

impl Ballistics {
    pub(super) fn vertical_drop(&self) -> Option<i32> {
        self.drop_ceiling
            .filter(|_| self.launch_ticks == 0 && self.rocket.is_none())
    }

    pub(super) fn predicts_damage(&self) -> bool {
        !self.uncertain_hit && self.sonic_damage.is_none()
    }

    /// A launcher checks its own range against the target's footprint.
    /// Its child flies towards a fixed point, but the launcher isn't artillery.
    pub(in crate::battle) fn arcing_range(&self) -> bool {
        self.style == 1 && self.rocket.is_none()
    }

    /// Non-turning projectiles derive their acceleration threshold from
    /// weapon range and world gravity, independently of the drop's acceleration.
    pub fn drop_speed(range: i32, gravity: u16, floater: bool) -> u16 {
        let speed = arc::scaled_muzzle_speed(i64::from(range.max(0)), i64::from(gravity), floater);
        u16::try_from(speed).unwrap_or(u16::MAX)
    }

    /// Eight-way flash lists start at screen north and run clockwise.
    /// Other lists use their first entry for every facing.
    pub fn muzzle_index(yaw32: u16, count: usize) -> usize {
        if count != 8 {
            return 0;
        }
        ((45 * 32 - i32::from(yaw32) + 45 * 16).rem_euclid(360 * 32) / (45 * 32)) as usize
    }

    /// Waves and particle streams arm the weapon's own ROF after every shot:
    /// no burst gap, random draw, rank or status modifier applies.
    fn fixed_rearm(&self) -> bool {
        self.sonic_damage.is_some() || self.particle_stream
    }
}

/// Committed multi-shot volley on one attacker. `left == 0` means idle ([`Default`]).
#[derive(Clone, Debug, Default)]
pub(super) struct BurstState {
    /// Shots still owed after the last successful fire.
    left: u8,
    /// Index into `delays` for the cooldown armed after the last fire.
    index: u8,
    /// Target id locked for this volley.
    target: u32,
    /// Base weapon ROF. Apply the firer's modifiers when rearming.
    rof: u16,
    /// Snapshot of inter-shot delays for this volley.
    delays: [u8; 7],
}

impl BurstState {
    pub(super) fn continues_at(&self, target: u32) -> bool {
        self.left != 0 && self.target == target
    }
}

/// Only units with more inter-shot intervals than fit inline need a row.
/// Keep the committed delays stable if the weapon is rebound during a volley.
#[derive(Default)]
struct BurstTail {
    configured: Option<Arc<[u8]>>,
    committed: Option<Arc<[u8]>>,
}

const MIN_FLIGHT: u16 = 1;

/// A ballistic round retained its position for one object visit. The key is
/// stable even if the firer moves, turns, or no longer exists when drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoundHold {
    pub launched: u32,
    pub from: u32,
    pub slot: u8,
    pub tick: u32,
}

impl RoundHold {
    pub fn key(self) -> (u32, u32, u8) {
        (self.launched, self.from, self.slot)
    }
}

/// One HP drop for presentation. Attacker identity and position never leave combat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DamageCue {
    pub tick: u32,
    pub target: u32,
    pub x: i32,
    pub y: i32,
    pub previous: i32,
    pub current: i32,
    pub strength: i32,
    pub side: u8,
    pub kind: u8,
    pub sourced: bool,
    pub single_cell: bool,
}

pub type MuzzleClocks = alloc::boxed::Box<[Option<(u32, u32)>]>;

/// In-flight and per-tick impact / hit buffers. Scratch vecs are reused across detonations.
#[derive(Default)]
pub(super) struct Projectiles {
    payloads: Vec<super::WarheadEffects>,
    pub(super) disclosures: Vec<FireSight>,
    pub(super) aircraft_sight: Vec<AircraftSight>,
    /// Only vehicles with an active stride or turn need a pre-movement pose.
    drive_targets: Vec<lead::DriveTarget>,
    bridge_strength: Option<u16>,
    jitter_rearm: bool,
    campaign_reload: Option<(VeteranRate, VeteranRate)>,
    burst_tails: BTreeMap<u32, BurstTail>,
    flights: Vec<Flight>,
    /// Sorted positions of live boarding rounds, rebuilt during compaction.
    boarding_flights: Vec<usize>,
    disks: Vec<disk::Charge>,
    disk_segments: Vec<(Shot, [[i32; 3]; 2])>,
    landings: Vec<boarding::Landing>,
    waves: Vec<sonic::Wave>,
    fire: fire::Streams,
    fields: Vec<magnetic::Field>,
    wave_rounds: Vec<sonic::Companion>,
    racks: BTreeMap<u32, rocket::Rack>,
    rockets: rocket::Rockets,
    holds: Vec<RoundHold>,
    timings: Vec<ImpactTiming<(u32, u32)>>,
    muzzle_ticks: Vec<MuzzleClocks>,
    local_move_flash_ticks: u32,
    pub(super) infantry_blast_ticks: u32,
    animations: Vec<animation::Animation>,
    escapes: Vec<escapes::Escape>,
    ground_contacts: Vec<animation::GroundContact>,
    pub(super) animation_id: u64,
    /// Last effect in front of the current object, including persistent layers.
    pub(super) effect_prefix: Option<u64>,
    pub(super) displaced_layers: usize,
    fragments: Vec<fragments::Fragment>,
    fragment_effects: Vec<FragmentEffect>,
    debris_profiles: BTreeMap<u32, crate::combat::debris::Profile>,
    pub(super) debris_bursts: Vec<(
        super::CombatVisual,
        crate::combat::debris::Source,
        crate::combat::debris::Loss,
    )>,
    impacts: Vec<Shot>,
    hits: Vec<Shot>,
    /// Ordered damage records shared by combat observers and AI.
    /// Layout: `(victim_id, victim_side, victim_kind, firer_id, firer_side, damage)`.
    wounds: Vec<(u32, u8, u8, u32, u8, i32)>,
    combat_start: usize,
    before_projectiles: bool,
    settled_end: usize,
    /// Only sourced campaign wounds with two distinct owners enter this list.
    house_hits: Vec<(u32, u32, u32, i32)>,
    settled_house_end: usize,
    damage_cues: Vec<DamageCue>,
    settled_cues: usize,
    candidates: Vec<BlastReceiver>,
    deaths: death::Chain,
    /// Readable campaign HP drops for the current observe window (`is_combat` flag).
    /// Cleared with [`Battle::hits`] at the start of [`Battle::advance_projectiles`].
    health_changes: Vec<(u32, i32, i32, i32, bool)>,
    /// Deferred script HP drops from [`Battle::scenario_damage`] (always `is_combat=false`).
    /// Promoted into `health_changes` on the next [`Battle::advance_projectiles`] cleanup.
    health_pending: Vec<(u32, i32, i32, i32, bool)>,
    /// Sparse per-unit impact overlays (wall / shrapnel / scatter). Sorted by unit id.
    impacts_bound: Vec<BoundImpact>,
    /// DrainWeapon per unit slot (primary/secondary). Sorted by unit id.
    drain_flags: Vec<BoundDrain>,
    /// Reused shrapnel target ids for one detonation.
    shrapnel_ids: Vec<u32>,
    reflection_cells: Vec<(i32, i32, i32, u32)>,
}

#[derive(Clone, Copy)]
struct BoundImpact {
    id: u32,
    slots: [ImpactProfile; 2],
}

#[derive(Clone, Copy)]
struct BoundDrain {
    id: u32,
    /// `[primary, secondary]` DrainWeapon flags.
    slots: [bool; 2],
}

impl Projectiles {
    fn push_round(&mut self, flight: Flight) {
        if flight.boarding {
            self.boarding_flights.push(self.flights.len());
        }
        self.flights.push(flight);
    }

    pub(super) fn has_following_object(&self, actor: u64) -> bool {
        self.flights.last().is_some_and(|r| r.after_unit >= actor)
            || self
                .animations
                .last()
                .is_some_and(|a| a.after_unit >= actor)
    }

    /// A removed actor shifts only its immediate successor behind the visit
    /// cursor. Both compact arrays are in insertion order. Each record retains
    /// the actor frontier at insertion, even as earlier records disappear.
    pub(super) fn displace_after(&mut self, actor: u64, next_actor: u64) -> bool {
        if actor == 0 || actor >= next_actor {
            return false;
        }
        let i = self.flights.partition_point(|r| r.after_unit < actor);
        let j = self.animations.partition_point(|a| a.after_unit < actor);
        if let Some(fx) = self.animations.get_mut(j)
            && fx.before <= i
            && fx.after_unit < next_actor
        {
            fx.displaced = true;
            return true;
        }
        if let Some(round) = self.flights.get_mut(i)
            && round.after_unit < next_actor
        {
            round.displaced = true;
            return true;
        }
        false
    }
}

#[derive(Clone, Copy, Default)]
struct Flight {
    /// Host at release, or zero for a shot fired from the field. A contact
    /// can arrive after its passenger has left or changed transports.
    rider_host: u32,
    /// An ownership round stays non-damaging if its source disappears.
    control: bool,
    particle_carrier: bool,
    after_unit: u64,
    displaced: bool,
    boarding: bool,
    /// A zero-flight contact resolved before the target's first drive visit.
    rest_contact: bool,
    /// Row of a newly launched guided round, valid only during this visit.
    launch_row: Option<usize>,
    effect_prefix: u64,
    elite: bool,
    gunner_mode: Option<u8>,
    /// One-based index into the active rocket pool.
    rocket: u32,
    inviso: bool,
    cluster: Option<u32>,
    missile: Option<guidance::Missile>,
    shell: Option<arc::Shell>,
    /// Physical contact or scatter point, independent of target motion.
    contact_point: Option<[i32; 3]>,
    optics: Option<reflections::Optics>,
    due_tick: u32,
    from_id: u32,
    to_id: u32,
    from_x: i32,
    from_y: i32,
    from_air_height: u32,
    aim_x: i32,
    aim_y: i32,
    style: u8,
    flight: u16,
    anim: [u8; 16],
    impact_id: u32,
    damage: i32,
    verses: [i32; 11],
    firer_side: u8,
    targets: u8,
    spread_256: u16,
    edge_1000: u16,
    affects_allies: bool,
    /// Weapon slot used at fire time (warhead / impact profile).
    slot: u8,
    payload_id: u32,
    infantry_death: u8,
    collision: ImpactCollision,
    wall: bool,
    wall_absolute: bool,
    wood: bool,
    shrapnel_count: u8,
    shrapnel_damage: i32,
    shrapnel_range_256: u16,
    shrapnel_speed_256: u16,
    shrapnel_targets: u8,
    /// Child split marker (empty-cell remainder aims only for non-shrapnel parents
    /// when no unit targets remain; shrapnel children skip further splits).
    is_shrapnel: bool,
    /// Weapon `RadLevel` carried from [`ImpactProfile`] (`0` = no site).
    rad_level: u16,
    /// Site radius already as `ceil(CellSpread) + 1` (`0` = skip).
    rad_radius_256: u16,
}

/// Release-time aircraft and aim cells, with absolute heights in leptons.
/// The firing commander observes the aircraft independently of enemy disclosure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AircraftSight {
    pub viewer: u8,
    pub origin: [i32; 3],
    pub target: [i32; 3],
}

/// Location and viewer fixed at discharge, before any ownership or damage effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FireSight {
    pub viewer: u8,
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl Battle {
    /// Bind the match's immutable payload table before any shots are launched.
    pub fn set_projectile_payloads(&mut self, payloads: &[super::WarheadEffects]) {
        self.projectiles.payloads.clear();
        self.projectiles.payloads.extend_from_slice(payloads);
    }

    /// A controller keeps its links when a promotion or passenger changes
    /// the gun. Only the currently mounted payload can create a new link.
    pub(super) fn control_primary(&self, agent: &super::Agent) -> bool {
        agent.special.capacity != 0
            && (agent.ballistics[0].payload_id == 0
                || self.control_payload(agent.ballistics[0].payload_id))
    }

    pub(super) fn control_payload(&self, payload: u32) -> bool {
        payload
            .checked_sub(1)
            .and_then(|i| self.projectiles.payloads.get(i as usize))
            .is_some_and(|effects| effects.mind_control)
    }

    pub(super) fn supports_payload(
        &self,
        agent: &super::Agent,
        slot: u8,
        gun: &Ballistics,
    ) -> bool {
        (slot == 0 && agent.special.capacity != 0) || !self.control_payload(gun.payload_id)
    }

    /// Check the active weapon after resolving the order's recipients.
    pub fn uses_control_weapon(&self, id: u32) -> bool {
        self.index_of(id)
            .is_some_and(|i| self.control_primary(&self.agents[i]))
    }

    /// An occupant, passenger or alternate weapon can fire through a host
    /// whose own slot differs or changes before impact. Standalone callers
    /// without a rules table can still bind effects directly to a slot.
    fn projectile_effects(&self, payload: u32, from: u32, slot: u8) -> super::WarheadEffects {
        payload
            .checked_sub(1)
            .and_then(|i| self.projectiles.payloads.get(i as usize))
            .copied()
            .unwrap_or_else(|| self.warhead_effects(from, slot))
    }

    /// An active erasure excludes ordinary warheads. Resolve the selected
    /// slot, including weapons carried by passengers, before accepting fire.
    pub(super) fn can_aim_during_erasure(&self, ui: usize, ti: usize) -> bool {
        !self.is_warped(self.units[ti].id)
            || self.select_base_weapon(ui, ti).is_some_and(|(slot, _, _)| {
                let gun = &self.agents[ui].ballistics[usize::from(slot)];
                self.projectile_effects(gun.payload_id, self.units[ui].id, slot)
                    .temporal
            })
    }

    pub(super) fn payload_can_target(
        &self,
        target: u32,
        from: u32,
        slot: u8,
        gun: &Ballistics,
    ) -> bool {
        !self.is_warped(target) || self.projectile_effects(gun.payload_id, from, slot).temporal
    }

    fn flight_effects(&self, shot: &Flight) -> super::WarheadEffects {
        self.projectile_effects(shot.payload_id, shot.from_id, shot.slot)
    }

    pub fn aircraft_sight(&self) -> &[AircraftSight] {
        &self.projectiles.aircraft_sight
    }

    pub fn fire_sight(&self) -> &[FireSight] {
        &self.projectiles.disclosures
    }

    pub(super) fn stamp_projectile_payloads(&self, stamp: &mut super::SyncStamp) {
        if !self.projectiles.disks.is_empty() {
            stamp.word(self.projectiles.disks.len() as u32);
            for charge in &self.projectiles.disks {
                charge.stamp(stamp);
            }
        }
        self.stamp_structure_refits(stamp);
        self.stamp_crew_strides(stamp);
        stamp.word(self.projectiles.flights.len() as u32);
        for flight in &self.projectiles.flights {
            stamp.word(flight.from_id);
            if flight.rider_host != 0 {
                stamp.word(flight.rider_host);
            }
            stamp.word(flight.to_id);
            stamp.word(flight.due_tick);
            stamp.word(flight.payload_id);
            if flight.boarding {
                stamp.point((flight.aim_x, flight.aim_y));
                stamp.point((flight.from_x, flight.from_y));
            }
            if flight.particle_carrier || flight.control {
                stamp.word(u32::from(flight.particle_carrier) | (u32::from(flight.control) << 1));
            }
            stamp.wide(flight.after_unit);
            stamp.word(flight.effect_prefix as u32);
            stamp.word((flight.effect_prefix >> 32) as u32);
            if flight.rocket != 0 {
                self.stamp_rocket_exhaust(flight.rocket, stamp);
            }
            if let Some(missile) = &flight.missile {
                missile.stamp(stamp, self.missile_safety_altitude);
            }
        }
    }

    pub(super) fn disclose_fire(&mut self, source: usize, target: usize, concealed: bool) {
        let viewer = self.units[target].side;
        if concealed
            || viewer == self.units[source].side
            || viewer == super::SIDE_NEUTRAL
            || !self.person_controlled(target)
        {
            return;
        }
        // Fire is disclosed to the commander of the victim at shot time.
        // Allied observers only share ordinary sight, not this disclosure.
        let viewer = if self.campaign {
            super::SIDE_PLAYER
        } else {
            viewer
        };
        let [x, y, z] = self.object_center_256(source);
        self.projectiles.disclosures.push(FireSight {
            viewer,
            x: (x + 128).div_euclid(256),
            y: (y + 128).div_euclid(256),
            z,
        });
    }

    /// Bind primary / secondary ballistics on a living unit. Does not change HP or weapon spec.
    pub fn configure_ballistics(
        &mut self,
        id: u32,
        primary: Ballistics,
        secondary: Ballistics,
    ) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        self.bind_rails(id, primary.rocket.or(secondary.rocket));
        self.agents[i].ballistics = [primary, secondary];
        if !self.projectiles.burst_tails.is_empty() {
            self.set_burst_tail(i, &[]);
        }
        true
    }

    /// Bind the unit's extra BurstDelay entries, starting at the eighth gap.
    /// Both weapon slots use the same unit-level delay list.
    pub fn configure_burst_tail(&mut self, id: u32, tail: &[u8]) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        self.set_burst_tail(i, tail);
        true
    }

    fn set_burst_tail(&mut self, i: usize, tail: &[u8]) {
        let id = self.units[i].id;
        let rows = &mut self.projectiles.burst_tails;
        if tail.is_empty() {
            if self.agents[i].burst.left == 0 {
                rows.remove(&id);
            } else if let Some(row) = rows.get_mut(&id) {
                row.configured = None;
            }
        } else {
            let row = rows.entry(id).or_default();
            if row.configured.as_deref() != Some(tail) {
                row.configured = Some(Arc::from(tail));
            }
        }
    }

    pub(super) fn forget_burst_tail(&mut self, id: u32) {
        self.projectiles.burst_tails.remove(&id);
    }

    /// Bind wall / scatter / shrapnel overlay on a living unit's weapon slot (`0`/`1`).
    pub fn configure_impact(&mut self, id: u32, slot: u8, profile: ImpactProfile) -> bool {
        if slot > 1 {
            return false;
        }
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        let slot = usize::from(slot);
        let mut profile = profile;
        if profile.shrapnel_targets == 0 {
            profile.shrapnel_targets = TARGETS_ALL;
        }
        match self
            .projectiles
            .impacts_bound
            .binary_search_by_key(&id, |b| b.id)
        {
            Ok(idx) => {
                self.projectiles.impacts_bound[idx].slots[slot] = profile;
            }
            Err(idx) => {
                let mut slots = [ImpactProfile::default(); 2];
                slots[slot] = profile;
                self.projectiles
                    .impacts_bound
                    .insert(idx, BoundImpact { id, slots });
            }
        }
        true
    }

    /// Bound impact overlay for `id` / slot, or default (no wall / shrapnel).
    pub fn impact_profile(&self, id: u32, slot: u8) -> ImpactProfile {
        if slot > 1 {
            return ImpactProfile::default();
        }
        let slot = usize::from(slot);
        match self
            .projectiles
            .impacts_bound
            .binary_search_by_key(&id, |b| b.id)
        {
            Ok(idx) => self.projectiles.impacts_bound[idx].slots[slot],
            Err(_) => ImpactProfile::default(),
        }
    }

    /// Bind DrainWeapon flags for a living unit's primary / secondary slots.
    /// When set, [`Battle::fire_shot`] attaches via [`Battle::drain_attach`] and
    /// skips ordinary HP / splash (baseline Weapon.fire DrainWeapon path).
    pub fn configure_drain_weapon(&mut self, id: u32, primary: bool, secondary: bool) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        let slots = [primary, secondary];
        match self
            .projectiles
            .drain_flags
            .binary_search_by_key(&id, |b| b.id)
        {
            Ok(idx) => {
                if primary || secondary {
                    self.projectiles.drain_flags[idx].slots = slots;
                } else {
                    self.projectiles.drain_flags.remove(idx);
                }
            }
            Err(idx) => {
                if primary || secondary {
                    self.projectiles
                        .drain_flags
                        .insert(idx, BoundDrain { id, slots });
                }
            }
        }
        true
    }

    /// Whether `id` / slot is a DrainWeapon (default false).
    pub fn is_drain_weapon(&self, id: u32, slot: u8) -> bool {
        if slot > 1 {
            return false;
        }
        let slot = usize::from(slot);
        match self
            .projectiles
            .drain_flags
            .binary_search_by_key(&id, |b| b.id)
        {
            Ok(idx) => self.projectiles.drain_flags[idx].slots[slot],
            Err(_) => false,
        }
    }

    /// Only aircraft on a release pass override ordinary timed bursts.
    /// Both collection and rearm must commit to the same number of shots.
    fn release_rounds(&self, id: u32, gun: &Ballistics) -> Option<u8> {
        if gun.burst <= 1 || gun.fire_once || gun.fixed_rearm() || !self.fixed_wing_release(id) {
            return None;
        }
        Some(if self.airfield.single_round {
            1
        } else {
            gun.burst
        })
    }

    /// Reserve consecutive requests before dispatch compacts the shot buffer.
    /// Every round gets its own muzzle, trajectory and impact record.
    pub(super) fn collect_weapon_shot(&mut self, ui: usize, slot: u8, to: u32, x: i32, y: i32) {
        let agent = &self.agents[ui];
        let gun = &agent.ballistics[usize::from(slot)];
        let rounds = if agent.mobility == MOBILITY_FLY {
            self.release_rounds(self.units[ui].id, gun).unwrap_or(1)
        } else {
            1
        };
        for _ in 0..rounds {
            self.collect_shot(ui, to, x, y);
        }
    }

    /// Whether unit index `ui` still owes shots in a committed burst volley.
    pub(super) fn bursting(&self, ui: usize) -> bool {
        self.agents.get(ui).is_some_and(|a| a.burst.left > 0)
    }

    /// Drop invalid committed bursts and restore weapon ROF (no free skip of remaining reload).
    /// Called before `tick_spin` / `resolve_combat`. Stance clears burst without touching cooldown.
    pub(super) fn tick_bursts(&mut self) {
        self.check_bursts_in(0..self.units.len());
    }

    pub(super) fn check_bursts_in(&mut self, actors: core::ops::Range<usize>) {
        for ui in actors {
            if self.agents[ui].burst.left == 0 || self.agents[ui].scan.visited_release {
                continue;
            }
            if self.burst_still_valid(ui) {
                continue;
            }
            let rof = self.house_reload(self.units[ui].id, None, self.agents[ui].burst.rof);
            self.agents[ui].burst = BurstState::default();
            self.agents[ui].cooldown = self.effective_rof_delay(self.units[ui].id, rof);
        }
    }

    /// Preserve only the suffix added by the host after the last simulation step.
    pub(super) fn begin_wound_tick(&mut self) {
        self.help.begin_step();
        let p = &mut self.projectiles;
        p.wounds.drain(..p.settled_end);
        p.house_hits.drain(..p.settled_house_end);
        p.settled_house_end = 0;
        p.damage_cues.drain(..p.settled_cues);
        p.settled_cues = 0;
        p.settled_end = 0;
        p.combat_start = 0;
        p.impacts.clear();
        p.hits.clear();
        p.before_projectiles = true;
    }

    pub(super) fn finish_wound_tick(&mut self) {
        self.help.finish_step();
        self.projectiles.settled_end = self.projectiles.wounds.len();
        self.projectiles.settled_house_end = self.projectiles.house_hits.len();
        self.projectiles.settled_cues = self.projectiles.damage_cues.len();
    }

    pub fn damage_cues(&self) -> &[DamageCue] {
        &self.projectiles.damage_cues
    }

    /// Presentation may consume host damage immediately. AI keeps its own read window.
    pub fn clear_damage_cues(&mut self) {
        self.projectiles.damage_cues.clear();
        self.projectiles.settled_cues = 0;
    }

    /// Reset the combat view while keeping earlier damage for this tick's AI update.
    pub(super) fn advance_projectiles(&mut self) {
        // Early damage (charges, radiation and powers) can already have
        // detonated death weapons. Keep those events for this step.
        if !core::mem::take(&mut self.projectiles.before_projectiles) {
            self.projectiles.impacts.clear();
            self.projectiles.hits.clear();
        }
        self.projectiles.holds.clear();
        self.projectiles.fragment_effects.clear();
        self.projectiles.combat_start = self.projectiles.wounds.len();
        // Same-tick cleanup as hits: drop prior readable campaign HP events, then
        // promote deferred script damage into the readable buffer (Vec reuse).
        self.projectiles.health_changes.clear();
        core::mem::swap(
            &mut self.projectiles.health_changes,
            &mut self.projectiles.health_pending,
        );
        // A newly released disk first advances on the following combat step.
        self.advance_disks();
    }

    pub fn round_holds(&self) -> &[RoundHold] {
        &self.projectiles.holds
    }

    fn removed_predecessors_since(&mut self, first: usize) -> usize {
        self.projectiles.effect_prefix = None;
        core::mem::take(&mut self.projectiles.displaced_layers)
            + self.combat_visuals[first..]
                .iter()
                .filter(|row| {
                    matches!(
                        row.kind,
                        super::CombatVisualKind::VehicleDeath
                            | super::CombatVisualKind::BuildingDeath
                    )
                })
                .count()
    }

    /// Visit rounds in insertion order, including fragments appended during
    /// this pass. Removing a slot moves its successor into the slot just
    /// visited. Keep that successor for the next tick. Compact in one pass.
    pub(super) fn visit_projectiles(&mut self, start: usize) {
        if start == self.projectiles.flights.len()
            && self.projectiles.animations.is_empty()
            && self.projectiles.escapes.is_empty()
        {
            self.projectiles.ground_contacts.clear();
            return;
        }
        self.ensure_occupancy();
        let entries = &mut self.projectiles.boarding_flights;
        if start == 0 {
            entries.clear();
        } else {
            entries.truncate(entries.partition_point(|&pos| pos < start));
        }
        let mut read = start;
        let mut write = start;
        let mut skipped = 0usize;
        let mut read_piece = 0;
        let mut write_piece = 0;
        let mut smoke = super::smoke::SmokePass::default();
        let mut sparks = super::control::sparks::SparkPass::default();
        let mut ground = animation::GroundPass::default();
        let mut sonic = sonic::Pass::default();
        let mut fire = fire::Pass::default();
        let mut read_fx = 0;
        let mut write_fx = 0;
        let mut crew = escapes::Pass::default();
        loop {
            if crew.due(&self.projectiles, read, read_fx) {
                crew.visit(self, write, write_fx, &mut skipped);
                continue;
            }
            if read >= self.projectiles.flights.len()
                && read_fx >= self.projectiles.animations.len()
            {
                break;
            }
            // Both arrays keep insertion order. Store the flight prefix on each
            // animation so a timer never needs a full projectile-sized slot.
            if let Some(mut fx) = self.projectiles.animations.get(read_fx).copied()
                && fx.before <= read
            {
                read_fx += 1;
                if fx.is_control_ring() && !self.control_ring_live(fx.id) {
                    continue;
                }
                let held = core::mem::take(&mut fx.displaced) || skipped != 0;
                skipped = skipped.saturating_sub(1);
                // Fragment ids are a sparse, ordered subset of animation ids.
                // Both vectors can grow during this pass and compact in place.
                let done = if let Some(mut piece) =
                    self.projectiles.fragments.get(read_piece).copied()
                    && piece.id == fx.id
                {
                    read_piece += 1;
                    let first = self.combat_visuals.len();
                    self.projectiles.effect_prefix = Some(fx.id);
                    let done = !held && piece.visit(self);
                    skipped += self.removed_predecessors_since(first);
                    if !done {
                        self.projectiles.fragments[write_piece] = piece;
                        write_piece += 1;
                    }
                    done
                } else if fire.owns(&self.projectiles.fire, fx.id) {
                    let first = self.combat_visuals.len();
                    self.projectiles.effect_prefix = Some(fx.id);
                    let done = fire.visit(self, held);
                    skipped += self.removed_predecessors_since(first);
                    done
                } else if sonic.owns(&self.projectiles, fx.id) {
                    let first = self.combat_visuals.len();
                    self.projectiles.effect_prefix = Some(fx.id);
                    let done = sonic.visit(self, fx.id, held);
                    skipped += self.removed_predecessors_since(first);
                    done
                } else if smoke.owns(&self.damage_smoke, fx.id) {
                    smoke.visit(self, held)
                } else if sparks.owns(self, fx.id) {
                    sparks.visit(self, held)
                } else {
                    fx.finished(held)
                };
                ground.visit(self, fx, done, held);
                if done {
                    skipped += 1;
                } else {
                    fx.before = write;
                    self.projectiles.animations[write_fx] = fx;
                    write_fx += 1;
                }
                continue;
            }
            let mut flight = self.projectiles.flights[read];
            read += 1;
            let row = flight.launch_row.take();
            let course = if core::mem::take(&mut flight.displaced) || skipped != 0 {
                skipped = skipped.saturating_sub(1);
                if flight.style == 1 && !flight.is_shrapnel {
                    self.projectiles.holds.push(RoundHold {
                        launched: flight.due_tick.saturating_sub(u32::from(flight.flight)),
                        from: flight.from_id,
                        slot: flight.slot,
                        tick: self.tick,
                    });
                    flight.flight = flight.flight.saturating_add(1);
                }
                flight.due_tick = flight.due_tick.saturating_add(1);
                guidance::Course::Flying
            } else {
                if flight.rocket != 0 {
                    self.fly_rocket(&mut flight)
                } else {
                    self.guide_missile(&mut flight)
                }
            };
            let removed = !matches!(course, guidance::Course::Flying);
            skipped += usize::from(removed);
            if let Some(index) = row {
                let tracer = &mut self.shot_buf[index];
                if removed {
                    tracer.flight = 0;
                    tracer.style = 0;
                } else {
                    tracer.style = 2;
                    tracer.flight = flight.flight.max(1);
                }
            }
            match course {
                guidance::Course::Flying => {
                    if flight.boarding {
                        self.projectiles.boarding_flights.push(write);
                    }
                    self.projectiles.flights[write] = flight;
                    write += 1;
                }
                guidance::Course::Expired if flight.boarding => {
                    self.boarding_contact(flight, false)
                }
                guidance::Course::Impact if flight.particle_carrier => {}
                guidance::Course::Impact => {
                    self.projectiles.effect_prefix = Some(flight.effect_prefix);
                    // Structures and vehicles already had their turn. Each removal before
                    // the cursor also moves a successor behind that cursor.
                    let first = self.combat_visuals.len();
                    self.resolve_clusters(flight);
                    skipped += self.removed_predecessors_since(first);
                }
                guidance::Course::Expired => {}
            }
        }
        self.projectiles.flights.truncate(write);
        self.projectiles.animations.truncate(write_fx);
        crew.finish(&mut self.projectiles);
        debug_assert_eq!(read_piece, self.projectiles.fragments.len());
        self.projectiles.fragments.truncate(write_piece);
        smoke.finish(&mut self.damage_smoke);
        sparks.finish(self);
        ground.finish(self);
        fire.finish(&mut self.projectiles.fire);
        sonic.finish(&mut self.projectiles);
    }

    #[cfg(test)]
    pub(super) fn fire_shot(&mut self, index: usize, ai: usize, ti: usize) -> bool {
        let start = self.projectiles.flights.len();
        let fired = self.enqueue_shot(index, index, ai, ti);
        self.visit_projectiles(start);
        fired
    }

    /// Commit the weapon and its cooldown before the projectile pass.
    pub(super) fn enqueue_shot(
        &mut self,
        index: usize,
        output: usize,
        ai: usize,
        ti: usize,
    ) -> bool {
        self.enqueue_aim(index, output, ai, Some(ti))
    }

    /// Cell fire uses the same weapon, dispersion, flight and detonation as
    /// object fire. Only a real target can acquire a lock or provide a lead.
    pub(super) fn enqueue_aim(
        &mut self,
        index: usize,
        output: usize,
        ai: usize,
        ti: Option<usize>,
    ) -> bool {
        if index >= self.shot_buf.len() || ai >= self.units.len() || self.units[ai].hp <= 0 {
            return false;
        }
        if ti.is_some_and(|i| {
            i >= self.units.len() || self.units[i].hp <= 0 || !self.tracked_target_visible(ai, i)
        }) {
            return false;
        }
        let cell = ti.map_or((self.shot_buf[index].tx, self.shot_buf[index].ty), |i| {
            (self.units[i].x, self.units[i].y)
        });
        let Some(payload) = self.shot_payload(ai, ti, cell) else {
            return false;
        };
        if self.agents[ai].area_slot == Some(payload.slot) {
            return self.enqueue_area(index, output, ai);
        }
        let launch = Launch {
            index,
            output,
            shooter: ai,
            target: ti,
            cell,
            area_deck: None,
            rider: None,
        };
        self.launch_payload(launch, payload)
    }

    /// Area fire targets the firer's own cell. It has no contact to track,
    /// but shares the normal fire, reload, impact and animation pipeline.
    pub(super) fn enqueue_area(&mut self, index: usize, output: usize, ai: usize) -> bool {
        let agent = &self.agents[ai];
        let (Some(slot), Some(spec)) = (agent.area_slot, agent.spec.as_ref()) else {
            return false;
        };
        let (weapon, ballistics) = match (slot, spec.secondary.as_ref()) {
            (0, _) => (super::primary_weapon(spec), agent.ballistics[0]),
            (1, Some(secondary)) => (super::secondary_weapon(secondary), agent.ballistics[1]),
            (1, None) => {
                let Some((weapon, gun)) = agent
                    .area_profile
                    .as_ref()
                    .and_then(|profile| profile.exclusive.as_ref())
                else {
                    return false;
                };
                (super::secondary_weapon(weapon), *gun)
            }
            _ => return false,
        };
        // A moving unit may already own the next cell. Resolve AreaFire
        // from the body at discharge, not its movement reservation.
        let ([px, py, _], deck) = self.surface_position_at(ai);
        let cell = ((px + 128).div_euclid(256), (py + 128).div_euclid(256));
        self.shot_buf[index].to = 0;
        self.shot_buf[index].x = cell.0;
        self.shot_buf[index].y = cell.1;
        self.shot_buf[index].tx = cell.0;
        self.shot_buf[index].ty = cell.1;
        let payload = ShotPayload::new(slot, ballistics, weapon);
        let launch = Launch {
            index,
            output,
            shooter: ai,
            target: None,
            cell,
            area_deck: Some(deck),
            rider: None,
        };
        self.launch_payload(launch, payload)
    }

    /// A passenger fires from its carrier's position. The weapon, cooldown,
    /// veterancy and projectile owner remain those of the passenger.
    pub(super) fn enqueue_rider_shot(
        &mut self,
        carrier: usize,
        target: usize,
        rider: usize,
        id: u32,
        payload: ShotPayload,
    ) {
        let victim = self.units[target];
        let index = self.shot_buf.len();
        self.collect_shot(carrier, victim.id, victim.x, victim.y);
        self.shot_buf[index].from = id;
        let launch = Launch {
            index,
            output: index,
            shooter: carrier,
            target: Some(target),
            cell: (victim.x, victim.y),
            area_deck: None,
            rider: Some(rider),
        };
        if !self.launch_payload(launch, payload) {
            self.shot_buf.pop();
        }
    }

    /// A rocket remembers the ground contact at release, not the cell reserved
    /// for movement. The target can move away without steering it afterwards.
    fn rocket_aim_point(
        &self,
        target: Option<usize>,
        (x, y): (i32, i32),
        collision: ImpactCollision,
        scattered: bool,
    ) -> [i32; 3] {
        if !scattered
            && collision != ImpactCollision::Wall
            && let Some(i) = target
            && self.units[i].hp > 0
            && self.units[i].kind != super::KIND_BASE
            && !self.air_target(i)
        {
            return self.surface_position_at(i).0;
        }
        if collision == ImpactCollision::OnBridge {
            self.cell_aim_point(x, y)
        } else {
            self.ground_aim_point(x, y)
        }
    }

    fn launch_payload(&mut self, launch: Launch, payload: ShotPayload) -> bool {
        let Launch {
            index,
            output,
            shooter: ai,
            target: ti,
            cell,
            area_deck,
            rider,
        } = launch;
        let ShotPayload {
            slot,
            mut ballistics,
            range_256,
            mut damage,
            verses,
            rof,
            targets,
        } = payload;
        let from_id = rider.map_or(self.units[ai].id, |_| self.shot_buf[index].from);
        if let Some(ti) = ti
            && !self.payload_can_target(self.units[ti].id, from_id, slot, &ballistics)
        {
            return false;
        }
        let boarding = ballistics.limbo_launch
            && rider.is_none()
            && self.warhead_effects(self.units[ai].id, slot).parasite;
        if boarding && ti.is_none_or(|i| !self.parasite_target_ok(i)) {
            return false;
        }
        if ballistics.suicide && rider.is_none() {
            self.suicide_release(ai);
            return false;
        }
        if damage == 0 && ballistics.fire_profile == 0 {
            return false;
        }

        // Use the recorded origin for both the launch and the impact.
        let from_x = self.shot_buf[index].x;
        let from_y = self.shot_buf[index].y;
        let to_id = ti.map_or(0, |i| self.units[i].id);
        if self.projectiles.fire_linked(from_id)
            || (ballistics.fire_profile != 0 && matches!(self.agents[ai].order, Order::Move { .. }))
        {
            return false;
        }
        let rail = if let Some(kind) = ballistics.rocket {
            let Some(index) = self
                .available_rail(from_id, to_id, cell)
                .filter(|&n| n < usize::from(kind.count))
            else {
                return false;
            };
            (index + 1) as u8
        } else {
            0
        };
        // The stored index names the preceding gap. Mirror the lateral
        // component before rotating this shot, never the bound weapon.
        let passenger = rider.map(|i| self.transport.rider_combat(i));
        let volley = passenger.map_or(&self.agents[ai].burst, |(_, a)| &a.burst);
        if !ballistics.mount.hull_fixed
            && volley.left != 0
            && volley.target == to_id
            && volley.index % 2 == 0
        {
            ballistics.mount.flh[1] = ballistics.mount.flh[1].saturating_neg();
        }
        let firer_side = self.units[ai].side;
        let shooter = passenger.map_or(&self.agents[ai], |(_, a)| a);
        let control = slot == 0 && self.control_primary(shooter);
        // A control warhead without a manager cannot turn its slot count
        // into ordinary HP damage, including on a passenger weapon.
        if !self.supports_payload(shooter, slot, &ballistics) {
            return false;
        }
        if control && ti.is_some_and(|i| rider.is_none() && !self.control_eligible(ai, i)) {
            return false;
        }
        // Snapshot the firing unit’s current modifiers at release, including passengers.
        let firepower = passenger.map_or_else(
            || self.veteran_damage_at(ai),
            |(r, _)| {
                r.effective_rate(
                    super::ability_bits::FIREPOWER,
                    &self.abilities.globals.veteran,
                )
            },
        );
        // A restorative dose is authored outright. No bonus enlarges it.
        if !control && damage > 0 && firepower != super::VeteranRate::ONE {
            damage = firepower.apply(damage);
            if damage <= 0 {
                return false;
            }
        }
        let (mut yaw32, hull_yaw32) = self.fire_bearings(ai, cell);
        if rider.is_some() {
            yaw32 = super::turret::yaw32_from_delta(cell.0 - from_x, cell.1 - from_y);
        } else if ballistics.mount.building && self.agents[ai].turret.is_none() {
            yaw32 = self.fixed_socket_yaw(ai, self.stream_aim(ti, cell));
        }
        let rotary_pair = passenger
            .map_or(&self.agents[ai], |(_, a)| a)
            .spin
            .as_deref()
            .map(super::gattling::Spin::firing_pair);
        let elite = passenger.map_or_else(
            || {
                self.abilities
                    .rows
                    .get(ai)
                    .is_some_and(|r| r.veteran.level == super::VeteranLevel::Elite)
            },
            |(r, _)| r.veteran.level == super::VeteranLevel::Elite,
        );
        let gunner_mode = shooter.gunner_mode();
        let source = passenger.map_or_else(
            || self.abilities.rows.get(ai).map_or(0, |row| row.type_key),
            |(row, _)| row.type_key,
        );
        // A shelter owns the projectile but the infantryman at the current
        // firing port owns its report. The queue rotates immediately after launch.
        let shelter = shooter
            .quarters
            .as_deref()
            .filter(|q| rider.is_none() && q.firing_count != 0);
        let crew = if let Some(q) = shelter.filter(|q| !q.building_reports) {
            self.transport
                .firing_occupant(from_id, q.firing_port)
                .map(|i| self.transport.rider_combat(i))
        } else {
            None
        };
        let report = Some(crew.map_or((source, shooter.report_variant), |(r, a)| {
            (r.type_key, a.report_variant)
        }));
        let occupied = shelter.is_some();
        let occupant_elite = crew.map(|(r, _)| r.veteran.level == super::VeteranLevel::Elite);
        let laser = self.focus_laser(ai, ballistics.laser_id, slot, &mut damage);
        let effect = ShotEffect {
            report,
            occupant_elite,
            animation_id: 0,
            rotary_pair,
            elite,
            gunner_mode,
            arc: None,
            projectile_position: None,
            laser,
            source_air_height: self.agents[ai].motion.air_height,
            target_air_height: ti.map_or(0, |i| self.agents[i].motion.air_height),
            profile: ballistics.impact_id,
            damage,
            contact: ShotContact::Fired,
        };

        // DrainWeapon: attach power drain and skip ordinary HP / flights.
        if let Some(target) = ti {
            self.disclose_fire(ai, target, ballistics.concealed_fire);
        }
        if let Some(ti) = ti
            && self.is_drain_weapon(from_id, slot)
        {
            let range_cells = self
                .select_engage_weapon(ai, ti)
                .map(|(_, w)| w.range_256.saturating_add(255).div_euclid(256))
                .unwrap_or(0);
            self.rearm_weapon(ai, rider, from_id, to_id, &ballistics, rof);
            if !self.drain_attach(from_id, to_id, range_cells) && self.is_drain_victim(to_id) {
                self.leave_drain_station(ai, ti);
            }
            // Tracer still records a zero-flight shot for UI / feedback. The ray
            // has its own sound, so the weapon does not report the shot.
            if index < self.shot_buf.len() {
                self.shot_buf[index].flight = 0;
                self.shot_buf[index].style = 0;
                self.shot_buf[index].anim = ballistics.anim;
                self.shot_buf[index].effect = ShotEffect {
                    report: None,
                    ..effect
                };
                self.shot_buf[index].beam = ballistics.beam;
                self.shot_buf[index].slot = slot;
                self.shot_buf[index].yaw32 = yaw32;
                self.shot_buf[index].hull_yaw32 = hull_yaw32;
            }
            let _ = (damage, verses, targets, firer_side, from_x, from_y);
            return true;
        }

        let mut impact = self.impact_profile(from_id, slot);
        impact.subject_to_walls |= ballistics.subject_to_walls;
        impact.wall |= ballistics.wall;
        impact.wall_absolute |= ballistics.wall_absolute;
        impact.wood |= ballistics.wood;

        if self
            .laser_profile(ballistics.laser_id)
            .is_some_and(|p| p.disk)
        {
            self.rearm_weapon(ai, rider, from_id, to_id, &ballistics, rof);
            let shot = &mut self.shot_buf[index];
            shot.slot = slot;
            shot.effect = effect;
            shot.effect.report = None;
            if let Some(trace) = &mut shot.effect.laser {
                trace.charging = true;
            }
            // Disk emitters never create a conventional bullet. Capture the
            // payload now, so changing rank or slot cannot change its damage.
            let round = Flight {
                from_id: self.units[ai].id,
                to_id,
                aim_x: cell.0,
                aim_y: cell.1,
                firer_side,
                slot,
                elite,
                gunner_mode,
                impact_id: ballistics.impact_id,
                payload_id: ballistics.payload_id,
                damage,
                verses,
                targets,
                spread_256: ballistics.spread_256,
                edge_1000: ballistics.edge_1000,
                affects_allies: ballistics.affects_allies || self.is_berserk(from_id),
                infantry_death: self
                    .projectile_effects(ballistics.payload_id, from_id, slot)
                    .infantry_death,
                wall: impact.wall,
                wall_absolute: impact.wall_absolute,
                wood: impact.wood,
                ..Flight::default()
            };
            self.start_disk(ai, ti, round, ballistics.laser_id, range_256, report);
            return true;
        }

        let (mut aim_x, mut aim_y) = cell;
        let mut scattered = self.flak_aim(
            ai,
            ti,
            cell,
            ballistics,
            (yaw32, hull_yaw32),
            impact.flak_scatter_256,
        );
        if let Some([x, y, _]) = scattered {
            aim_x = x.saturating_add(128).div_euclid(256);
            aim_y = y.saturating_add(128).div_euclid(256);
        } else if impact.inaccurate && impact.scatter_256 > 0 {
            let (sx, sy) = scatter_delta(from_id, self.tick, impact.scatter_256);
            aim_x = aim_x.saturating_add(sx);
            aim_y = aim_y.saturating_add(sy);
        }

        // launch_ticks > 0 (spawned missiles): aim at launch-time ground cell like style 1.
        let drop_ceiling = ballistics.vertical_drop();
        let style = if ballistics.launch_ticks > 0 || drop_ceiling.is_some() {
            1
        } else {
            match ballistics.style {
                1 | 2 => ballistics.style,
                _ => 0,
            }
        };
        let powered = style != 0 && ballistics.speed_256 > 0;

        let ballistic = drop_ceiling.is_none()
            && style == 1
            && ballistics.launch_ticks == 0
            && ballistics.gravity > 0;
        let foundation = ti
            .filter(|_| {
                ballistic && ballistics.turn == 0 && scattered.is_none() && !impact.inaccurate
            })
            .and_then(|i| self.struck_foundation(i))
            .map(|i| self.object_center_256(i));
        let mut at_rest = false;
        if let Some(point) = foundation {
            [aim_x, aim_y] = lead::cell(point);
        } else if ballistic
            && ballistics.turn == 0
            && scattered.is_none()
            && !impact.inaccurate
            && let Some(start) = ti.and_then(|i| self.pre_departure_cell(ai, i))
        {
            at_rest = true;
            [aim_x, aim_y] = start;
            let tracer = &mut self.shot_buf[index];
            [tracer.tx, tracer.ty] = start;
        }

        // SubjectToWalls: a wall on the way ends the flight and takes the hit.
        let deck = if ti.is_none() && area_deck.is_none() && drop_ceiling.is_none() {
            self.terrain_grid()
                .and_then(|grid| grid.get(aim_x, aim_y))
                .filter(|c| c.is_high_bridge())
        } else {
            None
        };
        let mut collision = if scattered.is_none()
            && (deck.is_some() || (ti.is_some() && self.unit_on_bridge(to_id)))
        {
            ImpactCollision::OnBridge
        } else {
            ImpactCollision::None
        };
        let mut flight_aim_x = aim_x;
        let mut flight_aim_y = aim_y;
        if drop_ceiling.is_none()
            && impact.subject_to_walls
            && let Some([wx, wy]) = self.wall_contact(
                self.weapon_origin(ai, ballistics.cell_rangefinding),
                match ti {
                    Some(i) if !impact.inaccurate && impact.flak_scatter_256 == 0 => {
                        self.shot_target(ai, i)
                    }
                    _ => scattered.unwrap_or([aim_x * 256, aim_y * 256, 0]),
                },
                (!ballistics.inviso).then_some(ballistics.speed_256),
            )
        {
            flight_aim_x = wx;
            flight_aim_y = wy;
            scattered = None;
            collision = ImpactCollision::Wall;
        }

        let mut effect = effect;
        let deck_contact = deck
            .filter(|_| collision == ImpactCollision::OnBridge)
            .map(|tile| {
                effect.target_air_height = u32::from(tile.bridge_elev) * super::LEVEL_HEIGHT;
                [aim_x * 256, aim_y * 256, tile.surface_z(true, 0, 0)]
            });
        let mut travelling = None;
        let guided = (style == 2 && ballistics.turn != 0 && powered).then(|| {
            let victim = ti.filter(|_| collision != ImpactCollision::Wall);
            self.launch_missile(
                ai,
                ballistics,
                yaw32,
                hull_yaw32,
                (victim, flight_aim_x, flight_aim_y),
            )
        });
        let flight = if let Some(ceiling) = drop_ceiling {
            let origin = self.shell_origin(ai, ballistics.mount, yaw32, hull_yaw32);
            [flight_aim_x, flight_aim_y] = lead::cell(origin);
            collision = ImpactCollision::None;
            effect.target_air_height = 0;
            let launch = if ballistics.voxel_drop {
                let target = ti.map_or_else(
                    || self.missile_target(None, aim_x, aim_y),
                    |i| self.object_center_256(i),
                );
                guidance::drop_vector(
                    i64::from(target[0]) - i64::from(origin[0]),
                    i64::from(target[1]) - i64::from(origin[1]),
                )
            } else {
                guidance::DropVector::default()
            };
            let (mut shell, estimate) = self.vertical_launch(
                origin,
                ballistics.gravity,
                ballistics.speed_256,
                launch,
                impact.inaccurate,
            );
            // A grounded mount below the surface still integrates its
            // horizontal launch step before the first terrain contact.
            if ballistics.voxel_drop && origin[2] < self.shell_floor(origin) {
                let speed = i64::from(launch.speed) + i64::from(ballistics.gravity);
                let [vx, vy] = launch
                    .direction
                    .map(|d| (d * speed).div_euclid(guidance::SCALE) as i32);
                shell.step = [vx, vy, 0, 0];
            }
            let next = origin[2]
                .saturating_add(shell.step[2])
                .saturating_sub(shell.step[3]);
            if next > ceiling {
                scattered = Some([origin[0], origin[1], next]);
                0
            } else {
                scattered = None;
                effect.arc = Some(shell.step);
                travelling = Some(shell);
                estimate
            }
        } else if ballistic {
            let (flight, step) = if let Some(position) = scattered {
                let base = self.missile_target(Some(ai), 0, 0);
                let offset = self.mount_offset(ai, ballistics.mount, yaw32, hull_yaw32);
                let delta =
                    |i: usize| i64::from(position[i]) - i64::from(base[i]) - i64::from(offset[i]);
                arc::solve(delta(0), delta(1), delta(2), i64::from(ballistics.gravity))
            } else if let Some(ti) = ti
                && !impact.inaccurate
                && collision != ImpactCollision::Wall
                && let Some((shell, estimate, [x, y])) = match foundation {
                    Some(point) => self.foundation_launch(ai, point, ballistics, yaw32, hull_yaw32),
                    None => self.drive_launch(ai, ti, ballistics, yaw32, hull_yaw32),
                }
            {
                // Intercept alters the velocity, never the saved target cell.
                flight_aim_x = x;
                flight_aim_y = y;
                travelling = Some(shell);
                (estimate, shell.step)
            } else {
                self.launch_arc(
                    ai,
                    ti,
                    (flight_aim_x, flight_aim_y),
                    ballistics.mount,
                    (yaw32, hull_yaw32),
                    ballistics.gravity,
                )
            };
            effect.arc = Some(step);
            flight
        } else if let Some((_, _, _, Some(estimate))) = &guided {
            *estimate
        } else if powered {
            let d256 = dist_256(from_x, from_y, flight_aim_x, flight_aim_y);
            flight_ticks(
                d256,
                ballistics.speed_256,
                ballistics.launch_ticks,
                ballistics.acceleration_q8,
            )
        } else {
            0
        };

        let delayed = flight != 0;
        self.shot_buf[index].flight = flight;
        self.shot_buf[index].style = if delayed { style } else { 0 };
        self.shot_buf[index].anim = ballistics.anim;
        self.shot_buf[index].effect = effect;
        if delayed && style == 1 {
            let tracer = &mut self.shot_buf[index];
            if travelling.is_some() {
                tracer.tx = flight_aim_x;
                tracer.ty = flight_aim_y;
            } else if (tracer.tx, tracer.ty) != (flight_aim_x, flight_aim_y) {
                tracer.effect.contact = ShotContact::Redirected {
                    intended_x: tracer.tx,
                    intended_y: tracer.ty,
                };
                tracer.tx = flight_aim_x;
                tracer.ty = flight_aim_y;
                tracer.effect.target_air_height = 0;
            }
        }
        self.shot_buf[index].beam = self
            .laser_profile(ballistics.laser_id)
            .map(|profile| profile.color)
            .or(ballistics.beam);
        self.shot_buf[index].slot = slot;
        self.shot_buf[index].yaw32 = yaw32;
        self.shot_buf[index].hull_yaw32 = hull_yaw32;
        // One successful fire consumes one burst slot; cooldown is inter-shot delay or ROF.
        let effects = self.projectile_effects(ballistics.payload_id, from_id, slot);
        if let Some(target) = ti
            && !control
            && !effects.temporal
            && !impact.inaccurate
            && ballistics.predicts_damage()
        {
            self.account_incoming(target, damage, &verses);
        }
        self.rearm_weapon(ai, rider, from_id, to_id, &ballistics, rof);

        // Berserk fire hits friendlies (WeaponTargeting) — snapshot into splash gate.
        let affects_allies = ballistics.affects_allies || self.is_berserk(from_id);

        let missile = guided.map(|(missile, origin, bearing, _)| {
            self.shot_buf[index].effect.projectile_position = Some(origin);
            self.shot_buf[index].yaw32 = bearing;
            missile
        });
        let shell = if let Some(shell) = travelling {
            self.shot_buf[index].effect.projectile_position = Some(shell.position);
            Some(shell)
        } else if let Some(step) = effect.arc {
            let position = self.shell_origin(ai, ballistics.mount, yaw32, hull_yaw32);
            self.shot_buf[index].effect.projectile_position = Some(position);
            (!self.field_bridge_pieces().is_empty()).then_some(arc::Shell {
                position,
                step,
                lead: None,
            })
        } else {
            None
        };
        if ((rider.is_some()
            || occupied
            || ballistics.particle_stream
            || self.units[ai].kind == super::KIND_INFANTRY
            || self.body_tilted(ai))
            && self.shot_buf[index].effect.projectile_position.is_none())
            || (!delayed && ballistics.burst > 1 && ballistics.mount.flh[1] != 0)
        {
            // Invisible rounds have no in-flight sample. Their muzzle flashes
            // and sparks still need the firing socket, including infantry
            // subcell positions and the vehicle's lean at release.
            let position = self.shell_origin(ai, ballistics.mount, yaw32, hull_yaw32);
            self.shot_buf[index].effect.projectile_position = Some(position);
        }
        let rocket = if let Some(kind) = ballistics.rocket {
            // Spawn sockets are attached to the hull. The second socket is
            // selected by the physical rack slot, including partial reloads.
            let mut mount = ballistics.mount;
            if rail % 2 == 0 && ballistics.burst > 1 {
                for (component, delta) in mount.flh.iter_mut().zip(kind.second_offset) {
                    *component = component.saturating_add(delta);
                }
            }
            let mut origin = self.shell_origin(ai, mount, hull_yaw32, hull_yaw32);
            origin[2] = origin[2].saturating_add(10);
            if kind.raise != 0 {
                origin[0] = origin[0].saturating_sub(40);
                origin[1] = origin[1].saturating_sub(40);
            }
            let floor = self.missile_target(Some(ai), 0, 0)[2];
            let mut target = self.rocket_aim_point(
                ti,
                (flight_aim_x, flight_aim_y),
                collision,
                scattered.is_some() || (impact.inaccurate && impact.scatter_256 > 0),
            );
            if collision == ImpactCollision::None
                && let Some(fp) = self.footprint(to_id)
            {
                target[0] = target[0].saturating_add((fp.w - 1).saturating_mul(128));
                target[1] = target[1].saturating_add((fp.h - 1).saturating_mul(128));
                flight_aim_x = (target[0] + 128).div_euclid(256);
                flight_aim_y = (target[1] + 128).div_euclid(256);
            }
            self.shot_buf[index].effect.projectile_position = Some(origin);
            let report = self.fire_rail(from_id, usize::from(rail - 1), kind);
            let pose = rocket::LaunchPose {
                origin,
                yaw: hull_yaw32,
                floor,
            };
            self.launch_rocket(report, kind, &ballistics, pose, target)
        } else {
            0
        };
        // Instant AreaFire detonates at the centre of the firing cell.
        // Supplying a physical contact lets the spread pass measure each
        // body's actual position, even within a stack or mid-stride.
        let mut contact_point = scattered.or(deck_contact);
        if let Some(deck) = area_deck
            && !delayed
            && contact_point.is_none()
            && collision == ImpactCollision::None
            && (flight_aim_x, flight_aim_y) == cell
        {
            if deck {
                collision = ImpactCollision::OnBridge;
            }
            let z = self
                .terrain_grid()
                .and_then(|g| g.get(cell.0, cell.1))
                .map_or(0, |c| c.surface_z(deck, 0, 0));
            contact_point = Some([cell.0 * 256, cell.1 * 256, z]);
        }
        let record = Flight {
            rider_host: rider.map_or(0, |_| self.units[ai].id),
            control,
            particle_carrier: ballistics.fire_profile != 0,
            boarding,
            rest_contact: at_rest && !delayed && collision != ImpactCollision::Wall,
            rocket,
            launch_row: missile.map(|_| output),
            after_unit: self.order_bank.next_activation.saturating_sub(1),
            displaced: false,
            effect_prefix: self.projectiles.animation_id,
            elite,
            gunner_mode,
            inviso: ballistics.inviso,
            cluster: ballistics.cluster,
            shell,
            missile,
            contact_point,
            optics: laser.map(|_| reflections::Optics {
                id: ballistics.laser_id,
                firepower,
            }),
            due_tick: self.tick.saturating_add(u32::from(flight)),
            from_id,
            to_id,
            from_x,
            from_y,
            from_air_height: effect.source_air_height,
            aim_x: flight_aim_x,
            aim_y: flight_aim_y,
            style: if delayed { style } else { 0 },
            flight,
            anim: ballistics.anim,
            impact_id: ballistics.impact_id,
            damage,
            verses,
            firer_side,
            targets,
            spread_256: ballistics.spread_256,
            edge_1000: ballistics.edge_1000,
            affects_allies,
            slot,
            payload_id: ballistics.payload_id,
            infantry_death: effects.infantry_death,
            collision,
            wall: impact.wall,
            wall_absolute: impact.wall_absolute,
            wood: impact.wood,
            shrapnel_count: impact.shrapnel_count,
            shrapnel_damage: impact.shrapnel_damage,
            shrapnel_range_256: impact.shrapnel_range_256,
            shrapnel_speed_256: impact.shrapnel_speed_256,
            shrapnel_targets: if impact.shrapnel_targets == 0 {
                TARGETS_ALL
            } else {
                impact.shrapnel_targets
            },
            is_shrapnel: false,
            rad_level: impact.rad_level,
            rad_radius_256: impact.rad_radius_256,
        };

        if ballistics.fire_profile != 0 {
            // The carrier still participates in the ordered visit pass. Its
            // expiry can hold the following system, but it cannot detonate.
            self.shot_buf[index].effect.damage = 0;
            self.projectiles.push_round(Flight {
                damage: 0,
                ..record
            });
            if let Some(origin) = self.shot_buf[index].effect.projectile_position {
                let aim = self.stream_aim(ti, cell);
                self.emit_fire_stream(ai, &record, ballistics, origin, aim);
            }
        } else if let Some(ambient) = ballistics.sonic_damage
            && (ti.is_some()
                || matches!(self.weapon_order(ai),
                Order::AttackGround { x, y, .. } if (x, y) == cell))
        {
            self.shot_buf[index].flight = 0;
            self.shot_buf[index].style = 0;
            let round = Flight {
                damage: ambient,
                affects_allies: affects_allies
                    || (ti.is_some() && self.sonic_rescue(from_id, to_id)),
                // A cell order retains its own coordinates even when a projectile
                // would scatter or strike an intervening obstacle.
                aim_x: cell.0,
                aim_y: cell.1,
                ..record
            };
            self.emit_wave(round, ai, ti, ballistics.gravity);
        } else {
            if boarding {
                self.start_boarding(
                    ai,
                    to_id,
                    ti.is_some_and(|i| self.units[i].kind == super::KIND_INFANTRY),
                );
            }
            self.projectiles.push_round(record);
        }
        if ballistics.magnetic {
            self.open_field(from_id, to_id, cell);
        }
        // This animation follows the round in object order. Its removal can
        // postpone the first visit of a later round, even with no image.
        if let Some((duration, frame_ticks)) = ballistics
            .muzzle_id
            .checked_sub(1)
            .and_then(|i| self.projectiles.muzzle_ticks.get(i as usize))
            .and_then(|frames| frames.get(Ballistics::muzzle_index(yaw32, frames.len())))
            .copied()
            .flatten()
        {
            let clock = if control && frame_ticks > 1 {
                self.admit_timed_animation(duration, frame_ticks)
            } else {
                self.queue_animation(duration)
            };
            self.shot_buf[index].effect.animation_id = clock;
        }
        true
    }

    /// Impacts from the latest combat phase (includes misses). Cleared in [`Self::advance_projectiles`].
    pub fn impacts(&self) -> &[Shot] {
        &self.projectiles.impacts
    }

    /// Actual HP deductions from the latest combat phase; `to` is the victim id.
    pub fn hits(&self) -> &[Shot] {
        &self.projectiles.hits
    }

    /// Damage since the latest projectile phase began.
    /// Same clear cadence as [`Self::hits`]. Tuple:
    /// `(victim_id, victim_side, victim_kind, firer_id, firer_side, damage)`.
    pub fn combat_wounds(&self) -> &[(u32, u8, u8, u32, u8, i32)] {
        &self.projectiles.wounds[self.projectiles.combat_start..]
    }

    /// Stable damage input for every seat in the last completed tick. Host
    /// effects applied after that boundary enter the next tick in source order.
    pub fn settled_wounds(&self) -> &[(u32, u8, u8, u32, u8, i32)] {
        &self.projectiles.wounds[..self.projectiles.settled_end]
    }

    /// Campaign damage between different houses in the same window as
    /// [`Self::settled_wounds`]. Each row is (victim id, victim house, attacking
    /// house, HP lost). Ownership is resolved at the hit, before capture or culling.
    pub fn settled_house_hits(&self) -> &[(u32, u32, u32, i32)] {
        if !self.campaign {
            return &[];
        }
        &self.projectiles.house_hits[..self.projectiles.settled_house_end]
    }

    /// Campaign HP drops for trigger observe: `(id, prev_hp, new_hp, max_hp, is_combat)`.
    ///
    /// Combat detonations (`is_combat=true`) land in this buffer the same tick as
    /// [`Self::hits`] and clear with them. Script cell damage
    /// ([`Self::scenario_damage`], `is_combat=false`) waits in a pending Vec and is
    /// promoted on the next [`Self::advance_projectiles`] cleanup so post-observe
    /// script calls are not lost or duplicated.
    ///
    /// Pre-clear combat (mind-control overload via [`Self::tick_control`]) also stages
    /// through pending with `is_combat=true` so the same-tick promote keeps the event
    /// without double-fire or loss when `tick_control` runs before buffer clear.
    ///
    /// Non-campaign battles never push here (empty slice, no scan).
    ///
    /// TODO(compat): other HP mutation paths (heal / production cap / garrison /
    /// charges / pure remove) are not wired yet — only real positive combat,
    /// overload combat, and scenario cell damage that actually reduce HP are recorded.
    pub fn campaign_health_changes(&self) -> &[(u32, i32, i32, i32, bool)] {
        &self.projectiles.health_changes
    }

    /// Script damage that waits for the next step. The rows keep their index
    /// when they move to [`Self::campaign_health_changes`].
    pub fn pending_health_changes(&self) -> &[(u32, i32, i32, i32, bool)] {
        &self.projectiles.health_pending
    }

    /// Seat for a wound packet. `firer_id == 0` is source-free (seat 0) and must
    /// not be confused with a living player-0 unit (`firer_id != 0`, side 0).
    /// Missing / dead firers also resolve to source-free seat 0.
    pub(super) fn wound_firer_side(&self, firer_id: u32) -> u8 {
        if firer_id == 0 {
            return 0;
        }
        match self.index_of(firer_id) {
            Some(i) if self.units[i].hp > 0 => self.units[i].side,
            None => self
                .transport
                .open_rider(firer_id)
                .map_or(0, |(_, _, side)| side),
            _ => 0,
        }
    }

    /// Record one skirmish / threat wound packet (all battles).
    /// `firer_id == 0` keeps source-free seat provenance for superweapons;
    /// a real player-0 firer keeps `firer_id != 0` with `firer_side == 0`.
    pub(super) fn push_combat_wound(
        &mut self,
        victim_id: u32,
        firer_id: u32,
        firer_side: u8,
        damage: i32,
    ) {
        if damage <= 0 {
            return;
        }
        let Some(vi) = self.index_of(victim_id) else {
            return;
        };
        self.record_wound(vi, firer_id, firer_side, damage);
    }

    fn record_wound(&mut self, vi: usize, firer_id: u32, firer_side: u8, damage: i32) {
        self.fear_on_hit(vi, firer_id != 0);
        let u = self.units[vi];
        self.projectiles
            .wounds
            .push((u.id, u.side, u.kind, firer_id, firer_side, damage));
        if self.campaign
            && damage > 0
            && firer_id != 0
            && let Some(victim) = self.controlling_house(vi)
            && let Some(attacker) = self.mission_house(firer_id)
            && victim != attacker
        {
            self.projectiles
                .house_hits
                .push((u.id, victim, attacker, damage));
        }
    }

    /// A real source, a source-free combat effect (zero), and a scenario change
    /// (none) have distinct alert and campaign semantics.
    pub(super) fn observe_hp_change(
        &mut self,
        ui: usize,
        before: i32,
        after: i32,
        source: Option<u32>,
        pending: bool,
    ) {
        self.observe_damage_smoke(ui, before, after);
        if after >= before || before <= 0 {
            return;
        }
        let u = self.units[ui];
        let (w, h) = if u.kind == super::KIND_BASE {
            self.structure_size(u.id).unwrap_or((1, 1))
        } else {
            (1, 1)
        };
        let strength = self.unit_max_hp(ui);
        self.projectiles.damage_cues.push(DamageCue {
            tick: self.tick,
            target: u.id,
            x: u.x + w / 2,
            y: u.y + h / 2,
            previous: before,
            current: after,
            strength,
            side: u.side,
            kind: u.kind,
            sourced: source.is_some_and(|id| id != 0),
            single_cell: (w, h) == (1, 1),
        });
        if self.campaign {
            let event = (
                u.id,
                before.clamp(0, strength),
                after.clamp(0, strength),
                strength,
                source.is_some(),
            );
            if pending {
                self.projectiles.health_pending.push(event);
            } else {
                self.projectiles.health_changes.push(event);
            }
        }
    }

    pub(super) fn observe_hit(&mut self, ui: usize, before: i32, after: i32, attacker: u32) {
        self.observe_hp_change(
            ui,
            before,
            after,
            Some(attacker),
            self.projectiles.before_projectiles,
        );
    }

    pub(super) fn observe_hit_pre_clear(
        &mut self,
        ui: usize,
        before: i32,
        after: i32,
        attacker: u32,
    ) {
        self.observe_hp_change(ui, before, after, Some(attacker), true);
    }

    /// Source-free damage or a scripted change. Scripts survive the next combat reset.
    pub(super) fn push_campaign_health_change(
        &mut self,
        id: u32,
        ui: usize,
        before: i32,
        after: i32,
        combat: bool,
    ) {
        debug_assert_eq!(id, self.units[ui].id);
        self.observe_hp_change(ui, before, after, combat.then_some(0), !combat);
    }

    /// Promote source-free pre-combat changes once when projectile processing begins.
    pub(super) fn push_campaign_health_change_pre_clear(
        &mut self,
        id: u32,
        ui: usize,
        before: i32,
        after: i32,
        combat: bool,
    ) {
        debug_assert_eq!(id, self.units[ui].id);
        self.observe_hp_change(ui, before, after, combat.then_some(0), true);
    }

    /// Initialize the shared sequence once when loading a scenario. An
    /// active battle cannot be rewound by rebinding weapons or movement.
    pub fn seed_scenario(&mut self, seed: u32) {
        self.start_scenario_stream(crate::time::ScenarioRng::new(seed));
    }

    /// Start map object construction after the initial house and waypoint draws.
    pub fn start_scenario_stream(&mut self, rng: crate::time::ScenarioRng) {
        if self.tick == 0 {
            self.scenario_rng = rng;
            self.projectiles.jitter_rearm = true;
        }
    }

    /// Set the player and computer house factors once at campaign start.
    /// Normal rules incur no extra ownership lookup on the firing path.
    pub fn set_campaign_reload_rates(&mut self, player: VeteranRate, computer: VeteranRate) {
        self.projectiles.campaign_reload = (self.campaign
            && (player != VeteranRate::ONE || computer != VeteranRate::ONE))
            .then_some((player, computer));
    }

    fn house_reload(&self, id: u32, rider: Option<usize>, rof: u16) -> u16 {
        if !self.campaign {
            return rof;
        }
        let Some((player, computer)) = self.projectiles.campaign_reload else {
            return rof;
        };
        let controlled = if let Some(i) = rider {
            let (_, agent) = self.transport.rider_combat(i);
            self.player_controls_owner(self.transport.rider_side(i), agent.house)
        } else {
            self.player_controls(id)
        };
        (if controlled { player } else { computer }).apply_u16(rof)
    }

    /// A full reload scales the weapon delay before jitter, then applies
    /// rank and status multipliers. Inter-shot gaps have their own timing.
    pub(super) fn full_rearm(&mut self, id: u32, rider: Option<usize>, rof: u16) -> u16 {
        let rof = self.house_reload(id, rider, rof);
        let base = if self.projectiles.jitter_rearm {
            rof.saturating_add(self.scenario_rng.range(0..=2) as u16)
        } else {
            rof
        };
        if let Some(i) = rider {
            let (row, _) = self.transport.rider_combat(i);
            let delay = row
                .veteran
                .multiplier(super::ability_bits::ROF, &self.abilities.globals.veteran)
                .apply_u16(base);
            self.status_weapon_delay(id, delay)
        } else {
            self.effective_rof_delay(id, base)
        }
    }

    fn burst_inter_delay(&mut self, configured: u8) -> u16 {
        if configured == 0 {
            self.scenario_rng.range(3..=5) as u16
        } else {
            u16::from(configured)
        }
    }

    /// Planting uses the secondary weapon's rearm timer without firing
    /// a projectile or consuming a shot from a pending volley.
    pub(super) fn rearm_after_sabotage(&mut self, ui: usize) {
        let agent = &self.agents[ui];
        let Some(secondary) = agent.spec.and_then(|spec| spec.secondary) else {
            self.agents[ui].cooldown = 1;
            return;
        };
        let index = usize::from(agent.burst.index);
        let shot = &agent.ballistics[1];
        let delay = if index < usize::from(shot.burst.max(1)) {
            let configured = if (1..=4).contains(&index) {
                shot.burst_delays[index - 1]
            } else {
                0
            };
            self.burst_inter_delay(configured)
        } else {
            self.full_rearm(self.units[ui].id, None, secondary.rof)
        };
        self.agents[ui].cooldown = delay;
    }

    /// Update `Agent::burst` / cooldown after a shot that actually fires.
    fn apply_burst_after_fire(&mut self, ai: usize, to_id: u32, ballistics: &Ballistics, rof: u16) {
        if ballistics.disguise_flash_ticks != 0
            && let Some(row) = self.abilities.rows.get_mut(ai)
            && row.disguise.when_still
        {
            row.disguise.flash_until = self
                .tick
                .saturating_add(u32::from(ballistics.disguise_flash_ticks));
        }
        let mut burst = core::mem::take(&mut self.agents[ai].burst);
        let mut delay =
            self.advance_volley(&mut burst, self.units[ai].id, None, to_id, ballistics, rof);
        if !ballistics.fixed_rearm()
            && burst.left == 0
            && let Some(q) = self.agents[ai]
                .quarters
                .as_deref()
                .filter(|q| q.firing_count > 0)
        {
            // The random rearm and veteran modifiers apply before the
            // integer division among occupied seats. Scale only full reloads.
            let shared = delay / u16::from(q.firing_count);
            delay = (u32::from(shared) * 1000 / q.occupy_rof_1000.max(1)).min(u32::from(u16::MAX))
                as u16;
        }
        self.agents[ai].cooldown = delay;
        self.agents[ai].burst = burst;
    }

    fn rearm_weapon(
        &mut self,
        ai: usize,
        rider: Option<usize>,
        from_id: u32,
        to_id: u32,
        gun: &Ballistics,
        rof: u16,
    ) {
        let Some(i) = rider else {
            self.apply_burst_after_fire(ai, to_id, gun, rof);
            if gun.fire_once {
                // Consume only the current designation, at release. The next
                // guard scan, mission or player command can set a new one
                // while this round is in flight. Keep the delay already drawn.
                self.agents[ai].burst = BurstState::default();
                // A self-cell pulse has no designation to consume. Its deploy
                // mission can request another pulse when the gun is ready.
                if to_id != 0 || matches!(self.agents[ai].order, Order::AttackGround { .. }) {
                    self.release_weapon_contact(ai);
                    self.agents[ai].retaliate = false;
                    self.agents[ai].explicit_fire = None;
                }
            }
            return;
        };
        let mut burst = core::mem::take(&mut self.transport.rider_combat_mut(i).1.burst);
        let delay = self.advance_volley(&mut burst, from_id, Some(i), to_id, gun, rof);
        let (_, agent) = self.transport.rider_combat_mut(i);
        agent.cooldown = delay;
        if gun.fire_once {
            agent.order = Order::Idle;
            burst = BurstState::default();
        }
        agent.burst = burst;
    }

    fn advance_volley(
        &mut self,
        burst: &mut BurstState,
        unit_id: u32,
        rider: Option<usize>,
        to_id: u32,
        ballistics: &Ballistics,
        rof: u16,
    ) -> u16 {
        let mut reload = rof;
        let release = if rider.is_none() {
            self.release_rounds(unit_id, ballistics)
        } else {
            None
        };
        let rounds = release.unwrap_or(ballistics.burst);
        if burst.continues_at(to_id) {
            burst.left -= 1;
            burst.index = burst.index.saturating_add(1);
            if burst.left == 0 {
                reload = burst.rof;
                *burst = BurstState::default();
            }
        } else if rounds > 1 {
            let left = rounds - 1;
            *burst = BurstState {
                left,
                index: 0,
                target: to_id,
                rof,
                delays: ballistics.burst_delays,
            };
            if usize::from(left) > burst.delays.len()
                && let Some(row) = self.projectiles.burst_tails.get_mut(&unit_id)
            {
                row.committed.clone_from(&row.configured);
            }
        } else {
            *burst = BurstState::default();
        }
        if ballistics.fixed_rearm() {
            return rof;
        }
        if burst.left == 0 {
            // A launcher waits for its manager to replace the child.
            // Only physical shots on the weapon timer start a full rearm.
            if ballistics.rocket.is_some() {
                return 0;
            }
            return self.full_rearm(unit_id, rider, reload);
        }
        // Keep the burst index for alternating mounts. Only the last round
        // starts a reload. No gap timer or random draw occurs within a salvo.
        if release.is_some() {
            return 0;
        }
        let index = usize::from(burst.index);
        let configured = if index < burst.delays.len() {
            burst.delays[index]
        } else {
            self.projectiles
                .burst_tails
                .get(&unit_id)
                .and_then(|row| row.committed.as_deref())
                .and_then(|tail| tail.get(index - burst.delays.len()))
                .copied()
                .unwrap_or(0)
        };
        let delay = self.burst_inter_delay(configured);
        self.status_weapon_delay(unit_id, delay)
    }

    fn burst_still_valid(&self, ui: usize) -> bool {
        if ui >= self.units.len() || self.units[ui].hp <= 0 {
            return false;
        }
        if !self.has_weapon(ui) {
            return false;
        }
        let target = match self.agents[ui].order {
            Order::AttackGround { x, y, scenery } => {
                return self.agents[ui].burst.target == 0
                    && (!scenery || self.has_scenery(x, y))
                    && self.ground_weapon(ui, x, y).is_some();
            }
            Order::Attack { target } | Order::Guard { target } => target,
            _ => return false,
        };
        if target != self.agents[ui].burst.target {
            return false;
        }
        let Some(ti) = self.index_of(target) else {
            return false;
        };
        if self.units[ti].hp <= 0 {
            return false;
        }
        // Skirmish / campaign: keep volley while combat targeting still allows it.
        if !self.combat_may_target(ui, ti) && !self.directed_fire(ui, ti) {
            return false;
        }
        if !self.can_engage_target(ui, ti) {
            return false;
        }
        if self.hit_damage(ui, ti) <= 0 {
            return false;
        }
        true
    }

    fn shot_payload(&self, ai: usize, ti: Option<usize>, cell: (i32, i32)) -> Option<ShotPayload> {
        match self.agents[ai].spec.as_ref() {
            Some(spec) => {
                let (slot, weapon) = match ti {
                    Some(_) if self.control_primary(&self.agents[ai]) => {
                        (0, super::primary_weapon(spec))
                    }
                    Some(ti) => self.tracked_weapon(ai, ti)?,
                    None => self.ground_weapon(ai, cell.0, cell.1)?,
                };
                let ballistics = self.agents[ai].ballistics[usize::from(slot)];
                // Deploy moves the alternate ballistics to the primary
                // position. Profiles and presentation still use the source
                // weapon slot, even if the shooter packs up before impact.
                let source = self.stance_weapon_source(ai, slot);
                Some(ShotPayload::new(source, ballistics, weapon))
            }
            None => {
                let stats = kind_stats(self.units[ai].kind);
                Some(ShotPayload {
                    slot: 0,
                    ballistics: self.agents[ai].ballistics[0],
                    range_256: stats.range * 256,
                    damage: stats.damage,
                    verses: [1000; 11],
                    rof: stats.cooldown,
                    targets: TARGETS_ALL,
                })
            }
        }
    }

    /// Sample once while the attacker and the target are still indexed.
    fn fire_bearings(&self, ai: usize, cell: (i32, i32)) -> (u16, u16) {
        let agent = &self.agents[ai];
        if agent.mobility == MOBILITY_FLY
            && let Some(yaw) = self.airfield.yaw(self.units[ai].id)
        {
            return (yaw, yaw);
        }
        if let Some(turret) = agent.turret {
            let hull = agent.body.map_or(turret.body_yaw32, |body| body.yaw32);
            return (turret.yaw32, hull);
        }
        let facing = agent.body.map_or_else(
            || {
                let dx = cell.0 - self.units[ai].x;
                let dy = cell.1 - self.units[ai].y;
                super::turret::yaw32_from_delta(dx, dy)
            },
            |body| body.yaw32,
        );
        (facing, facing)
    }

    pub(super) fn detonate_wreck(
        &mut self,
        unit: super::Unit,
        position: [i32; 3],
        deck: bool,
        payload: CrashPayload,
    ) {
        self.queue_blast(unit, position, deck, payload);
        self.resolve_death_chain();
    }

    fn death_round(
        unit: super::Unit,
        position: [i32; 3],
        deck: bool,
        payload: CrashPayload,
    ) -> Flight {
        let blast = payload.blast;
        let (rad_level, rad_radius_256) = payload.radiation.unwrap_or_default();
        Flight {
            rad_level,
            rad_radius_256,
            from_id: unit.id,
            firer_side: unit.side,
            from_x: unit.x,
            from_y: unit.y,
            aim_x: unit.x,
            aim_y: unit.y,
            contact_point: Some(position),
            inviso: payload.inviso,
            collision: if deck {
                ImpactCollision::OnBridge
            } else {
                ImpactCollision::None
            },
            anim: payload.anim,
            impact_id: payload.impact_id,
            targets: TARGETS_ALL,
            damage: blast.damage,
            verses: blast.verses,
            spread_256: blast.spread_256,
            edge_1000: blast.edge_1000,
            infantry_death: blast.infantry_death,
            affects_allies: blast.affects_allies,
            wall: blast.wall,
            wall_absolute: blast.wall_absolute,
            wood: blast.wood,
            ..Flight::default()
        }
    }

    fn detonate_flight(&mut self, flight: Flight) {
        self.detonate_at(flight, None);
    }

    fn detonate_at(&mut self, flight: Flight, offset_origin: Option<[i32; 3]>) {
        let (impact_x, impact_y, homing_alive) = self.impact_cell(&flight);
        let position = flight.missile.map(|m| m.position).or(flight.contact_point);
        let impact_index = self.open_impact(&flight, impact_x, impact_y, homing_alive);

        // A powered warhead starts its blast at the nose before dealing
        // damage. Its timer therefore precedes any wreckage freed by the hit.
        if flight.rocket != 0 {
            self.admit_impact(impact_index);
        }
        self.apply_contact(flight, impact_x, impact_y, homing_alive, impact_index);
        if let Some(point) = offset_origin {
            self.offset_impact_image(impact_index, point);
        }
        if !self.projectiles.debris_profiles.is_empty() {
            self.admit_impact_debris(&flight, position.or(offset_origin), impact_x, impact_y);
        }
    }

    /// Roll once per invisible contact regardless of visibility or mounted art.
    /// Damage, radiation and debris keep the original centre.
    fn offset_impact_image(&mut self, index: usize, point: [i32; 3]) {
        let direction = self.scenario_rng.next_u32() as u8;
        let offset = self.radial_point(point, 32, direction);
        self.projectiles.impacts[index].effect.projectile_position = Some(offset);
    }

    fn open_impact(
        &mut self,
        flight: &Flight,
        impact_x: i32,
        impact_y: i32,
        homing_alive: bool,
    ) -> usize {
        let airborne_target = self.index_of(flight.to_id).filter(|&ti| {
            (self.agents[ti].mobility == MOBILITY_FLY || self.parachuting_at(ti))
                && (homing_alive || (self.units[ti].x, self.units[ti].y) == (impact_x, impact_y))
        });
        let position = flight.missile.map(|m| m.position).or(flight.contact_point);
        let target_air_height = if let Some(point) = position {
            let floor = self.missile_target(None, impact_x, impact_y)[2];
            point[2].saturating_sub(floor).max(0) as u32
        } else {
            airborne_target.map_or(0, |ti| self.agents[ti].motion.air_height)
        };
        let impact_index = self.projectiles.impacts.len();
        let contact = if self.cell_is_water(impact_x, impact_y)
            && flight.collision != ImpactCollision::OnBridge
            && airborne_target.is_none()
            && (flight.contact_point.is_none() || target_air_height == 0)
        {
            ShotContact::Water
        } else {
            ShotContact::Impact
        };
        self.projectiles.impacts.push(Shot {
            from: flight.from_id,
            to: flight.to_id,
            x: flight.from_x,
            y: flight.from_y,
            tx: impact_x,
            ty: impact_y,
            tick: self.tick,
            flight: flight.flight,
            style: flight.style,
            anim: flight.anim,
            effect: ShotEffect {
                report: None,
                occupant_elite: None,
                animation_id: 0,
                rotary_pair: None,
                elite: flight.elite,
                gunner_mode: flight.gunner_mode,
                arc: None,
                projectile_position: position,
                laser: None,
                source_air_height: flight.from_air_height,
                target_air_height,
                profile: flight.impact_id,
                damage: flight.damage,
                contact,
            },
            beam: None,
            slot: flight.slot,
            yaw32: 0,
            hull_yaw32: 0,
        });

        impact_index
    }

    fn apply_contact(
        &mut self,
        flight: Flight,
        impact_x: i32,
        impact_y: i32,
        homing_alive: bool,
        impact_index: usize,
    ) {
        if flight.boarding {
            if flight.to_id != 0 {
                self.boarding_contact(flight, flight.collision != ImpactCollision::Wall);
            }
            return;
        }
        if flight.control {
            if flight.to_id != 0
                && flight.collision != ImpactCollision::Wall
                && let Some((id, _)) = self.direct_victim(&flight, impact_x, impact_y, homing_alive)
                && let Some(ti) = self.index_of(id)
            {
                if let Some(ai) = self.index_of(flight.from_id) {
                    self.control_contact(ai, ti, true);
                } else if let Some((slot, _, side)) = self.transport.open_rider(flight.from_id) {
                    let (_, agent) = self.transport.rider_combat(slot);
                    let house = self.owner_slot(side, agent.house);
                    if self.rider_can_control(flight.from_id, side, house, agent, ti) {
                        self.transfer_control(
                            flight.from_id,
                            side,
                            house,
                            agent.special.capacity,
                            ti,
                        );
                    }
                }
            }
            return;
        }
        if flight.damage < 0 {
            self.restore_health(flight.to_id, flight.damage.saturating_neg());
            return;
        }
        // Splits inspect the occupied impact cell before a lethal hit or
        // terrain change can remove the target. Their rounds visit later.
        if let Some(optics) = flight.optics {
            self.reflect_laser(&flight, optics, impact_x, impact_y);
        }

        // Weapon RadLevel → radiation site at the impact cell (baseline Warhead.detonate).
        // Shrapnel children skip; parent detonation covers the epicenter once.
        if !flight.is_shrapnel && flight.rad_level > 0 && flight.rad_radius_256 > 0 {
            let _ = self.create_rad_site_256(
                impact_x,
                impact_y,
                flight.rad_level,
                flight.rad_radius_256,
            );
        }

        // The gas payload is a status duration, not damage to a primary
        // victim. A cell detonation also applies when the centre is empty.
        let effects = self.flight_effects(&flight);
        if flight.spread_256 != 0 && effects.psychedelic {
            self.resolve_blast(
                &flight,
                (impact_x, impact_y),
                homing_alive,
                Some(impact_index),
            );
            return;
        }

        // Special warhead on the aimed primary before ordinary splash / terrain.
        // Consuming warheads skip HP splash and terrain (baseline detonateNormally=false).
        // A temporal beam never becomes an ordinary explosion if the emitter
        // disembarks, disappears, or the target is lost before contact.
        let mut detonate_normally = !effects.temporal;
        if effects.any()
            && flight.collision != ImpactCollision::Wall
            && let Some((primary_id, _)) =
                self.direct_victim(&flight, impact_x, impact_y, homing_alive)
            && let Some(ti) = self.index_of(primary_id)
            && self.units[ti].hp > 0
        {
            if effects.temporal && flight.rider_host != 0 {
                self.status_temporal_acquire(
                    flight.from_id,
                    Some(flight.rider_host),
                    ti,
                    flight.slot,
                );
            } else if let Some(ai) = self.index_of(flight.from_id)
                && self.units[ai].hp > 0
            {
                let hit = self.warhead_hit(ai, ti, flight.damage, flight.slot, Some(effects));
                detonate_normally = hit.detonate_normally;
            }
        }

        if !detonate_normally {
            self.spawn_shrapnel(&flight, impact_x, impact_y);
            return;
        }

        self.resolve_blast(
            &flight,
            (impact_x, impact_y),
            homing_alive,
            Some(impact_index),
        );
        self.spawn_shrapnel(&flight, impact_x, impact_y);
    }

    /// A falling part can detonate a warhead at a physical coordinate
    /// without creating a weapon shot or a second impact animation.
    fn resolve_blast(
        &mut self,
        flight: &Flight,
        (impact_x, impact_y): (i32, i32),
        homing_alive: bool,
        impact_index: Option<usize>,
    ) {
        self.resolve_blast_from(
            flight,
            (impact_x, impact_y),
            homing_alive,
            impact_index,
            None,
        );
    }

    /// Resolve an externally triggered warhead without inventing a primary
    /// target, reading the launcher's gun, or creating another impact sprite.
    pub fn detonate_power(
        &mut self,
        owner: impl Into<super::DamageOwner>,
        firer: u32,
        cell: (i32, i32),
        blast: crate::combat::debris::Blast,
        effects: super::WarheadEffects,
    ) {
        self.ensure_occupancy();
        let (x, y) = cell;
        let owner = owner.into();
        let flight = Flight {
            from_id: firer,
            firer_side: owner.side,
            from_x: x,
            from_y: y,
            aim_x: x,
            aim_y: y,
            contact_point: Some(self.cell_aim_point(x, y)),
            targets: TARGETS_ALL,
            damage: blast.damage,
            verses: blast.verses,
            spread_256: blast.spread_256,
            edge_1000: blast.edge_1000,
            infantry_death: blast.infantry_death,
            affects_allies: blast.affects_allies,
            wall: blast.wall,
            wall_absolute: blast.wall_absolute,
            wood: blast.wood,
            ..Flight::default()
        };
        self.resolve_blast_from(&flight, cell, false, None, Some((effects, owner.house)));
    }

    fn resolve_blast_from(
        &mut self,
        flight: &Flight,
        (impact_x, impact_y): (i32, i32),
        homing_alive: bool,
        impact_index: Option<usize>,
        power: Option<(super::WarheadEffects, Option<u32>)>,
    ) {
        let (effects, house) = power.unwrap_or_else(|| (self.flight_effects(flight), None));
        let mut receivers =
            self.blast_receivers(flight, (impact_x, impact_y), homing_alive, effects);
        let base = receivers.start;
        let owner = super::DamageOwner {
            side: flight.firer_side,
            house,
        };
        let primary_hurt = self.damage_receivers_with_credit(
            flight,
            &mut receivers,
            effects,
            impact_index,
            Some(owner),
        );
        self.projectiles.candidates.truncate(base);
        // Finish direct and area damage on the original layer. A collapse
        // removes ground victims and detaches actors from the deck.
        if !effects.psychedelic && !effects.psychic_damage {
            self.apply_terrain_damage(flight, impact_x, impact_y);
        }
        if primary_hurt {
            self.retaliate_from_primary(flight);
        }
    }

    fn blast_receivers(
        &mut self,
        flight: &Flight,
        (impact_x, impact_y): (i32, i32),
        homing_alive: bool,
        effects: super::WarheadEffects,
    ) -> core::ops::Range<usize> {
        self.blast_scenery(flight, (impact_x, impact_y), effects);
        let base = self.projectiles.candidates.len();
        if flight.collision == ImpactCollision::Wall && flight.spread_256 == 0 {
            // Wall clip with no CellSpread: no phantom unit hit beyond the wall.
        } else if flight.spread_256 == 0 {
            if let Some((victim_id, dist)) =
                self.direct_victim(flight, impact_x, impact_y, homing_alive)
            {
                let hit = |id| BlastReceiver {
                    id,
                    distance: dist,
                    ..Default::default()
                };
                self.projectiles.candidates.push(hit(victim_id));
                // Both halves of an occupied bunker stand on this point. The
                // vehicle receives the shot first.
                if let Some(vi) = self.index_of(victim_id)
                    && let Some(peer) = self.berth_peer(vi)
                {
                    self.projectiles.candidates.push(hit(self.units[peer].id));
                    if self.units[vi].kind == super::KIND_BASE {
                        self.projectiles.candidates[base..].reverse();
                    }
                }
            }
        } else {
            self.area_receivers(flight, (impact_x, impact_y), homing_alive);
        }
        base..self.projectiles.candidates.len()
    }

    /// Hits of a scripted detonation at a physical point, in visit order.
    /// Without CellSpread it reaches the structure in that cell and actors
    /// that stand exactly on the point.
    pub(super) fn scripted_hits(
        &mut self,
        point: [i32; 3],
        blast: crate::combat::debris::Blast,
        effects: super::WarheadEffects,
    ) -> alloc::vec::Vec<(u32, i32)> {
        let cell = (
            (point[0] + 128).div_euclid(256),
            (point[1] + 128).div_euclid(256),
        );
        let flight = Flight {
            contact_point: Some(point),
            targets: TARGETS_ALL,
            damage: blast.damage,
            verses: blast.verses,
            spread_256: blast.spread_256,
            edge_1000: blast.edge_1000,
            affects_allies: true,
            wall: blast.wall,
            wall_absolute: blast.wall_absolute,
            wood: blast.wood,
            ..Flight::default()
        };
        self.blast_scenery(&flight, cell, effects);
        let base = self.projectiles.candidates.len();
        self.area_receivers(&flight, cell, false);
        let mut hits = alloc::vec::Vec::new();
        for i in base..self.projectiles.candidates.len() {
            let BlastReceiver { id, distance, .. } = self.projectiles.candidates[i];
            let Some(vi) = self.index_of(id) else {
                continue;
            };
            if !self.splash_eligible(&flight, vi, false)
                || self.bunker_spares(vi, effects.penetrates_bunker)
                || self.status_invulnerable(id)
            {
                continue;
            }
            let armor = self.agents[vi].spec.map_or(0, |s| s.armor.min(10));
            let raw = self.infantry_raw_damage(vi, flight.damage, effects.prone_damage_1000);
            let verse = flight.verses[usize::from(armor)];
            if effects.psychedelic {
                let duration = scatter::damage(raw, 0, flight.spread_256, flight.edge_1000, verse);
                self.apply_psychedelic(vi, duration, false);
                continue;
            }
            let reduced = scatter::falloff(raw, distance, flight.spread_256, flight.edge_1000);
            let amount = self.armor_damage(vi, reduced, verse);
            let applied = self.warhead_damage(vi, amount, effects.psychic_damage);
            if applied > 0 {
                hits.push((id, applied));
            }
        }
        self.projectiles.candidates.truncate(base);
        hits
    }

    #[inline]
    fn warhead_damage(&self, vi: usize, amount: i32, psychic: bool) -> i32 {
        if amount == 0 || (psychic && self.agents[vi].special.immune_psionic_weapons) {
            return 0;
        }
        self.veteran_armor_at(vi).absorb(amount)
    }

    fn blast_scenery(
        &mut self,
        flight: &Flight,
        (impact_x, impact_y): (i32, i32),
        effects: super::WarheadEffects,
    ) {
        if !effects.psychedelic && flight.wood && flight.damage > 0 {
            self.scenery_blast(flight, impact_x, impact_y);
        }
        if !effects.psychedelic && (flight.wall || flight.wall_absolute || flight.wood) {
            let damage = if flight.wall_absolute {
                -1
            } else {
                flight.damage
            };
            self.wall_blast(
                (impact_x, impact_y),
                flight.spread_256,
                damage,
                !flight.wall && !flight.wall_absolute,
            );
        }
    }

    fn area_receivers(
        &mut self,
        flight: &Flight,
        (impact_x, impact_y): (i32, i32),
        homing_alive: bool,
    ) {
        let base = self.projectiles.candidates.len();
        self.collect_spread_candidates(flight, impact_x, impact_y);
        let target = self.index_of(flight.to_id);
        // During a stride the reserved cell can be one cell ahead of the
        // target. A confirmed physical contact still receives full damage.
        if (flight.rest_contact
            || (homing_alive && (flight.missile.is_some() || flight.live_shell())))
            && target.is_some_and(|i| self.units[i].kind != super::KIND_BASE)
        {
            if let Some(hit) = self.projectiles.candidates[base..]
                .iter_mut()
                .find(|r| r.id == flight.to_id)
            {
                hit.distance = 0;
            } else {
                self.projectiles.candidates.push(BlastReceiver {
                    id: flight.to_id,
                    ..Default::default()
                });
            }
        }
        // A shot at an occupied bunker strikes the centre of its foundation.
        // The vehicle stands there and receives the shot first.
        if let Some(ti) = target
            && self.units[ti].kind == super::KIND_BASE
            && let Some(peer) = self.berth_peer(ti)
            && self
                .direct_victim(flight, impact_x, impact_y, homing_alive)
                .is_some()
        {
            let id = self.units[peer].id;
            let hit = BlastReceiver {
                id,
                ..Default::default()
            };
            let rows = &mut self.projectiles.candidates;
            match rows[base..].iter().position(|r| r.id == id) {
                Some(row) => rows[base + row] = hit,
                None => rows.push(hit),
            }
        }
        // Preserve spread order for casualties, follow-up animations
        // and their random draws. Duplicate reservations share one key.
        let rows = &mut self.projectiles.candidates;
        rows[base..].sort_unstable();
        if base == 0 {
            rows.dedup_by_key(|r| (r.cell, r.id));
        } else {
            // A child blast must leave its caller's receiver list untouched.
            let mut write = base;
            for read in base..rows.len() {
                let row = rows[read];
                if write > base && (rows[write - 1].cell, rows[write - 1].id) == (row.cell, row.id)
                {
                    continue;
                }
                rows[write] = row;
                write += 1;
            }
            rows.truncate(write);
        }
    }

    fn damage_receivers(
        &mut self,
        flight: &Flight,
        receivers: &mut core::ops::Range<usize>,
        effects: super::WarheadEffects,
        impact_index: Option<usize>,
    ) -> bool {
        self.damage_receivers_with_credit(
            flight,
            receivers,
            effects,
            impact_index,
            Some(flight.firer_side.into()),
        )
    }

    // A power may belong to a house without a live firer. An environmental
    // contact has neither, so the attacker's seat cannot be inferred from id.
    fn damage_receivers_with_credit(
        &mut self,
        flight: &Flight,
        receivers: &mut core::ops::Range<usize>,
        effects: super::WarheadEffects,
        impact_index: Option<usize>,
        credit: Option<super::DamageOwner>,
    ) -> bool {
        let source = if effects.psychedelic {
            self.index_of(flight.from_id)
        } else {
            None
        };
        let mut primary_hurt = false;
        for i in receivers {
            let BlastReceiver {
                id: victim_id,
                distance: dist_256,
                ..
            } = self.projectiles.candidates[i];
            let Some(vi) = self.index_of(victim_id) else {
                continue;
            };
            if self.units[vi].hp <= 0 {
                continue;
            }
            if !self.splash_eligible(flight, vi, effects.psychedelic)
                || self.bunker_spares(vi, effects.penetrates_bunker)
            {
                continue;
            }
            if flight.damage > 0 {
                self.call_for_help(vi, flight.from_id);
            }
            // Iron curtain / temporal warp: no ordinary HP from this detonation.
            if self.status_invulnerable(victim_id) {
                if let Some(index) = impact_index {
                    self.projectiles.impacts[index].effect.contact = ShotContact::Nullified;
                }
                continue;
            }
            let armor = self.agents[vi].spec.map(|s| s.armor.min(10)).unwrap_or(0);
            let verse = flight.verses[usize::from(armor)];
            let raw = self.infantry_raw_damage(vi, flight.damage, effects.prone_damage_1000);
            // Distance gates inclusion in the cloud. Once admitted, the
            // timer uses the centre damage for this armour class.
            if effects.psychedelic {
                let duration = scatter::damage(raw, 0, flight.spread_256, flight.edge_1000, verse);
                self.psychedelic_hit(flight.firer_side, source, vi, duration);
                continue;
            }
            self.parasite_host_damage(victim_id, flight.from_id, raw);
            let reduced = scatter::falloff(raw, dist_256, flight.spread_256, flight.edge_1000);
            let amount = self.armor_damage(vi, reduced, verse);
            let mut applied = self.warhead_damage(vi, amount, effects.psychic_damage);
            if applied == 0 {
                continue;
            }
            // The fuse belongs to each lethally hit building, including
            // collateral hits and explosions with no surviving firer.
            if effects.causes_delay_kill
                && self.units[vi].kind == super::KIND_BASE
                && applied >= self.units[vi].hp
                && self
                    .abilities
                    .rows
                    .get(vi)
                    .is_some_and(|row| row.eligible_for_delay_kill)
            {
                let delay = effects.delay_at(dist_256, flight.spread_256);
                self.status_delay_kill(victim_id, delay, flight.from_id, flight.firer_side);
                applied = self.units[vi].hp - 1;
            }
            let before = self.units[vi].hp;
            self.units[vi].hp = self.units[vi].hp.saturating_sub(applied);
            let after = self.units[vi].hp;
            if self.units[vi].kind == super::KIND_BASE {
                self.refit_building_layers(vi, before, after);
            }
            // All battles: wound packet for skirmish threat (firer seat snapshot).
            if applied > 0 && before > after {
                if after > 0 {
                    self.scatter_on_wound(vi, flight.from_id, flight.firer_side);
                }
                self.call_for_escort(vi, flight.from_id, before);
                // Campaign hostility counts health lost, excluding overkill.
                let wound = if self.campaign {
                    before.saturating_sub(after.max(0))
                } else {
                    before.saturating_sub(after)
                };
                self.record_wound(vi, flight.from_id, flight.firer_side, wound);
                if self.projectiles.before_projectiles {
                    self.abilities_on_wound(vi, before.saturating_sub(after));
                }
            }
            self.observe_hit(vi, before, after, flight.from_id);
            // First living→dead combat kill only; attacker is flight firer (splash included).
            // Mutual exclusion: already-dead victims skipped above; non-lethal skips here.
            if before > 0 && after <= 0 {
                let mut owner = credit.unwrap_or_else(|| flight.firer_side.into());
                if flight.infantry_death == 9 && owner.house.is_none() && flight.from_id != 0 {
                    owner.house = self.mission_house(flight.from_id);
                }
                self.combat_fell_by(vi, flight.infantry_death, owner);
                self.record_combat_loss(
                    victim_id,
                    flight.from_id,
                    credit.map(|source| source.side),
                );
                if let Some(rocket) = self.rocket_aircraft(flight) {
                    self.note_depot_loss(victim_id, rocket);
                }
                let _ = self.abilities_note_kill(flight.from_id, victim_id, false);
            }
            // Each surviving member of a hovering formation can be
            // interrupted by the same blast. The intended victim gets
            // its usual response after impact resolution.
            if victim_id != flight.to_id && before > after && after > 0 && self.holds_hover_post(vi)
            {
                self.retaliate_to_impact(vi, flight);
            }
            if victim_id == flight.to_id {
                primary_hurt = true;
                // Friendly fire (affects_allies / allied firer) must not arm player retaliate.
                if (self.units[vi].side == SIDE_PLAYER || self.remote_human(self.units[vi].side))
                    && self
                        .retaliation_source(vi, flight.from_id, flight.firer_side)
                        .is_some()
                {
                    self.agents[vi].retaliate = true;
                }
            }
            let vx = self.units[vi].x;
            let vy = self.units[vi].y;
            self.projectiles.hits.push(Shot {
                from: flight.from_id,
                to: victim_id,
                x: flight.from_x,
                y: flight.from_y,
                tx: vx,
                ty: vy,
                tick: self.tick,
                flight: flight.flight,
                style: flight.style,
                anim: flight.anim,
                effect: ShotEffect {
                    target_air_height: self.agents[vi].motion.air_height,
                    ..impact_index
                        .map(|i| self.projectiles.impacts[i].effect)
                        .unwrap_or_else(|| ShotEffect {
                            projectile_position: flight.contact_point,
                            elite: flight.elite,
                            gunner_mode: flight.gunner_mode,
                            damage: flight.damage,
                            contact: ShotContact::Impact,
                            ..ShotEffect::default()
                        })
                },
                beam: None,
                slot: flight.slot,
                yaw32: 0,
                hull_yaw32: 0,
            });
            if !self.projectiles.deaths.pending.is_empty() {
                break;
            }
        }

        primary_hurt
    }

    fn impact_cell(&self, flight: &Flight) -> (i32, i32, bool) {
        if let Some(position) = flight
            .missile
            .map(|m| m.position)
            .or_else(|| flight.contact_point.filter(|_| flight.live_shell()))
        {
            let [mx, my, _] = position;
            let x = mx.saturating_add(128).div_euclid(256);
            let y = my.saturating_add(128).div_euclid(256);
            // A lost lock or an obstacle cannot teleport the explosion
            // to a target which has moved beyond the contact cell.
            let hit = self.index_of(flight.to_id).is_some_and(|i| {
                self.units[i].hp > 0
                    && !self.units[i].in_parasite_limbo()
                    && (self.missile_target(Some(i), x, y) == position
                        || (flight.live_shell()
                            && self
                                .struck_foundation(i)
                                .is_some_and(|f| self.unit_covers_cell(f, x, y))))
            });
            return (x, y, hit);
        }
        match flight.style {
            2 => {
                if let Some(ti) = self.index_of(flight.to_id)
                    && self.units[ti].hp > 0
                    && !self.units[ti].in_parasite_limbo()
                {
                    return (self.units[ti].x, self.units[ti].y, true);
                }
                (flight.aim_x, flight.aim_y, false)
            }
            // Arc and instant land on the aimed cell (instant aims at fire-time target cell).
            _ => (flight.aim_x, flight.aim_y, false),
        }
    }

    fn direct_victim(
        &self,
        flight: &Flight,
        impact_x: i32,
        impact_y: i32,
        homing_alive: bool,
    ) -> Option<(u32, u32)> {
        let ti = self.index_of(flight.to_id)?;
        if self.units[ti].hp <= 0 {
            return None;
        }
        if flight.rest_contact {
            return Some((flight.to_id, 0));
        }
        match flight.style {
            1 if flight.live_shell() => return homing_alive.then_some((flight.to_id, 0)),
            1 => {
                // Arc: no phantom hit if the target left the aimed cell.
                if !self.unit_covers_cell(ti, flight.aim_x, flight.aim_y) {
                    return None;
                }
            }
            2 => {
                if !homing_alive {
                    return None;
                }
            }
            _ => {
                // Instant: must still occupy the impact cell recorded at fire.
                if !self.unit_covers_cell(ti, impact_x, impact_y) {
                    return None;
                }
            }
        }
        let dist = if flight.missile.is_some() && homing_alive {
            0
        } else {
            self.unit_dist_256(ti, impact_x, impact_y)
        };
        Some((flight.to_id, dist))
    }

    /// A blast chooses just one traffic layer. At the midpoint it still
    /// belongs to the underpass, even if its radius extends above the deck.
    fn blast_on_deck(
        flight: &Flight,
        tile: Option<&crate::map::terrain::Cell>,
        point: Option<[i32; 3]>,
    ) -> bool {
        tile.is_some_and(|cell| {
            cell.is_high_bridge()
                && point.map_or(flight.collision == ImpactCollision::OnBridge, |p| {
                    p[2] > cell.surface_z(false, 0, 0) + 2 * super::LEVEL_HEIGHT as i32
                })
        })
    }

    fn collect_spread_candidates(&mut self, flight: &Flight, impact_x: i32, impact_y: i32) {
        let radius_cells = spread_scan_radius(flight.spread_256);
        if radius_cells == 0 && flight.contact_point.is_none() {
            return;
        }
        let point = flight.missile.map(|m| m.position).or(flight.contact_point);
        let tile = self.terrain_grid().and_then(|g| g.get(impact_x, impact_y));
        let floor = tile.map_or(0, |c| c.surface_z(false, 0, 0));
        let height = point.map(|p| p[2].saturating_sub(floor));
        // The impact selects one connected surface, even if the other
        // traffic layer is geometrically within the sphere.
        let site = BlastSite {
            x: impact_x,
            y: impact_y,
            point,
            // Truncate CellSpread + 0.99 in 256-fixed cells.
            radius: (u32::from(flight.spread_256) + 253) / 256,
            upper: Self::blast_on_deck(flight, tile, point),
            raised: height.is_some_and(|h| h > 0),
            wave: false,
        };
        // Airborne fixed-wing targets use half the physical blast distance.
        // Leave one more cell for a moving target's reserved position.
        let scan_air = !self.air_occ.is_empty();
        let r = if scan_air && flight.contact_point.is_some() && targets_match(flight.targets, true)
        {
            radius_cells * 2 + 1
        } else if point.is_some() {
            radius_cells + 1
        } else {
            radius_cells
        };
        for dy in -r..=r {
            for dx in -r..=r {
                let cx = impact_x.saturating_add(dx);
                let cy = impact_y.saturating_add(dy);
                let Some(ci) = self.cell_index(cx, cy) else {
                    continue;
                };
                self.collect_surface_occupants(flight, site, (cx, cy), ci);
                if scan_air {
                    self.push_spread_mark(
                        flight,
                        site,
                        (cx, cy),
                        self.layer_mark(ci, MOBILITY_FLY),
                    );
                    if !self.air_transit.is_empty() {
                        let mut i = 0;
                        while let Some(&mark) = self.air_transit.get(&ci).and_then(|v| v.get(i)) {
                            self.push_spread_mark(flight, site, (cx, cy), mark);
                            i += 1;
                        }
                    }
                }
            }
        }
    }

    /// Shared ground/deck lookup for radial blasts and swept cell contacts.
    fn collect_surface_occupants(
        &mut self,
        flight: &Flight,
        site: BlastSite,
        (cx, cy): (i32, i32),
        ci: usize,
    ) {
        if site.upper {
            if let Some(deck) = self.deck_traffic.get(&ci) {
                let slots = *deck.slots.slots();
                let top = self.deck_mark(ci, true);
                self.push_spread_stack(flight, site, (cx, cy), top, slots);
                if let Some(i) = self.covered_crush_target(ci, true) {
                    self.push_spread_mark(flight, site, (cx, cy), i as u32 + 1);
                }
            }
        } else {
            let top = self.layer_mark(ci, MOBILITY_LAND);
            if top != 0 {
                if let Some(slots) = self.occ_subs.sub_slots(cx, cy) {
                    self.push_spread_stack(flight, site, (cx, cy), top, *slots.slots());
                } else {
                    self.push_spread_mark(flight, site, (cx, cy), top);
                }
                for n in 0..self.crowded_door(ci).len() {
                    let id = self.door_crowds[&ci][n];
                    if let Some(i) = self.index_of(id)
                        && i as u32 + 1 != top
                    {
                        self.push_spread_mark(flight, site, (cx, cy), i as u32 + 1);
                    }
                }
                if let Some(i) = self.covered_crush_target(ci, false) {
                    self.push_spread_mark(flight, site, (cx, cy), i as u32 + 1);
                }
                // Continue below the two ordinary marks in the same order
                // as departures. Each member has its own impact position.
                if let Some(column) = self.vehicle_columns.get(&ci) {
                    for index in (0..column.len().saturating_sub(2)).rev() {
                        let mark = self.vehicle_columns[&ci][index];
                        self.push_spread_mark(flight, site, (cx, cy), mark);
                    }
                }
            }
            // A drivable foundation cell has a separate owner so a vehicle
            // can share it. Both still participate in the same blast.
            if let Some(&id) = self.apron_cells.get(&ci)
                && let Some(i) = self.index_of(id)
            {
                self.push_spread_mark(flight, site, (cx, cy), i as u32 + 1);
            }
        }
    }

    /// A cell's top mark represents only one actor. Inspect the other
    /// infantry in place without allocating or rescanning the roster.
    fn push_spread_stack(
        &mut self,
        flight: &Flight,
        site: BlastSite,
        cell: (i32, i32),
        top: u32,
        slots: [u32; 5],
    ) {
        self.push_spread_mark(flight, site, cell, top);
        let top_id = top
            .checked_sub(1)
            .and_then(|i| self.units.get(i as usize))
            .map_or(0, |u| u.id);
        for id in slots {
            if id != 0
                && id != top_id
                && let Some(i) = self.index_of(id)
            {
                self.push_spread_mark(flight, site, cell, i as u32 + 1);
            }
        }
    }

    fn push_spread_mark(&mut self, flight: &Flight, site: BlastSite, cell: (i32, i32), mark: u32) {
        if mark == 0 {
            return;
        }
        let ui = mark.saturating_sub(1) as usize;
        if ui >= self.units.len() || self.units[ui].hp <= 0 {
            return;
        }
        let id = self.units[ui].id;
        let BlastSite {
            x: impact_x,
            y: impact_y,
            point: contact,
            ..
        } = site;
        let mut physical_cell = cell;
        let foundation = self.units[ui].kind == super::KIND_BASE;
        let dist = if site.wave {
            // Travelling hulls reserve ahead; hover height does not move
            // an occupant to a different cell or onto the bridge deck.
            if !foundation {
                physical_cell = sonic::surface_cell(self.surface_position_at(ui).0);
            }
            if physical_cell != (impact_x, impact_y) {
                return;
            }
            0
        } else if foundation {
            let point = contact.unwrap_or_else(|| self.missile_target(None, impact_x, impact_y));
            let ground = self.missile_target(None, cell.0, cell.1);
            if cell == (impact_x, impact_y) {
                // The centre receiver absorbs the first two levels of
                // impact height. Adjacent cells keep the full 3D distance.
                let allowance = 2 * super::LEVEL_HEIGHT;
                if point[2] <= ground[2].saturating_add(allowance as i32) {
                    0
                } else {
                    scatter::distance(point, ground).saturating_sub(allowance)
                }
            } else {
                scatter::distance(point, ground)
            }
        } else if let Some(position) = contact {
            let target = self.missile_target(Some(ui), impact_x, impact_y);
            physical_cell = (
                target[0].saturating_add(128).div_euclid(256),
                target[1].saturating_add(128).div_euclid(256),
            );
            let physical = scatter::distance(position, target);
            if flight.contact_point.is_some()
                && self.agents[ui].motion.air_height >= super::AIR_TARGET_HEIGHT
                && (self.aircraft_airborne(id) || self.rocket_aircraft_at(ui))
            {
                physical / 2
            } else {
                physical
            }
        } else {
            let planar = self.unit_dist_256(ui, impact_x, impact_y);
            if self.deck_traffic.is_empty() {
                planar
            } else {
                let impact_deck = flight.collision == ImpactCollision::OnBridge;
                let victim_deck = self.unit_on_bridge(id);
                if impact_deck == victim_deck {
                    planar
                } else {
                    let z = |x, y, deck| {
                        self.terrain_grid()
                            .and_then(|g| g.get(x, y))
                            .map_or(0, |c| c.surface_z(deck, 0, 0))
                    };
                    let u = self.units[ui];
                    let dz = z(impact_x, impact_y, impact_deck).abs_diff(z(u.x, u.y, victim_deck));
                    (u64::from(planar).pow(2) + u64::from(dz).pow(2)).isqrt() as u32
                }
            }
        };
        if dist <= u32::from(flight.spread_256) {
            let cell = BlastCell::new(physical_cell.0 - impact_x, physical_cell.1 - impact_y);
            let agent = &self.agents[ui];
            let flying = agent.mobility == MOBILITY_FLY;
            if !flying && cell.ring > site.radius {
                return;
            }
            // Air bursts visit sector lists in entry order. The ground
            // occupancy stack is newest-first and has no bearing on that pass.
            let raised = flying && site.raised;
            let (cell, arrival, activation) = if raised {
                let sector = super::air_traffic::sector_order(
                    self.air_sector((impact_x, impact_y)),
                    self.air_sector((self.units[ui].x, self.units[ui].y)),
                );
                (
                    BlastCell {
                        row: sector,
                        ..Default::default()
                    },
                    agent.air_membership.entered,
                    agent.activation,
                )
            } else {
                (cell, !agent.motion.walk_arrival, !agent.activation)
            };
            self.projectiles.candidates.push(BlastReceiver {
                surface_pass: !raised,
                cell,
                layer: if flying { 2 } else { u8::from(foundation) },
                arrival,
                activation,
                id,
                distance: dist,
            });
        }
    }

    /// A hovering craft parked over water or another object reserves the
    /// flight layer before its first climb. Only lift-off makes it airborne.
    fn left_ground(&self, ui: usize) -> bool {
        let a = &self.agents[ui];
        a.mobility == MOBILITY_FLY
            && (a.motion.jet == 0 || a.motion.zone != super::MoveZone::Ground as u8)
    }

    fn splash_eligible(&self, flight: &Flight, vi: usize, psychedelic: bool) -> bool {
        let victim = self.units[vi];
        // Launch immunity covers ground occupants only. A carrier that has
        // left the ground is subject to the blast of its own dropped payload.
        if victim.id == flight.from_id {
            let dropped = flight
                .shell
                .and_then(|s| s.lead)
                .is_some_and(|t| t.vertical_speed.is_some());
            if !dropped || !self.left_ground(vi) {
                return false;
            }
        }
        if self.damage_immune(vi) {
            return false;
        }
        // Fire-time firer_side + Battle::allied: no FF unless affects_allies
        // (also set when the firer was berserk at launch).
        // Snapshot side ignores later control / death of the firer unit.
        // A psychedelic receiver checks its own house declaration below.
        if !psychedelic && !flight.affects_allies && self.allied(flight.firer_side, victim.side) {
            return false;
        }
        // TypeImmune belongs to the receiver. It compares the live owners
        // and techno classes at impact, independent of alliance treaties.
        if let Some(receiver) = self.abilities.rows.get(vi)
            && receiver.type_immune
            && flight.damage >= 0
            && receiver.type_key != 0
            && let Some(ai) = self.index_of(flight.from_id)
            && self
                .abilities
                .rows
                .get(ai)
                .is_some_and(|a| a.type_key == receiver.type_key)
            && self.same_owner(ai, vi)
        {
            return false;
        }
        let air = self.air_target(vi);
        if self.rocket_aircraft_at(vi) && !air {
            return false;
        }
        targets_match(flight.targets, air)
    }

    fn retaliate_from_primary(&mut self, flight: &Flight) {
        let Some(ti) = self.index_of(flight.to_id) else {
            return;
        };
        self.retaliate_to_impact(ti, flight);
    }

    fn retaliate_to_impact(&mut self, ti: usize, flight: &Flight) {
        let sentry = &self.agents[ti];
        let idle = matches!(sentry.order, Order::Idle) || self.centering_guard(ti);
        // A human sentry keeps its post while engaged. Once it breaks
        // contact the trip home is part of Guard, not a player Move.
        let answering = (self.walking_to_post(ti)
            && (self.is_ground_drive(ti) || self.is_walking_infantry(ti)))
            || (matches!(sentry.order, Order::Guard { target } if target == flight.from_id)
                && self.fixed_ground_drive(ti)
                && !self.person_controlled(ti)
                && sentry.maneuver == super::maneuvers::Maneuver::None
                && (self.is_area_watch(ti)
                    || (self.campaign
                        && self.is_local_watch(ti)
                        && self.mission_area_duty(ti).is_some()
                        && self
                            .script_members
                            .binary_search(&self.units[ti].id)
                            .is_err())));
        let helper = sentry.relief.is_active();
        if !idle && !answering && !helper && sentry.motion.jet == 0 {
            return;
        }
        let Some(ai) = self.retaliation_source(ti, flight.from_id, flight.firer_side) else {
            return;
        };
        if !self.has_weapon(ti) || !self.can_engage_target(ti, ai) {
            return;
        }
        let attacker_id = flight.from_id;
        if helper && !self.end_rescue_for(ti, ai) {
            return;
        }
        let answering = answering || (helper && !idle && self.agents[ti].motion.jet == 0);
        if !idle && !answering {
            self.answer_hover_fire(ti, attacker_id);
            return;
        }
        if idle && self.holds_hover_post(ti) {
            self.queue_hover_reply(ti, attacker_id);
            return;
        }
        // A round may arrive after its firer moved. A unit holding its
        // position never turns a delayed hit into a chase order.
        let holding = self.agents[ti].maneuver == super::maneuvers::Maneuver::Hold
            || self.is_draining(self.units[ti].id);
        if holding && !self.fires_from_here(ti, ai) {
            return;
        }
        if holding || (!answering && self.base_ai && !self.campaign) {
            self.watch_new_contact(ti, attacker_id);
            self.agents[ti].order = Order::Guard {
                target: attacker_id,
            };
        } else {
            if answering {
                if self.is_ground_drive(ti) {
                    self.stop_ground_track(ti);
                    self.agents[ti].motion.track.retry = None;
                }
                self.agents[ti].maneuver = super::maneuvers::Maneuver::None;
                self.agents[ti].firing_goal = None;
            }
            // An accepted reply replaces Sticky. Ordinary acquisition
            // during sentry duty, including charging, keeps the post.
            if self.is_sticky_watch(ti) {
                self.leave_sentry_post(ti);
            }
            self.begin_counterattack(ti, attacker_id);
        }
        // No search would keep these contacts for the unit under fire.
        if self.units[ai].side == super::SIDE_NEUTRAL || !self.acquisition_candidate(ti, ai) {
            self.agents[ti].explicit_fire = Some(super::ExplicitFire::Answer);
        }
    }

    fn unit_covers_cell(&self, ui: usize, x: i32, y: i32) -> bool {
        let u = self.units[ui];
        if let Some(fp) = self.footprint(u.id) {
            x >= u.x && x < u.x.saturating_add(fp.w) && y >= u.y && y < u.y.saturating_add(fp.h)
        } else {
            u.x == x && u.y == y
        }
    }

    fn unit_dist_256(&self, ui: usize, ix: i32, iy: i32) -> u32 {
        let u = self.units[ui];
        if let Some(fp) = self.footprint(u.id) {
            let mut best = u32::MAX;
            let mut dy = 0;
            while dy < fp.h {
                let mut dx = 0;
                while dx < fp.w {
                    let d = dist_256(ix, iy, u.x.saturating_add(dx), u.y.saturating_add(dy));
                    if d < best {
                        best = d;
                    }
                    dx = dx.saturating_add(1);
                }
                dy = dy.saturating_add(1);
            }
            best
        } else {
            dist_256(ix, iy, u.x, u.y)
        }
    }

    /// A disabled match rule suppresses projectile damage, including absolute
    /// wall destruction. Scripted demolition remains a separate operation.
    pub fn configure_bridge_damage(&mut self, enabled: bool, strength: u16) {
        self.projectiles.bridge_strength = Some(if enabled { strength.max(1) } else { 0 });
    }

    fn reaches_bridge_height(deck_z: i32, impact_z: i32) -> bool {
        let level = super::LEVEL_HEIGHT as i32;
        impact_z > deck_z - 2 * level && impact_z <= deck_z + level
    }

    fn admits_bridge_hit(&mut self, flight: &Flight, x: i32, y: i32) -> bool {
        if !flight.wall || flight.damage <= 0 {
            return false;
        }
        let Some(cell) = self.terrain_grid().and_then(|g| g.get(x, y)) else {
            return false;
        };
        if !cell.has_bridge() {
            return false;
        }
        if cell.is_high_bridge() {
            let deck_z = cell.surface_z(true, 0, 0);
            let impact_z = flight
                .missile
                .map(|m| m.position)
                .or(flight.contact_point)
                .map_or_else(
                    || cell.surface_z(flight.collision == ImpactCollision::OnBridge, 0, 0),
                    |p| p[2],
                );
            if !Self::reaches_bridge_height(deck_z, impact_z) {
                return false;
            }
        }
        match self.projectiles.bridge_strength {
            Some(0) => false,
            Some(strength) => {
                self.scenario_rng.range(1..=u32::from(strength)) < flight.damage as u32
            }
            None => true,
        }
    }

    fn scenery_blast(&mut self, flight: &Flight, x: i32, y: i32) {
        let Some(grid) = self.terrain_grid() else {
            return;
        };
        if grid.objects().is_empty() {
            return;
        }
        let contact = flight.missile.map(|m| m.position).or(flight.contact_point);
        if Self::blast_on_deck(flight, grid.get(x, y), contact) {
            return;
        }
        let floor = self.missile_target(None, x, y);
        let point = contact.unwrap_or(floor);
        let radius = (i32::from(flight.spread_256) + 253) / 256;
        let mut opened = false;
        for cy in y.saturating_sub(radius)..=y.saturating_add(radius) {
            for cx in x.saturating_sub(radius)..=x.saturating_add(radius) {
                let Some(piece) = self.terrain_grid().and_then(|g| g.object_at(cx, cy)) else {
                    continue;
                };
                if piece.immune || piece.nearest(x, y) != (cx, cy) {
                    continue;
                }
                let dist = if (x, y) == (cx, cy)
                    && point[2] <= floor[2].saturating_add(2 * super::LEVEL_HEIGHT as i32)
                {
                    0
                } else {
                    scatter::distance(point, self.missile_target(None, cx, cy))
                };
                if dist > u32::from(flight.spread_256) {
                    continue;
                }
                let verse = flight.verses[usize::from(piece.armor.min(10))];
                let damage = scatter::damage(
                    flight.damage,
                    dist,
                    flight.spread_256,
                    flight.edge_1000,
                    verse,
                );
                // Only a destroyed object changes traversal. Invalidate once per blast.
                if damage > 0
                    && let Some(grid) = self.ground_path.terrain.as_mut()
                {
                    opened |= grid.hurt_object(cx, cy, damage);
                }
            }
        }
        if opened {
            self.invalidate_path_caches();
        }
    }

    fn apply_terrain_damage(&mut self, flight: &Flight, x: i32, y: i32) {
        if !flight.wall && !flight.wall_absolute && !flight.wood {
            return;
        }
        if self.admits_bridge_hit(flight, x, y) {
            self.field_damage_bridge_cell(x, y);
        }
        let has_wall = self
            .terrain_grid()
            .and_then(|g| g.get(x, y))
            .is_some_and(|c| c.wall && c.wall_hp > 0);
        // Authored materials already took their stage hit in the blast walk.
        if !has_wall
            || self
                .field_wall(x, y)
                .and_then(|o| self.wall_type(o.overlay_id))
                .is_some()
        {
            return;
        }
        let damage = if flight.wall_absolute {
            u16::MAX
        } else {
            u16::try_from(flight.damage.max(0)).unwrap_or(u16::MAX)
        };
        let _ = self.damage_terrain_wall(x, y, damage);
    }

    /// Spawn child split flights toward nearby hostile units (deterministic id order).
    fn spawn_shrapnel(&mut self, parent: &Flight, impact_x: i32, impact_y: i32) {
        if parent.optics.is_some() {
            return;
        }
        let count = parent.shrapnel_count;
        if count == 0 || parent.shrapnel_damage <= 0 {
            return;
        }
        let range = u32::from(parent.shrapnel_range_256.max(256));
        let targets_mask = if parent.shrapnel_targets == 0 {
            TARGETS_ALL
        } else {
            parent.shrapnel_targets
        };
        self.projectiles.shrapnel_ids.clear();
        for (ui, u) in self.units.iter().enumerate() {
            if u.hp <= 0 || u.id == parent.from_id {
                continue;
            }
            if !self.hostile(parent.firer_side, u.side) {
                continue;
            }
            let air = self.air_target(ui);
            if !targets_match(targets_mask, air) {
                continue;
            }
            let d = self.unit_dist_256(ui, impact_x, impact_y);
            if d == 0 || d > range {
                continue;
            }
            self.projectiles.shrapnel_ids.push(u.id);
        }
        self.projectiles.shrapnel_ids.sort_unstable();
        self.projectiles.shrapnel_ids.dedup();
        // Detach ids so child detonations can reuse the scratch buffer.
        let mut pending = core::mem::take(&mut self.projectiles.shrapnel_ids);
        let from_air_height = self.air_height(parent.to_id);

        let mut spawned = 0u8;
        let mut pi = 0;
        while pi < pending.len() {
            if spawned >= count {
                break;
            }
            let tid = pending[pi];
            pi = pi.saturating_add(1);
            let Some(ti) = self.index_of(tid) else {
                continue;
            };
            if self.units[ti].hp <= 0 {
                continue;
            }
            let tx = self.units[ti].x;
            let ty = self.units[ti].y;
            let d256 = dist_256(impact_x, impact_y, tx, ty);
            // `shrapnel_speed_256 == 0` → instant child (same-tick detonation).
            let flight_t = if parent.shrapnel_speed_256 == 0 {
                0
            } else {
                flight_ticks(d256, parent.shrapnel_speed_256, 0, 0)
            };
            let delayed = flight_t > 0;
            let child = Flight {
                rider_host: parent.rider_host,
                control: false,
                particle_carrier: false,
                boarding: false,
                rest_contact: false,
                launch_row: None,
                after_unit: self.order_bank.next_activation.saturating_sub(1),
                displaced: false,
                effect_prefix: self.projectiles.animation_id,
                elite: parent.elite,
                gunner_mode: parent.gunner_mode,
                inviso: false,
                cluster: None,
                rocket: 0,
                missile: None,
                shell: None,
                contact_point: None,
                optics: None,
                due_tick: self.tick.saturating_add(u32::from(flight_t)),
                from_id: parent.from_id,
                to_id: tid,
                from_x: impact_x,
                from_y: impact_y,
                from_air_height,
                aim_x: tx,
                aim_y: ty,
                style: if delayed { 1 } else { 0 },
                flight: flight_t,
                anim: parent.anim,
                impact_id: parent.impact_id,
                damage: parent.shrapnel_damage,
                verses: parent.verses,
                firer_side: parent.firer_side,
                targets: targets_mask,
                spread_256: 0,
                edge_1000: 1000,
                affects_allies: false,
                slot: parent.slot,
                payload_id: parent.payload_id,
                infantry_death: parent.infantry_death,
                collision: ImpactCollision::None,
                wall: false,
                wall_absolute: false,
                wood: false,
                // One generation of splits unless the child profile re-binds count.
                shrapnel_count: 0,
                shrapnel_damage: 0,
                shrapnel_range_256: 0,
                shrapnel_speed_256: 0,
                shrapnel_targets: 0,
                is_shrapnel: true,
                rad_level: 0,
                rad_radius_256: 0,
            };
            if delayed {
                self.projectiles.flights.push(child);
            } else {
                self.detonate_flight(child);
            }
            spawned = spawned.saturating_add(1);
        }
        pending.clear();
        self.projectiles.shrapnel_ids = pending;
        // Remaining count → deterministic empty-cell aims (primary detonation only;
        // shrapnel children do not fan into further empty tiles).
        if parent.is_shrapnel {
            return;
        }
        while spawned < count {
            let n = u32::from(spawned);
            let (dx, dy) = scatter_delta(
                parent.from_id.wrapping_add(n).wrapping_add(parent.to_id),
                self.tick.wrapping_add(n),
                parent.shrapnel_range_256.max(256),
            );
            let tx = impact_x.saturating_add(dx);
            let ty = impact_y.saturating_add(dy);
            let d256 = dist_256(impact_x, impact_y, tx, ty);
            let flight_t = if parent.shrapnel_speed_256 == 0 {
                0
            } else {
                flight_ticks(d256, parent.shrapnel_speed_256, 0, 0)
            };
            let child = Flight {
                rider_host: parent.rider_host,
                control: false,
                particle_carrier: false,
                boarding: false,
                rest_contact: false,
                launch_row: None,
                after_unit: self.order_bank.next_activation.saturating_sub(1),
                displaced: false,
                effect_prefix: self.projectiles.animation_id,
                elite: parent.elite,
                gunner_mode: parent.gunner_mode,
                inviso: false,
                cluster: None,
                rocket: 0,
                missile: None,
                shell: None,
                contact_point: None,
                optics: None,
                due_tick: self.tick.saturating_add(u32::from(flight_t)),
                from_id: parent.from_id,
                to_id: 0,
                from_x: impact_x,
                from_y: impact_y,
                from_air_height,
                aim_x: tx,
                aim_y: ty,
                style: if flight_t > 0 { 1 } else { 0 },
                flight: flight_t,
                anim: parent.anim,
                impact_id: parent.impact_id,
                damage: parent.shrapnel_damage,
                verses: parent.verses,
                firer_side: parent.firer_side,
                targets: targets_mask,
                spread_256: 0,
                edge_1000: 1000,
                affects_allies: false,
                slot: parent.slot,
                payload_id: parent.payload_id,
                infantry_death: parent.infantry_death,
                collision: ImpactCollision::None,
                wall: false,
                wall_absolute: false,
                wood: false,
                shrapnel_count: 0,
                shrapnel_damage: 0,
                shrapnel_range_256: 0,
                shrapnel_speed_256: 0,
                shrapnel_targets: 0,
                is_shrapnel: true,
                rad_level: 0,
                rad_radius_256: 0,
            };
            if flight_t > 0 {
                self.projectiles.flights.push(child);
            } else {
                self.detonate_flight(child);
            }
            spawned = spawned.saturating_add(1);
        }
    }
}

/// Deterministic aim offset in cells from a 256-fixed scatter budget.
fn scatter_delta(seed_a: u32, seed_b: u32, scatter_256: u16) -> (i32, i32) {
    if scatter_256 == 0 {
        return (0, 0);
    }
    let cells = i32::from(scatter_256 / 256).max(1);
    let h = seed_a
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add(seed_b.wrapping_mul(0x85EB_CA6B));
    let dx = (h % (2 * cells as u32 + 1)) as i32 - cells;
    let dy = ((h / 7) % (2 * cells as u32 + 1)) as i32 - cells;
    (dx, dy)
}

pub(super) fn spread_scan_radius(spread_256: u16) -> i32 {
    i32::from(spread_256.div_ceil(256))
}

/// Prep plus travel in simulation ticks. Only the public shot clock's
/// representation bounds the duration. Compute distance without ticking ahead.
fn flight_ticks(dist_256: u32, speed_256: u16, launch_ticks: u16, acceleration_q8: u16) -> u16 {
    let speed = speed_256.max(1);
    let travel = if acceleration_q8 > 0 {
        accel_travel_ticks(dist_256, speed, acceleration_q8, u16::MAX - launch_ticks)
    } else {
        let ticks = dist_256.div_ceil(u32::from(speed));
        u16::try_from(ticks).unwrap_or(u16::MAX).max(MIN_FLIGHT)
    };
    launch_ticks.saturating_add(travel)
}

/// Cumulative Q8 distance after `n` post-launch ticks.
/// Tick `k` speed = min(speed_256·256, k·acceleration_q8); accel 0 uses the cap every tick.
fn missile_travel_q8(n: u64, speed_256: u16, acceleration_q8: u16) -> u64 {
    if n == 0 || speed_256 == 0 {
        return 0;
    }
    let cap = u64::from(speed_256).saturating_mul(256);
    if acceleration_q8 == 0 {
        return n.saturating_mul(cap);
    }
    let a = u64::from(acceleration_q8);
    // Last tick still on the linear ramp (speed = k·a ≤ cap).
    let k_full = cap / a;
    if k_full == 0 {
        return n.saturating_mul(cap);
    }
    if n <= k_full {
        let tri = n.saturating_mul(n.saturating_add(1)) / 2;
        return a.saturating_mul(tri);
    }
    let tri = k_full.saturating_mul(k_full.saturating_add(1)) / 2;
    let sum_ramp = a.saturating_mul(tri);
    let rest = n - k_full;
    sum_ramp.saturating_add(rest.saturating_mul(cap))
}

/// First travel tick whose Q8 distance reaches the target, or the last
/// tick representable after preparation.
fn accel_travel_ticks(dist_256: u32, speed_256: u16, acceleration_q8: u16, max_travel: u16) -> u16 {
    let need = u64::from(dist_256).saturating_mul(256);
    if need == 0 {
        return MIN_FLIGHT;
    }
    let speed = speed_256.max(1);
    if max_travel == 0 {
        return MIN_FLIGHT;
    }
    if missile_travel_q8(u64::from(max_travel), speed, acceleration_q8) < need {
        return max_travel;
    }
    // The interval shrinks on every iteration, including at the u16 boundary.
    let mut lo: u16 = 1;
    let mut hi: u16 = max_travel;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if missile_travel_q8(u64::from(mid), speed, acceleration_q8) >= need {
            hi = mid;
        } else {
            lo = mid.saturating_add(1);
        }
    }
    lo.max(MIN_FLIGHT)
}

/// Euclidean cell distance in 256ths: floor(sqrt(dx²+dy²) * 256).
fn dist_256(ax: i32, ay: i32, bx: i32, by: i32) -> u32 {
    let dx = i64::from(ax).saturating_sub(i64::from(bx));
    let dy = i64::from(ay).saturating_sub(i64::from(by));
    let dist_sq = dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy));
    if dist_sq <= 0 {
        return 0;
    }
    // floor(sqrt(dist_sq * 65536)) == floor(sqrt(dist_sq) * 256)
    let sq = (dist_sq as u64).saturating_mul(65_536);
    isqrt_u64(sq) as u32
}

fn isqrt_u64(n: u64) -> u64 {
    if n < 2 {
        return n;
    }
    let mut x = n;
    let mut y = x.saturating_add(1) / 2;
    while y < x {
        x = y;
        y = x.saturating_add(n / x) / 2;
    }
    x
}

#[cfg(test)]
mod tests;
