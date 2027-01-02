//! Unit hit-status clocks for [`Battle`]: berserk, parasite, temporal, Ivan,
//! delayed kill, drain, magnetic lift, electric overcharge, poison.
//!
//! Hit-time installs live in [`super::warheads`]. This module owns stacking,
//! expiry, per-tick damage, and cleanup. Sparse vecs stay empty when unused.
//!
//! Storage lives on [`super::Control`] (`control.status` / `control.warheads`).
//! [`Battle::tick_control`] invokes [`Battle::tick_status`] each tick.
//! Ballistics should call [`Battle::warhead_hit`] on impact; cull should call
//! [`Battle::status_forget`].
//!
//! DoT / fuse HP drops settle wound + reveal once here, keep the firer seat
//! (`wound_firer_side` / Ivan `owner`), and stage campaign health through
//! [`Battle::observe_hit_pre_clear`] so
//! [`Battle::advance_projectiles`] can clear prior wound rows without losing
//! the readable health event.

use alloc::vec::Vec;

use super::super::{
    Agent, Battle, EconomyAccount, KIND_BASE, KIND_INFANTRY, MOBILITY_FLY, MOBILITY_LAND, Order,
    StatusBind, Unit, chebyshev,
};
use super::warheads::{CombatDamage, clear_orders_at};

/// Erase budget multiplier: `10 * max_hp` (baseline TemporalTrait).
const TEMPORAL_HP_FACTOR: i32 = 10;

// Parasites retain their live row for damage, credit and release. Their
// position is absent until they resurface, unlike a flight beyond the map.
const PARASITE_LIMBO: (i32, i32) = (i32::MIN, i32::MIN);

/// A live host can be contested again if a long flight outlasts this reservation.
const BOARDING_WINDOW: u32 = 20;
const FORCED_RELEASE_TICKS: u32 = 50;
/// A flying craft checks at this interval that it still is above the building
/// that it drains.
const DRAIN_VISIT: u32 = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Release {
    Normal,
    Forced,
    Jump { landing: (i32, i32) },
}

impl Unit {
    /// A launched or attached actor keeps its ID for the effect that owns it,
    /// but has no position for a new shot, repair or pursuit.
    pub fn has_combat_position(&self) -> bool {
        self.hp > 0 && !self.in_parasite_limbo()
    }

    pub fn in_parasite_limbo(&self) -> bool {
        (self.x, self.y) == PARASITE_LIMBO
    }
}

/// Sparse status tables. All lists sorted by primary id where noted.
#[derive(Default)]
pub(super) struct Status {
    berserk: Vec<Berserk>,
    parasites: Vec<Parasite>,
    /// Sorted host ids waiting for this step's refinery visit.
    recall_bites: Vec<u32>,
    splashes: u32,
    water: Vec<super::super::WakeSample>,
    /// Attacker → current temporal victim.
    temporal_links: Vec<TemporalLink>,
    /// Victims currently warped (erase budget + attacker count).
    temporal_victims: Vec<TemporalVictim>,
    ivan: Vec<IvanCharge>,
    // Sparse, sorted by detector id. The clock refreshes the whole list together.
    bomb_detectors: Vec<(u32, u16)>,
    bomb_refresh: u8,
    delay_kills: Vec<DelayKill>,
    /// Detonated buildings leave the active roster on their next visit.
    retiring_fuses: Vec<(u64, u32)>,
    drains: Vec<DrainLink>,
    /// Transfers in attachment order, settled by the match with access to all ledgers.
    refinery_transfers: Vec<(EconomyAccount, EconomyAccount, u32)>,
    magnets: Vec<MagnetLink>,
    lift_bindings: Vec<LiftBinding>,
    poison: Vec<Poison>,
    /// Units that refuse psychedelic / temporal / poison when set.
    immunities: Vec<Immunity>,
    /// Per-unit size / drainable / parasiteable / warpable profile.
    profiles: Vec<UnitProfile>,
    /// Absolute ticks until iron-curtain style invulnerability expires (`None` row = none).
    invuln: Vec<Invuln>,
    combat: CombatDamage,
    /// Scratch for magnet crush victims (reused; cleared each use).
    crush_scratch: Vec<u32>,
    /// Reused temporal tick accumulate: `(victim_id, damage_sum, live_attackers)`.
    temporal_scratch: Vec<(u32, i32, u32)>,
}

#[derive(Clone, Copy)]
struct Berserk {
    id: u32,
    ticks_left: u32,
}

/// What a parasite does to its host.
#[derive(Clone, Copy, Default)]
pub(in crate::battle) struct ParasiteBite {
    pub damage: i32,
    /// Idle ticks between two bites.
    pub period: u16,
    /// The host is held and cannot act.
    pub paralyzes: bool,
    /// A weak host dies at once.
    pub culling: bool,
    /// The hull rocks with each bite.
    pub rocker: bool,
}

#[derive(Clone, Copy)]
struct Parasite {
    /// Launch tick during reservation, then the most recent host visit.
    updated_at: u32,
    visits: u32,
    roll: i8,
    last_roll: i8,
    host: u32,
    parasite: u32,
    bite: ParasiteBite,
    cooldown: u16,
    suppressed_until: u32,
    hull_roll: i16,
    hull_rate: i16,
}

/// One grip cycle advances from loose tentacles to ten rocking poses.
/// The final pose stays on screen across each change of direction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GrapplePose {
    pub attacker: u32,
    pub side: u8,
    pub bank: u8,
    pub stage: u8,
    pub roll_mrad: i16,
}

// One entrance visit followed by ten three-step tentacle poses.
const GRIP_LEAD: u16 = 1 + 10 * 3;

impl Parasite {
    fn grip_phase(self, age: u32) -> (u8, u8, i16) {
        // A release between two draws must never leave a stale arm overlay.
        let elapsed = age.saturating_sub(u32::from(GRIP_LEAD));
        let period = u32::from(self.bite.period) + 1;
        let phase = (elapsed + 1) % period;
        let stage = (phase * 10 / period) as u8;
        let retained = if phase == 0 {
            self.roll
        } else {
            self.last_roll
        };
        if stage == 0 && retained != 0 {
            return (if retained < 0 { 1 } else { 2 }, 9, 0);
        }
        if self.roll == 0 || stage == 0 {
            return (0, (age.saturating_sub(1) / 3).min(9) as u8, 0);
        }
        // pi/4 * sin(stage*pi/10) in milliradians. No platform math in the clock.
        let arc = [0, 243, 462, 635, 747, 785, 747, 635, 462, 243];
        let roll = if self.bite.rocker {
            arc[stage as usize] * i16::from(self.roll)
        } else {
            0
        };
        (if self.roll < 0 { 1 } else { 2 }, stage, roll)
    }
}

#[derive(Clone, Copy)]
struct TemporalLink {
    attacker: u32,
    carrier: Option<u32>,
    victim: u32,
    slot: u8,
}

#[derive(Clone, Copy)]
struct TemporalVictim {
    id: u32,
    erase_ticks: i32,
    attackers: u32,
}

#[derive(Clone, Copy)]
struct IvanCharge {
    target: u32,
    /// Remaining fuse ticks (baseline `Timer.activeTicks`), not an absolute clock.
    until: u32,
    attacker: u32,
    owner: u8,
    /// Per-owner visibility from the most recent detection pulse.
    visible_to: [u64; 4],
}

impl IvanCharge {
    fn visible_to(&self, side: u8) -> bool {
        self.visible_to[usize::from(side / 64)] & (1 << (side % 64)) != 0
    }

    fn reveal_to(&mut self, side: u8) {
        self.visible_to[usize::from(side / 64)] |= 1 << (side % 64);
    }
}

#[derive(Clone, Copy)]
struct DelayKill {
    id: u32,
    until: u32,
    attacker: u32,
    side: u8,
}

#[derive(Clone, Copy)]
struct DrainLink {
    attacker: u32,
    victim: u32,
    range: i32,
    /// Visual clock only. A payment or a repeated attack must not rewind it.
    started: u32,
    stopping: bool,
}

#[derive(Clone, Copy)]
struct MagnetLink {
    attacker: u32,
    victim: u32,
    attached: u32,
    landing: (i32, i32),
    dropping: bool,
    restore_mobility: u8,
    speed: u32,
    samples: [(i16, i16); 2],
}

#[derive(Clone, Copy)]
struct LiftMotion {
    cruise: u32,
    climb: u32,
    speed: u32,
    acceleration: u32,
    crash: u32,
    deviation: u32,
    frequency: u32,
}

impl Default for LiftMotion {
    fn default() -> Self {
        Self {
            cruise: 500,
            climb: 5,
            speed: 14,
            acceleration: 2,
            crash: 5,
            deviation: 40,
            frequency: 150,
        }
    }
}

#[derive(Clone, Copy)]
struct LiftBinding {
    id: u32,
    motion: LiftMotion,
}

#[derive(Clone, Copy)]
struct Poison {
    id: u32,
    remaining: u16,
    per_tick: u16,
    attacker: u32,
}

#[derive(Clone, Copy, Default)]
struct Immunity {
    id: u32,
    psionics: bool,
    poison: bool,
}

#[derive(Clone, Copy)]
struct UnitProfile {
    id: u32,
    size: u8,
    parasiteable: bool,
    suppression_threshold: i32,
    boarding_infantry: bool,
    drainable: bool,
    refinery: bool,
    generator: bool,
    warpable: bool,
    bombable: bool,
    organic: bool,
}

impl Default for UnitProfile {
    fn default() -> Self {
        Self {
            id: 0,
            size: 1,
            parasiteable: true,
            suppression_threshold: 0,
            boarding_infantry: false,
            drainable: false,
            refinery: false,
            generator: false,
            warpable: true,
            bombable: true,
            organic: false,
        }
    }
}

#[derive(Clone, Copy)]
struct Invuln {
    id: u32,
    until: u32,
    tint: Option<Curtain>,
}

#[derive(Clone, Copy)]
struct Curtain {
    force: bool,
    stage: u8,
    deadline: u32,
}

impl Curtain {
    fn visit(&mut self, now: u32, remaining: u32, jitter: impl FnOnce() -> u32) {
        if now < self.deadline {
            return;
        }
        let (stage, length) = match self.stage {
            1 => (2, 4),
            2 => (3, 15 + jitter()),
            3 => (4, 8),
            4 => (5, 16),
            5 if remaining >= 54 => (4, 8),
            5 => (6, 0),
            6 if remaining <= 30 => (7, 6),
            7 => (8, 4),
            8 => (9, 20),
            9 => (10, 0),
            _ => return,
        };
        self.stage = stage;
        self.deadline = now.saturating_add(length);
    }

    fn intensity(&self, now: u32) -> u16 {
        let left = self.deadline.saturating_sub(now);
        (match self.stage {
            1 => (12 - left) * 256 / 6,
            2 | 8 => 512,
            3 => 51 + left * 461 / 20,
            4 => (1024 - left * 77) / 8,
            5 => 51 + left * 77 / 16,
            6 => 51,
            7 => (3072 - left * 461) / 6,
            9 => 256 + left * 256 / 20,
            _ => 256,
        }) as u16
    }
}

impl super::Control {
    pub(in crate::battle) fn in_magnetic_transit(&self, id: u32) -> bool {
        self.status.magnets.iter().any(|m| m.victim == id)
    }
}

impl Status {
    pub(super) fn sync_combat(&mut self, combat: CombatDamage) {
        self.combat = combat;
    }
}

impl Battle {
    /// Advance all status clocks. Empty tables are O(1). Safe to call every tick.
    pub fn tick_status(&mut self) {
        self.tick_berserk();
        self.tick_parasites();
        self.tick_temporal();
        self.tick_ivan();
        self.tick_delay_kills();
        self.tick_drains();
        self.tick_magnets();
        self.tick_poison();
        self.tick_invuln();
    }

