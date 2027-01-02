//! Ore harvest / return-to-refinery state machine (GatherOre + ReturnOre).
//!
//! Miners share one ore map and dock at their owning house's refineries.
//! Players, skirmish seats and named campaign houses have separate ledgers.
//!
//! Return mode is rules-driven: `Teleporter` + `ChronoHarvTooFarDistance` for
//! chrono recall (forced DockOrder pads skip the distance ceiling), else ground
//! move; `HarvesterTooFarDistance` and a single per-pad dock hold gate congestion
//! / queueing (explicit docks skip the too-far queue). Docking faces engine 270°
//! (east) before unload. Successful unload defers hold release until every miner
//! in that economy pass has run (peer still queues), then resumes gather preferring
//! `last_ore`.
//!
//! Submodules: [`ore`] growth + multi-resource field + incremental refresh,
//! [`dock`] pad queue / forced player docks / facing, [`slaves`] Enslaves crew
//! cycle and FreeSlaves on master loss.

mod dock;
mod minerals;
mod ore;
mod player;
mod roster;
mod slaves;
mod smoke;

use std::collections::{BTreeMap, HashMap};

use rera21_sim::battle::{SIDE_ENEMY, SIDE_PLAYER};
use rera21_sim::map::terrain::CellLevel;

use crate::rules::MinerProfile;

use self::dock::{
    DockBook, chebyshev, docking_tile, docking_tile_blocked, find_queue_cell, near_refinery,
    needs_dock_facing, request_dock_facing,
};
#[cfg(test)]
use self::dock::{is_refinery, refinery_still_valid};
use self::ore::{OreField, ResourceKind};
use self::roster::Roster;
use self::slaves::{OrePass, SlaveYard};

use super::live::LiveBattle;
use super::{Battle, Rules, UnitMeta, VisionState};

/// The two computer ledgers are mutually exclusive. Retain the worker
/// identity until settlement, before another house can take control.
pub(super) struct OreIncome<'a> {
    pub sides: &'a mut [u32; 256],
    pub mission: Option<&'a mut crate::mission::Mission>,
}

impl OreIncome<'_> {
    fn credit(&mut self, b: &mut Battle, id: u32, side: u8, amount: u32) {
        if amount == 0 {
            return;
        }
        if side == SIDE_PLAYER {
            b.grant(amount);
        } else if let Some(mission) = self.mission.as_deref_mut() {
            if let Some(slot) = b.mission_house(id) {
                mission.credit_house(slot, amount);
            }
        } else {
            let total = &mut self.sides[usize::from(side)];
            *total = total.saturating_add(amount);
        }
    }
}

/// Re-issue move orders at most this often (matches classic 15-tick harvest pacing).
const MOVE_PERIOD: u32 = 15;
/// A cutter completes nine stages. Mission dispatch observes the stage
/// before the animation advances, so the completed cut is seen one tick later.
fn cut_period(rate: u32) -> u32 {
    9u32.saturating_mul(rate).saturating_add(1)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum WorkClock {
    #[default]
    Ready,
    /// A map Guard is visited in the placement order of all mobile units.
    PlacedGuard,
    PlayerMove(u32),
    Search(u32),
    Cutting(u32),
    LeavingPatch(u32),
    /// Driving to a waiting cell without a berth reservation.
    SeekingBerth(u32),
    Returning(u32),
    FinishingDrive,
    /// A live Enter turn. The locomotor may invalidate the scheduled
    /// revisit while an already committed stride still owns this turn.
    EnterVisit {
        started: u32,
        due: u32,
        finishing: bool,
    },
    Entering(u32),
    StartUnload(u32),
    Dumping(u32),
    Restart(u32),
    /// Revisit an unsuccessful Harvest before giving up the unloading cell.
    Exhausted(u32),
    /// An exhausted worker leaves under Guard. Only reaching this destination
    /// transfers control back to the owner's idle logic.
    LeavingRefinery((i32, i32)),
    /// Traffic displaced a worker while its harvest mission was still active.
    Yielding {
        due: u32,
        destination: (i32, i32),
    },
}

/// Throttle full ore / refinery rescans while a miner is waiting.
const SCAN_PERIOD: u32 = 30;
const EMPTY_HARVEST_REVISIT: u32 = 7 * rera21_sim::battle::TICKS_PER_SECOND;
/// Default harvester `Storage` when rules do not expose a capacity field.
const DEFAULT_CAPACITY: u32 = 28;
/// Ore units collected per harvest tick while standing on a stocked cell.
const GATHER_RATE: u32 = 1;
/// No position progress for this many ticks → drop target and rescan.
const STUCK_TICKS: u32 = 90;
/// Transition through guard and search after the manual route comes to rest.
const SEARCH_AFTER_ARRIVAL: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    MovingToOre,
    /// The last stride has finished. Keep the claim and mission deadline
    /// without exposing a navigation destination or starting the cutter.
    AtOre,
    /// A competing unit took the patch. Re-scan from the reached cell on
    /// the next Harvest visit, after the drive has given up its destination.
    RescanOre,
    /// A vehicle already held the destination when the command arrived.
    /// This is a Move visit until the real goal opens or the drive settles.
    MoveToClaim,
    Harvesting,
    MovingToRefinery,
    /// On the docking tile: face engine 270° (east) before unload.
    Docking,
    Unloading,
    /// A placed or explicitly stopped guard, released by a new order.
    Stationed,
    /// The destination is gone, but a committed stride must finish.
    Stopping,
    Interrupted,
}

#[derive(Clone, Debug)]
struct Miner {
    side: u8,
    phase: Phase,
    phase_tick: u32,
    /// Accumulated credit value (profiled) or legacy unit cargo.
    cargo: u32,
    capacity: u32,
    /// Resolved once at miner creation; `None` keeps legacy gather/full rules.
    profile: Option<MinerProfile>,
    walk_rate: u32,
    idle_rate: u32,
    /// Last stationary animation sample, independent of the next cargo visit.
    shovel_time: Option<u32>,
    /// Portion count toward `profile.storage` (ignored without profile).
    loads: u32,
    /// Ore-class portion count (Riparius); settled before gems.
    ore_loads: u32,
    /// Gem-class portion count (Cruentus).
    gem_loads: u32,
    /// Exact portion values at pickup, independent of the current rules price.
    gem_credits: u32,
    target_ore: Option<(i32, i32)>,
    target_ref: Option<(i32, i32)>,
    /// Ore cell that recently failed (stuck); skipped until no alternative remains.
    skip_ore: Option<(i32, i32)>,
    last_move_tick: Option<u32>,
    last_scan_tick: Option<u32>,
    /// Last profiled gather tick (15-tick pacing); cleared on unload.
    last_gather_tick: Option<u32>,
    clock: WorkClock,
    /// The mission visit observes the drive before this step pays its last
    /// stride. Save that fact only for a visit due on the current step.
    driving_at_visit: bool,
    last_progress_tick: u32,
    last_x: i32,
    last_y: i32,
    interrupt_tick: u32,
    /// A change of owner or an exhausted patch can send a partial load home.
    /// A player command or completed delivery clears this preference.
    prefer_return: bool,
    /// Last standable ore cell this miner harvested; preferred after unload.
    last_ore: Option<(i32, i32)>,
    /// Player GatherOrder / GatherAt: keep map wait gate and pinned ore cell.
    explicit_gather: bool,
}

/// Bundles per-tick miner identity so phase helpers stay under clippy's arg limit.
#[derive(Clone, Copy)]
struct MinerStep<'a> {
    id: u32,
    tick: u32,
    pos: (i32, i32),
    side: u8,
    /// What limits the search for ore, see [`ore_sight`].
    sight: Option<&'a VisionState>,
}

/// The explored cells that a search for ore may pick from. Only a mission hides
/// ore, and only from the player. Computer houses know the whole map.
fn ore_sight<'a>(b: &Battle, vision: Option<&'a VisionState>, side: u8) -> Option<&'a VisionState> {
    vision.filter(|_| side == SIDE_PLAYER && b.is_campaign())
}

impl Miner {
    fn new(x: i32, y: i32, tick: u32, side: u8, profile: Option<MinerProfile>) -> Self {
        Self {
            side,
            phase: Phase::Idle,
            phase_tick: tick,
            cargo: 0,
            capacity: DEFAULT_CAPACITY,
            profile,
            walk_rate: 1,
            idle_rate: 0,
            shovel_time: None,
            loads: 0,
            ore_loads: 0,
            gem_loads: 0,
            gem_credits: 0,
            target_ore: None,
            target_ref: None,
            skip_ore: None,
            last_move_tick: None,
            last_scan_tick: None,
            last_gather_tick: None,
            clock: WorkClock::Ready,
            driving_at_visit: false,
            last_progress_tick: tick,
            last_x: x,
            last_y: y,
            interrupt_tick: 0,
            prefer_return: false,
            last_ore: None,
            explicit_gather: false,
        }
    }

    /// An unloaded truck can revisit its last deposit even when a
    /// vehicle is standing on it. This is not a fresh resource claim.
    fn returning_to_patch(&self, cell: (i32, i32)) -> bool {
        self.profile.is_some() && self.is_empty() && self.last_ore == Some(cell)
    }

    fn is_full(&self) -> bool {
        match self.profile {
            Some(p) => self.loads >= p.storage,
            None => self.cargo >= self.capacity,
        }
    }

    /// Start Enter before its movement/berth checks. A turn may be opened
    /// before house decisions or by a new mission in the economy pass.
    fn visit_enter(&mut self, b: &mut Battle, tick: u32, rate: u32) {
        if matches!(self.clock, WorkClock::EnterVisit { started, .. } if started == tick)
            || matches!(self.clock, WorkClock::Entering(due) if tick < due)
        {
            return;
        }
        self.clock = WorkClock::EnterVisit {
            started: tick,
            due: tick.saturating_add(b.next_mission_interval(rate)),
            finishing: self.clock == WorkClock::FinishingDrive,
        };
    }

    /// Finish a cut before handing off to Enter. Both a full hold and an
    /// exhausted patch with a partial load leave on the same mission cadence.
    fn finish_cut(&mut self, tick: u32) {
        if matches!(self.clock, WorkClock::Cutting(_)) {
            self.clock = WorkClock::LeavingPatch(tick.saturating_add(1));
        }
        self.prefer_return = !self.is_empty();
        self.phase = Phase::Idle;
        self.target_ore = None;
        self.last_scan_tick = None;
    }

    fn contact_range(&self, rules: &Rules) -> u32 {
        self.profile
            .filter(|p| p.teleporter)
            .map_or(rules.harvester_too_far, |p| p.max_recall)
    }

    fn visit_return(&mut self, b: &mut Battle, rules: &Rules, tick: u32) {
        if matches!(self.clock, WorkClock::SeekingBerth(due) if tick >= due) {
            let wait = b.next_mission_interval(rules.general.harvest_ticks);
            self.clock = WorkClock::SeekingBerth(tick.saturating_add(wait));
            return;
        }
        if matches!(self.clock, WorkClock::LeavingPatch(due) if tick >= due) {
            // Draw the delay on the next Harvest visit, in mission order.
            let wait = b.next_mission_interval(rules.general.harvest_ticks);
            self.clock = WorkClock::Returning(tick.saturating_add(wait).saturating_add(1));
        }
    }

    fn visit_unload(&mut self, b: &mut Battle, rules: &Rules, tick: u32) {
        match self.clock {
            WorkClock::StartUnload(first) if tick >= first => {
                let rate = b.next_mission_interval(rules.general.unload_ticks);
                let stages = rules.general.harvester_dump_ticks.saturating_add(1);
                self.clock = WorkClock::Dumping(tick.saturating_add(rate.max(stages)));
            }
            WorkClock::Dumping(due) if tick > due && self.is_empty() => {
                let rate = b.next_mission_interval(rules.general.harvest_ticks);
                self.clock = WorkClock::Restart(tick.saturating_add(rate));
            }
            _ => {}
        }
    }

    fn release_job(&mut self, tick: u32) {
        self.interrupt_tick = tick;
        self.last_ore = None;
        self.target_ore = None;
        self.target_ref = None;
        self.skip_ore = None;
        self.last_move_tick = None;
        self.clock = WorkClock::Ready;
        self.driving_at_visit = false;
        self.prefer_return = false;
        self.explicit_gather = false;
    }

    fn guard_after_harvest(&mut self, b: &mut Battle, id: u32, rate: u32) {
        self.release_job(b.tick_count());
        self.phase = Phase::Stationed;
        self.clock = WorkClock::PlacedGuard;
        self.last_scan_tick = None;
        b.start_worker_guard(id, rate);
    }

    fn resume_due(&self, tick: u32) -> bool {
        match (self.phase, self.clock) {
            (Phase::Interrupted, _) => {
                tick.saturating_sub(self.interrupt_tick) >= SEARCH_AFTER_ARRIVAL
            }
            (Phase::Idle, WorkClock::Restart(due)) => tick >= due,
            _ => false,
        }
    }

    fn may_seek_ore(&self) -> bool {
        self.is_empty() || (self.profile.is_some() && !self.is_full() && !self.prefer_return)
    }

    fn is_empty(&self) -> bool {
        self.cargo == 0 && self.ore_loads == 0 && self.gem_loads == 0
    }

    fn clear_cargo(&mut self) {
        self.cargo = 0;
        self.loads = 0;
        self.ore_loads = 0;
        self.gem_loads = 0;
        self.gem_credits = 0;
    }

    fn add_portion(&mut self, kind: ResourceKind, credits: u32) {
        self.cargo = self.cargo.saturating_add(credits);
        self.loads = self.loads.saturating_add(1);
        match kind {
            ResourceKind::Ore => self.ore_loads = self.ore_loads.saturating_add(1),
            ResourceKind::Gem => {
                self.gem_loads = self.gem_loads.saturating_add(1);
                self.gem_credits = self.gem_credits.saturating_add(credits);
            }
        }
    }

    /// Next resource class to settle (ore before gem); returns (kind, credit).
    fn next_bail(&self) -> Option<(ResourceKind, u32)> {
        if self.ore_loads > 0 {
            return Some((
                ResourceKind::Ore,
                self.cargo.saturating_sub(self.gem_credits),
            ));
        }
        if self.gem_loads > 0 {
            return Some((ResourceKind::Gem, self.gem_credits));
        }
        if self.cargo > 0 {
            // Legacy untyped cargo: settle as one lump.
            return Some((ResourceKind::Ore, self.cargo));
        }
        None
    }

    /// Remove one settled class (or all legacy cargo when loads are zero).
    fn take_bail(&mut self, kind: ResourceKind, credit: u32) {
        match kind {
            ResourceKind::Ore if self.ore_loads > 0 => {
                let n = self.ore_loads;
                self.ore_loads = 0;
                self.loads = self.loads.saturating_sub(n);
                self.cargo = self.cargo.saturating_sub(credit);
            }
            ResourceKind::Gem if self.gem_loads > 0 => {
                let n = self.gem_loads;
                self.gem_loads = 0;
                self.gem_credits = 0;
                self.loads = self.loads.saturating_sub(n);
                self.cargo = self.cargo.saturating_sub(credit);
            }
            _ => {
                self.clear_cargo();
            }
        }
    }
}

/// Per-session ore stockpile and harvester AI.
pub(super) struct Harvest {
    field: OreField,
    mineral_rules: minerals::Settings,
    ore_twinkle: Option<minerals::OreTwinkle>,
    smoke: smoke::Smoke,
    docks: DockBook,
    slaves: SlaveYard,
    roster: Roster,
    /// Active miner state by unit id (sorted iteration). All sides share this
    /// map; player / computer tick paths each advance only their miners once.
    miners: BTreeMap<u32, Miner>,
    /// The filtered BTreeMap traversal preserves id order for dock priority.
    scratch_ids: Vec<u32>,
    /// Stale dock reservations collected before clearing the corresponding miners.
    scratch_sync: Vec<(u32, i32, i32, u8)>,
    /// Computer miners, with their sides, that found no ore in this pass.
    vain_searches: Vec<(u32, u8)>,
}

impl Default for Harvest {
    fn default() -> Self {
        Self::new(&[])
    }
}

impl Harvest {
    /// The commanded destination survives a temporary queue cell or approach turn.
    #[cfg(test)]
    pub(super) fn order_target(&self, id: u32) -> Option<super::OrderTarget> {
        self.order_target_for(id, SIDE_PLAYER)
    }

    pub(super) fn order_target_for(&self, id: u32, side: u8) -> Option<super::OrderTarget> {
        let miner = self.miners.get(&id)?;
        if miner.side != side {
            return None;
        }
        match miner.phase {
            Phase::MovingToOre => {
                let (x, y) = miner.target_ore?;
                Some(super::OrderTarget::Move { x, y })
            }
            Phase::MovingToRefinery | Phase::Docking => {
                let target = self.docks.pad_id(miner.target_ref?, miner.side)?;
                Some(super::OrderTarget::Approach { target })
            }
            _ => None,
        }
    }

    pub(super) fn presentation(&self, id: u32, tick: u32) -> Option<super::MinerView> {
        let m = self.miners.get(&id)?;
        let capacity = m.profile.map_or(m.capacity, |p| p.storage);
        Some(super::MinerView {
            ore: if m.profile.is_some() {
                m.ore_loads
            } else {
                m.cargo
            },
            gems: if m.profile.is_some() { m.gem_loads } else { 0 },
            capacity,
            gathering: (m.phase == Phase::Harvesting).then(|| tick.saturating_sub(m.phase_tick)),
            unloading: m.phase == Phase::Unloading,
        })
    }

    /// Build from start payload `ore: [[x, y, amount], ...]`. Non-positive amounts ignored.
    pub(super) fn new(ore: &[[i32; 3]]) -> Self {
        Self {
            field: OreField::from_start(ore),
            mineral_rules: minerals::Settings::default(),
            ore_twinkle: None,
            smoke: smoke::Smoke::default(),
            docks: DockBook::default(),
            slaves: SlaveYard::default(),
            roster: Roster::default(),
            miners: BTreeMap::new(),
            scratch_ids: Vec::new(),
            scratch_sync: Vec::new(),
            vain_searches: Vec::new(),
        }
    }