    /// Bind immunity / size / parasiteable flags on a living unit.
    pub fn configure_status(&mut self, id: u32, bind: StatusBind) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        upsert_profile(
            &mut self.control.status.profiles,
            UnitProfile {
                id,
                size: bind.size.max(1),
                parasiteable: bind.parasiteable,
                suppression_threshold: bind.suppression_threshold,
                boarding_infantry: false,
                drainable: bind.drainable,
                refinery: false,
                generator: false,
                warpable: bind.warpable,
                bombable: bind.bombable,
                organic: bind.organic,
            },
        );
        upsert_immunity(
            &mut self.control.status.immunities,
            Immunity {
                id,
                psionics: bind.immune_psionics,
                poison: bind.immune_poison,
            },
        );
        true
    }

    /// Absolute-tick invulnerability window (Iron Curtain stand-in).
    pub fn status_set_invulnerable(&mut self, id: u32, until: u32) -> bool {
        if self.index_of(id).is_none() {
            return false;
        }
        match self
            .control
            .status
            .invuln
            .binary_search_by_key(&id, |e| e.id)
        {
            Ok(i) => self.control.status.invuln[i].until = until,
            Err(i) => self.control.status.invuln.insert(
                i,
                Invuln {
                    id,
                    until,
                    tint: None,
                },
            ),
        }
        true
    }

    /// The protection timer owns both immunity and its visual envelope.
    pub fn apply_curtain(&mut self, id: u32, duration: u32, force: bool) {
        let Some(i) = self.index_of(id) else { return };
        if duration == 0 || self.units[i].hp <= 0 {
            return;
        }
        if self.units[i].kind == KIND_BASE {
            self.clear_charge(id);
        } else if let Some(link) = self.infested_index(id) {
            self.force_uninfest(link);
        }
        let next = Invuln {
            id,
            until: self.tick.saturating_add(duration),
            tint: Some(Curtain {
                force,
                stage: 1,
                deadline: self.tick.saturating_add(6),
            }),
        };
        let entries = &mut self.control.status.invuln;
        match entries.binary_search_by_key(&id, |entry| entry.id) {
            Ok(i) => entries[i] = next,
            Err(i) => entries.insert(i, next),
        }
    }

    pub fn curtain_tint(&self, id: u32) -> Option<(bool, u16)> {
        let entries = &self.control.status.invuln;
        let e = entries.get(entries.binary_search_by_key(&id, |e| e.id).ok()?)?;
        let tint = e.tint?;
        (self.tick < e.until).then(|| (tint.force, tint.intensity(self.tick)))
    }

    pub fn is_berserk(&self, id: u32) -> bool {
        let entries = &self.control.status.berserk;
        entries
            .binary_search_by_key(&id, |e| e.id)
            .is_ok_and(|i| entries[i].ticks_left > 0)
    }

    /// A dislodged swimmer remains paralyzed. A land boarder can
    /// already track a new host while movement and firing recover.
    #[inline]
    pub(in crate::battle) fn grip_blocks_tracking(&self, i: usize) -> bool {
        let a = &self.agents[i];
        a.gripped
            || self.units[i].in_parasite_limbo()
            || (a.naval.naval && self.tick < a.disabled_until)
    }

    #[inline]
    pub(in crate::battle) fn grip_blocks_action(&self, i: usize) -> bool {
        let a = &self.agents[i];
        a.gripped || self.tick < a.disabled_until || self.units[i].in_parasite_limbo()
    }

    pub fn reentry_age_at(&self, i: usize) -> Option<u32> {
        self.tick.checked_sub(self.agents.get(i)?.reentered?.get())
    }

    /// Combined hull suspension, excluding a full grapple pose.
    pub fn hull_roll_mrad_at(&self, ui: usize) -> i16 {
        let mut roll = self.overload_roll_mrad_at(ui);
        let links = &self.control.status.parasites;
        if !links.is_empty()
            && let Some(host) = self.units.get(ui)
            && let Ok(index) = links.binary_search_by_key(&host.id, |link| link.host)
        {
            roll += links[index].hull_roll;
        }
        roll
    }

    pub fn grapple_pose(&self, host: u32) -> Option<GrapplePose> {
        let links = &self.control.status.parasites;
        if links.is_empty() {
            return None;
        }
        let link = &links[links.binary_search_by_key(&host, |e| e.host).ok()?];
        if !link.bite.paralyzes || link.parasite == 0 {
            return None;
        }
        let attacker = &self.units[self.index_of(link.parasite)?];
        let (bank, stage, roll_mrad) = link.grip_phase(link.visits);
        Some(GrapplePose {
            attacker: attacker.id,
            side: attacker.side,
            bank,
            stage,
            roll_mrad,
        })
    }

    /// Grapple animations are attached to the hull, never to the hidden attacker.
    pub fn grapple_age(&self, host: u32) -> Option<u32> {
        let links = &self.control.status.parasites;
        let link = links.get(links.binary_search_by_key(&host, |e| e.host).ok()?)?;
        (link.bite.paralyzes && link.parasite != 0).then_some(link.visits)
    }

    pub fn is_infested(&self, id: u32) -> bool {
        self.parasite_attached(id)
    }

    pub(in crate::battle) fn valid_parasite_host(&self, ti: usize) -> bool {
        let target = self.units[ti];
        target.has_combat_position()
            && target.kind != KIND_BASE
            && !self.status_invulnerable(target.id)
            && profile_of(&self.control.status.profiles, target.id).is_none_or(|p| p.parasiteable)
    }

    pub(in crate::battle) fn parasite_target_ok(&self, ti: usize) -> bool {
        self.valid_parasite_host(ti)
            && self.bunker_vehicle_link(ti).is_none()
            && self
                .control
                .status
                .parasites
                .binary_search_by_key(&self.units[ti].id, |e| e.host)
                .is_err()
    }

    pub(in crate::battle) fn start_boarding(&mut self, ai: usize, host: u32, infantry: bool) {
        let id = self.units[ai].id;
        self.status_parasite_boarding(host, true);
        self.set_boarding_infantry(id, infantry);
        self.interrupt_move(id);
        self.agents[ai].scan.ordered();
        self.agents[ai].firing_goal = None;
        self.agents[ai].reentered = None;
        self.occ_clear_unit_cells(ai);
        (self.units[ai].x, self.units[ai].y) = PARASITE_LIMBO;
        self.expire_tracked_target(id);
        self.invalidate_targeting_index();
    }

    pub(in crate::battle) fn set_boarding_infantry(&mut self, id: u32, active: bool) {
        let profiles = &mut self.control.status.profiles;
        if let Ok(i) = profiles.binary_search_by_key(&id, |row| row.id) {
            profiles[i].boarding_infantry = active;
        }
    }

    /// Temporary absence for an infantry attack is distinct from cargo or a grip.
    pub fn boarding_infantry_type(&self, id: u32, owner: u8) -> Option<u16> {
        let i = self.index_of(id)?;
        let u = self.units[i];
        if u.side != owner
            || u.hp <= 0
            || !u.in_parasite_limbo()
            || !profile_of(&self.control.status.profiles, id)?.boarding_infantry
        {
            return None;
        }
        self.agents[i].catalog_index
    }

    pub(in crate::battle) fn finish_boarding(&mut self, host: u32, launched: u32) {
        let links = &mut self.control.status.parasites;
        if let Ok(i) = links.binary_search_by_key(&host, |e| e.host)
            && links[i].parasite == 0
            && links[i].updated_at == launched
        {
            links.remove(i);
        }
    }

    pub fn is_warped(&self, id: u32) -> bool {
        self.control
            .status
            .temporal_victims
            .binary_search_by_key(&id, |e| e.id)
            .is_ok()
    }

    pub fn has_ivan_charge(&self, id: u32) -> bool {
        self.ivan_ticks_left(id).is_some()
    }

    /// Visible targets in stable id order. Does not expose hidden enemy charges.
    pub fn detected_ivan_targets(&self) -> impl Iterator<Item = u32> + '_ {
        self.control
            .status
            .ivan
            .iter()
            .filter(|e| e.visible_to(self.human_side))
            .map(|e| e.target)
    }

    /// The overlay and the local disarm cursor share the last detection pass.
    pub fn visible_ivan_ticks(&self, id: u32) -> Option<u32> {
        self.ivan_ticks_for(id, self.human_side)
    }

    pub(in crate::battle) fn ivan_ticks_for(&self, id: u32, viewer: u8) -> Option<u32> {
        let charges = &self.control.status.ivan;
        let i = charges.binary_search_by_key(&id, |e| e.target).ok()?;
        charges[i].visible_to(viewer).then_some(charges[i].until)
    }

    pub fn configure_bomb_sight(&mut self, id: u32, cells: u16) {
        let detectors = &mut self.control.status.bomb_detectors;
        match detectors.binary_search_by_key(&id, |e| e.0) {
            Ok(i) if cells == 0 => {
                detectors.remove(i);
            }
            Ok(i) => detectors[i].1 = cells,
            Err(i) if cells > 0 => detectors.insert(i, (id, cells)),
            Err(_) => {}
        }
    }

    /// Remaining fuse ticks on `id`, if a charge is planted.
    pub fn ivan_ticks_left(&self, id: u32) -> Option<u32> {
        self.control
            .status
            .ivan
            .binary_search_by_key(&id, |e| e.target)
            .ok()
            .map(|i| self.control.status.ivan[i].until)
    }

    pub fn configure_drain_target(&mut self, id: u32, refinery: bool, generator: bool) {
        let profiles = &mut self.control.status.profiles;
        if let Ok(i) = profiles.binary_search_by_key(&id, |row| row.id) {
            profiles[i].refinery = refinery;
            profiles[i].generator = generator;
        }
    }

    /// A vehicle on its way down no longer hangs on its emitter.
    pub(in crate::battle) fn magnet_released(&self, attacker: u32, victim: u32) -> bool {
        self.control
            .status
            .magnets
            .iter()
            .any(|row| row.dropping && (row.attacker, row.victim) == (attacker, victim))
    }

    /// A craft that flies drains a building from the air above it. Returns
    /// the building's middle, where the craft stops before the shot.
    pub(in crate::battle) fn drain_station(
        &self,
        ai: usize,
        ti: usize,
        slot: u8,
    ) -> Option<[i32; 3]> {
        let craft = &self.agents[ai];
        ((craft.mobility == MOBILITY_FLY || craft.motion.jet != 0)
            && self.units[ti].kind == KIND_BASE
            && self.is_drain_weapon(self.units[ai].id, slot)
            && self.drainable_target(ti))
        .then(|| self.object_center_256(ti))
    }

    pub fn drain_links(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.timed_drain_links().map(|(from, to, _)| (from, to))
    }

    /// Active endpoints and elapsed simulation steps since attachment.
    pub fn timed_drain_links(&self) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
        self.control
            .status
            .drains
            .iter()
            .filter(|d| !d.stopping)
            .map(|d| (d.attacker, d.victim, self.tick.saturating_sub(d.started)))
    }

    pub fn grid_drained(&self, side: u8) -> bool {
        self.control.status.drains.iter().any(|d| {
            !d.stopping
                && profile_of(&self.control.status.profiles, d.victim).is_some_and(|p| p.generator)
                && self
                    .index_of(d.victim)
                    .is_some_and(|i| self.units[i].hp > 0 && self.units[i].side == side)
        })
    }

    pub(in crate::battle) fn drainable_target(&self, ti: usize) -> bool {
        let u = self.units[ti];
        u.kind == KIND_BASE
            && profile_of(&self.control.status.profiles, u.id).is_some_and(|p| p.drainable)
    }

    pub(in crate::battle) fn drain_target(&self, attacker: u32) -> Option<u32> {
        self.control
            .status
            .drains
            .iter()
            .find(|e| !e.stopping && e.attacker == attacker)
            .map(|e| e.victim)
    }

    pub fn is_draining(&self, attacker: u32) -> bool {
        self.drain_target(attacker).is_some()
    }

    pub fn is_drain_victim(&self, id: u32) -> bool {
        self.control
            .status
            .drains
            .iter()
            .any(|e| !e.stopping && e.victim == id)
    }

    pub fn configure_magnetic_motion(&mut self, id: u32, controls: [u32; 7]) {
        let [
            cruise,
            climb,
            speed,
            acceleration,
            crash,
            deviation,
            frequency,
        ] = controls;
        let motion = LiftMotion {
            cruise,
            climb: climb.max(1),
            speed: speed.max(1),
            acceleration: acceleration.max(1),
            crash,
            deviation,
            frequency,
        };
        let rows = &mut self.control.status.lift_bindings;
        match rows.binary_search_by_key(&id, |r| r.id) {
            Ok(i) => rows[i].motion = motion,
            Err(i) => rows.insert(i, LiftBinding { id, motion }),
        }
    }

    pub(in crate::battle) fn carried_by_magnet(&self, id: u32) -> bool {
        self.control.in_magnetic_transit(id)
    }

    pub(in crate::battle) fn magnet_samples(&self, id: u32) -> Option<[(i16, i16); 2]> {
        self.control
            .status
            .magnets
            .iter()
            .find(|m| m.victim == id)
            .map(|m| m.samples)
    }

    pub(in crate::battle) fn holding_magnet(&self, id: u32, victim: u32) -> bool {
        self.control
            .status
            .magnets
            .iter()
            .any(|m| m.attacker == id && m.victim == victim && !m.dropping)
    }

    pub fn is_magnet_lifted(&self, id: u32) -> bool {
        self.control
            .status
            .magnets
            .iter()
            .any(|e| e.victim == id || e.attacker == id)
    }

    pub fn status_invulnerable(&self, id: u32) -> bool {
        if self.is_warped(id) {
            return true;
        }
        match self
            .control
            .status
            .invuln
            .binary_search_by_key(&id, |e| e.id)
        {
            Ok(i) => self.tick < self.control.status.invuln[i].until,
            Err(_) => false,
        }
    }

    fn status_immunity(&self, id: u32) -> Option<&Immunity> {
        let rows = &self.control.status.immunities;
        rows.binary_search_by_key(&id, |e| e.id)
            .ok()
            .map(|i| &rows[i])
    }

    pub(in crate::battle) fn status_immune_psionics(&self, id: u32) -> bool {
        self.status_immunity(id).is_some_and(|e| e.psionics)
    }

    pub(in crate::battle) fn status_immune_poison(&self, id: u32) -> bool {
        self.status_immunity(id).is_some_and(|e| e.poison)
    }

    pub(in crate::battle) fn psychedelic_hit(
        &mut self,
        side: u8,
        source: Option<usize>,
        ti: usize,
        duration: i32,
    ) {
        let unit = self.units[ti];
        if duration <= 0 || unit.kind == KIND_BASE {
            return;
        }
        // A receiver checks its own declaration. Distinct map houses can
        // share a side, and passive owners need not be allied to the firer.
        let allied = match source {
            Some(i) if self.campaign && self.units[i].side == side => self.declared_ally(ti, i),
            _ => self.allied(unit.side, side),
        };
        if !allied {
            self.apply_psychedelic(ti, duration, source.is_some());
        }
    }

    /// An ownerless detonation bypasses the alliance check, never immunity.
    pub(in crate::battle) fn apply_psychedelic(
        &mut self,
        ti: usize,
        duration: i32,
        has_source: bool,
    ) {
        let unit = self.units[ti];
        if duration > 0 && unit.kind != KIND_BASE && !self.status_immune_psionics(unit.id) {
            self.status_berserk_start(ti, duration as u32);
            self.fear_on_hit(ti, has_source);
        }
    }

    /// Start / refresh berserk. Duration is warhead damage points (baseline).
    pub(in crate::battle) fn status_berserk_start(&mut self, ti: usize, duration: u32) -> bool {
        if ti >= self.units.len() || duration == 0 {
            return false;
        }
        let id = self.units[ti].id;
        match self
            .control
            .status
            .berserk
            .binary_search_by_key(&id, |e| e.id)
        {
            Ok(i) => {
                // A second dose resets only the timer, preserving the current hunt.
                self.control.status.berserk[i].ticks_left = duration;
                return true;
            }
            Err(i) => self.control.status.berserk.insert(
                i,
                Berserk {
                    id,
                    ticks_left: duration,
                },
            ),
        }
        // Start searching on the next visit. A pending guard contact
        // belongs to the old allegiance and cannot survive the switch.
        clear_orders_at(self, ti);
        self.agents[ti].scan.retarget(self.tick.saturating_add(1));
        self.agents[ti].firing_goal = None;
        self.agents[ti].hunting = self.has_weapon(ti) && !self.agents[ti].worker;
        true
    }

    /// Mark projectile boarding in flight (parasite warhead pre-limbo).
    pub fn status_parasite_boarding(&mut self, host: u32, boarding: bool) -> bool {
        match self
            .control
            .status
            .parasites
            .binary_search_by_key(&host, |e| e.host)
        {
            Ok(i) if !boarding && self.control.status.parasites[i].parasite == 0 => {
                self.control.status.parasites.remove(i);
                true
            }
            Ok(_) => false,
            Err(i) if boarding => {
                self.control.status.parasites.insert(
                    i,
                    Parasite {
                        updated_at: self.tick,
                        visits: 0,
                        roll: 0,
                        last_roll: 0,
                        host,
                        parasite: 0,
                        bite: ParasiteBite::default(),
                        cooldown: 0,
                        suppressed_until: 0,
                        hull_roll: 0,
                        hull_rate: 0,
                    },
                );
                true
            }
            Err(_) => false,
        }
    }

    pub(super) fn status_infest(&mut self, ai: usize, ti: usize, bite: ParasiteBite) -> bool {
        self.attach_parasite(ai, ti, bite, false)
    }

    pub(super) fn attach_parasite(
        &mut self,
        ai: usize,
        ti: usize,
        bite: ParasiteBite,
        launched: bool,
    ) -> bool {
        if ai == ti
            || ai >= self.units.len()
            || ti >= self.units.len()
            || self.units[ai].hp <= 0
            || self.units[ai].in_parasite_limbo() != launched
            || !self.parasite_target_ok(ti)
        {
            return false;
        }
        let host = self.units[ti].id;
        let parasite = self.units[ai].id;
        // A launched attacker has already vacated its cell. Keep it hidden
        // across impact so no other actor can acquire it during the handoff.
        if !launched {
            self.interrupt_move(parasite);
            self.occ_clear_unit_cells(ai);
            (self.units[ai].x, self.units[ai].y) = PARASITE_LIMBO;
            self.expire_tracked_target(parasite);
            self.invalidate_targeting_index();
        }
        clear_orders_at(self, ai);
        self.agents[ai].reentered = None;
        let link = Parasite {
            updated_at: self.tick,
            visits: 0,
            roll: 0,
            last_roll: 0,
            host,
            parasite,
            bite,
            suppressed_until: 0,
            hull_roll: 0,
            hull_rate: 0,
            cooldown: if bite.paralyzes {
                bite.period.saturating_add(GRIP_LEAD)
            } else {
                0
            },
        };
        let entries = &mut self.control.status.parasites;
        let index = entries.partition_point(|e| e.host < host);
        entries.insert(index, link);
        if bite.paralyzes {
            self.interrupt_move(host);
            clear_orders_at(self, ti);
            self.agents[ti].gripped = true;
        }
        if launched {
            // The projectile disappeared on the previous step. This is the
            // first host visit, after the normal status pass has already run.
            self.visit_parasite(index, ai, ti, true);
        }
        true
    }

    pub(in crate::battle) fn temporal_target(&self, attacker: u32) -> Option<u32> {
        let links = &self.control.status.temporal_links;
        let i = links.binary_search_by_key(&attacker, |l| l.attacker).ok()?;
        Some(links[i].victim)
    }

    /// A mounted emitter retains its own aim and weapon. Only its live
    /// position comes from the carrier, even during movement or reload.
    fn temporal_source(&self, link: TemporalLink, vi: usize) -> Option<&Agent> {
        let ui = self.index_of(link.carrier.unwrap_or(link.attacker))?;
        if self.units[ui].hp <= 0 || self.chrono_frozen(ui) {
            return None;
        }
        let Some(carrier) = link.carrier else {
            return Some(&self.agents[ui]);
        };
        let (i, host, _) = self.transport.open_rider(link.attacker)?;
        if host != carrier || self.agents[ui].motion.bridge_fall != 0 {
            return None;
        }
        let distance = super::super::motion::loco::warp_distance(
            self.object_center_256(ui),
            self.object_center_256(vi),
        );
        (distance <= self.transport.open_warp_distance_256)
            .then(|| self.transport.rider_combat(i).1)
    }

    pub(in crate::battle) fn status_temporal_acquire(
        &mut self,
        attacker: u32,
        carrier: Option<u32>,
        ti: usize,
        slot: u8,
    ) -> bool {
        let Some(target) = self.units.get(ti) else {
            return false;
        };
        let victim = target.id;
        let link = TemporalLink {
            attacker,
            carrier,
            victim,
            slot,
        };
        if target.hp <= 0
            || self.temporal_source(link, ti).is_none()
            || profile_of(&self.control.status.profiles, victim).is_some_and(|p| !p.warpable)
        {
            return false;
        }
        let first = !self.is_warped(victim);
        if first && self.status_invulnerable(victim) {
            return false;
        }
        let links = &mut self.control.status.temporal_links;
        let i = match links.binary_search_by_key(&attacker, |l| l.attacker) {
            Ok(i) if links[i].victim == victim => {
                // A reload refreshes the weapon but never resets the victim's progress.
                links[i] = link;
                return true;
            }
            Ok(i) => {
                self.temporal_release_attacker(attacker);
                i
            }
            Err(i) => i,
        };
        self.control.status.temporal_links.insert(i, link);
        let max_hp = self.unit_max_hp(ti).max(1);
        match self
            .control
            .status
            .temporal_victims
            .binary_search_by_key(&victim, |v| v.id)
        {
            Ok(i) => {
                self.control.status.temporal_victims[i].attackers += 1;
            }
            Err(i) => {
                self.control.status.temporal_victims.insert(
                    i,
                    TemporalVictim {
                        id: victim,
                        erase_ticks: max_hp.saturating_mul(TEMPORAL_HP_FACTOR),
                        attackers: 1,
                    },
                );
            }
        }
        if first {
            self.temporal_release_attacker(victim);
            // Free the victim's outgoing links before immobilizing it.
            if self.is_controlling(victim) {
                self.release_owner_links(victim);
            }
            clear_orders_at(self, ti);
        }
        true
    }

    pub(in crate::battle) fn status_magnetic_acquire(
        &mut self,
        ai: usize,
        ti: usize,
        strength: i32,
    ) -> bool {
        if ai >= self.units.len() || ti >= self.units.len() || strength <= 0 {
            return false;
        }
        let attacker = self.units[ai].id;
        let victim = self.units[ti].id;
        if self.units[ti].kind == KIND_BASE || self.units[ti].kind == KIND_INFANTRY {
            return false;
        }
        // A beam that was aimed before the vehicle parked cannot pull it out
        // of its bunker.
        if self.agents[ti].mobility == MOBILITY_FLY || self.bunker_vehicle_link(ti).is_some() {
            return false;
        }
        if let Some(p) = profile_of(&self.control.status.profiles, victim)
            && p.organic
        {
            return false;
        }
        if self.status_invulnerable(victim) || self.is_magnet_lifted(victim) {
            return false;
        }
        // Already lifted as a source holding someone else blocks re-acquire.
        if self.is_magnet_lifted(attacker) {
            return false;
        }
        let size = profile_of(&self.control.status.profiles, victim)
            .map(|p| i32::from(p.size))
            .unwrap_or(1);
        if strength <= size {
            return false;
        }
        // A sustained pull takes the vehicle across the emitter, then
        // deposits it in the neighboring cell on the far side.
        let source = self.units[ai];
        let target = self.units[ti];
        let dx = source.x - target.x;
        let dy = source.y - target.y;
        let major = dx.abs().max(dy.abs()).max(1);
        let axis = |d: i32| if d.abs() * 2 >= major { d.signum() } else { 0 };
        let landing = (source.x + axis(dx), source.y + axis(dy));
        // A moving hull may still be in the cell behind its reservation.
        // Capture its actual position before releasing the drive track.
        let ([x, y, _], _) = self.surface_position_at(ti);
        let (cx, cy) = ((x + 128).div_euclid(256), (y + 128).div_euclid(256));
        if self.cell_index(cx, cy).is_none() {
            return false;
        }
        let offset = ((x - cx * 256) as i16, (y - cy * 256) as i16);
        let restore_mobility = self.agents[ti].mobility;
        self.control.status.magnets.push(MagnetLink {
            attacker,
            victim,
            restore_mobility,
            attached: self.tick,
            landing,
            dropping: false,
            speed: 0,
            samples: [offset; 2],
        });
        if !self.set_mobility(victim, MOBILITY_FLY) {
            self.control.status.magnets.pop();
            return false;
        }
        self.release_factory_product(ti);
        self.interrupt_move(victim);
        self.move_airframe_column(ti, cx, cy);
        true
    }

    pub(super) fn status_electric_charge(&mut self, ai: usize, ti: usize) -> bool {
        if ai >= self.units.len() || ti >= self.units.len() {
            return false;
        }
        if self.units[ti].kind != KIND_BASE {
            return false;
        }
        self.overpower_charge(self.units[ti].id, self.units[ai].id)
    }

    /// MakesDisguise: firer copies target appearance (same class; baseline Projectile).
    pub(super) fn status_mark_disguise(&mut self, ai: usize, ti: usize) -> bool {
        if ai >= self.units.len() || ti >= self.units.len() {
            return false;
        }
        let firer = self.units[ai];
        let target = self.units[ti];
        if firer.hp <= 0 || target.hp <= 0 {
            return false;
        }
        // Source infantry/vehicle only; target must match class.
        if firer.kind == KIND_BASE || firer.kind != target.kind {
            return false;
        }
        self.abilities.ensure_len(self.units.len());
        if ai >= self.abilities.rows.len() || !self.abilities.rows[ai].disguise.can_disguise {
            return false;
        }
        let (key, side, house) = if let Some(form) = self.infantry_disguise_at(ti) {
            let Ok(key) = u16::try_from(form.as_type) else {
                return false;
            };
            (key, form.as_side, form.as_house)
        } else {
            (
                self.abilities.rows[ti].type_key,
                Some(target.side),
                self.controlling_house(ti),
            )
        };
        if !self.abilities_disguise_as(
            firer.id,
            super::super::abilities::DisguiseKind::Infantry,
            key,
        ) {
            return false;
        }
        let form = &mut self.abilities.rows[ai].disguise;
        form.as_side = side;
        form.as_house = house;
        true
    }

    pub(in crate::battle) fn charge_target_open(&self, target: u32) -> bool {
        !self.status_invulnerable(target)
            && !self.has_ivan_charge(target)
            && profile_of(&self.control.status.profiles, target).is_none_or(|p| p.bombable)
    }

    pub(super) fn status_plant_ivan(&mut self, ai: usize, ti: usize, delay: u32) -> bool {
        if ai >= self.units.len() || ti >= self.units.len() || delay == 0 {
            return false;
        }
        let target = self.units[ti].id;
        if !self.charge_target_open(target) {
            return false;
        }
        // Countdown remaining ticks (baseline Timer.setActiveFor), not absolute clock.
        // `tick_status` alone must advance the fuse without requiring Battle::tick.
        let attacker = self.units[ai].id;
        let owner = self.units[ai].side;
        match self
            .control
            .status
            .ivan
            .binary_search_by_key(&target, |e| e.target)
        {
            Ok(_) => false,
            Err(i) => {
                self.control.status.ivan.insert(
                    i,
                    IvanCharge {
                        target,
                        until: delay,
                        attacker,
                        owner,
                        visible_to: [0; 4],
                    },
                );
                // An attachment schedules the second subsequent update for
                // all charges, including those already on the field.
                self.control.status.bomb_refresh = 1;
                true
            }
        }
    }

    pub(super) fn status_clear_ivan(&mut self, id: u32) -> bool {
        match self
            .control
            .status
            .ivan
            .binary_search_by_key(&id, |e| e.target)
        {
            Ok(i) => {
                self.control.status.ivan.remove(i);
                true
            }
            Err(_) => false,
        }
    }

    /// Each building has one fuse. A later hit can bring its deadline
    /// forward but cannot postpone an explosion that has already been armed.
    pub(in crate::battle) fn status_delay_kill(
        &mut self,
        id: u32,
        frames: u32,
        attacker: u32,
        side: u8,
    ) {
        let pending = &mut self.control.status.delay_kills;
        let hit = DelayKill {
            id,
            until: self.tick.saturating_add(frames),
            attacker,
            side,
        };
        match pending.binary_search_by_key(&id, |e| e.id) {
            Ok(i) if hit.until < pending[i].until => pending[i] = hit,
            Ok(_) => {}
            Err(i) => pending.insert(i, hit),
        }
    }

    pub(in crate::battle) fn stamp_delay_kills(&self, stamp: &mut super::super::SyncStamp) {
        let retiring = &self.control.status.retiring_fuses;
        if !retiring.is_empty() {
            stamp.word(retiring.len() as u32);
            for &(visit, id) in retiring {
                stamp.wide(visit);
                stamp.word(id);
            }
        }
        let pending = &self.control.status.delay_kills;
        if !pending.is_empty() {
            stamp.word(pending.len() as u32);
            for hit in pending {
                stamp.word(hit.id);
                stamp.word(hit.until);
                stamp.word(hit.attacker);
                stamp.word(hit.side.into());
            }
        }
    }

    pub(super) fn status_poison(&mut self, ti: usize, total: u16, attacker: u32) -> bool {
        if ti >= self.units.len() || total == 0 {
            return false;
        }
        let id = self.units[ti].id;
        // Stack: refresh remaining; per-tick = max(1, total/15).
        let per = (total / 15).max(1);
        match self
            .control
            .status
            .poison
            .binary_search_by_key(&id, |e| e.id)
        {
            Ok(i) => {
                self.control.status.poison[i].remaining = self.control.status.poison[i]
                    .remaining
                    .saturating_add(total);
                self.control.status.poison[i].per_tick =
                    self.control.status.poison[i].per_tick.max(per);
                self.control.status.poison[i].attacker = attacker;
            }
            Err(i) => self.control.status.poison.insert(
                i,
                Poison {
                    id,
                    remaining: total,
                    per_tick: per,
                    attacker,
                },
            ),
        }
        true
    }

    /// Attach a drain-power link (DrainWeapon fire). `range` is Chebyshev cells.
    pub fn drain_attach(&mut self, attacker: u32, victim: u32, range: i32) -> bool {
        let Some(ai) = self.index_of(attacker) else {
            return false;
        };
        let Some(ti) = self.index_of(victim) else {
            return false;
        };
        if self.units[ai].hp <= 0 || self.units[ti].hp <= 0 {
            return false;
        }
        if self.units[ti].kind != KIND_BASE {
            return false;
        }
        if !self.hostile_contact(ai, ti) {
            return false;
        }
        if let Some(p) = profile_of(&self.control.status.profiles, victim)
            && !p.drainable
        {
            return false;
        }
        if self
            .control
            .status
            .drains
            .iter()
            .any(|d| !d.stopping && d.attacker == attacker && d.victim == victim)
        {
            return true;
        }
        // A building has room for one ray. A second craft gets nothing.
        if (self.control.status.drains.iter()).any(|d| !d.stopping && d.victim == victim) {
            return false;
        }
        // FreeAll: release outgoing MC held by the drain victim.
        if self.is_controlling(victim) {
            self.release_owner_links(victim);
        }
        self.control
            .status
            .drains
            .retain(|d| d.attacker != attacker);
        self.control.status.drains.push(DrainLink {
            attacker,
            victim,
            range: range.max(0),
            started: self.tick,
            stopping: false,
        });
        true
    }

    /// A team can send the free members on to another objective without
    /// recalling the one sustaining the ray. Conventional weapons are not
    /// blocked by another unit's drain.
    pub(in crate::battle) fn drain_station_busy(&self, ai: usize, ti: usize) -> bool {
        !self.control.status.drains.is_empty()
            && self.units[ti].kind == KIND_BASE
            && self.is_drain_victim(self.units[ti].id)
            && self
                .select_engage_weapon(ai, ti)
                .is_some_and(|(slot, _)| self.is_drain_weapon(self.units[ai].id, slot))
    }

    /// A cancelled or contested drain releases the roof to the ray's owner.
    /// Give the craft a regular flight to an unoccupied column. Check both
    /// the footprint and the ground layer, including non-solid roof cells.
    pub(in crate::battle) fn leave_drain_station(&mut self, ai: usize, ti: usize) -> bool {
        if self.agents[ai].mobility != MOBILITY_FLY && self.agents[ai].motion.jet == 0 {
            return false;
        }
        self.ensure_occupancy();
        let [x, y, _] = self.object_center_256(ti);
        let destination = self.nearby_projected_cell(
            ((x + 128).div_euclid(256), (y + 128).div_euclid(256)),
            None,
            1,
            self.tick.saturating_sub(1),
            |_, x, y| {
                !self.cell_on_shelter(ti, x, y)
                    && self.player_dest_playable(x, y)
                    && self.spawn_cell_open_ready(x, y, MOBILITY_FLY)
                    && self.hover_ground_open(ai, x, y)
            },
        );
        self.agents[ai].order = Order::Idle;
        self.agents[ai].explicit_fire = None;
        self.agents[ai].retaliate = false;
        self.agents[ai].firing_goal = None;
        self.clear_maneuver(ai);
        let Some((x, y)) = destination else {
            return false;
        };
        self.assign_move_mission(ai, x, y);
        true
    }

    /// The player can release one endpoint with a second click or cancel
    /// the current link regardless of target with Stop.
    pub(in crate::battle) fn cancel_drain(&mut self, ai: usize, target: Option<u32>) -> bool {
        let attacker = self.units[ai].id;
        let Some(victim) = self
            .drain_target(attacker)
            .filter(|&victim| target.is_none_or(|id| id == victim))
        else {
            return false;
        };
        // The ray stays attached during departure. The normal footprint
        // visit ends it once the craft has actually cleared the building.
        if self.index_of(victim).is_none_or(|ti| {
            !self.on_shelter_footprint(ai, ti) || !self.leave_drain_station(ai, ti)
        }) {
            self.drain_stop(attacker);
        }
        true
    }

    /// Player Stop cancels an active drain from `attacker`.
    pub fn drain_stop(&mut self, attacker: u32) -> bool {
        let mut found = false;
        for d in &mut self.control.status.drains {
            if d.attacker == attacker {
                d.stopping = true;
                found = true;
            }
        }
        found
    }

    /// Drop every status row that references `id` (cull / reinforce reuse).
    /// Planted charges on `id` detonate before drop. Charges planted *by* `id`
    /// stay armed (planter death does not disarm); attacker id is cleared to 0.
    pub fn status_forget(&mut self, id: u32) {
        self.configure_bomb_sight(id, 0);
        self.control.status.berserk.retain(|e| e.id != id);
        if let Some(i) = self
            .control
            .status
            .parasites
            .iter()
            .position(|e| e.host == id || e.parasite == id)
        {
            self.uninfest_at(i, Release::Normal);
        }
        self.temporal_forget(id);
        // Death / cull of a charged unit: explode before the row is dropped.
        if let Ok(i) = self
            .control
            .status
            .ivan
            .binary_search_by_key(&id, |e| e.target)
        {
            if let Some(ti) = self.index_of(id) {
                self.detonate_attached_charge(i, ti);
            } else {
                self.control.status.ivan.remove(i);
            }
        }
        // Planter death: keep the fuse, drop only the living attacker handle.
        for e in &mut self.control.status.ivan {
            if e.attacker == id {
                e.attacker = 0;
            }
        }
        self.control.status.delay_kills.retain(|e| e.id != id);
        self.control
            .status
            .drains
            .retain(|e| e.attacker != id && e.victim != id);
        self.control.status.magnets.retain(|e| e.victim != id);
        for row in &mut self.control.status.magnets {
            if row.attacker == id {
                row.attacker = 0;
            }
        }
        let slots = &mut self.control.status.lift_bindings;
        if let Ok(i) = slots.binary_search_by_key(&id, |row| row.id) {
            slots.remove(i);
        }
        self.control.status.poison.retain(|e| e.id != id);
        if let Ok(i) = self
            .control
            .status
            .immunities
            .binary_search_by_key(&id, |e| e.id)
        {
            self.control.status.immunities.remove(i);
        }
        if let Ok(i) = self
            .control
            .status
            .profiles
            .binary_search_by_key(&id, |e| e.id)
        {
            self.control.status.profiles.remove(i);
        }
        if let Ok(i) = self
            .control
            .status
            .invuln
            .binary_search_by_key(&id, |e| e.id)
        {
            self.control.status.invuln.remove(i);
        }
        self.warheads_forget(id);
    }

    /// Whether demolition / fuse should skip destroy (invulnerable / warped).
    pub(in super::super) fn status_blocks_demolition(&self, id: u32) -> bool {
        self.status_invulnerable(id)
    }

    // --- per-tick ---

    fn tick_berserk(&mut self) {
        if self.control.status.berserk.is_empty() {
            return;
        }
        let mut w = 0usize;
        for i in 0..self.control.status.berserk.len() {
            let mut row = self.control.status.berserk[i];
            if row.ticks_left == 0 {
                continue;
            }
            row.ticks_left -= 1;
            if row.ticks_left == 0 {
                if let Some(ui) = self.index_of(row.id) {
                    clear_orders_at(self, ui);
                    self.agents[ui].firing_goal = None;
                    self.agents[ui].scan.retarget(self.tick);
                    // Human units return to Guard. Resolve the current controller
                    // at expiry, as ownership can change while a dose is active.
                    self.agents[ui].hunting = self.computer_controlled(ui)
                        && !self.agents[ui].worker
                        && (self.agents[ui].special.engineer || self.has_weapon(ui));
                }
                continue;
            }
            self.control.status.berserk[w] = row;
            w += 1;
        }
        self.control.status.berserk.truncate(w);
    }

    /// A charge can kill an earlier row, another host or its own planter.
    /// Consume it before applying splash, then check again in target id order.
    /// Leave living timers alone. Only the regular status pass advances them.
    pub(in crate::battle) fn resolve_lost_attachments(&mut self) {
        loop {
            self.release_lost_hosts();
            let dead = self
                .control
                .status
                .ivan
                .iter()
                .enumerate()
                .find_map(|(i, row)| {
                    let ti = self.index_of(row.target)?;
                    (self.units[ti].hp <= 0).then_some((i, ti))
                });
            let Some((i, ti)) = dead else { return };
            self.detonate_attached_charge(i, ti);
        }
    }

    fn release_lost_hosts(&mut self) {
        let mut i = 0;
        while let Some(link) = self.control.status.parasites.get(i) {
            let dead = |id| self.index_of(id).is_none_or(|j| self.units[j].hp <= 0);
            if dead(link.host) || (link.parasite != 0 && dead(link.parasite)) {
                self.uninfest_at(i, Release::Normal);
            } else {
                i += 1;
            }
        }
    }

    pub fn set_water_impact_count(&mut self, count: usize) {
        self.control.status.splashes = u32::try_from(count).unwrap_or(u32::MAX);
    }

    pub(in crate::battle) fn grapple_water(&self) -> &[super::super::WakeSample] {
        &self.control.status.water
    }

    // Local displacement rotates with the deck. Draws belong to the battle
    // stream and are independent of visibility, sound and rendering.
    fn disturb_water(&mut self, hi: usize, impact: bool) {
        use super::super::{WakeSample, turret::flight_vector};
        let count = self.control.status.splashes;
        if impact && count == 0 {
            return;
        }
        let from = self.units[hi].id;
        let yaw = self.body_yaw32(from).unwrap_or(0);
        let [cx, cy, z] = self.surface_position_at(hi).0;
        for station in -1..=1 {
            let (along, across, splash) = if impact {
                let lateral = if self.scenario_rng.range(0..=1) == 0 {
                    64
                } else {
                    -64
                };
                (
                    station * 128,
                    lateral,
                    Some(self.scenario_rng.range(0..=count - 1)),
                )
            } else {
                (
                    self.scenario_rng.range(0..=360) as i32 - 180,
                    self.scenario_rng.range(0..=128) as i32 - 64,
                    None,
                )
            };
            let (dx, dy) = flight_vector(yaw, along);
            let (sx, sy) = flight_vector((yaw + 2880) % 11520, across);
            let position = [cx + dx + sx, cy + dy + sy, z];
            self.control.status.water.push(WakeSample {
                tick: self.tick,
                from,
                position,
                splash,
            });
        }
    }

    /// External fire can prevent an attached parasite from surviving the
    /// loss of its host. It does not pause the parasite's own weapon timer.
    pub(in crate::battle) fn parasite_host_damage(&mut self, host: u32, source: u32, raw: i32) {
        let Some(index) = self.infested_index(host) else {
            return;
        };
        let link = &mut self.control.status.parasites[index];
        if raw == 0 || link.parasite == source {
            return;
        }
        if raw < 0 {
            self.force_uninfest(index);
        } else {
            let threshold = profile_of(&self.control.status.profiles, link.parasite)
                .map_or(0, |profile| profile.suppression_threshold);
            if raw > threshold {
                let duration = raw.saturating_mul(2).saturating_sub(threshold);
                link.suppressed_until = self.tick.saturating_add(duration as u32);
            }
        }
    }

    pub(super) fn stamp_drains(&self, stamp: &mut super::super::SyncStamp) {
        let rows = &self.control.status.drains;
        if !rows.is_empty() {
            stamp.word(rows.len() as u32);
            for link in rows {
                stamp.word(link.attacker);
                stamp.word(link.victim);
                stamp.word(link.range as u32);
                stamp.word(u32::from(link.stopping));
            }
        }
    }

    pub(super) fn stamp_parasites(&self, stamp: &mut super::super::SyncStamp) {
        self.stamp_boarder_landings(stamp);
        let links = &self.control.status.parasites;
        if links.is_empty() {
            return;
        }
        stamp.word(links.len() as u32);
        for link in links {
            stamp.word(link.host);
            stamp.word(link.parasite);
            stamp.word(link.updated_at);
            stamp.word(link.visits);
            stamp.word(link.suppressed_until);
            stamp.word(u32::from(link.cooldown));
            stamp.word(u32::from(link.bite.period));
            stamp.word(link.bite.damage as u32);
            stamp.word(u32::from(link.bite.paralyzes));
            stamp.word(u32::from(link.bite.culling));
        }
    }

    fn tick_parasites(&mut self) {
        self.control.status.water.clear();
        if self.control.status.parasites.is_empty() {
            return;
        }
        let mut i = 0;
        while i < self.control.status.parasites.len() {
            let row = self.control.status.parasites[i];
            if row.parasite == 0 {
                if self.tick.saturating_sub(row.updated_at) >= BOARDING_WINDOW {
                    self.control.status.parasites.remove(i);
                } else {
                    i += 1;
                }
                continue;
            }
            let Some(hi) = self.index_of(row.host) else {
                self.control.status.parasites.remove(i);
                continue;
            };
            if self.units[hi].hp <= 0 {
                self.uninfest_at(i, Release::Normal);
                continue;
            }
            let Some(pi) = self.index_of(row.parasite) else {
                self.control.status.parasites.remove(i);
                continue;
            };
            if self.units[pi].hp <= 0 {
                self.uninfest_at(i, Release::Normal);
                continue;
            }
            if (row.cooldown == 0
                && self
                    .control
                    .status
                    .recall_bites
                    .binary_search(&row.host)
                    .is_ok())
                || self.visit_parasite(i, pi, hi, false)
            {
                i += 1;
            }
        }
    }

    /// A landing and an established attachment share the same clock. Only
    /// the visited link can be removed when a pulse kills its host.
    fn visit_parasite(&mut self, i: usize, pi: usize, hi: usize, landing: bool) -> bool {
        let row = self.control.status.parasites[i];
        if row.visits != 0 && row.updated_at == self.tick {
            return true;
        }
        // A protected source still counts down. Keep an overdue bite
        // pending for arrival, without consuming effects or random draws.
        if row.cooldown == 0 && self.chrono_source_held(hi) {
            return true;
        }
        let active = &mut self.control.status.parasites[i];
        active.updated_at = self.tick;
        active.visits = row.visits.saturating_add(1);
        if row.bite.paralyzes
            && (row.cooldown == row.bite.period && row.roll == 0 || row.cooldown == 0)
        {
            if row.cooldown == 0 {
                self.disturb_water(hi, true);
            }
            // Zero selects the positive roll and third bank. Draw exactly
            // once when the entrance ends or the preceding impact completes.
            let next = if self.scenario_rng.range(0..=1) == 0 {
                1
            } else {
                -1
            };
            let link = &mut self.control.status.parasites[i];
            link.last_roll = link.roll;
            link.roll = next;
            self.disturb_water(hi, false);
        }
        let link = &mut self.control.status.parasites[i];
        if link.bite.rocker && !link.bite.paralyzes {
            super::advance_hull_roll(&mut link.hull_roll, &mut link.hull_rate);
        }
        if row.cooldown > 0 {
            link.cooldown -= 1;
            return true;
        }
        if !row.bite.paralyzes {
            let (position, _) = self.surface_position_at(hi);
            self.emit_default_sparks(position);
            // The direction is drawn on every pulse, even if the hull is
            // off screen or the warhead suppresses the visual response.
            let sign = if self.scenario_rng.range(0..=1) == 0 {
                1
            } else {
                -1
            };
            if row.bite.rocker {
                self.control.status.parasites[i].hull_rate = sign * 15;
            }
        }
        let mut dmg = self.veteran_damage_at(pi).apply(row.bite.damage);
        if let Some(weapon) = self.agents[pi].spec.as_ref() {
            let armor = self.agents[hi]
                .spec
                .map_or(0, |s| usize::from(s.armor.min(10)));
            dmg = super::super::mul_millipercent(dmg, weapon.verses[armor]);
        }
        dmg = self.veteran_armor_at(hi).absorb(dmg);
        if row.bite.culling {
            let max_hp = self.unit_max_hp(hi).max(1);
            let hp = self.units[hi].hp;
            // Elite parasites cull at ConditionYellow; otherwise ConditionRed.
            let elite = self
                .abilities
                .rows
                .get(pi)
                .map(|r| r.veteran.is_elite())
                .unwrap_or(false);
            let thr = if elite {
                i32::from(self.control.status.combat.condition_yellow_1000)
            } else {
                i32::from(self.control.status.combat.condition_red_1000)
            };
            // Baseline: health percent ≤ 100*threshold (millipercent: hp*1000 ≤ max*thr).
            if hp.saturating_mul(1000) <= max_hp.saturating_mul(thr) {
                dmg = hp;
            }
        }
        // The walls protect the host from the parasite it brought along.
        let penetrates = self.warhead_effects(row.parasite, 0).penetrates_bunker;
        if dmg > 0 && !self.bunker_spares(hi, penetrates) {
            let before = self.units[hi].hp;
            let after = (before - dmg).max(0);
            self.units[hi].hp = after;
            let dealt = before.saturating_sub(after);
            if dealt > 0 {
                // DoT keeps parasite seat; firer_id 0 would be source-free.
                let seat = self.wound_firer_side(row.parasite);
                self.push_combat_wound(row.host, row.parasite, seat, dealt);
                // A landing goes through the regular combat reveal pass.
                if !landing {
                    self.abilities_on_wound(hi, dealt);
                }
            }
            if landing {
                self.observe_hit(hi, before, after, row.parasite);
            } else {
                self.observe_hit_pre_clear(hi, before, after, row.parasite);
            }
            if before > 0 && after == 0 {
                // The parasite lets go before the wreck explodes.
                self.defer_death_chain(|b| {
                    b.combat_fell(hi, 0);
                    b.record_campaign_event(super::super::CampaignEvent::Destroyed {
                        id: row.host,
                        attacker: row.parasite,
                    });
                    let organic = b.abilities.rows.get(hi).is_some_and(|r| r.organic);
                    let _ = b.abilities_note_kill(row.parasite, row.host, organic);
                    b.uninfest_at(i, Release::Normal);
                });
                return false;
            }
        }
        self.control.status.parasites[i].cooldown = row.bite.period;
        true
    }

    pub(in crate::battle) fn release_recycled_host(&mut self, host: u32) -> u32 {
        let Some(index) = self.infested_index(host) else {
            return 0;
        };
        let id = self.control.status.parasites[index].parasite;
        let Some(pi) = self.index_of(id).filter(|&i| self.units[i].hp > 0) else {
            return 0;
        };
        let refund = self.roster_recycling_value(pi);
        self.force_uninfest(index);
        refund
    }

    /// Repair, protection and recycling all suppress before detaching.
    fn force_uninfest(&mut self, index: usize) {
        self.control.status.parasites[index].suppressed_until =
            self.tick.saturating_add(FORCED_RELEASE_TICKS);
        self.uninfest_at(index, Release::Forced);
    }

    /// A returning worker can leave before its passenger's turn. Only defer
    /// mature pulses on an active recall visit, never the reload clock.
    pub fn prepare_recall_bites(&mut self, recalling: impl Fn(u32) -> bool) {
        let status = &mut self.control.status;
        status.recall_bites.clear();
        status
            .recall_bites
            .extend(status.parasites.iter().filter_map(|link| {
                (link.parasite != 0
                    && link.cooldown == 0
                    && !link.bite.paralyzes
                    && recalling(link.host))
                .then_some(link.host)
            }));
    }

    /// A committed recall removed the link. A blocked or cancelled one
    /// still takes its damage on the same step, in stable host order.
    pub fn finish_recall_bites(&mut self) {
        for i in 0..self.control.status.recall_bites.len() {
            let host = self.control.status.recall_bites[i];
            if let Some(hi) = self.index_of(host) {
                self.resume_transferred_parasite(hi);
            }
        }
        self.control.status.recall_bites.clear();
    }

    /// Settlement follows the ordinary status pass. Only a bite deferred
    /// in that pass can be due again on the arrival step.
    pub(in crate::battle) fn resume_transferred_parasite(&mut self, hi: usize) {
        let host = self.units[hi];
        let Some(i) = self.infested_index(host.id) else {
            return;
        };
        let row = self.control.status.parasites[i];
        if host.hp > 0
            && row.cooldown == 0
            && row.updated_at != self.tick
            && let Some(pi) = self.index_of(row.parasite)
        {
            self.visit_parasite(i, pi, hi, false);
        }
    }

    /// A self-propelled jump sheds its passenger at the departing pose.
    /// Do not apply repair suppression or reset an existing suppression timer.
    pub(in crate::battle) fn leave_parasite_behind(&mut self, host: u32, landing: (i32, i32)) {
        if let Some(i) = self.infested_index(host) {
            self.uninfest_at(i, Release::Jump { landing });
        }
    }

    /// A two-point field releases naval grips when it takes its source
    /// snapshot. Land passengers stay attached through the transfer.
    pub(in crate::battle) fn release_naval_grip(&mut self, host: u32) {
        if let Some(i) = self.infested_index(host)
            && let Some(pi) = self.index_of(self.control.status.parasites[i].parasite)
            && self.agents[pi].naval.naval
        {
            self.uninfest_at(i, Release::Forced);
        }
    }

    fn uninfest_at(&mut self, index: usize, cause: Release) {
        use super::super::turret::DriveTurn;
        let link = self.control.status.parasites.remove(index);
        let Some(hi) = self.index_of(link.host) else {
            return;
        };
        self.agents[hi].gripped = false;
        let Some(pi) = self.index_of(link.parasite) else {
            return;
        };
        if self.units[pi].hp <= 0 {
            return;
        }

        if self.tick < link.suppressed_until && !self.agents[pi].naval.naval {
            self.units[pi].hp = 0;
            return;
        }
        let host_yaw = self.body_yaw32(link.host).unwrap_or(0);
        let heading = DriveTurn::heading(host_yaw);
        let octant = (heading.wrapping_add(4096) >> 13) as usize;
        let side = if octant <= 2 {
            heading.wrapping_add(16384)
        } else {
            heading.wrapping_sub(16384)
        };
        let first = (side.wrapping_add(4096) >> 13) as usize;
        let (x, y) = (self.units[hi].x, self.units[hi].y);
        self.ensure_occupancy();
        let vacating = self.units[hi].hp <= 0 || matches!(cause, Release::Jump { .. });
        if vacating {
            self.occ_clear_unit_cells(hi);
        }
        let free = |cell: (i32, i32)| {
            !matches!(cause, Release::Jump { landing } if landing == cell)
                && self.passable_for(cell.0, cell.1, link.parasite)
        };
        const DIR: [(i32, i32); 8] = [
            (0, -1),
            (1, -1),
            (1, 0),
            (1, 1),
            (0, 1),
            (-1, 1),
            (-1, 0),
            (-1, -1),
        ];
        let destination = if vacating && free((x, y)) {
            Some((x, y))
        } else {
            (0..8)
                .map(|j| DIR[(first + j) % 8])
                .map(|(dx, dy)| (x + dx, y + dy))
                .find(|&cell| free(cell))
                .or_else(|| {
                    super::super::rings::Rings::new(x, y, self.width, self.height)
                        .find(|&cell| free(cell))
                })
        };
        let Some(cell) = destination else {
            self.units[pi].hp = 0;
            return;
        };
        let mode = self.agents[pi].mobility;
        let deck = self
            .move_surface(cell.0, cell.1, mode, Some(link.parasite))
            .is_some_and(|(_, deck)| deck);
        if !self.occupy_boarder_site(pi, cell, deck, self.unit_sub_cell(link.parasite)) {
            self.units[pi].hp = 0;
            return;
        }
        // A land passenger taking the vacated spot inherits the body heading.
        if vacating && !self.agents[pi].naval.naval {
            let rounded = heading.wrapping_add(128) & 0xff00;
            self.set_landed_heading(pi, DriveTurn::yaw_from_raw(rounded));
        } else {
            self.set_rolling_heading(pi, DriveTurn::yaw_from_raw(side));
        }
        self.invalidate_targeting_index();
        self.agents[pi].reentered = core::num::NonZeroU32::new(self.tick);
        self.emerge(link.parasite);
        self.resume_after_boarding(pi);
        // A forced exit from a living host has its own recovery, measured
        // in primary reloads. Losing the host in combat does not impose it.
        if cause != Release::Normal {
            let rof = self.agents[pi].spec.map_or(0, |spec| spec.rof);
            self.agents[pi].disabled_until = self.tick.saturating_add(u32::from(rof) * 3);
        }
    }

    pub(in crate::battle) fn stamp_temporal(&self, stamp: &mut super::super::SyncStamp) {
        let status = &self.control.status;
        if status.temporal_links.is_empty() {
            return;
        }
        stamp.word(self.transport.open_warp_distance_256);
        stamp.word(status.temporal_links.len() as u32);
        for link in &status.temporal_links {
            stamp.word(link.attacker);
            stamp.optional(link.carrier);
            stamp.word(link.victim);
            stamp.word(u32::from(link.slot));
        }
        stamp.word(status.temporal_victims.len() as u32);
        for victim in &status.temporal_victims {
            stamp.word(victim.id);
            stamp.word(victim.erase_ticks as u32);
            stamp.word(victim.attackers);
        }
    }

    fn tick_temporal(&mut self) {
        if self.control.status.temporal_victims.is_empty() {
            return;
        }
        // One pass over links (sorted by attacker): keep only living aimers,
        // accumulate damage into temporal_scratch by victim — no per-victim link rescan.
        self.control.status.temporal_scratch.clear();
        let mut w = 0usize;
        let n = self.control.status.temporal_links.len();
        for i in 0..n {
            let l = self.control.status.temporal_links[i];
            let Some(vi) = self.index_of(l.victim) else {
                continue;
            };
            let Some(source) = self.temporal_source(l, vi) else {
                continue;
            };
            // A rider can track the carrier's next contact while its old
            // beam is still active. Only a new hit transfers that tether.
            if self.units[vi].hp <= 0
                || (l.carrier.is_none()
                    && !matches!(
                        source.order,
                        Order::Attack { target } | Order::Guard { target } if target == l.victim
                    ))
            {
                continue;
            }
            // Erasure uses the equipped weapon's strength, independent of
            // armour, ordinary firepower bonuses and carrier HP multipliers.
            let damage = match l.slot {
                0 => source.spec.as_ref().map(|s| s.damage),
                1 if l.carrier.is_some() => source.rider_secondary().map(|(w, _)| w.damage),
                _ => source
                    .spec
                    .as_ref()
                    .and_then(|s| s.secondary.as_ref())
                    .map(|w| w.damage),
            }
            .unwrap_or(1)
            .max(1);
            self.control.status.temporal_links[w] = l;
            w = w.saturating_add(1);
            // Upsert scratch by victim id (sorted).
            match self
                .control
                .status
                .temporal_scratch
                .binary_search_by_key(&l.victim, |e| e.0)
            {
                Ok(j) => {
                    self.control.status.temporal_scratch[j].1 =
                        self.control.status.temporal_scratch[j]
                            .1
                            .saturating_add(damage);
                    self.control.status.temporal_scratch[j].2 =
                        self.control.status.temporal_scratch[j].2.saturating_add(1);
                }
                Err(j) => self
                    .control
                    .status
                    .temporal_scratch
                    .insert(j, (l.victim, damage, 1)),
            }
        }
        self.control.status.temporal_links.truncate(w);

        let mut i = 0;
        while i < self.control.status.temporal_victims.len() {
            let victim_id = self.control.status.temporal_victims[i].id;
            let Some(vi) = self.index_of(victim_id) else {
                self.temporal_drop_victim(victim_id);
                continue;
            };
            if self.units[vi].hp <= 0 {
                self.temporal_drop_victim(victim_id);
                continue;
            }
            let scratch = self
                .control
                .status
                .temporal_scratch
                .binary_search_by_key(&victim_id, |e| e.0)
                .ok()
                .map(|j| self.control.status.temporal_scratch[j]);
            let Some((_, total, live_attackers)) = scratch else {
                self.temporal_drop_victim(victim_id);
                continue;
            };
            if live_attackers == 0 {
                self.temporal_drop_victim(victim_id);
                continue;
            }
            self.control.status.temporal_victims[i].attackers = live_attackers;
            self.control.status.temporal_victims[i].erase_ticks =
                self.control.status.temporal_victims[i]
                    .erase_ticks
                    .saturating_sub(total);
            if self.control.status.temporal_victims[i].erase_ticks <= 0 {
                self.emit_visual(vi, super::super::CombatVisualKind::WarpAway);
                // Erasure removes the victim whole. Its death weapon stays
                // silent, and an attached charge vanishes with it.
                self.take_charge(victim_id);
                let before = self.units[vi].hp;
                self.units[vi].hp = 0;
                if before > 0 {
                    let attacker = self
                        .control
                        .status
                        .temporal_links
                        .iter()
                        .find(|l| l.victim == victim_id)
                        .map(|l| l.attacker)
                        .unwrap_or(0);
                    let seat = self.wound_firer_side(attacker);
                    self.push_combat_wound(victim_id, attacker, seat, before);
                    self.abilities_on_damage(vi);
                    self.observe_hit_pre_clear(vi, before, 0, attacker);
                    self.record_campaign_event(super::super::CampaignEvent::Destroyed {
                        id: victim_id,
                        attacker,
                    });
                    let _ = self.abilities_note_kill(attacker, victim_id, true);
                }
                self.temporal_drop_victim(victim_id);
                continue;
            }
            i += 1;
        }
    }

    fn temporal_drop_victim(&mut self, victim: u32) {
        self.control
            .status
            .temporal_victims
            .retain(|v| v.id != victim);
        self.control
            .status
            .temporal_links
            .retain(|l| l.victim != victim);
    }

    fn temporal_forget(&mut self, id: u32) {
        // Single in-place walk: no scratch collect / second link scan.
        let mut i = 0;
        while i < self.control.status.temporal_links.len() {
            let link = self.control.status.temporal_links[i];
            if link.attacker != id && link.victim != id && link.carrier != Some(id) {
                i += 1;
                continue;
            }
            let dec_victim = (link.victim != id).then_some(link.victim);
            self.control.status.temporal_links.remove(i);
            if let Some(v) = dec_victim
                && let Ok(vi) = self
                    .control
                    .status
                    .temporal_victims
                    .binary_search_by_key(&v, |e| e.id)
            {
                let left = self.control.status.temporal_victims[vi]
                    .attackers
                    .saturating_sub(1);
                if left == 0 {
                    self.control.status.temporal_victims.remove(vi);
                } else {
                    self.control.status.temporal_victims[vi].attackers = left;
                }
            }
        }
        if let Ok(vi) = self
            .control
            .status
            .temporal_victims
            .binary_search_by_key(&id, |e| e.id)
        {
            self.control.status.temporal_victims.remove(vi);
        }
    }

    pub(in crate::battle) fn temporal_release_attacker(&mut self, attacker: u32) {
        let links = &mut self.control.status.temporal_links;
        let Ok(i) = links.binary_search_by_key(&attacker, |l| l.attacker) else {
            return;
        };
        let victim = links.remove(i).victim;
        if let Ok(i) = self
            .control
            .status
            .temporal_victims
            .binary_search_by_key(&victim, |e| e.id)
        {
            let left = self.control.status.temporal_victims[i]
                .attackers
                .saturating_sub(1);
            if left == 0 {
                self.control.status.temporal_victims.remove(i);
            } else {
                self.control.status.temporal_victims[i].attackers = left;
            }
        }
    }

    /// Live centre in leptons, relative to the centre of map cell (0, 0).
    pub fn object_center(&self, id: u32) -> Option<[i32; 3]> {
        let i = self.index_of(id)?;
        let unit = &self.units[i];
        (unit.hp > 0 && !unit.in_parasite_limbo()).then(|| self.object_center_256(i))
    }

    pub(in crate::battle) fn object_center_256(&self, ui: usize) -> [i32; 3] {
        let (mut pos, _) = self.surface_position_at(ui);
        pos[2] += self.agents[ui].motion.air_height.min(i32::MAX as u32 / 2) as i32;
        if self.units[ui].kind == KIND_BASE
            && let Some((width, height)) = self.structure_size(self.units[ui].id)
        {
            pos[0] += (width - 1) * 128;
            pos[1] += (height - 1) * 128;
        }
        pos
    }

    fn refresh_charge_sight(&self, ti: usize, charge: &mut IvanCharge) {
        charge.visible_to = [0; 4];
        charge.reveal_to(charge.owner);
        let point = self.object_center_256(ti);
        for &(id, sight) in &self.control.status.bomb_detectors {
            let Some(ui) = self.index_of(id) else {
                continue;
            };
            let detector = self.units[ui];
            if detector.hp <= 0 || charge.visible_to(detector.side) {
                continue;
            }
            let position = self.object_center_256(ui);
            let distance2 = (0..3)
                .map(|axis| {
                    let d = i64::from(point[axis]) - i64::from(position[axis]);
                    d * d
                })
                .sum::<i64>();
            if distance2 < (i64::from(sight) * 256).pow(2) {
                charge.reveal_to(detector.side);
            }
        }
    }

    fn detonate_attached_charge(&mut self, i: usize, ti: usize) {
        // The host lets go of its charge first. A bomber that dies in this
        // blast can still arm one of its own.
        let row = self.control.status.ivan.remove(i);
        if self.status_blocks_demolition(row.target) {
            return;
        }
        if self.is_bridge_hut(ti) {
            let hut = self.units[ti];
            self.sabotage_bridge(hut.x, hut.y);
        }
        self.queue_charge(ti, row.attacker, row.owner);
        self.resolve_death_chain();
    }

    /// Take the charge off its host. Returns the planter and its side.
    pub(in crate::battle) fn take_charge(&mut self, host: u32) -> Option<(u32, u8)> {
        let rows = &mut self.control.status.ivan;
        let i = rows.binary_search_by_key(&host, |e| e.target).ok()?;
        let row = rows.remove(i);
        Some((row.attacker, row.owner))
    }

    fn tick_ivan(&mut self) {
        if self.control.status.ivan.is_empty() {
            return;
        }
        let refresh = self.control.status.bomb_refresh == 0;
        if refresh {
            self.control.status.bomb_refresh = 45;
        } else {
            self.control.status.bomb_refresh -= 1;
        }
        let mut i = 0;
        while i < self.control.status.ivan.len() {
            let row = self.control.status.ivan[i];
            let Some(ti) = self.index_of(row.target) else {
                self.control.status.ivan.remove(i);
                continue;
            };
            if self.units[ti].hp <= 0 {
                // Death (non-plant) detonates splash via the bound charge warhead.
                self.detonate_attached_charge(i, ti);
                i = self.next_charge(row.target);
                continue;
            }
            if refresh {
                let mut refreshed = row;
                self.refresh_charge_sight(ti, &mut refreshed);
                self.control.status.ivan[i] = refreshed;
            }
            // Timer.tick: decrement then fire when remaining hits 0 this step.
            let left = row.until.saturating_sub(1);
            self.control.status.ivan[i].until = left;
            if left > 0 {
                i += 1;
                continue;
            }
            self.detonate_attached_charge(i, ti);
            i = self.next_charge(row.target);
        }
    }

    /// A blast can use up charges on either side of the one that caused it.
    fn next_charge(&self, host: u32) -> usize {
        self.control
            .status
            .ivan
            .partition_point(|row| row.target <= host)
    }

    /// A removal advances the cursor past the object that slides into its
    /// slot. A live intervening object consumes this skip. Only build the
    /// visit list when a removal and a ready fuse actually overlap.
    fn displaced_fuses(&mut self) -> Vec<(u64, u32)> {
        let status = &mut self.control.status;
        if status.retiring_fuses.is_empty() {
            return Vec::new();
        }
        if !status.delay_kills.iter().any(|f| f.until <= self.tick) {
            status.retiring_fuses.clear();
            return Vec::new();
        }
        let mut active = self.take_active_visits();
        let retired = &mut self.control.status.retiring_fuses;
        retired.sort_unstable();
        let mut cursor = 0;
        active.retain(|slot| {
            let start = cursor;
            while cursor < retired.len() && retired[cursor] < *slot {
                cursor += 1;
            }
            // Adjacent retiring objects alternate between removing and
            // absorbing the preceding removal's displaced visit.
            !(cursor - start).is_multiple_of(2)
        });
        retired.clear();
        active.sort_unstable_by_key(|&(_, id)| id);
        active
    }

    fn tick_delay_kills(&mut self) {
        if self.control.status.delay_kills.is_empty() {
            self.control.status.retiring_fuses.clear();
            return;
        }
        let now = self.tick;
        let mut displaced = self.displaced_fuses();
        let mut i = 0;
        while i < self.control.status.delay_kills.len() {
            let row = self.control.status.delay_kills[i];
            if now < row.until
                || displaced
                    .binary_search_by_key(&row.id, |&(_, id)| id)
                    .is_ok()
            {
                i += 1;
                continue;
            }
            let Some(ti) = self.index_of(row.id) else {
                self.control.status.delay_kills.remove(i);
                continue;
            };
            if self.units[ti].hp <= 0 {
                self.control.status.delay_kills.remove(i);
                continue;
            }
            if self.status_invulnerable(row.id) {
                // Hold fuse while invulnerable; retry next tick.
                i += 1;
                continue;
            }
            self.control.status.delay_kills.remove(i);
            self.control
                .status
                .retiring_fuses
                .push((self.agents[ti].activation, row.id));
            let before = self.units[ti].hp;
            self.units[ti].hp = 0;
            self.push_combat_wound(row.id, row.attacker, row.side, before);
            self.abilities_on_damage(ti);
            self.observe_hit_pre_clear(ti, before, 0, row.attacker);
            self.combat_fell_by(ti, 0, row.side);
            self.record_combat_loss(row.id, row.attacker, Some(row.side));
            let _ = self.abilities_note_kill(row.attacker, row.id, false);
            // A detonation can arm or remove other entries in this list.
            i = self
                .control
                .status
                .delay_kills
                .partition_point(|hit| hit.id <= row.id);
        }
        if displaced.capacity() != 0 {
            displaced.clear();
            self.order_bank.visit_order = displaced;
        }
    }

    /// Completed drain visits as (payer, recipient, maximum amount).
    pub fn take_refinery_transfers(&mut self) -> Vec<(EconomyAccount, EconomyAccount, u32)> {
        core::mem::take(&mut self.control.status.refinery_transfers)
    }

    fn tick_drains(&mut self) {
        if self.control.status.drains.is_empty() {
            return;
        }
        let mut i = 0;
        while i < self.control.status.drains.len() {
            let row = self.control.status.drains[i];
            let drop = row.stopping
                || match (self.index_of(row.attacker), self.index_of(row.victim)) {
                    (Some(ai), Some(ti))
                        if self.units[ai].hp > 0
                            && self.units[ti].hp > 0
                            && self.hostile_contact(ai, ti) =>
                    {
                        let dist = chebyshev(
                            self.units[ai].x,
                            self.units[ai].y,
                            self.units[ti].x,
                            self.units[ti].y,
                        );
                        // The shot that attaches the ray ends the attack order.
                        // The ray lasts until the craft leaves the building.
                        if self.agents[ai].mobility == MOBILITY_FLY {
                            self.tick.is_multiple_of(DRAIN_VISIT)
                                && !self.on_shelter_footprint(ai, ti)
                        } else {
                            dist > row.range
                        }
                    }
                    _ => true,
                };
            if drop {
                self.control.status.drains.remove(i);
                continue;
            }
            let amount = self.control.status.combat.drain_money_amount;
            let delay = self.control.status.combat.drain_money_frame_delay;
            // All refineries share the scenario clock. Attaching another
            // ray changes the endpoints, never the phase of a payment.
            if amount > 0
                && delay > 0
                && self.tick.is_multiple_of(delay)
                && profile_of(&self.control.status.profiles, row.victim)
                    .is_some_and(|p| p.drainable && p.refinery)
                && let Some(payer) = self
                    .index_of(row.victim)
                    .and_then(|i| self.economy_account(i))
                && let Some(recipient) = self
                    .index_of(row.attacker)
                    .and_then(|i| self.economy_account(i))
                && payer != recipient
            {
                self.control
                    .status
                    .refinery_transfers
                    .push((payer, recipient, amount));
            }
            i += 1;
        }
    }

    fn tick_magnets(&mut self) {
        let mut i = 0;
        while i < self.control.status.magnets.len() {
            let mut row = self.control.status.magnets[i];
            let Some(vi) = self
                .index_of(row.victim)
                .filter(|&vi| self.units[vi].hp > 0)
            else {
                self.control.status.magnets.remove(i);
                continue;
            };
            let bindings = &self.control.status.lift_bindings;
            let motion = bindings
                .binary_search_by_key(&row.victim, |slot| slot.id)
                .map(|index| bindings[index].motion)
                .unwrap_or_default();
            row.samples[0] = row.samples[1];
            if !row.dropping {
                let source = self.index_of(row.attacker).filter(|&ai| {
                    self.units[ai].hp > 0
                        && matches!(self.weapon_order(ai),
                        Order::Attack { target } | Order::Guard { target } if target == row.victim)
                });
                if source.is_none_or(|_| self.pull_magnetic(vi, motion, &mut row)) {
                    row.dropping = true;
                    // The first free-fall step includes the ongoing descent.
                    // Released vehicles accelerate by one lepton per tick,
                    // independently of projectile gravity.
                    row.speed = motion.crash.saturating_add(motion.climb);
                }
            } else {
                let h = &mut self.agents[vi].motion.air_height;
                *h = h.saturating_sub(row.speed);
                row.speed = row.speed.saturating_add(1);
                if *h == 0 {
                    self.control.status.magnets.remove(i);
                    self.magnet_land(vi, row);
                    continue;
                }
            }
            self.control.status.magnets[i] = row;
            i += 1;
        }
    }

    /// Horizontal acceleration starts after clearing half the cruising
    /// altitude. Move in leptons and preserve offsets across cell boundaries.
    fn pull_magnetic(&mut self, vi: usize, motion: LiftMotion, row: &mut MagnetLink) -> bool {
        let v = self.units[vi];
        let (ox, oy) = row.samples[1];
        let dx = (row.landing.0 - v.x) * 256 - i32::from(ox);
        let dy = (row.landing.1 - v.y) * 256 - i32::from(oy);
        let distance = (i64::from(dx).pow(2) + i64::from(dy).pow(2)).isqrt();
        if distance == 0 {
            return true;
        }
        // Only slow down once the remaining straight-line run reaches
        // stopping distance plus the half-cell approach to the anchor.
        let braking =
            i64::from(motion.speed).saturating_pow(2) / (2 * i64::from(motion.acceleration));
        let approach = distance <= braking + 128;
        let entered = self.index_of(row.attacker).is_some_and(|i| {
            let src = self.units[i];
            (src.x, src.y) == (v.x, v.y)
        });
        // Crossing the field source requires clearance above its body.
        // Do not apply the cruise ceiling to the climb toward that obstacle.
        let clearance = if entered {
            crate::battle::LEVEL_HEIGHT / 2
        } else if distance <= 2 * 256 + 128 && !approach {
            crate::battle::LEVEL_HEIGHT
        } else {
            0
        };
        let elapsed = self.tick.saturating_sub(row.attached);
        let period = u64::from(crate::time::BASE_TICKS_PER_SECOND) * 1000;
        let phase = (u64::from(elapsed) * u64::from(motion.frequency)) % period;
        let (wave, _) = crate::battle::projectiles::phase_wave((phase * 8192 / period) as usize);
        let wobble = wave * i64::from(motion.deviation) / crate::battle::projectiles::WAVE_SCALE;
        let target = if approach {
            motion.cruise - motion.cruise / 4
        } else {
            (i64::from(motion.cruise) + i64::from(clearance) + wobble)
                .clamp(i64::from(motion.cruise / 2), i64::from(u32::MAX)) as u32
        };
        let h = &mut self.agents[vi].motion.air_height;
        *h = if *h < target {
            h.saturating_add(motion.climb).min(target)
        } else {
            h.saturating_sub(motion.climb).max(target)
        };
        if *h <= motion.cruise / 2 && row.speed == 0 {
            return false;
        }
        if approach {
            let half = motion.speed.div_ceil(2);
            row.speed = if row.speed > half {
                row.speed
                    .saturating_sub(motion.acceleration.saturating_mul(3).div_ceil(2))
                    .max(1)
            } else {
                half
            };
        } else {
            row.speed = row
                .speed
                .saturating_add(motion.acceleration)
                .min(motion.speed);
        }
        let pace = if distance <= i64::from(motion.speed) * 2 {
            distance
        } else {
            i64::from(row.speed).min(distance)
        };
        let step =
            |d: i32| ((i64::from(d.abs()) * pace + distance / 2) / distance) as i32 * d.signum();
        let x = i32::from(ox) + step(dx);
        let y = i32::from(oy) + step(dy);
        let (cx, cy) = ((x + 128).div_euclid(256), (y + 128).div_euclid(256));
        if (cx, cy) != (0, 0) {
            if !self.move_airframe_column(vi, v.x + cx, v.y + cy) {
                return true;
            }
            self.invalidate_targeting_index();
        }
        row.samples = [
            (
                (i32::from(ox) - cx * 256) as i16,
                (i32::from(oy) - cy * 256) as i16,
            ),
            ((x - cx * 256) as i16, (y - cy * 256) as i16),
        ];
        pace >= distance
    }

    fn magnet_land(&mut self, vi: usize, row: MagnetLink) {
        clear_orders_at(self, vi);
        // Crush infantry on the landing cell. As under a set of tracks, their
        // death weapons and attached charges do not go off.
        let (x, y) = (self.units[vi].x, self.units[vi].y);
        self.control.status.crush_scratch.clear();
        if self
            .cell_index(x, y)
            .is_some_and(|c| self.mark_is_living_infantry(self.layer_mark(c, MOBILITY_LAND)))
        {
            for (ui, u) in self.units.iter().enumerate() {
                if ui != vi
                    && u.hp > 0
                    && u.x == x
                    && u.y == y
                    && u.kind == KIND_INFANTRY
                    && self.agents[ui].mobility != MOBILITY_FLY
                {
                    self.control.status.crush_scratch.push(u.id);
                }
            }
        }
        let attacker = self.units[vi].id;
        let seat = self.units[vi].side;
        let mut ids = core::mem::take(&mut self.control.status.crush_scratch);
        for &id in ids.iter() {
            if let Some(ti) = self.index_of(id) {
                let before = self.units[ti].hp;
                self.units[ti].hp = 0;
                if before > 0 {
                    self.occ_clear_unit_cells(ti);
                    self.push_combat_wound(id, attacker, seat, before);
                    self.abilities_on_damage(ti);
                    self.observe_hit_pre_clear(ti, before, 0, attacker);
                    self.take_charge(id);
                    self.record_campaign_event(super::super::CampaignEvent::Destroyed {
                        id,
                        attacker,
                    });
                    let _ = self.abilities_note_kill(attacker, id, false);
                }
            }
        }
        ids.clear();
        self.control.status.crush_scratch = ids;
        let victim = self.units[vi];
        if !self.set_mobility(victim.id, row.restore_mobility) {
            self.occ_clear_unit_cells(vi);
            self.units[vi].hp = 0;
            let side = self
                .index_of(row.attacker)
                .map_or(super::super::SIDE_NEUTRAL, |i| self.units[i].side);
            self.push_combat_wound(victim.id, row.attacker, side, victim.hp);
            self.observe_hit_pre_clear(vi, victim.hp, 0, row.attacker);
            self.record_campaign_event(super::super::CampaignEvent::Destroyed {
                id: victim.id,
                attacker: row.attacker,
            });
            self.abilities_note_kill(row.attacker, victim.id, false);
        }
    }

    fn tick_poison(&mut self) {
        if self.control.status.poison.is_empty() {
            return;
        }
        let mut i = 0;
        while i < self.control.status.poison.len() {
            let row = self.control.status.poison[i];
            let Some(ui) = self.index_of(row.id) else {
                self.control.status.poison.remove(i);
                continue;
            };
            if self.units[ui].hp <= 0 || self.status_immune_poison(row.id) {
                self.control.status.poison.remove(i);
                continue;
            }
            let tick_dmg = i32::from(row.per_tick.min(row.remaining));
            if tick_dmg > 0 {
                let before = self.units[ui].hp;
                let after = (before - tick_dmg).max(0);
                self.units[ui].hp = after;
                let dealt = before.saturating_sub(after);
                if dealt > 0 {
                    // Continuous poison keeps source seat while attacker lives.
                    let seat = self.wound_firer_side(row.attacker);
                    self.push_combat_wound(row.id, row.attacker, seat, dealt);
                    self.abilities_on_wound(ui, dealt);
                }
                self.observe_hit_pre_clear(ui, before, after, row.attacker);
                if before > 0 && after == 0 {
                    self.combat_fell(ui, 0);
                    self.record_campaign_event(super::super::CampaignEvent::Destroyed {
                        id: row.id,
                        attacker: row.attacker,
                    });
                    let _ = self.abilities_note_kill(row.attacker, row.id, false);
                }
            }
            let left = row.remaining.saturating_sub(row.per_tick);
            if left == 0 || self.units[ui].hp <= 0 {
                self.control.status.poison.remove(i);
                continue;
            }
            self.control.status.poison[i].remaining = left;
            i += 1;
        }
    }

    fn tick_invuln(&mut self) {
        if self.control.status.invuln.is_empty() {
            return;
        }
        let now = self.tick;
        let rng = &mut self.scenario_rng;
        self.control.status.invuln.retain_mut(|e| {
            if now >= e.until {
                return false;
            }
            if let Some(tint) = &mut e.tint {
                tint.visit(now, e.until - now, || rng.range(0..=10));
            }
            true
        });
    }

    /// A reservation excludes another launch but is not yet an infestation.
    fn infested_index(&self, host: u32) -> Option<usize> {
        let links = &self.control.status.parasites;
        let i = links.binary_search_by_key(&host, |e| e.host).ok()?;
        (links[i].parasite != 0).then_some(i)
    }

    pub(in super::super) fn parasite_attached(&self, host: u32) -> bool {
        self.infested_index(host).is_some()
    }

    pub(in crate::battle) fn status_sonic_hit(&mut self, ai: usize, ti: usize) -> bool {
        let Some(host) = self.units.get(ti).map(|u| u.id) else {
            return false;
        };
        let links = &self.control.status.parasites;
        let Ok(i) = links.binary_search_by_key(&host, |e| e.host) else {
            return false;
        };
        if links[i].parasite == 0 {
            return false;
        }
        self.uninfest_at(i, Release::Forced);
        if ai < self.agents.len()
            && matches!(self.agents[ai].order,
            Order::Attack { target } | Order::Guard { target } if target == host)
        {
            clear_orders_at(self, ai);
            self.agents[ai].explicit_fire = None;
        }
        true
    }
}

fn profile_of(profiles: &[UnitProfile], id: u32) -> Option<UnitProfile> {
    profiles
        .binary_search_by_key(&id, |e| e.id)
        .ok()
        .map(|i| profiles[i])
}

fn upsert_profile(profiles: &mut Vec<UnitProfile>, row: UnitProfile) {
    match profiles.binary_search_by_key(&row.id, |e| e.id) {
        Ok(i) => profiles[i] = row,
        Err(i) => profiles.insert(i, row),
    }
}

fn upsert_immunity(immunities: &mut Vec<Immunity>, row: Immunity) {
    match immunities.binary_search_by_key(&row.id, |e| e.id) {
        Ok(i) => immunities[i] = row,
        Err(i) => immunities.insert(i, row),
    }
}

#[cfg(test)]
#[path = "status/tests.rs"]
mod tests;