    /// An empty miner that finds no ore tells its house that ore is short.
    pub(super) fn drain_vain_searches(&mut self) -> impl Iterator<Item = (u32, u8)> + '_ {
        self.vain_searches.drain(..)
    }

    /// Tag gem cells that currently hold stock; others are ignored.
    pub(super) fn with_gems(mut self, cells: &[[i32; 2]]) -> Self {
        self.field = self.field.with_gems(cells);
        self
    }

    /// Only skirmish computer seats supply a virtual purifier count.
    pub(super) fn set_virtual_purifiers(&mut self, side: u8, count: u32) {
        self.docks.virtual_purifiers[usize::from(side)] = count;
    }

    /// Campaign actions 85/86 / Basic growth gates.
    pub(super) fn set_growth_flags(&mut self, tiberium: bool, vein: bool) {
        self.field.set_growth_flags(tiberium, vein);
    }

    pub(super) fn worker_animation(&self, b: &Battle, id: u32) -> Option<(bool, u32)> {
        self.slaves.animation(b, id)
    }

    pub(super) fn flush_crew_morphs(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        factory: &mut super::factory::Factory,
        meta: &mut HashMap<u32, UnitMeta>,
    ) {
        self.slaves.flush_morphs(b, rules, factory, meta);
    }

    /// One economy pass over every miner and slave crew. New slaves enter `meta`
    /// and take ids from `next_id`. Player miners pay the player ledger. Computer
    /// miners pay the controlling house or skirmish seat.
    pub(super) fn tick_with_slaves(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &mut HashMap<u32, UnitMeta>,
        next_id: &mut u32,
        mut income: OreIncome<'_>,
        vision: Option<&VisionState>,
    ) {
        let tick = self.prepare(b, rules, meta);

        self.scratch_ids.clear();
        self.scratch_ids.extend(
            self.miners
                .iter()
                .filter(|(_, m)| m.side == SIDE_PLAYER)
                .map(|(&id, _)| id),
        );
        for i in 0..self.scratch_ids.len() {
            let id = self.scratch_ids[i];
            let _ = self.tick_miner(b, rules, meta, id, tick, vision);
        }
        self.docks.flush_pass_releases();
        self.scratch_ids.clear();
        self.scratch_ids.extend(
            self.miners
                .iter()
                .filter(|(_, m)| m.side != SIDE_PLAYER && b.mining_side(m.side))
                .map(|(&id, _)| id),
        );
        for i in 0..self.scratch_ids.len() {
            let id = self.scratch_ids[i];
            let gained = self.tick_miner(b, rules, meta, id, tick, vision);
            if gained == 0 {
                continue;
            }
            let side = self.miners.get(&id).map(|m| m.side).unwrap_or(SIDE_ENEMY);
            income.credit(b, id, side, gained);
        }
        self.docks.flush_pass_releases();
        b.finish_recall_bites();
        let mut pass = OrePass {
            field: &mut self.field,
            docks: &self.docks,
            smoke: &mut self.smoke,
            income,
            vision,
        };
        self.slaves
            .tick_spawn(&mut LiveBattle::new(b, rules, meta, next_id), &mut pass);
    }

    /// A player order temporarily owns these workers.
    pub(super) fn interrupt(&mut self, ids: &[u32], tick: u32) {
        let mut ordered = ids.to_vec();
        ordered.sort_unstable();
        ordered.dedup();
        self.interrupt_ordered(&ordered, tick);
    }

    /// Stop cancels a worker's destination immediately. Harvest switches to
    /// Guard now, while an outstanding Move keeps its clock until arrival.
    pub(super) fn stop(&mut self, b: &mut Battle, ordered: &[u32], guard_ticks: u32) {
        self.slaves.interrupt(ordered);
        for &id in ordered {
            self.docks.release_all_for(id);
            let Some(miner) = self.miners.get_mut(&id) else {
                continue;
            };
            let clock = miner.clock;
            let guarding = matches!(miner.phase, Phase::Stationed | Phase::Stopping);
            let moving = b.worker_in_transit(id);
            miner.release_job(b.tick_count());
            miner.phase = if moving {
                Phase::Stopping
            } else {
                Phase::Stationed
            };
            if moving && matches!(clock, WorkClock::PlayerMove(_)) {
                miner.clock = clock;
            } else if !guarding {
                b.start_worker_guard(id, guard_ticks);
            }
        }
    }

    pub(super) fn interrupt_ordered(&mut self, ordered: &[u32], tick: u32) {
        self.slaves.interrupt(ordered);
        for &id in ordered {
            self.docks.release_all_for(id);
            if let Some(miner) = self.miners.get_mut(&id) {
                miner.release_job(tick);
                miner.phase = Phase::Interrupted;
            }
        }
    }

    /// A player can hand a miner back to the field without choosing a cell.
    /// Let the regular Harvest visit choose ore or a compatible refinery.
    pub(super) fn search_ordered(&mut self, ordered: &[u32], tick: u32) {
        for &id in ordered {
            let Some(miner) = self.miners.get_mut(&id) else {
                continue;
            };
            // Repeated orders while cutting must not postpone the next load.
            if miner.phase == Phase::Harvesting && !miner.is_full() {
                continue;
            }
            // Once dumping starts, the truck owns the berth through the
            // final empty stage. Unload already hands it back to Harvest.
            if matches!(miner.clock, WorkClock::Dumping(_)) {
                continue;
            }
            self.docks.release_all_for(id);
            miner.release_job(tick);
            miner.phase = Phase::Idle;
            miner.clock = WorkClock::Restart(tick.saturating_add(1));
            miner.last_scan_tick = None;
            miner.last_progress_tick = tick;
        }
    }

    /// Check the berth from the physical position before advancing the drive.
    /// The mission visit later in this tick owns the next timer roll.
    fn dispatch_return_route(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        step: MinerStep,
    ) {
        let MinerStep {
            id,
            side,
            pos,
            tick,
            ..
        } = step;
        let m = &self.miners[&id];
        let Some(profile) = m.profile else { return };
        let entering = matches!(m.clock, WorkClock::Returning(_));
        if entering && profile.teleporter {
            if m.target_ref.is_some() {
                b.end_worker_approach(id);
            }
            return;
        }
        if entering
            && (m.is_empty() || b.worker_order_active(id) || self.docks.forced_pad(id).is_some())
        {
            return;
        }
        let was_seeking = matches!(m.clock, WorkClock::SeekingBerth(_));
        if was_seeking {
            self.miners.get_mut(&id).unwrap().clock = WorkClock::LeavingPatch(tick);
        }
        let Some(anchor) = self.find_pad(rules, meta, pos, side, id) else {
            return;
        };
        let Some(pad) = self.docks.pad_id(anchor, side) else {
            return;
        };
        if !b.has_refinery_dock(pad)
            || b.is_warped(pad)
            || b.buildup(pad).is_some()
            || super::unit_by_sorted_id(b.units(), pad)
                .is_none_or(|u| u.hp <= 0 || u.side != side || (u.x, u.y) != anchor)
        {
            return;
        }

        // A conventional truck keeps its current navigation until arrival.
        // A teleporter can contact the building during that crossing.
        let driving = was_seeking && b.worker_move_active(id, false);
        let in_range = b.refinery_in_range(id, pad, self.miners[&id].contact_range(rules));
        if !entering && in_range && (profile.teleporter || !driving) {
            return;
        }
        let berth = self.docks.footprint_at(rules, meta, anchor, side, id);
        if entering {
            // A truck starts steering on the first Enter visit. Leave occupied
            // berths and stale destinations to the normal queue/retry logic.
            let tile = docking_tile(berth);
            if !in_range
                || !self.docks.exact_dock(anchor)
                || tile == pos
                || docking_tile_blocked(b, tile.0, tile.1, id)
                || !self.docks.try_reserve(anchor, id)
            {
                return;
            }
            let m = self.miners.get_mut(&id).unwrap();
            m.phase = Phase::MovingToRefinery;
            m.target_ref = Some(anchor);
            m.last_move_tick = None;
            m.last_progress_tick = tick;
            m.last_scan_tick = Some(tick);
            m.clock = WorkClock::Entering(tick);
            self.maybe_move(b, id, tick, tile.0, tile.1);
            return;
        }
        let m = self.miners.get_mut(&id).unwrap();
        m.clock = WorkClock::SeekingBerth(tick);
        m.target_ref = Some(anchor);
        if driving || (!profile.teleporter && b.refinery_in_range(id, pad, 3)) {
            return;
        }
        if let Some((qx, qy)) = find_queue_cell(b, berth, pos)
            && (qx, qy) != pos
        {
            self.maybe_move(b, id, tick, qx, qy);
        }
    }

    /// A resumed search and a cutter exhausting its patch both issue their
    /// next destination before the drive runs. The cutting deadline advances
    /// with each portion, so the economy pass cannot take that portion twice.
    pub(super) fn dispatch_harvest_routes(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        vision: Option<&VisionState>,
        ore_short: impl Fn(Option<u32>, u8) -> bool,
    ) {
        let tick = b.tick_count().saturating_add(1);
        self.scratch_ids.clear();
        self.scratch_ids
            .extend(self.miners.iter_mut().filter_map(|(&id, m)| {
                if b.in_chrono_transition(id) {
                    return None;
                }
                if m.phase == Phase::Stationed && m.clock == WorkClock::PlacedGuard {
                    if b.prepare_placed_miner_guard(id, |world, computer| {
                        if computer {
                            !ore_short(world.mission_house(id), m.side)
                                && self.docks.owns_mining_dock(world, rules, meta, id, m.side)
                        } else {
                            m.profile.is_some_and(|p| p.teleporter)
                                && (self.docks.next_to_refinery(world, id)
                                    || (m.is_full() && world.worker_in_transit(id)))
                        }
                    }) {
                        // Guard queues Harvest. Search starts on its next turn.
                        m.phase = Phase::Idle;
                        m.clock = WorkClock::Restart(tick.saturating_add(1));
                    }
                    return None;
                }
                // Mission timers and movement finish in different passes. A timer
                // expiring on the last stride must observe the incoming drive.
                m.driving_at_visit = match (m.phase, m.clock) {
                    (Phase::MovingToOre, WorkClock::Search(due)) if due <= tick => {
                        b.worker_in_transit(id)
                    }
                    (Phase::MoveToClaim, WorkClock::PlayerMove(due)) if due <= tick => {
                        b.worker_move_active(id, true)
                    }
                    _ => false,
                };
                if let Some(cell) = m.target_ore
                    && (m.phase == Phase::MoveToClaim
                        || (m.phase == Phase::MovingToOre
                            && (matches!(m.clock, WorkClock::Cutting(_))
                                || m.returning_to_patch(cell))))
                {
                    b.prepare_mining_approach(id, cell);
                }
                let cutting = m.phase == Phase::Harvesting
                    && !m.is_full()
                    && matches!(m.clock, WorkClock::Cutting(due) if tick >= due);
                let returning = m.phase == Phase::Idle
                    && !m.may_seek_ore()
                    && matches!(m.clock, WorkClock::LeavingPatch(due) | WorkClock::SeekingBerth(due)
                    | WorkClock::Returning(due) if tick >= due);
                (cutting
                    || returning
                    || m.phase == Phase::RescanOre
                    || (m.resume_due(tick) && m.may_seek_ore()))
                .then_some(id)
            }));
        for i in 0..self.scratch_ids.len() {
            let id = self.scratch_ids[i];
            let Some(unit) = super::unit_by_sorted_id(b.units(), id).copied() else {
                continue;
            };
            let side = unit.side;
            if unit.hp <= 0
                || self.miners.get(&id).is_none_or(|m| m.side != side)
                || (side != SIDE_PLAYER && !b.mining_side(side))
            {
                continue;
            }
            let step = MinerStep {
                id,
                tick,
                pos: (unit.x, unit.y),
                side,
                sight: ore_sight(b, vision, side),
            };
            if self.miners[&id].phase == Phase::Idle && !self.miners[&id].may_seek_ore() {
                self.dispatch_return_route(b, rules, meta, step);
                continue;
            }
            if b.worker_order_active(id) {
                continue;
            }
            if self.miners[&id].phase == Phase::RescanOre {
                if self.after_empty_cell(b, rules, meta, step, true)
                    && self.miners[&id].phase == Phase::MovingToOre
                {
                    self.drive_to_ore(b, rules, step);
                }
                continue;
            }
            if self.miners[&id].phase == Phase::Harvesting {
                if self.miners[&id].target_ore == Some(step.pos)
                    && self.field.map_prices.contains_key(&step.pos)
                    && self.gather(b, rules, meta, step)
                    && self.miners[&id].phase == Phase::MovingToOre
                {
                    self.drive_to_ore(b, rules, step);
                }
                continue;
            }
            let Some(target) = self.select_patch(b, step, rules.general.mineral.long_scan) else {
                continue;
            };
            if let Some(miner) = self.miners.get_mut(&id) {
                miner.clock = WorkClock::Ready;
                miner.last_scan_tick = Some(tick);
            }
            if target != step.pos {
                self.maybe_move(b, id, tick, target.0, target.1);
            }
        }
        // The worker's Enter visit is split across the movement and economy
        // passes. A passenger due this turn must see its result first.
        b.prepare_recall_bites(|id| {
            self.miners.get(&id).is_some_and(|m| {
                m.profile.is_some_and(|p| p.teleporter && p.max_recall > 0)
                    && match (m.phase, m.clock) {
                        (Phase::Idle, WorkClock::Returning(due)) => {
                            tick >= due && !m.may_seek_ore()
                        }
                        (Phase::MovingToRefinery, WorkClock::Ready) => true,
                        _ => false,
                    }
            })
        });
    }

    /// Player GatherOrder / OrderEffect::GatherAt: pin ore cell and resume mining.
    pub(super) fn gather_at(&mut self, b: &mut Battle, ids: &[u32], x: i32, y: i32, tick: u32) {
        if !b.power_in_bounds(x, y) {
            return;
        }
        for &id in ids {
            self.docks.release_all_for(id);
            let Some(miner) = self.miners.get_mut(&id) else {
                continue;
            };
            b.resume_worker_harvest(id);
            if miner.profile.is_some() && b.another_vehicle_on_ore(id, x, y) {
                miner.release_job(tick);
                miner.phase = Phase::MoveToClaim;
                miner.target_ore = Some((x, y));
                miner.last_progress_tick = tick;
                continue;
            }
            miner.phase = Phase::MovingToOre;
            miner.target_ore = Some((x, y));
            miner.last_ore = None;
            miner.target_ref = None;
            miner.skip_ore = None;
            // The simulation already submitted the designated cell for this
            // order. A second Move here would reset the active drive segment.
            miner.last_move_tick = Some(tick);
            // A new destination during a live cut keeps the Harvest mission
            // active. A stationary guard or ordinary Move starts a new search.
            if !matches!(miner.clock, WorkClock::Cutting(_)) {
                miner.clock = WorkClock::Ready;
            }
            miner.interrupt_tick = tick;
            miner.explicit_gather = true;
            miner.prefer_return = false;
            miner.last_progress_tick = tick;
        }
    }

    /// Player DockOrder on a refinery: force return to that pad.
    pub(super) fn dock_at(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        commands: &[(u32, u32)],
        tick: u32,
    ) {
        if commands.is_empty() {
            return;
        }
        // One live index per command batch, including multi-miner returns.
        self.roster.refresh(b, rules, meta);
        self.docks.rebuild_index(b, &self.roster);
        for &(id, dock_unit) in commands {
            let side = match self.miners.get(&id) {
                Some(m) => m.side,
                None => continue,
            };
            let Some(pad) = super::unit_by_sorted_id(b.units(), dock_unit) else {
                continue;
            };
            let anchor = (pad.x, pad.y);
            if !self.docks.force_pad(b, rules, meta, id, side, anchor) {
                continue;
            }
            self.docks.release_for(id);
            if let Some(miner) = self.miners.get_mut(&id) {
                miner.target_ref = Some(anchor);
                miner.target_ore = None;
                miner.phase = Phase::MovingToRefinery;
                miner.prefer_return = true;
                miner.explicit_gather = false;
                miner.last_move_tick = None;
                // Enter visits a moving worker before the locomotor finishes
                // its committed stride. Recall cannot use that stride's final
                // visit, even though the economy runs after movement.
                miner.clock = if miner
                    .profile
                    .is_some_and(|p| p.teleporter && p.max_recall > 0)
                    && b.worker_in_transit(id)
                {
                    WorkClock::FinishingDrive
                } else {
                    WorkClock::Ready
                };
                miner.last_progress_tick = tick;
                miner.interrupt_tick = tick;
            }
        }
    }

    /// Cells fully drained this session, sorted by (x, y).
    pub(super) fn depleted_cells(&self) -> impl ExactSizeIterator<Item = [i32; 2]> + '_ {
        self.field.depleted.iter().map(|&(x, y)| [x, y])
    }

    #[cfg(test)]
    fn depleted(&self) -> Vec<[i32; 2]> {
        self.depleted_cells().collect()
    }

    pub(super) fn replace_map_ore(&mut self, battle: &mut Battle, cells: &[[i32; 4]]) {
        for &(x, y) in self.field.map_prices.keys() {
            battle.set_mineral_present(x, y, false);
        }
        self.field.set_map_ore(cells);
        for &[x, y, _, _] in cells {
            battle.set_mineral_present(x, y, true);
        }
    }

    #[cfg(test)]
    fn set_map_ore(&mut self, cells: &[[i32; 4]]) {
        self.field.set_map_ore(cells);
    }

    /// Incremental map-ore upsert for the session main loop.
    /// Only listed cells change; neighbors keep stock / prices / dirty state.
    pub(super) fn refresh_map_ore(&mut self, battle: &mut Battle, cells: &[[i32; 4]]) {
        self.field.refresh_map_ore(cells);
        for &[x, y, data, _] in cells {
            battle.set_mineral_present(x, y, data >= 0);
        }
    }

    /// Publish map-ore cell changes since the last drain.
    pub(super) fn drain_ore_updates(&mut self, apply: impl FnMut(i32, i32, Option<u8>)) {
        self.field.drain_updates(apply);
    }

    /// Sale / unspawn: release slave crew from a master (FreeSlaves).
    pub(super) fn release_slave_master(&mut self, b: &mut Battle, master_id: u32) {
        self.slaves.release_master(b, master_id);
    }

    /// NotifySell / structure removal: undock pad holders, clear forced returns,
    /// and FreeSlaves for Enslaves masters (DockTrait.onSell + SlaveMinerTrait).
    /// Call while the building id is still in the roster so the anchor resolves.
    pub(super) fn release_sold(&mut self, b: &mut Battle, building_id: u32) {
        let Some(unit) = super::unit_by_sorted_id(b.units(), building_id).copied() else {
            self.release_slave_master(b, building_id);
            return;
        };
        let anchor = (unit.x, unit.y);
        // Drop the single ore-dock hold at this pad (baseline undockUnit).
        if let Some(miner_id) = self.docks.holders.remove(&anchor) {
            self.docks.clear_force(miner_id);
            if let Some(miner) = self.miners.get_mut(&miner_id)
                && miner.target_ref == Some(anchor)
            {
                miner.target_ref = None;
                if matches!(
                    miner.phase,
                    Phase::MovingToRefinery | Phase::Docking | Phase::Unloading
                ) {
                    miner.phase = if miner.is_empty() {
                        Phase::Idle
                    } else {
                        Phase::MovingToRefinery
                    };
                }
            }
        }
        // Clear forced DockOrder pins aimed at this pad.
        self.scratch_ids.clear();
        for (&miner_id, &pad) in self.docks.forced.iter() {
            if pad == anchor {
                self.scratch_ids.push(miner_id);
            }
        }
        for i in 0..self.scratch_ids.len() {
            let id = self.scratch_ids[i];
            self.docks.clear_force(id);
            if let Some(miner) = self.miners.get_mut(&id)
                && miner.target_ref == Some(anchor)
            {
                miner.target_ref = None;
            }
        }
        // Miners mid-return to this pad: drop the lock so they reacquire next tick.
        self.scratch_ids.clear();
        self.scratch_ids.extend(
            self.miners
                .iter()
                .filter(|(_, m)| m.target_ref == Some(anchor))
                .map(|(&id, _)| id),
        );
        for i in 0..self.scratch_ids.len() {
            let id = self.scratch_ids[i];
            if let Some(miner) = self.miners.get_mut(&id) {
                miner.target_ref = None;
            }
        }
        self.release_slave_master(b, building_id);
    }
}

impl Harvest {
    fn reap_dead(&mut self, b: &Battle) {
        // Sorted roster: binary lookup per miner — reuse scratch, no fresh id Vec.
        let units = b.units();
        self.scratch_ids.clear();
        self.scratch_ids.extend(self.miners.keys().copied());
        self.miners
            .retain(|id, _| matches!(super::unit_by_sorted_id(units, *id), Some(u) if u.hp > 0));
        for i in 0..self.scratch_ids.len() {
            let id = self.scratch_ids[i];
            if !self.miners.contains_key(&id) {
                self.docks.release_for(id);
            }
        }
    }

    /// Mind-control / release: adopt `Unit.side`, drop ore/refinery targets, keep cargo.
    fn reconcile_sides(&mut self, b: &Battle) {
        // Sorted roster: side by id binary search — reuse scratch for transfers.
        let units = b.units();
        self.scratch_ids.clear();
        for (id, miner) in self.miners.iter_mut() {
            let Some(unit) = super::unit_by_sorted_id(units, *id) else {
                continue;
            };
            if unit.hp <= 0 {
                continue;
            }
            let unit_side = unit.side;
            if miner.side == unit_side {
                continue;
            }
            apply_owner_change(miner, unit_side);
            self.scratch_ids.push(*id);
        }
        for i in 0..self.scratch_ids.len() {
            let id = self.scratch_ids[i];
            self.docks.release_for(id);
        }
    }

    /// Keep registration and income order independent of roster layout. Master
    /// loss can release units, so take the type snapshot only after that pass.
    fn prepare(&mut self, b: &mut Battle, rules: &Rules, meta: &HashMap<u32, UnitMeta>) -> u32 {
        let tick = b.tick_count();
        self.reap_dead(b);
        self.reconcile_sides(b);
        if !self.minerals_configured() {
            self.field
                .tick_growth(b, tick, rules.mineral_growth_interval());
        }
        self.slaves.reap(b, tick);
        self.roster.refresh(b, rules, meta);
        self.slaves.sync(b, rules, &self.roster);
        self.register_miners(b, rules, meta, tick, |_, side| side == SIDE_PLAYER);
        self.register_miners(b, rules, meta, tick, |_, side| side != SIDE_PLAYER);
        self.docks.rebuild_index(b, &self.roster);
        self.docks
            .reap_forced(rules, meta, |id| self.miners.get(&id).map(|m| m.side));
        self.reap_stale_dock_holders(rules, meta);
        tick
    }

    fn register_miners(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        tick: u32,
        include: impl Fn(u32, u8) -> bool,
    ) {
        for &(slot, role) in &self.roster.rows {
            if !role.miner {
                continue;
            }
            let unit = b.units()[slot];
            if !include(unit.id, unit.side) || !b.mining_side(unit.side) {
                continue;
            }
            if let std::collections::btree_map::Entry::Vacant(entry) = self.miners.entry(unit.id) {
                let definition = meta
                    .get(&unit.id)
                    .and_then(|m| m.type_id.as_deref())
                    .and_then(|type_id| rules.miner_definition(type_id));
                let mut miner = Miner::new(
                    unit.x,
                    unit.y,
                    tick,
                    unit.side,
                    definition.map(|d| d.profile),
                );
                if let Some(d) = definition {
                    miner.walk_rate = d.walk_rate;
                    miner.idle_rate = d.idle_rate;
                }
                // A tick-zero mission may precede the first economy pass.
                if b.inventory_mission(unit.id) == Some(rera21_sim::battle::RecruitMission::Hunt) {
                    miner.phase = Phase::Interrupted;
                }
                entry.insert(miner);
                // Armed ore trucks must not take skirmish map-wide auto-attack.
                b.set_worker(unit.id, true);
            }
        }
    }

    /// Accept player commands immediately. Placed opposing sentries must
    /// also be known before the first object pass, even with no Harvest order.
    pub(super) fn bind_player_miners(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        guarding: &[u32],
    ) {
        self.roster.refresh(b, rules, meta);
        let mut sorted;
        let guarding = if guarding.is_sorted() {
            guarding
        } else {
            sorted = guarding.to_vec();
            sorted.sort_unstable();
            &sorted
        };
        self.register_miners(b, rules, meta, b.tick_count(), |id, side| {
            side == SIDE_PLAYER || guarding.binary_search(&id).is_ok()
        });
        for id in guarding {
            if let Some(miner) = self.miners.get_mut(id)
                && miner.phase != Phase::Interrupted
            {
                miner.phase = Phase::Stationed;
                miner.clock = WorkClock::PlacedGuard;
            }
        }
        if !guarding.is_empty() {
            self.docks.rebuild_index(b, &self.roster);
        }
    }

    /// A placed Harvest order must be ready for the first movement pass.
    /// Only registered workers can act on the order. New player commands
    /// replace this deadline in the same way as a post-unload restart.
    pub(super) fn start_harvesting(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        orders: &[u32],
    ) {
        let tick = b.tick_count();
        self.register_miners(b, rules, meta, tick, |_, side| side != SIDE_PLAYER);
        self.docks.rebuild_index(b, &self.roster);
        for id in orders {
            let Some(miner) = self.miners.get_mut(id) else {
                b.wait_for_harvest(*id);
                continue;
            };
            if miner.phase == Phase::Idle {
                // A map house cannot dispatch its placed harvester to
                // another house's refinery, even on a shared tactical side.
                if b.mission_house(*id).is_some()
                    && !self.docks.owns_mining_dock(b, rules, meta, *id, miner.side)
                {
                    miner.phase = Phase::Stationed;
                    miner.clock = WorkClock::PlacedGuard;
                    b.scenario_ground_guard(*id, rules.general.guard_ground_ticks);
                } else {
                    miner.clock = WorkClock::Restart(tick.saturating_add(1));
                }
            }
        }
    }

    /// Visit existing missions in unit order, before the houses. The cached
    /// dock index is rebuilt later by prepare(), so verify its live identity
    /// and readiness here. A drive may already have claimed its berth.
    /// Payment remains in the economy pass.
    pub(super) fn visit_missions(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
    ) {
        let tick = b.tick_count();
        self.scratch_ids.clear();
        self.scratch_ids.extend(self.miners.keys().copied());
        for i in 0..self.scratch_ids.len() {
            let id = self.scratch_ids[i];
            let Some(unit) = super::unit_by_sorted_id(b.units(), id).copied() else {
                continue;
            };
            let Some(miner) = self.miners.get_mut(&id) else {
                continue;
            };
            let side = unit.side;
            if unit.hp <= 0 || side != miner.side || (side != SIDE_PLAYER && !b.mining_side(side)) {
                continue;
            }
            if b.in_chrono_transition(id) {
                miner.shovel_time = None;
                continue;
            }
            // Even a stationary miner can animate between two mission visits.
            miner.shovel_time = b.advance_worker_animation(id, miner.walk_rate, miner.idle_rate);
            if miner.phase == Phase::Idle {
                miner.visit_return(b, rules, tick);
                if !matches!(miner.clock, WorkClock::Returning(due) if tick >= due)
                    || miner.may_seek_ore()
                    || !miner
                        .profile
                        .is_some_and(|p| p.teleporter && p.max_recall > 0)
                    || self.docks.forced_pad(id).is_some()
                {
                    continue;
                }
            }
            if miner.phase == Phase::Harvesting {
                continue;
            }
            let step = MinerStep {
                id,
                tick,
                pos: (unit.x, unit.y),
                side,
                // No visit in this pass searches for ore.
                sight: None,
            };
            if miner.phase == Phase::MoveToClaim {
                let moving = matches!(miner.clock, WorkClock::PlayerMove(_));
                if miner.driving_at_visit || b.worker_move_active(id, moving) {
                    if !matches!(miner.clock, WorkClock::PlayerMove(due) if tick < due) {
                        let period = b.next_mission_interval(rules.general.move_ticks);
                        miner.clock = WorkClock::PlayerMove(tick.saturating_add(period));
                    }
                } else if miner.target_ore == Some(step.pos) {
                    // An actual arrival follows the ordinary player drive
                    // handoff. A stop short of it must not start a new search.
                    miner.release_job(tick);
                    miner.phase = Phase::Interrupted;
                } else if !matches!(miner.clock, WorkClock::PlayerMove(due) if tick < due) {
                    miner.release_job(tick);
                    miner.phase = Phase::Stationed;
                    b.start_worker_guard(id, rules.general.guard_ground_ticks);
                }
                continue;
            }
            if miner.phase == Phase::Interrupted
                || (miner.phase == Phase::Stopping
                    && matches!(miner.clock, WorkClock::PlayerMove(_)))
            {
                // A player drive replaces Harvest, but keeps visiting Move
                // while the route is owned by the player. The same order
                // cannot be visited again in the economy pass.
                let moving = matches!(miner.clock, WorkClock::PlayerMove(_));
                if !b.worker_move_active(id, moving) {
                    miner.clock = WorkClock::Ready;
                    if miner.phase == Phase::Stopping {
                        miner.phase = Phase::Stationed;
                        b.start_worker_guard(id, rules.general.guard_ground_ticks);
                    }
                } else if !matches!(miner.clock, WorkClock::PlayerMove(due) if tick < due) {
                    let period = b.next_mission_interval(rules.general.move_ticks);
                    miner.clock = WorkClock::PlayerMove(tick.saturating_add(period));
                }
                continue;
            }
            if matches!(miner.phase, Phase::Stationed | Phase::Stopping) {
                if miner.clock != WorkClock::PlacedGuard {
                    b.visit_worker_guard(step.id);
                }
                if miner.phase == Phase::Stopping && !b.worker_in_transit(id) {
                    // The cell entered by this stride can start Harvest. Stop
                    // does not grant a search of neighbouring cells.
                    if self.field.stock(step.pos) > 0 && !miner.is_full() {
                        b.resume_worker_harvest(id);
                        miner.phase = Phase::Idle;
                        miner.clock = WorkClock::Restart(tick.saturating_add(1));
                        miner.last_scan_tick = None;
                    } else {
                        miner.phase = Phase::Stationed;
                    }
                }
                continue;
            }
            if matches!(miner.phase, Phase::MovingToOre | Phase::AtOre) {
                self.visit_harvest(b, rules, step);
                continue;
            }
            let anchor = if miner.phase == Phase::Idle {
                self.docks
                    .find_pad(rules, meta, (unit.x, unit.y), side, id, None)
            } else {
                miner.target_ref
            };
            let Some(anchor) = anchor else { continue };
            let Some(pad) = self.docks.pad_id(anchor, side) else {
                continue;
            };
            if !b.has_refinery_dock(pad)
                || b.is_warped(pad)
                || b.buildup(pad).is_some()
                || super::unit_by_sorted_id(b.units(), pad)
                    .is_none_or(|u| u.hp <= 0 || u.side != side || (u.x, u.y) != anchor)
                || !self
                    .docks
                    .pad_still_valid(rules, meta, anchor.0, anchor.1, side, id)
            {
                continue;
            }
            let berth = self.docks.footprint_at(rules, meta, anchor, side, id);
            let tile = docking_tile(berth);
            let free = !self.docks.held_by_other(anchor, id);
            match miner.phase {
                Phase::Idle => {
                    // The first Enter visit belongs to the returning worker,
                    // before house decisions. Claim only a usable berth so two
                    // workers cannot both start Enter for the same destination.
                    let distance = chebyshev(unit.x, unit.y, tile.0, tile.1);
                    if !free
                        || !self.docks.exact_dock(anchor)
                        || distance <= 1
                        || !b.refinery_in_range(id, pad, miner.contact_range(rules))
                        || docking_tile_blocked(b, tile.0, tile.1, id)
                        || !self.docks.try_reserve(anchor, id)
                    {
                        continue;
                    }
                    if miner.target_ref.is_some() && b.worker_in_transit(id) {
                        miner.clock = WorkClock::FinishingDrive;
                    }
                    miner.target_ref = Some(anchor);
                    miner.phase = Phase::MovingToRefinery;
                    miner.last_move_tick = None;
                    miner.last_scan_tick = Some(tick);
                    miner.last_progress_tick = tick;
                    miner.visit_enter(b, tick, rules.general.enter_ticks);
                }
                Phase::MovingToRefinery
                    if matches!(miner.clock, WorkClock::Entering(due) if tick >= due)
                        && miner.profile.is_some_and(|p| !p.teleporter)
                        && self.docks.holders.get(&anchor) == Some(&id) =>
                {
                    // Keep visiting Enter during the approach. If the truck
                    // has arrived, Docking can use this visit without a reroll.
                    miner.visit_enter(b, tick, rules.general.enter_ticks);
                    if (step.pos != tile || b.worker_in_transit(id))
                        && let WorkClock::EnterVisit { due, .. } = miner.clock
                    {
                        miner.clock = WorkClock::Entering(due);
                    }
                }
                Phase::MovingToRefinery
                    if (self.docks.forced_pad(id) == Some(anchor)
                        || miner.clock == WorkClock::FinishingDrive)
                        && miner
                            .profile
                            .is_some_and(|p| p.teleporter && p.max_recall > 0)
                        && (miner.clock == WorkClock::FinishingDrive
                            || (miner.clock == WorkClock::Ready
                                && free
                                && chebyshev(step.pos.0, step.pos.1, tile.0, tile.1) > 1
                                && !docking_tile_blocked(b, tile.0, tile.1, id))) =>
                {
                    miner.visit_enter(b, tick, rules.general.enter_ticks);
                }
                Phase::Docking if free && step.pos == tile => {
                    miner.visit_enter(b, tick, rules.general.enter_ticks);
                }
                Phase::Unloading if free && step.pos == tile => {
                    miner.visit_unload(b, rules, tick);
                    // The refinery opens its vents at every completed dump
                    // stage, including the final empty check.
                    if matches!(miner.clock, WorkClock::Dumping(due) if tick == due)
                        && let Some(name) = meta.get(&pad).and_then(|u| u.type_id.as_deref())
                    {
                        self.smoke.open(pad, anchor, name);
                    }
                }
                _ => {}
            }
        }
        self.smoke.step(b);
    }

    /// Advances one miner. Returns computer unload credits this call (0 for player).
    fn tick_miner(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        id: u32,
        tick: u32,
        vision: Option<&VisionState>,
    ) -> u32 {
        let Some(unit) = super::unit_by_sorted_id(b.units(), id).copied() else {
            return 0;
        };
        if unit.hp <= 0 || b.in_chrono_transition(id) {
            return 0;
        }
        // Ownership may change between economy frames; keep cargo, drop dock/ore.
        if let Some(miner) = self.miners.get_mut(&id)
            && miner.side != unit.side
        {
            apply_owner_change(miner, unit.side);
        }
        let side = match self.miners.get(&id) {
            Some(m) => m.side,
            None => return 0,
        };

        // A long route or an ongoing attack owns the worker until it ends.
        {
            let Some(miner) = self.miners.get_mut(&id) else {
                return 0;
            };
            if miner.phase == Phase::Interrupted {
                if b.worker_order_active(id) {
                    miner.interrupt_tick = tick.saturating_add(1);
                    return 0;
                }
                if !miner.resume_due(tick) {
                    return 0;
                }
                miner.phase = Phase::Idle;
                miner.last_scan_tick = None;
            }
            if unit.x != miner.last_x || unit.y != miner.last_y {
                miner.last_progress_tick = tick;
                miner.last_x = unit.x;
                miner.last_y = unit.y;
            }
        }

        // Phase transitions may need ore/refinery lookups that borrow `self`.
        // Re-read roster position each pass so a same-tick move lands before Docking.
        for _ in 0..8 {
            let phase = match self.miners.get(&id) {
                Some(m) => m.phase,
                None => return 0,
            };
            let pos = super::unit_by_sorted_id(b.units(), id)
                .map(|u| (u.x, u.y))
                .unwrap_or((unit.x, unit.y));
            let step = MinerStep {
                id,
                tick,
                pos,
                side,
                sight: ore_sight(b, vision, side),
            };
            let cont = match phase {
                Phase::Stationed | Phase::Stopping | Phase::Interrupted | Phase::MoveToClaim => {
                    return 0;
                }
                Phase::Idle => self.decide_idle(b, rules, meta, step),
                Phase::MovingToOre | Phase::AtOre => self.drive_to_ore(b, rules, step),
                Phase::RescanOre if tick > self.miners[&id].phase_tick => {
                    self.after_empty_cell(b, rules, meta, step, true)
                }
                Phase::RescanOre => return 0,
                Phase::Harvesting => self.gather(b, rules, meta, step),
                Phase::MovingToRefinery => self.drive_to_refinery(b, rules, meta, step),
                Phase::Docking => self.drive_docking(b, rules, meta, step),
                Phase::Unloading => return self.unload(b, rules, meta, id, step.pos),
            };
            if !cont {
                return 0;
            }
        }
        0
    }

    /// Returns true when the caller should re-enter the phase loop immediately.
    fn decide_idle(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        step: MinerStep,
    ) -> bool {
        if let Some(miner) = self.miners.get_mut(&step.id) {
            miner.visit_return(b, rules, step.tick);
            // A traffic request changes the route, not the Harvest deadline.
            // Arrival only resumes idle logic if the move outlasts Harvest.
            if let WorkClock::Yielding { due, destination } = miner.clock {
                if step.tick < due {
                    return false;
                }
                miner.clock = if b.worker_order_active(step.id) {
                    WorkClock::LeavingRefinery(destination)
                } else {
                    WorkClock::Exhausted(due)
                };
            }
            match miner.clock {
                WorkClock::Exhausted(due) => {
                    if step.tick < due {
                        return false;
                    }
                    // Harvest still requires a compatible dock, even if the
                    // refinery under the worker changed hands during the wait.
                    if self
                        .docks
                        .owns_mining_dock(b, rules, meta, step.id, step.side)
                        && let Some(pad) = self.docks.refinery_under(rules, step.pos)
                        && let Some(destination) = b.yield_refinery_cell(
                            step.id,
                            rera21_sim::battle::BerthRelease::Exhausted(pad),
                        )
                    {
                        miner.clock = WorkClock::LeavingRefinery(destination);
                    } else {
                        miner.guard_after_harvest(b, step.id, rules.general.guard_ground_ticks);
                    }
                    return false;
                }
                WorkClock::LeavingRefinery(destination) => {
                    if b.worker_order_active(step.id) {
                        return false;
                    }
                    if destination == step.pos
                        && (b.worker_auto_harvest_on_arrival(step.id)
                            || self.field.stock(step.pos) > 0)
                        && self
                            .docks
                            .owns_mining_dock(b, rules, meta, step.id, step.side)
                    {
                        // Arrival is an event, independent of later Guard visits.
                        // An unsuccessful search must not reset the house's shortage.
                        miner.release_job(step.tick);
                        miner.last_scan_tick = None;
                        miner.clock = WorkClock::Restart(step.tick.saturating_add(1));
                    } else {
                        miner.guard_after_harvest(b, step.id, rules.general.guard_ground_ticks);
                    }
                    return false;
                }
                WorkClock::LeavingPatch(_) | WorkClock::SeekingBerth(_) => return false,
                WorkClock::Restart(due) | WorkClock::Returning(due) if step.tick < due => {
                    return false;
                }
                _ => miner.clock = WorkClock::Ready,
            }
        }
        let (throttle, has_cargo, seek_ore) = {
            let Some(miner) = self.miners.get(&step.id) else {
                return false;
            };
            let throttle = miner.last_scan_tick.is_some_and(|last| {
                step.tick.saturating_sub(last) < SCAN_PERIOD && miner.target_ore.is_none()
            });
            (throttle, !miner.is_empty(), miner.may_seek_ore())
        };
        if throttle {
            return false;
        }
        if let Some(miner) = self.miners.get_mut(&step.id) {
            miner.last_scan_tick = Some(step.tick);
        }

        // Profiled + not full: prefer another ore cell before docking — unless a
        // post-capture delivery must go to the new owner's ready dock first.
        if seek_ore
            && self
                .select_patch(b, step, rules.general.mineral.long_scan)
                .is_some()
        {
            return true;
        }

        if has_cargo {
            if let Some((rx, ry)) = self.find_pad(rules, meta, step.pos, step.side, step.id) {
                if let Some(miner) = self.miners.get_mut(&step.id) {
                    miner.target_ref = Some((rx, ry));
                    miner.phase = Phase::MovingToRefinery;
                    miner.last_move_tick = None;
                    miner.last_progress_tick = step.tick;
                }
                return true;
            }
            // No ready same-owner dock: keep cargo and wait (never credit prior owner).
            return false;
        }
        if step.side != SIDE_PLAYER {
            self.vain_searches.push((step.id, step.side));
        }

        if let Some(miner) = self.miners.get_mut(&step.id)
            && miner.profile.is_some()
            && !b.worker_order_active(step.id)
            && self
                .docks
                .owns_mining_dock(b, rules, meta, step.id, step.side)
        {
            miner.clock = WorkClock::Exhausted(step.tick.saturating_add(EMPTY_HARVEST_REVISIT));
        }
        false
    }

    fn request_berth(&mut self, b: &mut Battle, id: u32, requester: u32, tick: u32) {
        let worker = self.miners.get_mut(&id);
        // Exhausted empties still yield. A post-unload Restart still has a
        // harvest search due, so a loaded peer must wait instead of forcing
        // LeavingRefinery (that path ends in Guard for player War Miners).
        if worker.as_ref().is_some_and(|m| {
            !m.is_empty()
                || !matches!(m.phase, Phase::Idle | Phase::Stationed)
                || matches!(
                    m.clock,
                    WorkClock::LeavingRefinery(_)
                        | WorkClock::Yielding { .. }
                        | WorkClock::Restart(_)
                )
                || self.docks.forced_pad(id).is_some()
        }) {
            return;
        }
        if let Some(destination) =
            b.yield_refinery_cell(id, rera21_sim::battle::BerthRelease::Requested(requester))
            && let Some(miner) = worker
        {
            if let WorkClock::Exhausted(due) = miner.clock {
                miner.clock = WorkClock::Yielding { due, destination };
            } else {
                miner.release_job(tick);
                miner.phase = Phase::Idle;
                miner.last_scan_tick = None;
                miner.clock = WorkClock::LeavingRefinery(destination);
            }
        }
    }

    fn select_patch(&mut self, b: &mut Battle, step: MinerStep, radius: u16) -> Option<(i32, i32)> {
        let target = self.claim_ore(b, step, radius)?;
        let miner = self.miners.get_mut(&step.id)?;
        miner.target_ore = Some(target);
        miner.phase = Phase::MovingToOre;
        miner.last_move_tick = None;
        miner.last_progress_tick = step.tick;
        Some(target)
    }

    /// Only the search phase arms a mission deadline. The field pass can
    /// enter it after a new order, or observe a deadline already set by the
    /// current mission visit. Both paths share one clock.
    fn visit_harvest(&mut self, b: &mut Battle, rules: &Rules, step: MinerStep) {
        let Some(miner) = self.miners.get_mut(&step.id) else {
            return;
        };
        let Some(cell) = miner.target_ore else { return };
        if miner.profile.is_none()
            || !self.field.map_prices.contains_key(&cell)
            || matches!(miner.clock, WorkClock::Cutting(_))
            || matches!(miner.clock, WorkClock::Search(due) if step.tick < due)
            || (cell == step.pos && !miner.driving_at_visit && !b.worker_in_transit(step.id))
        {
            return;
        }
        let period = b.next_mission_interval(rules.general.harvest_ticks);
        miner.clock = WorkClock::Search(step.tick.saturating_add(period));
    }

    fn drive_to_ore(&mut self, b: &mut Battle, rules: &Rules, step: MinerStep) -> bool {
        let id = step.id;
        let tick = step.tick;
        let (x, y) = step.pos;
        let target = self.miners.get(&id).and_then(|m| m.target_ore);
        let Some((ox, oy)) = target else {
            if let Some(miner) = self.miners.get_mut(&id) {
                miner.phase = Phase::Idle;
            }
            return true;
        };

        let depleted = self.field.stock((ox, oy)) <= 0;
        let occupied = (x, y) != (ox, oy)
            && b.mineral_occupant(ox, oy)
                .is_some_and(|kind| kind != rera21_sim::battle::KIND_BASE);
        if (depleted || occupied)
            && self.miners.get(&id).is_some_and(|m| {
                (m.profile.is_some() && matches!(m.clock, WorkClock::Cutting(_)))
                    || (occupied && !depleted && m.returning_to_patch((ox, oy)))
            })
        {
            // A cutter or returning truck finishes its approach even if a peer reaches
            // the same patch first. A reserved cell is not physical arrival.
            let reached = (x, y) == (ox, oy) || (occupied && chebyshev(x, y, ox, oy) == 1);
            if b.worker_in_transit(id) {
                return false;
            }
            if reached || self.miner_stuck(id, tick) {
                if b.worker_move_active(id, false) && step.side == SIDE_PLAYER {
                    b.stop(&[id]);
                }
                if let Some(miner) = self.miners.get_mut(&id) {
                    miner.phase = Phase::RescanOre;
                    miner.phase_tick = tick;
                    miner.target_ore = None;
                    miner.last_ore = None;
                    miner.skip_ore = Some((ox, oy));
                    miner.last_move_tick = None;
                    miner.last_scan_tick = None;
                }
                return false;
            }
            self.maybe_move(b, id, tick, ox, oy);
            return false;
        }
        if depleted {
            if let Some(miner) = self.miners.get_mut(&id) {
                miner.target_ore = None;
                miner.phase = Phase::Idle;
                miner.last_scan_tick = None;
            }
            return true;
        }

        // Searching revisits the worker at the mission rate while the
        // locomotor advances independently. A cutter crossing to a neighbouring
        // patch stays armed and does not pay the start-up interval a second time.
        self.visit_harvest(b, rules, step);
        let arrived = (x, y) == (ox, oy) && !b.worker_in_transit(id);
        if self.field.map_prices.contains_key(&(ox, oy))
            && let Some(miner) = self.miners.get_mut(&id)
            && miner.profile.is_some()
        {
            match miner.clock {
                WorkClock::Cutting(_) if arrived => {
                    // A loaded cutter can resume on the first visit after arrival.
                    miner.clock = WorkClock::Cutting(tick.saturating_add(1));
                }
                WorkClock::Cutting(_) => {}
                WorkClock::Search(due) if tick < due => {
                    if arrived {
                        miner.phase = Phase::AtOre;
                        return false;
                    }
                    // A displaced worker must travel back to the claim.
                    miner.phase = Phase::MovingToOre;
                }
                _ if arrived => {
                    miner.clock = WorkClock::Cutting(tick.saturating_add(cut_period(2)));
                }
                _ => {}
            }
        }

        // Must stand on the cell — no remote / through-air mining.
        if x == ox && y == oy {
            if !arrived {
                return false;
            }
            if let Some(miner) = self.miners.get_mut(&id) {
                miner.phase = Phase::Harvesting;
                miner.phase_tick = tick;
                miner.last_move_tick = None;
                if miner.skip_ore == Some((ox, oy)) {
                    miner.skip_ore = None;
                }
            }
            return true;
        }

        // Target became unstandable (e.g. refinery footprint): drop immediately.
        if !ore_cell_standable(b, x, y, ox, oy) {
            if let Some(miner) = self.miners.get_mut(&id) {
                miner.skip_ore = Some((ox, oy));
                miner.target_ore = None;
                miner.phase = Phase::Idle;
                miner.last_scan_tick = None;
                miner.last_progress_tick = tick;
            }
            return true;
        }

        if self.miner_stuck(id, tick) {
            let failed = (ox, oy);
            // Temporarily skip the failed cell and hunt an alternative; retry later.
            if let Some((nx, ny)) =
                self.pick_ore(b, step, rules.general.mineral.long_scan, Some(failed))
            {
                if let Some(miner) = self.miners.get_mut(&id) {
                    miner.skip_ore = Some(failed);
                    miner.target_ore = Some((nx, ny));
                    miner.last_move_tick = None;
                    miner.last_progress_tick = tick;
                }
                return true;
            }
            if let Some(miner) = self.miners.get_mut(&id) {
                miner.skip_ore = Some(failed);
                miner.target_ore = None;
                miner.phase = Phase::Idle;
                miner.last_scan_tick = None;
                miner.last_progress_tick = tick;
            }
            return true;
        }

        self.maybe_move(b, id, tick, ox, oy);
        false
    }

    fn gather(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        step: MinerStep,
    ) -> bool {
        let profiled = self.miners.get(&step.id).and_then(|m| m.profile).is_some();
        {
            let Some(miner) = self.miners.get_mut(&step.id) else {
                return false;
            };
            if let WorkClock::Cutting(due) = miner.clock {
                if step.tick < due {
                    return false;
                }
            } else if profiled
                && miner
                    .last_gather_tick
                    .is_some_and(|last| step.tick.saturating_sub(last) < MOVE_PERIOD)
            {
                return false;
            }
            // Full/empty decisions run only after the wait gate (map docked path).
            if miner.is_full() {
                miner.finish_cut(step.tick);
                return true;
            }
        }

        let stock = self.field.ore.get(&step.pos).copied().unwrap_or(0);
        if stock <= 0 {
            return self.after_empty_cell(b, rules, meta, step, profiled);
        }

        // Map-bound cells use action counts + per-portion prices (not JSON amounts).
        if self.field.map_prices.contains_key(&step.pos) {
            return self.gather_map(b, rules, meta, step, stock, profiled);
        }

        if profiled {
            return self.gather_profiled(b, rules, meta, step, stock);
        }

        let take = self.field.take_stock(b, step.pos, GATHER_RATE as i32);
        if take > 0
            && let Some(miner) = self.miners.get_mut(&step.id)
        {
            miner.cargo = miner.cargo.saturating_add(take as u32).min(miner.capacity);
            miner.last_progress_tick = step.tick;
            miner.last_ore = Some(step.pos);
            // Standing on a real stocked cell: clear any stale skip for this pad.
            if miner.skip_ore == Some(step.pos) {
                miner.skip_ore = None;
            }
            if miner.is_full() {
                miner.phase = Phase::Idle;
                miner.target_ore = None;
                miner.last_scan_tick = None;
                return true;
            }
        }
        false
    }

    /// Map overlay gather: one action per attempt. `actions > 1` loads one portion
    /// at `map_prices`; `actions == 1` clears only (no cargo / loads). Emits dirty.
    fn gather_map(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        step: MinerStep,
        actions: i32,
        profiled: bool,
    ) -> bool {
        let pos = step.pos;
        let price = self.field.map_prices.get(&pos).copied().unwrap_or(0);
        debug_assert_eq!(actions, self.field.stock(pos));
        let Some((load, left)) = self.field.take_map_action(b, pos) else {
            return false;
        };

        {
            let kind = self.field.kind_at(pos);
            let Some(miner) = self.miners.get_mut(&step.id) else {
                return false;
            };
            if load {
                if profiled {
                    miner.add_portion(kind, price);
                } else {
                    miner.cargo = miner.cargo.saturating_add(price).min(miner.capacity);
                }
            }
            if profiled {
                miner.last_gather_tick = Some(step.tick);
            }
            miner.last_progress_tick = step.tick;
            miner.last_ore = Some(pos);
            if miner.skip_ore == Some(pos) {
                miner.skip_ore = None;
            }
        }

        if profiled && load {
            let Some(miner) = self.miners.get_mut(&step.id) else {
                return false;
            };
            miner.phase_tick = step.tick;
            let period = cut_period(rules.general.harvester_load_rate);
            miner.clock = WorkClock::Cutting(step.tick.saturating_add(period));
            return false;
        }
        if left <= 0 {
            return self.after_empty_cell(b, rules, meta, step, profiled);
        }
        false
    }

    /// Profiled gather: one portion per 15 ticks, priced by ore/gem value, no overdraw.
    fn gather_profiled(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        step: MinerStep,
        stock: i32,
    ) -> bool {
        let kind = self.field.kind_at(step.pos);
        let price = self.cell_price(rules, step.pos);
        let take = self.field.take_stock(b, step.pos, price as i32);
        if take <= 0 {
            return false;
        }
        let left = stock - take;
        let depleted = left <= 0;
        {
            let Some(miner) = self.miners.get_mut(&step.id) else {
                return false;
            };
            miner.add_portion(kind, take as u32);
            miner.last_gather_tick = Some(step.tick);
            miner.last_progress_tick = step.tick;
            miner.last_ore = Some(step.pos);
            if miner.skip_ore == Some(step.pos) {
                miner.skip_ore = None;
            }
            if miner.is_full() {
                miner.phase = Phase::Idle;
                miner.target_ore = None;
                miner.last_scan_tick = None;
                return true;
            }
        }
        depleted && self.after_empty_cell(b, rules, meta, step, true)
    }

    fn after_empty_cell(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        step: MinerStep,
        profiled: bool,
    ) -> bool {
        let Some(miner) = self.miners.get(&step.id) else {
            return false;
        };
        let loaded = !miner.is_empty();
        if profiled
            && !miner.is_full()
            && self
                .select_patch(b, step, rules.general.mineral.short_scan)
                .is_some()
        {
            return true;
        }

        // Once a nearby patch is exhausted, deliver even a partial load.
        // The idle pass must not replace this decision with a long search.
        if loaded
            && self
                .find_pad(rules, meta, step.pos, step.side, step.id)
                .is_some()
        {
            if let Some(miner) = self.miners.get_mut(&step.id) {
                miner.finish_cut(step.tick);
            }
            return true;
        }
        if !profiled
            && self
                .select_patch(b, step, rules.general.mineral.long_scan)
                .is_some()
        {
            return true;
        }
        if let Some(miner) = self.miners.get_mut(&step.id) {
            miner.phase = Phase::Idle;
            miner.target_ore = None;
            miner.skip_ore = None;
            miner.last_scan_tick = None;
        }
        true
    }

    fn cell_price(&self, rules: &Rules, pos: (i32, i32)) -> u32 {
        self.field.cell_price(rules.ore_value, rules.gem_value, pos)
    }

    /// Prefer player-forced pad, else closest ready same-owner dock (index cache).
    fn find_pad(
        &self,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        pos: (i32, i32),
        side: u8,
        miner_id: u32,
    ) -> Option<(i32, i32)> {
        let forced = self.docks.forced_pad(miner_id);
        self.docks
            .find_pad(rules, meta, pos, side, miner_id, forced)
    }

    fn drive_to_refinery(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        step: MinerStep,
    ) -> bool {
        let empty = self
            .miners
            .get(&step.id)
            .map(|m| m.is_empty())
            .unwrap_or(true);
        if empty && self.docks.forced_pad(step.id).is_none() {
            self.docks.release_for(step.id);
            if let Some(miner) = self.miners.get_mut(&step.id) {
                miner.phase = Phase::Idle;
                miner.target_ref = None;
                miner.target_ore = None;
                miner.last_scan_tick = None;
                miner.last_progress_tick = step.tick;
            }
            return true;
        }

        let finishing = self
            .miners
            .get(&step.id)
            .filter(|m| {
                matches!(
                    m.clock,
                    WorkClock::FinishingDrive
                        | WorkClock::EnterVisit {
                            finishing: true,
                            ..
                        }
                )
            })
            .and_then(|m| m.target_ref);
        if let Some(anchor) = self.docks.forced_pad(step.id).or(finishing) {
            let moving = b.worker_in_transit(step.id);
            if let Some(miner) = self.miners.get_mut(&step.id)
                && matches!(
                    miner.clock,
                    WorkClock::FinishingDrive
                        | WorkClock::EnterVisit {
                            finishing: true,
                            ..
                        }
                )
            {
                if self.docks.exact_dock(anchor) {
                    miner.visit_enter(b, step.tick, rules.general.enter_ticks);
                }
                // Movement owns this visit, including the last stride step.
                // Cancel the normal delay so Enter can retry next turn.
                miner.clock = if moving {
                    WorkClock::FinishingDrive
                } else {
                    // An Enter mission interrupting an active drive relinquishes
                    // its throttle here. A normal harvest cycle keeps it.
                    b.finish_worker_drive_for_recall(step.id);
                    WorkClock::Ready
                };
                return false;
            }
            if moving {
                return false;
            }
        }
        let cached = self.miners.get(&step.id).and_then(|m| m.target_ref);
        let (rx, ry) = match cached {
            Some(t)
                if self
                    .docks
                    .pad_still_valid(rules, meta, t.0, t.1, step.side, step.id) =>
            {
                t
            }
            _ => {
                self.docks.release_for(step.id);
                match self.find_pad(rules, meta, step.pos, step.side, step.id) {
                    Some(t) => {
                        if let Some(miner) = self.miners.get_mut(&step.id) {
                            miner.target_ref = Some(t);
                        }
                        t
                    }
                    None => {
                        if let Some(miner) = self.miners.get_mut(&step.id) {
                            miner.target_ref = None;
                            miner.phase = Phase::Idle;
                            miner.last_scan_tick = None;
                        }
                        return false;
                    }
                }
            }
        };
        let anchor = (rx, ry);

        let berth = self
            .docks
            .footprint_at(rules, meta, (rx, ry), step.side, step.id);
        let (dock_x, dock_y) = docking_tile(berth);
        // Only maps without a registered walkable dock need the adjacency fallback.
        let exact = self.docks.exact_dock(anchor);
        if step.pos == (dock_x, dock_y) || (!exact && near_refinery(step.pos, berth)) {
            if exact && b.worker_in_transit(step.id) {
                return false;
            }
            if self.docks.held_by_other(anchor, step.id) {
                // Another miner holds the slot: stay queued beside the pad.
                if let Some((qx, qy)) = find_queue_cell(b, berth, step.pos)
                    && (step.pos.0, step.pos.1) != (qx, qy)
                {
                    self.maybe_move(b, step.id, step.tick, qx, qy);
                }
                return false;
            }
            let _ = self.docks.try_reserve(anchor, step.id);
            if let Some(miner) = self.miners.get_mut(&step.id) {
                miner.phase = Phase::Docking;
                miner.last_move_tick = None;
            }
            return true;
        }

        if self.miner_stuck(step.id, step.tick) {
            self.docks.release_for(step.id);
            if let Some(miner) = self.miners.get_mut(&step.id) {
                miner.target_ref = None;
                miner.phase = Phase::Idle;
                miner.last_scan_tick = None;
                miner.last_progress_tick = step.tick;
            }
            return true;
        }

        // The two contact radii are alternatives. A manual Enter order has
        // already chosen its building and skips automatic contact selection.
        let limit = self.miners[&step.id].contact_range(rules);
        let too_far = self.docks.forced_pad(step.id).is_none()
            && self
                .docks
                .pad_id(anchor, step.side)
                .is_none_or(|pad| !b.refinery_in_range(step.id, pad, limit));
        let blocker = dock::docking_blocker(b, dock_x, dock_y, step.id);
        let held_other = self.docks.held_by_other(anchor, step.id);
        if let Some(id) = blocker
            && !held_other
            && !too_far
            && !empty
        {
            if self.miners[&step.id].profile.is_some_and(|p| p.teleporter) {
                b.clear_berth_approach(step.id, id);
            } else {
                self.request_berth(b, id, step.id, step.tick);
            }
        }
        let tile_blocked = blocker.is_some();
        let congested = held_other || tile_blocked || too_far;

        if congested {
            // Far / busy: do not reserve or chrono; join the queue ring first.
            if held_other || tile_blocked {
                // Keep any foreign hold intact; drop a stale self hold if we lost the pad.
            } else {
                // too_far alone: release so a closer peer can claim once we queue in.
                self.docks.release_for(step.id);
            }
            if let Some((qx, qy)) = find_queue_cell(b, berth, step.pos) {
                self.maybe_move(b, step.id, step.tick, qx, qy);
            }
            return false;
        }

        if !self.docks.try_reserve(anchor, step.id) {
            if let Some((qx, qy)) = find_queue_cell(b, berth, step.pos) {
                self.maybe_move(b, step.id, step.tick, qx, qy);
            }
            return false;
        }

        // Rules Teleporter + ChronoHarvTooFarDistance: exact recall when dock is ours.
        if self.try_chrono_recall(b, step, dock_x, dock_y, rules.general.enter_ticks) {
            return false;
        }

        self.maybe_move(b, step.id, step.tick, dock_x, dock_y);
        false
    }

    /// ReturnOre Docking: face engine 270° (east), then hand off to Unloading.
    /// Same-tick transition when already oriented / no body-turn binding.
    fn drive_docking(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        step: MinerStep,
    ) -> bool {
        let empty = self
            .miners
            .get(&step.id)
            .map(|m| m.is_empty())
            .unwrap_or(true);
        if empty && self.docks.forced_pad(step.id).is_none() {
            self.docks.release_for(step.id);
            if let Some(miner) = self.miners.get_mut(&step.id) {
                miner.phase = Phase::Idle;
                miner.target_ref = None;
                miner.last_scan_tick = None;
            }
            return true;
        }
        let Some(anchor) = self.miners.get(&step.id).and_then(|m| m.target_ref) else {
            if let Some(miner) = self.miners.get_mut(&step.id) {
                miner.phase = Phase::Idle;
            }
            return true;
        };
        if !self
            .docks
            .pad_still_valid(rules, meta, anchor.0, anchor.1, step.side, step.id)
            || self.docks.held_by_other(anchor, step.id)
        {
            self.docks.release_for(step.id);
            if let Some(miner) = self.miners.get_mut(&step.id) {
                miner.phase = Phase::MovingToRefinery;
                miner.target_ref = None;
                miner.last_scan_tick = None;
            }
            return true;
        }
        let berth = self
            .docks
            .footprint_at(rules, meta, anchor, step.side, step.id);
        if !near_refinery(step.pos, berth) {
            if let Some(miner) = self.miners.get_mut(&step.id) {
                miner.phase = Phase::MovingToRefinery;
            }
            return true;
        }

        let exact = self.docks.exact_dock(anchor);
        // Validate the berth every tick. Enter issues a turn on its first
        // visit after landing and checks alignment on its next visit.
        let Some(miner) = self.miners.get_mut(&step.id) else {
            return false;
        };
        if matches!(miner.clock, WorkClock::Entering(due) if step.tick < due) {
            return false;
        }
        if exact {
            miner.visit_enter(b, step.tick, rules.general.enter_ticks);
        }
        if needs_dock_facing(b, step.id) {
            request_dock_facing(b, step.side, step.id);
            if let WorkClock::EnterVisit { due, .. } = miner.clock {
                miner.clock = WorkClock::Entering(due);
            }
            return false;
        }
        miner.phase = Phase::Unloading;
        miner.phase_tick = step.tick;
        miner.last_move_tick = None;
        if exact {
            // The aligned Enter visit changes the mission immediately.
            // Unload owns the next object turn and chooses its own rate.
            miner.clock = WorkClock::StartUnload(step.tick.saturating_add(1));
        }
        true
    }

    /// Teleport home when enabled, in range, dock free for self, and not yet adjacent.
    /// Land in the reserved berth itself when supported. Success ends the frame.
    /// Contact range was checked before reserving an automatic berth.
    fn try_chrono_recall(
        &mut self,
        b: &mut Battle,
        step: MinerStep,
        dock_x: i32,
        dock_y: i32,
        enter_ticks: u32,
    ) -> bool {
        let Some(profile) = self.miners.get(&step.id).and_then(|m| m.profile) else {
            return false;
        };
        if !profile.teleporter || profile.max_recall == 0 {
            return false;
        }
        let Some(anchor) = self.miners.get(&step.id).and_then(|m| m.target_ref) else {
            return false;
        };
        if self.docks.held_by_other(anchor, step.id) {
            return false;
        }
        if docking_tile_blocked(b, dock_x, dock_y, step.id) {
            return false;
        }
        let dist = chebyshev(step.pos.0, step.pos.1, dock_x, dock_y);
        if dist <= 1 {
            return false;
        }
        let land_x = if self.docks.exact_dock(anchor) {
            dock_x
        } else {
            dock_x.saturating_add(1)
        };
        let land_y = dock_y;
        if !b.recall_worker(step.id, land_x, land_y) {
            return false;
        }
        if self.docks.exact_dock(anchor)
            && let Some(miner) = self.miners.get_mut(&step.id)
        {
            miner.visit_enter(b, step.tick, enter_ticks);
            if let WorkClock::EnterVisit { due, .. } = miner.clock {
                miner.clock = WorkClock::Entering(due);
            }
        }
        true
    }

    /// Player: grant ledger. Computer: return the amount for the side's income.
    /// Settles one resource class per call (ore before gem) while the pad is ready.
    /// Destroyed / buildup / foreign pad keeps cargo and does not credit anyone.
    fn unload(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        id: u32,
        pos: (i32, i32),
    ) -> u32 {
        let (side, target, empty, bail) = {
            let Some(miner) = self.miners.get(&id) else {
                return 0;
            };
            (
                miner.side,
                miner.target_ref,
                miner.is_empty(),
                miner.next_bail(),
            )
        };
        let exact = target.is_some_and(|anchor| self.docks.exact_dock(anchor));
        let tick = b.tick_count();
        let dock_ok = match target {
            Some((rx, ry)) if self.docks.pad_still_valid(rules, meta, rx, ry, side, id) => {
                let berth = self.docks.footprint_at(rules, meta, (rx, ry), side, id);
                let in_range = if self.docks.exact_dock((rx, ry)) {
                    pos == docking_tile(berth)
                } else {
                    near_refinery(pos, berth)
                };
                in_range && !self.docks.held_by_other((rx, ry), id)
            }
            _ => false,
        };
        if exact
            && dock_ok
            && let Some(miner) = self.miners.get_mut(&id)
        {
            miner.visit_unload(b, rules, tick);
            if matches!(miner.clock, WorkClock::StartUnload(_)) {
                return 0;
            }
        }
        let dumping = match self.miners.get(&id).map(|m| m.clock) {
            Some(WorkClock::Dumping(due)) if exact => Some(due),
            _ => None,
        };
        if empty && dock_ok && dumping.is_some_and(|due| tick <= due) {
            return 0;
        }
        if empty || bail.is_none() {
            self.docks.release_for(id);
            self.docks.clear_force(id);
            if let Some(miner) = self.miners.get_mut(&id) {
                miner.clear_cargo();
                miner.last_gather_tick = None;
                if !dock_ok || !matches!(miner.clock, WorkClock::Restart(_)) {
                    miner.clock = WorkClock::Ready;
                }

                miner.target_ref = None;
                miner.target_ore = None;
                miner.prefer_return = false;
                miner.explicit_gather = false;
                miner.phase = Phase::Idle;
                miner.last_scan_tick = None;
                miner.last_move_tick = None;
            }
            return 0;
        }
        let (kind, raw) = bail.unwrap();

        if !dock_ok {
            self.docks.release_for(id);
            if let Some(miner) = self.miners.get_mut(&id) {
                miner.clock = WorkClock::Ready;
                miner.target_ref = None;
                miner.phase = Phase::Idle;
                miner.last_scan_tick = None;
                miner.last_move_tick = None;
                miner.prefer_return = true;
            }
            return 0;
        }

        // Settle one resource class each time the dump stage completes.
        // A final empty stage releases the berth before the next search.
        let Some(miner) = self.miners.get_mut(&id) else {
            return 0;
        };
        if dumping.is_some_and(|due| tick < due) {
            return 0;
        }
        let stored = miner.loads;
        let mut amount = self.docks.settle_purifiers(rules, side, id, raw);
        miner.take_bail(kind, raw);
        if exact {
            miner.clock =
                WorkClock::Dumping(tick.saturating_add(rules.general.harvester_dump_ticks.max(1)));
        }
        if !exact {
            // Abstract economies without a map berth settle all classes at once.
            while let Some((next, credits)) = miner.next_bail() {
                amount =
                    amount.saturating_add(self.docks.settle_purifiers(rules, side, id, credits));
                miner.take_bail(next, credits);
            }
        }
        b.score_harvest(side, stored.saturating_sub(miner.loads));
        if !exact && miner.ore_loads == 0 && miner.gem_loads == 0 {
            miner.clear_cargo();
            miner.last_gather_tick = None;
            miner.clock = WorkClock::Ready;
            miner.target_ref = None;
            miner.target_ore = None;
            miner.prefer_return = false;
            miner.explicit_gather = false;
            miner.phase = Phase::Idle;
            miner.last_scan_tick = None;
            miner.last_move_tick = None;
            self.docks.defer_release(id);
            self.docks.clear_force(id);
        }
        if side == SIDE_PLAYER {
            b.grant(amount);
            0
        } else {
            amount
        }
    }

    fn maybe_move(&mut self, b: &mut Battle, id: u32, tick: u32, x: i32, y: i32) {
        let Some(miner) = self.miners.get_mut(&id) else {
            return;
        };
        let due = match miner.last_move_tick {
            None => true,
            Some(last) => tick.saturating_sub(last) >= MOVE_PERIOD,
        };
        if !due {
            return;
        }
        let side = miner.side;
        miner.last_move_tick = Some(tick);
        if side == SIDE_PLAYER {
            if b.player_order_target(id) == Some(super::OrderTarget::Move { x, y }) {
                return;
            }
            b.move_to(&[id], x, y);
        } else {
            b.move_computer_worker(side, id, x, y);
        }
    }

    fn miner_stuck(&self, id: u32, tick: u32) -> bool {
        self.miners
            .get(&id)
            .map(|m| tick.saturating_sub(m.last_progress_tick) >= STUCK_TICKS)
            .unwrap_or(false)
    }

    /// Prefer a standable ore cell, temporarily honoring `skip_ore`; if nothing
    /// else remains, clear the skip and retry so a failed pad can be reconsidered.
    /// A truck may head back to its stocked patch while a vehicle is
    /// still on it. The approach resolves occupancy before cutting.
    fn claim_ore(&mut self, b: &mut Battle, step: MinerStep, radius: u16) -> Option<(i32, i32)> {
        let MinerStep {
            id, pos: (x, y), ..
        } = step;
        let miner = self.miners.get(&id)?;
        let skip = miner.skip_ore;
        if let Some((ox, oy)) = miner.last_ore
            && skip != Some((ox, oy))
            && self.field.ore.get(&(ox, oy)).copied().unwrap_or(0) > 0
            && (ore_cell_standable(b, x, y, ox, oy)
                || (b.mineral_occupant(ox, oy) == Some(rera21_sim::battle::KIND_TANK)
                    && miner.returning_to_patch((ox, oy))))
            && (b.terrain_grid().is_none()
                || b.same_island(
                    CellLevel {
                        x,
                        y,
                        bridge: b.unit_on_bridge(id),
                    },
                    CellLevel::ground(ox, oy),
                    id,
                ))
        {
            return Some((ox, oy));
        }
        if let Some(picked) = self.pick_ore(b, step, radius, skip) {
            return Some(picked);
        }
        if skip.is_some() {
            if let Some(miner) = self.miners.get_mut(&id) {
                miner.skip_ore = None;
            }
            return self.pick_ore(b, step, radius, None);
        }
        None
    }

    fn pick_ore(
        &self,
        b: &mut Battle,
        step: MinerStep,
        radius: u16,
        exclude: Option<(i32, i32)>,
    ) -> Option<(i32, i32)> {
        let (id, (x, y)) = (step.id, step.pos);
        let mut island = None;
        self.field.scan((x, y), radius, exclude, |ox, oy| {
            step.sight.is_none_or(|v| v.is_explored(ox, oy))
                && ore_cell_standable(b, x, y, ox, oy)
                && island
                    .get_or_insert_with(|| b.island_id(x, y, b.unit_on_bridge(id), id))
                    .is_none_or(|start| b.island_id(ox, oy, false, id) == Some(start))
        })
    }
}

/// True when a 1×1 miner can stand on `(ox,oy)`. The caller's current cell is
/// always allowed (self-occupancy would otherwise fail `can_place`).
fn ore_cell_standable(b: &Battle, from_x: i32, from_y: i32, ox: i32, oy: i32) -> bool {
    if ox == from_x && oy == from_y {
        return true;
    }
    b.can_place(ox, oy, 1, 1)
}

#[cfg(test)]
fn is_harvester(type_id: &str, rules: &Rules) -> bool {
    if let Some(techno) = rules.get(type_id)
        && techno.harvester
    {
        return true;
    }
    named_harvester(type_id)
}

fn named_harvester(type_id: &str) -> bool {
    eq_id(type_id, "HARV") || eq_id(type_id, "CMIN") || eq_id(type_id, "HORV")
}

fn named_refinery(type_id: &str) -> bool {
    eq_id(type_id, "GAREFN") || eq_id(type_id, "NAREFN") || eq_id(type_id, "YAREFN")
}

fn eq_id(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

impl Harvest {
    /// Drop ore-dock holds whose pad is no longer a ready mining dock.
    fn reap_stale_dock_holders(&mut self, rules: &Rules, meta: &HashMap<u32, UnitMeta>) {
        // Reuse sync scratch as (miner_id, ax, ay, side) rows for dead pads.
        self.scratch_sync.clear();
        for (&(ax, ay), &miner_id) in self.docks.holders.iter() {
            let side = self.miners.get(&miner_id).map(|m| m.side);
            let alive = match side {
                Some(side) => self
                    .docks
                    .pad_still_valid(rules, meta, ax, ay, side, miner_id),
                None => false,
            };
            if !alive {
                self.scratch_sync
                    .push((miner_id, ax, ay, side.unwrap_or(0)));
            }
        }
        for i in 0..self.scratch_sync.len() {
            let (miner_id, ax, ay, _) = self.scratch_sync[i];
            self.docks.holders.remove(&(ax, ay));
            if let Some(miner) = self.miners.get_mut(&miner_id)
                && miner.target_ref == Some((ax, ay))
            {
                miner.target_ref = None;
            }
        }
    }
}

/// Ownership transfer: adopt new side, drop dock/ore reservations, keep cargo.
/// Half-full (or any) cargo prefers return to the new owner's ready dock.
fn apply_owner_change(miner: &mut Miner, new_side: u8) {
    miner.side = new_side;
    miner.target_ore = None;
    miner.target_ref = None;
    miner.skip_ore = None;
    miner.last_move_tick = None;
    miner.last_scan_tick = None;
    miner.explicit_gather = false;
    miner.prefer_return = !miner.is_empty();
    // A placed guard has no active mining order to resume. Leave the
    // decision to the new house's guard visit or an explicit command.
    if !miner.prefer_return && miner.clock == WorkClock::PlacedGuard {
        miner.phase = Phase::Stationed;
    } else {
        miner.clock = WorkClock::Ready;
        miner.phase = Phase::Idle;
    }
}

#[cfg(test)]
impl Harvest {
    /// One economy pass without fog. New slaves stay out of the caller's `meta`.
    /// Returns the unload credits of each computer side.
    fn tick(&mut self, b: &mut Battle, rules: &Rules, meta: &HashMap<u32, UnitMeta>) -> [u32; 256] {
        let mut next_id = b.units().iter().map(|u| u.id).max().unwrap_or(0) + 1;
        let mut income = [0; 256];
        self.tick_with_slaves(
            b,
            rules,
            &mut meta.clone(),
            &mut next_id,
            OreIncome {
                sides: &mut income,
                mission: None,
            },
            None,
        );
        income
    }
}

#[cfg(test)]
mod tests;
