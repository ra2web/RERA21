//! Real tech-tree construction / production for one battle session.
//! Wired as `battle::factory` by the integrator; calls sim placement/economy APIs directly.

mod billing;
pub(super) mod catalog;
mod exit;
mod naval;
mod pricing;
mod queues;

pub(super) use pricing::PriceBook;

use rera21_sim::map::terrain::{SpeedClass, WallPass};
use serde::Serialize;
use std::collections::{HashMap, VecDeque};

pub(super) use self::billing::Billing;
pub(super) use self::catalog::veteran_bit_for_factory_kind;
use self::catalog::{
    DEFAULT_MAX_TECH, PadBook, PrimaryState, RallyBook, admits_build_limit, default_rally_for,
    find_air_pad, has_factory_for, is_aircraft_factory, is_aircraft_product, is_pad_aircraft,
    limit_needs_roster_tally, meets_prerequisites_with_proc, producer_slot, rebuild_cards,
    veteran_covers,
};
use self::exit::{WarExit, spawn_via_war_factory};
use self::naval::{
    MOBILITY_WATER, adjacent_to_own, find_factory_anchor, is_shipyard, is_war_factory,
    needs_shipyard,
};

pub(super) use self::exit::register_starting_aprons;
use self::queues::{
    Q_AIRCRAFT, QUEUE_COUNT, TabQueue, for_each_job, hud_tab, job_to_current, project_current,
    queue_capacity as fifo_capacity,
};
use rera21_sim::battle::houses::PowerBlackout;
use rera21_sim::battle::{ExitRefusal, HomeBase, Trainee};

use super::abilities::SessionAbilities;
use super::{Battle, Rules, Techno, Unit, UnitMeta, configure_techno};

use super::foundation::Foundation;
use super::live::LiveBattle;
#[cfg(test)]
use crate::rules::within_build_reach as rects_within;

#[cfg(test)]
const SIDE_PLAYER: u8 = 0;
const SIDE_NEUTRAL: u8 = 3;
const KIND_INFANTRY: u8 = 0;
const KIND_VEHICLE: u8 = 1;
const KIND_BUILDING: u8 = 2;

pub(super) const TAB_STRUCTURES: u8 = 0;
pub(super) const TAB_DEFENSES: u8 = 1;
pub(super) const TAB_INFANTRY: u8 = 2;
pub(super) const TAB_VEHICLES: u8 = 3;
pub(super) const TAB_AIRCRAFT: u8 = 4;

pub(super) const FACTORY_BUILDING: &str = "BuildingType";
pub(super) const FACTORY_INFANTRY: &str = "InfantryType";
pub(super) const FACTORY_UNIT: &str = "UnitType";

fn is_false(value: &bool) -> bool {
    !*value
}

/// Sidebar production card (snapshot `catalog[]` entry).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub type_id: String,
    pub kind: u8,
    pub tab: u8,
    pub cost: u32,
    pub ticks: u32,
    pub w: i32,
    pub h: i32,
    /// Technology and producers permit this item even if the queue is busy.
    pub unlocked: bool,
    pub enabled: bool,
    /// Water-bound buildings expose placement adjacency for the UI.
    #[serde(default, skip_serializing_if = "is_false")]
    pub water_bound: bool,
    /// Placement adjacency cells; omitted when land default `1`.
    #[serde(default, skip_serializing_if = "is_default_land_adjacent")]
    pub adjacent: i32,
}

fn is_default_land_adjacent(value: &i32) -> bool {
    *value == 1
}

/// In-progress or ready production (snapshot `current`).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Current {
    pub type_id: String,
    pub remaining: u32,
    pub total: u32,
    pub ready: bool,
    pub w: i32,
    pub h: i32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub water_bound: bool,
    #[serde(default, skip_serializing_if = "is_default_land_adjacent")]
    pub adjacent: i32,
}

/// One non-empty production tab for snapshot `queues`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct QueueView {
    pub tab: u8,
    pub head: Current,
    pub paused: bool,
    pub items: Vec<String>,
}

/// Power bar totals (snapshot `power`).
#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Power {
    pub output: i32,
    pub drain: i32,
}

#[derive(Clone)]
pub(super) struct Job {
    type_id: String,
    kind: u8,
    cost: u32,
    remaining: u32,
    total: u32,
    ready: bool,
    w: i32,
    h: i32,
    water_bound: bool,
    adjacent: i32,
    /// Progressive charge state when `Rules.build_rate` is present; unused on compat path.
    billing: Billing,
}

/// Faction-scoped build/produce state with independent production FIFOs.
/// HUD tabs: structures / defenses / infantry / vehicles / aircraft; land+naval share vehicles.
pub(super) struct Factory {
    faction: u8,
    catalog: Vec<Card>,
    /// Production FIFOs: structures, defenses, infantry, land, naval, aircraft.
    tabs: [TabQueue; QUEUE_COUNT],
    /// Parallel to `catalog`: production queue index (not HUD tab).
    prod_queue: Vec<u8>,
    power: Power,
    /// Installed capacity and demand before damage or temporary grid effects.
    pub(super) rated_power: i32,
    /// Sorted owned ready building type ids; rebuilt only when `owned_idx` changes.
    owned_sig: Vec<String>,
    prices: PriceBook,
    /// Stable `Techno.index` signature for ready own buildings (deduped).
    owned_idx: Vec<u16>,
    /// Reused each scan; compared to `owned_idx` before any String rebuild.
    owned_idx_scratch: Vec<u16>,
    /// Living player vehicle matches `Rules.proc_alternate` (PROC only; not a building unlock).
    proc_alt: bool,
    /// Own producer counts from the last world scan (includes buildup; affects T).
    producers: ProducerCounts,
    /// Stall flag for half-speed construction under low power (shared across queues).
    low_power_skip: bool,
    /// Prereq / factory gates aligned with `catalog` indices (no hot-path String keys).
    gate_ok: Vec<bool>,
    catalog_revision: u64,
    /// BuildLimit gates aligned with `catalog` indices.
    limit_ok: Vec<bool>,
    /// Parallel to `catalog`: last-seen BuildLimit (`i32::MAX` = unlimited).
    limit_caps: Vec<i32>,
    /// Reused watch list of techno indices that need owned+queued BuildLimit tallies.
    limit_watch: Vec<u16>,
    /// Reused owned counts keyed by `Techno.index` (filled once per world recompute).
    limit_owned: HashMap<u16, u32>,
    /// Reused queued counts keyed by `Techno.index` (filled on recompute / enqueue).
    limit_queued: HashMap<u16, u32>,
    /// Parallel to `catalog`: techno index when the card needs roster tally.
    limit_techno: Vec<Option<u16>>,
    /// Cached `Rules.queue_capacity` for infantry/vehicle queues (default 30).
    queue_capacity: usize,
    /// House-wide aircraft allowance after accounting for its living aircraft.
    air_slots: usize,
    /// Primary producer id + counts per factory class.
    primary: PrimaryState,
    /// Per-producer rally cells (capture / loss pruned on refresh).
    rallies: RallyBook,
    /// Sorted living player factory building ids (for rally retain).
    live_factories: Vec<u32>,
    /// Refunds from factory-loss purge deferred until a `&mut Battle` call.
    pending_refund: i64,
    /// True when `Rules.build_rate` is Some — progressive charge, no upfront spend.
    progressive: bool,
    /// Sparse building ids awaiting one-shot FreeUnit on BuildUp→Ready.
    pending_free: Vec<u32>,
    /// Stolen-tech bitset ([`crate::rules::STOLEN_*`]).
    stolen: u8,
    /// Optional country id for RequiredHouses / ForbiddenHouses.
    country: Option<String>,
    /// Session tech cap (MP dialog TechLevel); default [`DEFAULT_MAX_TECH`].
    max_tech: i32,
    /// Lifetime build counts for negative BuildLimit (type id → count).
    lifetime_built: HashMap<String, u32>,
    /// Helipad dock reservations / occupations for AirportBound delivery.
    pads: PadBook,
    /// Spy-unlocked veteran factory bits ([`catalog::VET_INFANTRY`] / [`catalog::VET_UNIT`]).
    veteran_types: u8,
    blackout: PowerBlackout,
    /// GetPowerOutput delta (ExtraPower buildings) folded after the HP-scaled scan.
    extra_output: i32,
    /// Stolen-tech bit changed since last catalog rebuild.
    stolen_dirty: bool,
    /// Per-yard animation clocks are independent of other factories and of ship lifetime.
    launch_ticks: HashMap<u32, u32>,
    pub(super) doorway_births: Vec<(u32, i32, i32)>,
    /// Skirmish ally-build: place beside eligible allied buildings.
    ally_build: bool,
}

impl Default for Factory {
    fn default() -> Self {
        Self {
            faction: 0,
            catalog: Vec::new(),
            tabs: Default::default(),
            prod_queue: Vec::new(),
            power: Power::default(),
            rated_power: 0,
            owned_sig: Vec::new(),
            prices: PriceBook::default(),
            owned_idx: Vec::new(),
            owned_idx_scratch: Vec::new(),
            proc_alt: false,
            producers: ProducerCounts::default(),
            low_power_skip: false,
            gate_ok: Vec::new(),
            catalog_revision: 0,
            limit_ok: Vec::new(),
            limit_caps: Vec::new(),
            limit_watch: Vec::new(),
            limit_owned: HashMap::new(),
            limit_queued: HashMap::new(),
            limit_techno: Vec::new(),
            queue_capacity: 30,
            air_slots: 0,
            primary: PrimaryState::default(),
            rallies: RallyBook::default(),
            live_factories: Vec::new(),
            pending_refund: 0,
            progressive: false,
            pending_free: Vec::new(),
            stolen: 0,
            country: None,
            max_tech: DEFAULT_MAX_TECH,
            lifetime_built: HashMap::new(),
            pads: PadBook::default(),
            veteran_types: 0,
            blackout: PowerBlackout::default(),
            extra_output: 0,
            stolen_dirty: false,
            launch_ticks: HashMap::new(),
            doorway_births: Vec::new(),
            ally_build: false,
        }
    }
}

impl Factory {
    pub(super) fn stamp_production(&self, state: &mut rera21_sim::battle::SyncStamp) {
        for queue in &self.tabs {
            state.word(u32::from(queue.paused));
            state.word(queue.items.len() as u32);
            for job in &queue.items {
                state.word(job.type_id.len() as u32);
                for byte in job.type_id.bytes() {
                    state.word(u32::from(byte));
                }
                state.word(job.cost);
                state.word(job.total);
                state.word(job.remaining);
                state.word(u32::from(job.ready));
                job.billing.stamp(state);
            }
        }
    }

    pub(super) fn new(faction: u8) -> Self {
        Self {
            faction: faction.min(2),
            ..Self::default()
        }
    }

    /// The next refresh rebuilds the catalog only for a first acquisition.
    pub(super) fn add_stolen_tech(&mut self, tech: crate::rules::StolenTech) {
        let bit = tech as u8;
        self.stolen_dirty |= self.stolen & bit == 0;
        self.stolen |= bit;
    }

    /// Spy infiltrate of InfantryType / UnitType factory → veteran production unlock.
    /// `factory_kind`: 1 infantry, 2 vehicle (baseline AgentTrait).
    pub(super) fn add_veteran_type(&mut self, factory_kind: u8) {
        if let Some(bit) = veteran_bit_for_factory_kind(factory_kind) {
            self.veteran_types |= bit;
        }
    }

    /// Bind the player country id for RequiredHouses / ForbiddenHouses.
    pub(super) fn set_country(&mut self, country: Option<&str>) {
        self.country = country
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
    }

    /// Session TechLevel cap for catalog membership.
    pub(super) fn set_max_tech(&mut self, level: i32) {
        self.max_tech = level;
    }

    /// Fold bio-reactor ExtraPower×passengers into the next power scan (may be 0).
    pub(super) fn set_extra_output(&mut self, bonus: i32) {
        self.extra_output = bonus;
    }

    /// Enable / disable placing beside eligible allied buildings.
    pub(super) fn set_ally_build(&mut self, enabled: bool) {
        self.ally_build = enabled;
    }

    /// Whether ally-build placement anchors are enabled.
    pub(super) fn ally_build(&self) -> bool {
        self.ally_build
    }

    /// A power outage begins on the triggering tick, including post-production casts.
    pub(super) fn apply_power_blackout(&mut self, frames: u32) {
        self.blackout.restart(frames);
    }

    pub(super) fn blackout_frames(&self) -> u32 {
        self.blackout.remaining()
    }

    /// Veteran factory bitset snapshot (tests / HUD).
    pub(super) fn veteran_types(&self) -> u8 {
        self.veteran_types
    }

    pub(super) fn producer_class(&self, id: u32, techno: &Techno) -> Option<usize> {
        self.live_factories.binary_search(&id).ok()?;
        producer_slot(techno)
    }

    pub(super) fn primary_yard(&self) -> Option<u32> {
        self.primary_factory(catalog::P_BUILDING)
    }

    pub(super) fn refresh_morph(
        &mut self,
        battle: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
    ) {
        self.refresh(battle, rules, meta);
        self.flush_refund(battle);
    }

    /// Crown a living producer as primary for factory class `slot` (Building/Infantry/War/Ship/Air).
    pub(super) fn set_primary_factory(&mut self, slot: usize, producer: u32) -> bool {
        if slot >= catalog::PRIMARY_SLOTS {
            return false;
        }
        if self.live_factories.binary_search(&producer).is_err() {
            return false;
        }
        self.primary.set_crown(slot, Some(producer));
        true
    }

    pub(super) fn catalog_type(&self, index: usize) -> Option<&str> {
        self.catalog.get(index).map(|card| card.type_id.as_str())
    }

    #[cfg(test)]
    pub(super) fn view(&self) -> (Vec<Card>, Option<Current>, Power) {
        let current = project_current(&self.tabs).map(|(_, job)| job_to_current(job));
        (self.catalog.clone(), current, self.power.clone())
    }

    #[cfg(test)]
    pub(super) fn queues(&self) -> Vec<QueueView> {
        let mut out = Vec::new();
        // Land before naval before aircraft; land+naval share HUD vehicles tab.
        for (qi, queue) in self.tabs.iter().enumerate() {
            let Some(head) = queue.head() else {
                continue;
            };
            out.push(QueueView {
                tab: hud_tab(qi),
                head: job_to_current(head),
                paused: queue.paused,
                items: queue.items.iter().map(|j| j.type_id.clone()).collect(),
            });
        }
        out
    }

    /// Project the current production state into a
    /// retired snapshot so its strings and vectors keep their allocations.
    /// The previous contents are never trusted: every field is compared or rewritten.
    pub(super) fn project_into(
        &self,
        catalog: &mut Vec<Card>,
        current: &mut Option<Box<Current>>,
        queues: &mut Option<Box<[QueueView]>>,
    ) -> Power {
        // Exhaustive patterns make a new DTO field a compile error here.
        fn write_card(out: &mut Card, card: &Card) {
            let Card {
                type_id,
                kind,
                tab,
                cost,
                ticks,
                w,
                h,
                unlocked,
                enabled,
                water_bound,
                adjacent,
            } = out;
            type_id.clone_from(&card.type_id);
            *kind = card.kind;
            *tab = card.tab;
            *cost = card.cost;
            *ticks = card.ticks;
            *w = card.w;
            *h = card.h;
            *unlocked = card.unlocked;
            *enabled = card.enabled;
            *water_bound = card.water_bound;
            *adjacent = card.adjacent;
        }

        fn write_current(out: &mut Current, job: &Job) {
            let Current {
                type_id,
                remaining,
                total,
                ready,
                w,
                h,
                water_bound,
                adjacent,
            } = out;
            type_id.clone_from(&job.type_id);
            *remaining = job.remaining;
            *total = job.total;
            *ready = job.ready;
            *w = job.w;
            *h = job.h;
            *water_bound = job.water_bound;
            *adjacent = job.adjacent;
        }

        catalog.truncate(self.catalog.len());
        for (out, card) in catalog.iter_mut().zip(&self.catalog) {
            if out != card {
                write_card(out, card);
            }
        }
        let kept = catalog.len();
        catalog.extend_from_slice(&self.catalog[kept..]);

        match project_current(&self.tabs) {
            Some((_, job)) => match current {
                Some(out) => write_current(out, job),
                None => *current = Some(Box::new(job_to_current(job))),
            },
            None => *current = None,
        }

        // Box -> Vec -> Box keeps the buffer while the number of rows is unchanged.
        let active = self.tabs.iter().filter(|queue| !queue.is_empty()).count();
        let mut rows: Vec<QueueView> = queues.take().map(Vec::from).unwrap_or_default();
        rows.truncate(active);
        rows.reserve_exact(active - rows.len());
        let mut row = 0;
        // FIFO order, as in `queues`: land and naval stay separate rows of one tab.
        for (qi, queue) in self.tabs.iter().enumerate() {
            let Some(head) = queue.head() else {
                continue;
            };
            if let Some(out) = rows.get_mut(row) {
                let QueueView {
                    tab,
                    head: out_head,
                    paused,
                    items,
                } = out;
                *tab = hud_tab(qi);
                write_current(out_head, head);
                *paused = queue.paused;
                items.truncate(queue.len());
                for (item, job) in items.iter_mut().zip(&queue.items) {
                    item.clone_from(&job.type_id);
                }
                let kept = items.len();
                items.extend(queue.items.iter().skip(kept).map(|j| j.type_id.clone()));
            } else {
                rows.push(QueueView {
                    tab: hud_tab(qi),
                    head: job_to_current(head),
                    paused: queue.paused,
                    items: queue.items.iter().map(|j| j.type_id.clone()).collect(),
                });
            }
            row += 1;
        }
        *queues = (!rows.is_empty()).then(|| rows.into_boxed_slice());

        self.power.clone()
    }

    /// True when grid power covers drain (`output >= drain`).
    /// Spy / DrainPower blackout zeroes `power.output` in [`Self::finalize_power`],
    /// so production sees low-power cadence during the outage.
    pub(super) fn power_balance(&self) -> i32 {
        self.power.output.saturating_sub(self.power.drain)
    }

    pub(super) fn control_powered(&self) -> bool {
        self.power.output >= self.power.drain
    }

    /// Primary producer id for a factory class slot (Building/Infantry/War/Ship/Air).
    pub(super) fn primary_factory(&self, slot: usize) -> Option<u32> {
        self.primary.get(slot)
    }

    pub(super) fn is_primary(&self, producer: u32, techno: &Techno) -> bool {
        producer_slot(techno).is_some_and(|slot| self.primary_factory(slot) == Some(producer))
    }

    /// Set rally cell for a living player factory building.
    pub(super) fn set_rally(&mut self, producer: u32, x: i32, y: i32) -> bool {
        if self.live_factories.binary_search(&producer).is_err() {
            return false;
        }
        self.rallies.set(producer, (x, y), true);
        true
    }

    pub(super) fn reset_rally(&mut self, producer: u32, x: i32, y: i32) {
        if self.live_factories.binary_search(&producer).is_ok() {
            self.rallies.set(producer, (x, y), false);
        }
    }

    pub(super) fn record_launch(&mut self, producer: u32, tick: u32) {
        self.launch_ticks.insert(producer, tick.saturating_add(1));
    }

    pub(super) fn shipyard_delivery_elapsed(&self, producer: u32, tick: u32) -> Option<u32> {
        tick.checked_sub(*self.launch_ticks.get(&producer)?)
    }

    pub(super) fn assigned_rally(&self, producer: u32) -> Option<(i32, i32)> {
        self.rallies.assigned(producer)
    }

    pub(super) fn rally_of(&self, producer: u32) -> Option<(i32, i32)> {
        self.rallies.get(producer)
    }

    pub(super) fn refresh(&mut self, b: &Battle, rules: &Rules, meta: &HashMap<u32, UnitMeta>) {
        self.queue_capacity = rules.queue_capacity;
        self.progressive = rules.build_rate.is_some();
        // Release departed aircraft before checking factory availability.
        self.sync_pads(b, rules, meta);
        let scan = self.scan_world(b, rules, meta);
        let owned_changed = scan.owned_changed;
        let proc_changed = scan.proc_alt != self.proc_alt;
        let producers_changed = scan.producers != self.producers;
        let next_power = self.finalize_power(scan.power, b.grid_drained(b.human_side()));
        let power_changed = next_power != self.power;
        let air_changed = scan.air_slots != self.air_slots;
        let primary_changed = scan.primary.primary != self.primary.primary
            || scan.primary.counts != self.primary.counts;
        self.power = next_power;
        self.producers = scan.producers;
        self.proc_alt = scan.proc_alt;
        self.air_slots = scan.air_slots;
        let crowns = self.primary.crown;
        self.primary = scan.primary;
        self.primary.crown = crowns;
        self.primary.retain_live(&self.live_factories);
        self.rallies.retain_live(&self.live_factories);
        self.launch_ticks
            .retain(|id, _| live_unit(b, *id).is_some());
        self.pads.retain_live_pads(&self.live_factories);
        self.ensure_default_rallies(b, rules, meta);
        let stolen_changed = self.stolen_dirty;
        if owned_changed || proc_changed || self.catalog.is_empty() || stolen_changed {
            if owned_changed || self.catalog.is_empty() || stolen_changed {
                // Rebuild already charges with the just-scanned producers / power.
                // Stolen-tech unlocks change catalog membership (RequiresStolen*).
                self.rebuild_catalog(rules);
                self.stolen_dirty = false;
            } else if self.progressive && (producers_changed || power_changed) {
                // PROC/gates path without owned-type rebuild must still apply new speed.
                self.sync_catalog_ticks(rules);
            }
            self.recompute_gates(rules);
            self.pending_refund = self
                .pending_refund
                .saturating_add(self.purge_orphaned(rules));
        } else if self.progressive && (producers_changed || power_changed) {
            // Same owned types can still change producer counts (dual yards / buildup) or power.
            self.sync_catalog_ticks(rules);
        } else if air_changed || primary_changed {
            // Pad loss / capture changes aircraft FIFO capacity and exit priority only.
        }
        self.recompute_limits(b, rules, meta);
        self.apply_enabled(b);
    }

    /// Force catalog / gate / orphan purge after a session TechLevel mutation.
    /// Runs even when owned buildings are unchanged (ordinary `refresh` would skip).
    pub(super) fn refresh_after_tech_change(
        &mut self,
        b: &Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
    ) {
        self.queue_capacity = rules.queue_capacity;
        self.progressive = rules.build_rate.is_some();
        self.sync_pads(b, rules, meta);
        let scan = self.scan_world(b, rules, meta);
        self.power = self.finalize_power(scan.power, b.grid_drained(b.human_side()));
        self.producers = scan.producers;
        self.proc_alt = scan.proc_alt;
        self.air_slots = scan.air_slots;
        let crowns = self.primary.crown;
        self.primary = scan.primary;
        self.primary.crown = crowns;
        self.primary.retain_live(&self.live_factories);
        self.rallies.retain_live(&self.live_factories);
        self.launch_ticks
            .retain(|id, _| live_unit(b, *id).is_some());
        self.pads.retain_live_pads(&self.live_factories);
        self.ensure_default_rallies(b, rules, meta);
        self.rebuild_catalog(rules);
        self.stolen_dirty = false;
        self.recompute_gates(rules);
        self.pending_refund = self
            .pending_refund
            .saturating_add(self.purge_orphaned(rules));
        self.recompute_limits(b, rules, meta);
        self.apply_enabled(b);
    }

    pub(super) fn build(&mut self, b: &mut Battle, type_id: &str) -> Result<(), &'static str> {
        self.flush_refund(b);
        let (card, qi) = {
            let idx = self
                .catalog
                .iter()
                .position(|c| eq_id(&c.type_id, type_id))
                .ok_or("invalid_type")?;
            let qi = self
                .prod_queue
                .get(idx)
                .copied()
                .map(|q| q as usize)
                .filter(|q| *q < QUEUE_COUNT)
                .ok_or("invalid_type")?;
            (self.catalog[idx].clone(), qi)
        };
        // Paused head of the same type: resume without charging (even if full / poor).
        if self.tabs[qi].paused
            && let Some(head) = self.tabs[qi].head_mut()
            && eq_id(&head.type_id, type_id)
        {
            head.billing.restart_timer();
            self.tabs[qi].paused = false;
            self.apply_enabled(b);
            return Ok(());
        }
        let cap = fifo_capacity(qi, self.queue_capacity, self.air_slots);
        if self.tabs[qi].len() >= cap {
            return Err("busy");
        }
        if !card.enabled {
            return Err("disabled");
        }
        if !self.progressive {
            // TODO(compat): bare rules without BuildSpeed keep full upfront charge;
            // replace when progressive build_rate is always present for material rules.
            if !b.spend(card.cost) {
                return Err("no_credits");
            }
        }
        self.tabs[qi].items.push_back(Job {
            type_id: card.type_id,
            kind: card.kind,
            cost: card.cost,
            remaining: card.ticks,
            total: card.ticks,
            ready: false,
            w: card.w,
            h: card.h,
            water_bound: card.water_bound,
            adjacent: card.adjacent,
            billing: Billing::default(),
        });
        // Queue changed: retally BuildLimit from cached caps (no full unit rescan).
        self.retally_limits_from_queues();
        self.apply_enabled(b);
        Ok(())
    }

    pub(super) fn pause_build(&mut self, type_id: &str) -> Result<(), &'static str> {
        let qi = self.queue_of_type(type_id).ok_or("invalid_type")?;
        let queue = &mut self.tabs[qi];
        let head = queue.head().ok_or("empty_queue")?;
        if !eq_id(&head.type_id, type_id) {
            return Err("empty_queue");
        }
        if head.ready {
            return Err("not_ready");
        }
        queue.paused = true;
        Ok(())
    }

    pub(super) fn cancel(&mut self, b: &mut Battle) -> Result<(), &'static str> {
        self.flush_refund(b);
        let qi = project_current(&self.tabs)
            .map(|(t, _)| t as usize)
            .ok_or("empty_queue")?;
        let job = self.tabs[qi].items.pop_front().ok_or("empty_queue")?;
        Self::settle(b, self.refund_for(&job, true));
        self.tabs[qi].paused = false;
        if self.tabs.iter().all(|q| q.is_empty()) {
            self.low_power_skip = false;
        }
        self.retally_limits_from_queues();
        self.apply_enabled(b);
        Ok(())
    }

    pub(super) fn cancel_type(
        &mut self,
        b: &mut Battle,
        type_id: &str,
    ) -> Result<(), &'static str> {
        self.flush_refund(b);
        let qi = self.queue_of_type(type_id).ok_or("invalid_type")?;
        let (job, was_head) = {
            let queue = &mut self.tabs[qi];
            // The active job is stored at the front, ahead of waiting copies.
            let idx = queue
                .items
                .iter()
                .skip(1)
                .position(|j| eq_id(&j.type_id, type_id))
                .map(|i| i + 1)
                .or_else(|| {
                    queue
                        .head()
                        .filter(|j| eq_id(&j.type_id, type_id))
                        .map(|_| 0)
                })
                .ok_or("empty_queue")?;
            let was_head = idx == 0;
            let job = queue.items.remove(idx).ok_or("empty_queue")?;
            (job, was_head)
        };
        Self::settle(b, self.refund_for(&job, was_head));
        if was_head {
            self.tabs[qi].paused = false;
        }
        if self.tabs.iter().all(|q| q.is_empty()) {
            self.low_power_skip = false;
        }
        self.retally_limits_from_queues();
        self.apply_enabled(b);
        Ok(())
    }

    pub(super) fn cancel_type_all(
        &mut self,
        b: &mut Battle,
        type_id: &str,
    ) -> Result<(), &'static str> {
        self.flush_refund(b);
        let qi = self.queue_of_type(type_id).ok_or("invalid_type")?;
        let head_refund = self.tabs[qi].head().map_or(0, |j| self.refund_for(j, true));
        let queue = &mut self.tabs[qi];
        let was_head = queue.head().is_some_and(|j| eq_id(&j.type_id, type_id));
        let before = queue.items.len();
        let progressive = self.progressive;
        let mut total_refund = if progressive && was_head {
            head_refund
        } else {
            0
        };
        queue.items.retain(|job| {
            if !eq_id(&job.type_id, type_id) {
                return true;
            }
            if !progressive {
                total_refund = total_refund.saturating_add(i64::from(job.cost));
            }
            false
        });
        if before == queue.items.len() {
            return Err("empty_queue");
        }
        if was_head {
            queue.paused = false;
        }
        Self::settle(b, total_refund);
        if self.tabs.iter().all(|q| q.is_empty()) {
            self.low_power_skip = false;
        }
        self.retally_limits_from_queues();
        self.apply_enabled(b);
        Ok(())
    }

    /// Test-only wrapper; production uses [`Self::tick_with_side_income`].
    #[cfg(test)]
    pub(super) fn tick(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &mut HashMap<u32, UnitMeta>,
        next_id: &mut u32,
    ) {
        let mut live = LiveBattle::new(b, rules, meta, next_id);
        self.tick_with_side_income(&mut live, None, |_| {});
    }

    /// Session economy path: FreeUnit blocked refunds can land in `income[owner_side]`.
    pub(super) fn tick_with_side_income(
        &mut self,
        live: &mut LiveBattle<'_>,
        credit: Option<FreeCredit<'_>>,
        mut delivered: impl FnMut(&Techno),
    ) {
        let rules = live.rules;
        // Reuse the same ordered side rows across human factories and
        // computer houses. A roster edit invalidates shifted row numbers.
        live.battle.prepare_side_rows();
        // Idle frames still need power / ownership / credit gates (destroy, income, base).
        // Catalog rebuilds on owned_sig change; progressive T syncs on producer/power change.
        self.refresh(live.battle, rules, live.meta);
        self.flush_refund(live.battle);
        // FreeUnit: consume sparse ready buildings after battle.tick advanced buildup.
        let mut credit = credit.unwrap_or(FreeCredit::Player(self.country.as_deref()));
        sweep_pending_free(&mut self.pending_free, live, &mut credit);
        let any_active = self
            .tabs
            .iter()
            .any(|q| q.head().map(|j| !j.ready && !q.paused).unwrap_or(false));
        if !any_active {
            return;
        }
        if self.progressive {
            // Low power is folded into cached catalog T; do not skip alternate ticks.
            // Land (Q_LAND) charges before naval (Q_NAVAL) on the shared balance.
            for qi in 0..QUEUE_COUNT {
                self.advance_tab_billed(live, qi, &mut delivered);
            }
            return;
        }
        // TODO(compat): bare rules without BuildSpeed keep alternate-tick low-power stall.
        let powered = self.control_powered();
        let advance = if !powered {
            self.low_power_skip = !self.low_power_skip;
            !self.low_power_skip
        } else {
            self.low_power_skip = false;
            true
        };
        if !advance {
            return;
        }
        for qi in 0..QUEUE_COUNT {
            self.advance_tab(live, qi, &mut delivered);
        }
    }

    /// Borrow the same job used by place / place_type. No HUD queue projection.
    pub(super) fn ready_building(&self, type_id: Option<&str>) -> Option<(&str, i32, i32)> {
        let head = match type_id {
            Some(tid) => {
                let job = self.tabs[self.queue_of_type(tid)?].head()?;
                if !eq_id(&job.type_id, tid) {
                    return None;
                }
                job
            }
            None => project_current(&self.tabs)?.1,
        };
        (head.kind == KIND_BUILDING && head.ready).then_some((&head.type_id, head.w, head.h))
    }

    pub(super) fn place(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &mut HashMap<u32, UnitMeta>,
        next_id: &mut u32,
        x: i32,
        y: i32,
    ) -> Result<(), &'static str> {
        self.flush_refund(b);
        let (qi, job) = {
            let (qi, job) = project_current(&self.tabs).ok_or("empty_queue")?;
            if job.kind != KIND_BUILDING || !job.ready {
                return Err("not_ready");
            }
            (qi as usize, job.clone())
        };
        let mut live = LiveBattle::new(b, rules, meta, next_id);
        let placed = commit_place(&mut live, (x, y), &job, self.ally_build, self.veteran_types)?;
        if let Some(id) = placed {
            self.note_free_unit(&mut live, id);
        }
        let _ = self.tabs[qi].items.pop_front();
        self.tabs[qi].paused = false;
        if self.tabs.iter().all(|q| q.is_empty()) {
            self.low_power_skip = false;
        }
        self.refresh(b, rules, meta);
        self.flush_refund(b);
        Ok(())
    }

    pub(super) fn place_type(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &mut HashMap<u32, UnitMeta>,
        next_id: &mut u32,
        cell: (i32, i32),
        type_id: &str,
    ) -> Result<(), &'static str> {
        self.flush_refund(b);
        let qi = self.queue_of_type(type_id).ok_or("invalid_type")?;
        let job = {
            let head = self.tabs[qi].head().ok_or("empty_queue")?;
            if !eq_id(&head.type_id, type_id) {
                return Err("empty_queue");
            }
            if head.kind != KIND_BUILDING || !head.ready {
                return Err("not_ready");
            }
            head.clone()
        };
        let mut live = LiveBattle::new(b, rules, meta, next_id);
        let placed = commit_place(&mut live, cell, &job, self.ally_build, self.veteran_types)?;
        if let Some(id) = placed {
            self.note_free_unit(&mut live, id);
        }
        *self.lifetime_built.entry(job.type_id.clone()).or_insert(0) += 1;
        let _ = self.tabs[qi].items.pop_front();
        self.tabs[qi].paused = false;
        if self.tabs.iter().all(|q| q.is_empty()) {
            self.low_power_skip = false;
        }
        self.refresh(b, rules, meta);
        self.flush_refund(b);
        Ok(())
    }

    pub(super) fn crew_prices(&self) -> PriceBook {
        self.prices
    }

    pub(super) fn structure_refund(&self, rules: &Rules, techno: &Techno) -> u32 {
        self.prices.structure_refund(rules, techno)
    }

    pub(super) fn sell(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &mut HashMap<u32, UnitMeta>,
        id: u32,
    ) -> Result<(), &'static str> {
        self.flush_refund(b);
        let unit = b
            .units()
            .iter()
            .find(|u| u.id == id)
            .copied()
            .ok_or("invalid_target")?;
        if unit.side != b.human_side() || unit.hp <= 0 || unit.kind != KIND_BUILDING {
            return Err("invalid_target");
        }
        let type_id = meta
            .get(&id)
            .and_then(|m| m.type_id.clone())
            .ok_or("invalid_target")?;
        let techno = rules.get(&type_id).ok_or("invalid_target")?;
        // Player sell cursor gates Unsellable; scripted scenario_sell bypasses at session.
        if techno.unsellable {
            return Err("invalid_target");
        }
        let refund = self.structure_refund(rules, techno);
        // Evacuate bio / bunker / hospital cargo onto the perimeter before the
        // hull is removed — remove_structure alone clears pending approaches
        // but does not run the facility unload path.
        let _ = b.exit_building(id);
        if !b.remove_structure(id) {
            return Err("invalid_target");
        }
        meta.remove(&id);
        // Drop dock reservations and producer-specific launch state.
        self.pads.release_pad(id);
        self.rallies.clear(id);
        self.launch_ticks.remove(&id);
        if refund > 0 {
            b.grant(refund);
        }
        self.refresh(b, rules, meta);
        self.flush_refund(b);
        Ok(())
    }

    fn advance_tab(
        &mut self,
        live: &mut LiveBattle<'_>,
        tab: usize,
        delivered: &mut impl FnMut(&Techno),
    ) {
        if self.tabs[tab].paused {
            return;
        }
        {
            let Some(job) = self.tabs[tab].head_mut() else {
                return;
            };
            if job.ready {
                return;
            }
            if job.remaining > 0 {
                job.remaining -= 1;
            }
            if job.remaining > 0 {
                return;
            }
            if job.kind == KIND_BUILDING {
                job.ready = true;
                return;
            }
        }
        let type_id = match self.tabs[tab].head() {
            Some(job) => job.type_id.clone(),
            None => return,
        };
        self.deliver_head(live, tab, type_id, delivered);
    }

    /// Hand a finished mobile to its producer. The producer makes one attempt.
    /// Money comes back at once for a product that cannot leave, and the next
    /// item takes its place. A producer that has yet to open keeps the item.
    fn deliver_head(
        &mut self,
        live: &mut LiveBattle<'_>,
        tab: usize,
        type_id: String,
        delivered: &mut impl FnMut(&Techno),
    ) {
        let rules = live.rules;
        let outcome = self.spawn_mobile(live, &type_id);
        match outcome {
            Ok(()) => {
                if let Some(techno) = rules.get(&type_id) {
                    live.battle
                        .score_production(live.battle.human_side(), techno.kind);
                    delivered(techno);
                }
                *self.lifetime_built.entry(type_id).or_insert(0) += 1;
            }
            Err(EXIT_BUSY | EXIT_SEALED) => {
                if let Some(job) = self.tabs[tab].head() {
                    Self::settle(live.battle, self.refund_for(job, true));
                }
            }
            Err(_) => return,
        }
        let _ = self.tabs[tab].items.pop_front();
        self.tabs[tab].paused = false;
        // Exit changed owned + queue: one roster pass, not per-card rescans.
        self.recompute_limits(live.battle, rules, live.meta);
        self.apply_enabled(live.battle);
    }

    /// Let a finished mobile out of its producer.
    fn spawn_mobile(
        &mut self,
        live: &mut LiveBattle<'_>,
        type_id: &str,
    ) -> Result<(), &'static str> {
        let rules = live.rules;
        let techno = rules.get(type_id).ok_or("invalid_type")?;
        // AirportBound / PadAircraft only: book a helipad dock (baseline produceAircraftAt).
        // Vertical vehicle products are released through the weapons factory roof.
        if is_pad_aircraft(rules, techno) {
            let Some((pad, dock, x, y)) = find_air_pad(
                live.battle,
                rules,
                live.meta,
                &self.primary,
                &self.pads,
                techno,
            ) else {
                return Err("cannot_place");
            };
            self.pads.occupy(pad, dock, 0);
            match spawn_named_exact_side(live, type_id, (x, y), live.battle.human_side()) {
                Ok(id) => {
                    self.pads.occupy(pad, dock, id);
                    live.battle.dock_new_aircraft(id, pad);
                    // A completed order leaves the FIFO on this step. Do not
                    // expose its slot to new orders before the next world scan.
                    if rules.general.pad_aircraft.is_empty() || rules.is_pad_aircraft(type_id) {
                        self.air_slots = self.air_slots.saturating_sub(1);
                    }
                    live.battle.note_unit_created(pad, id);
                    promote_if_veteran(live.battle, rules, techno, id, self.veteran_types);
                    // Docked craft stay on the pad (baseline AircraftType does not auto-rally).
                    Ok(())
                }
                Err(e) => {
                    self.pads.release_dock(pad, dock);
                    Err(e)
                }
            }
        } else if techno.kind == KIND_VEHICLE && !needs_shipyard(techno) {
            match spawn_via_war_factory(
                live,
                techno,
                live.battle.human_side(),
                self.primary.get(catalog::P_WAR),
                Some(&self.rallies),
            ) {
                WarExit::Spawned { vehicle } => {
                    promote_if_veteran(live.battle, rules, techno, vehicle, self.veteran_types);
                    Ok(())
                }
                WarExit::Busy => Err(EXIT_BUSY),
                WarExit::Blocked => Err("cannot_place"),
                // Non-weapons producers have no authored exit lane.
                WarExit::Compat => {
                    let (fx, fy, producer) =
                        find_factory_anchor(live.battle, live.meta, rules, techno, &self.primary)
                            .ok_or("cannot_place")?;
                    let id =
                        release_near(live, type_id, (fx, fy, producer), live.battle.human_side())?;
                    if let Some((rx, ry)) = self.rallies.get(producer) {
                        live.battle.move_to(&[id], rx, ry);
                    }
                    promote_if_veteran(live.battle, rules, techno, id, self.veteran_types);
                    Ok(())
                }
            }
        } else if techno.kind == KIND_INFANTRY {
            let (_, _, producer) =
                find_factory_anchor(live.battle, live.meta, rules, techno, &self.primary)
                    .ok_or("cannot_place")?;
            let id = barracks_release(
                live,
                techno,
                producer,
                live.battle.human_side(),
                RecruitOrders::Rally(Some(&self.rallies)),
                &mut self.doorway_births,
            )?;
            promote_if_veteran(live.battle, rules, techno, id, self.veteran_types);
            Ok(())
        } else {
            // A directed launch and a rendezvous are separate decisions.
            // An automatic point can be inside the completed yard.
            let (fx, fy, producer) = naval::shipyard_anchor(
                live.battle,
                live.meta,
                rules,
                &self.primary,
                Some(&self.rallies),
                techno,
            )
            .ok_or_else(|| {
                naval::launch_refusal(live.battle, live.meta, rules, live.battle.human_side())
            })?;
            let id = launch_vessel(
                live,
                techno,
                live.battle.human_side(),
                (fx, fy, producer),
                self.rallies.assigned(producer),
                self.rallies.get(producer),
            )?;
            self.launch_ticks
                .insert(producer, live.battle.tick_count().saturating_add(1));
            promote_if_veteran(live.battle, rules, techno, id, self.veteran_types);
            Ok(())
        }
    }

    /// Progressive path: charge from live credits each tick; ready only when fully paid.
    /// Uses catalog-cached T from the last producer/power sync — never rescans units here.
    fn advance_tab_billed(
        &mut self,
        live: &mut LiveBattle<'_>,
        tab: usize,
        delivered: &mut impl FnMut(&Techno),
    ) {
        let rules = live.rules;
        if self.tabs[tab].paused {
            return;
        }
        if rules.build_rate.is_none() {
            return;
        }
        let type_id = {
            let Some(job) = self.tabs[tab].head_mut() else {
                return;
            };
            if job.ready {
                return;
            }
            let charge = job
                .billing
                .advance(job.cost, job.total, live.battle.credits());
            if charge > 0 {
                let _ = live.battle.spend(charge);
            }
            job.remaining = job.billing.remaining(job.total);
            if !job.billing.ready() {
                return;
            }
            job.remaining = 0;
            if job.kind == KIND_BUILDING {
                job.ready = true;
                return;
            }
            job.type_id.clone()
        };
        self.deliver_head(live, tab, type_id, delivered);
    }

    fn refund_for(&self, job: &Job, active: bool) -> i64 {
        if !self.progressive {
            return i64::from(job.cost);
        }
        if !active {
            return 0;
        }
        let price = self
            .catalog
            .iter()
            .find(|c| eq_id(&c.type_id, &job.type_id))
            .map_or(job.cost, |card| card.cost);
        let balance = job.cost.saturating_sub(job.billing.paid());
        i64::from(price) - i64::from(balance)
    }

    fn settle(b: &mut Battle, adjustment: i64) {
        if adjustment < 0 {
            let debit = adjustment.unsigned_abs().min(u64::from(b.credits()));
            let _ = b.spend(debit as u32);
        } else {
            b.grant(adjustment.min(i64::from(u32::MAX)) as u32);
        }
    }

    fn queue_of_type(&self, type_id: &str) -> Option<usize> {
        self.catalog
            .iter()
            .position(|c| eq_id(&c.type_id, type_id))
            .and_then(|i| self.prod_queue.get(i).copied())
            .map(|q| q as usize)
            .filter(|q| *q < QUEUE_COUNT)
    }

    fn flush_refund(&mut self, b: &mut Battle) {
        if self.pending_refund != 0 {
            Self::settle(b, self.pending_refund);
            self.pending_refund = 0;
        }
    }

    /// Drop queued jobs that fail `gate_ok` (lost factory or required prereq).
    /// Head removal clears pause, tail-only removal leaves head pause.
    fn purge_orphaned(&mut self, _rules: &Rules) -> i64 {
        let mut refund = 0i64;
        for qi in 0..QUEUE_COUNT {
            refund = refund.saturating_add(self.purge_failed_gates(qi));
        }
        refund
    }

    /// Keep jobs whose catalog gate is still true; settle any abandoned head.
    fn purge_failed_gates(&mut self, tab: usize) -> i64 {
        if self.tabs[tab].is_empty() {
            return 0;
        }
        let old_head = self.tabs[tab].head().map(|j| j.type_id.clone());
        let mut refund = 0i64;
        let mut kept = VecDeque::new();
        let mut active = true;
        while let Some(job) = self.tabs[tab].items.pop_front() {
            if self.gate_allows(&job.type_id) {
                kept.push_back(job);
            } else {
                refund = refund.saturating_add(self.refund_for(&job, active));
            }
            active = false;
        }
        self.tabs[tab].items = kept;
        let new_head = self.tabs[tab].head().map(|j| j.type_id.clone());
        // Head gone or replaced → clear pause; tail-only drop keeps head pause/progress.
        if old_head != new_head {
            self.tabs[tab].paused = false;
        }
        refund
    }

    fn gate_allows(&self, type_id: &str) -> bool {
        self.catalog
            .iter()
            .position(|c| eq_id(&c.type_id, type_id))
            .and_then(|i| self.gate_ok.get(i).copied())
            .unwrap_or(false)
    }

    fn rebuild_catalog(&mut self, rules: &Rules) {
        let producers = self.producers;
        let output = self.power.output;
        let drain = self.power.drain;
        let ticks =
            |techno: &Techno| catalog_charge_ticks(rules, techno, &producers, output, drain);
        let (catalog, queues) = rebuild_cards(
            (self.faction, &self.owned_sig),
            rules,
            self.max_tech,
            self.country.as_deref(),
            self.stolen,
            &self.prices,
            ticks,
        );
        if self.progressive {
            // The active contract keeps its unpaid balance. Waiting copies
            // have no balance until the preceding item leaves the factory.
            for queue in &mut self.tabs {
                for (index, job) in queue.items.iter_mut().enumerate() {
                    if let Some(item) = rules.get(&job.type_id) {
                        if index != 0 {
                            job.cost = self.prices.price(rules, item);
                        }
                        job.total = ticks(item);
                        job.remaining = job.billing.remaining(job.total);
                    }
                }
            }
        }
        self.catalog = catalog;
        self.prod_queue = queues;
    }

    fn sync_catalog_ticks(&mut self, rules: &Rules) {
        let producers = self.producers;
        let output = self.power.output;
        let drain = self.power.drain;
        for card in &mut self.catalog {
            let Some(techno) = rules.get(&card.type_id) else {
                continue;
            };
            card.ticks = catalog_charge_ticks(rules, techno, &producers, output, drain);
        }
        // Update queued durations when rates change, outside the per-step charge path.
        for job in self.tabs.iter_mut().flat_map(|queue| &mut queue.items) {
            if let Some(item) = rules.get(&job.type_id) {
                job.total = catalog_charge_ticks(rules, item, &producers, output, drain);
                job.remaining = job.billing.remaining(job.total);
            }
        }
    }

    fn recompute_gates(&mut self, rules: &Rules) {
        self.catalog_revision = self.catalog_revision.wrapping_add(1);
        self.gate_ok.clear();
        self.gate_ok.reserve(self.catalog.len());
        let country = self.country.as_deref();
        for card in &self.catalog {
            let ok = match rules.get(&card.type_id) {
                Some(techno) => {
                    has_factory_for(&self.owned_sig, rules, techno)
                        && meets_prerequisites_with_proc(
                            &self.owned_sig,
                            rules,
                            techno,
                            self.proc_alt,
                        )
                        && rules.meets_stolen_tech(techno, self.stolen)
                        && rules.available_to_country(techno, country)
                }
                None => false,
            };
            self.gate_ok.push(ok);
        }
    }

    /// BuildLimit gates: one unit pass + one queue pass, then per-card queries.
    /// Unlimited / zero / negative limits skip roster tallies entirely.
    fn recompute_limits(&mut self, b: &Battle, rules: &Rules, meta: &HashMap<u32, UnitMeta>) {
        let n = self.catalog.len();
        self.limit_ok.clear();
        self.limit_ok.reserve(n);
        self.limit_caps.clear();
        self.limit_caps.reserve(n);
        self.limit_techno.clear();
        self.limit_techno.reserve(n);
        self.limit_watch.clear();
        self.limit_owned.clear();

        for card in &self.catalog {
            match rules.get(&card.type_id) {
                Some(techno) => {
                    let limit = rules.build_limit_of(techno);
                    self.limit_caps.push(limit);
                    if limit_needs_roster_tally(limit) {
                        self.limit_watch.push(techno.index);
                        self.limit_techno.push(Some(techno.index));
                    } else {
                        self.limit_techno.push(None);
                    }
                }
                None => {
                    self.limit_caps.push(0);
                    self.limit_techno.push(None);
                }
            }
        }
        self.limit_watch.sort_unstable();
        self.limit_watch.dedup();

        if !self.limit_watch.is_empty() {
            for (_, unit) in b.units_on_side(b.human_side()) {
                if unit.hp <= 0 {
                    continue;
                }
                let Some(tid) = meta.get(&unit.id).and_then(|m| m.type_id.as_deref()) else {
                    continue;
                };
                let Some(techno) = rules.get(tid) else {
                    continue;
                };
                if self.limit_watch.binary_search(&techno.index).is_err()
                    || !rules.tracks_ownership(techno)
                {
                    continue;
                }
                let slot = self.limit_owned.entry(techno.index).or_insert(0);
                *slot = (*slot).saturating_add(1);
            }
        }

        self.write_limit_ok_from_owned_and_queues();
    }

    /// After enqueue/cancel: recount queue jobs only; reuse last owned tallies.
    fn retally_limits_from_queues(&mut self) {
        if self.limit_caps.len() != self.catalog.len()
            || self.limit_techno.len() != self.catalog.len()
        {
            return;
        }
        self.write_limit_ok_from_owned_and_queues();
    }

    fn write_limit_ok_from_owned_and_queues(&mut self) {
        // One queue pass: only cards with positive finite BuildLimit are tallied.
        self.limit_queued.clear();
        if !self.limit_watch.is_empty() {
            let catalog = &self.catalog;
            let techno = &self.limit_techno;
            let queued = &mut self.limit_queued;
            for_each_job(&self.tabs, |job| {
                for (i, card) in catalog.iter().enumerate() {
                    let Some(idx) = techno.get(i).copied().flatten() else {
                        continue;
                    };
                    if !eq_id(&job.type_id, &card.type_id) {
                        continue;
                    }
                    let slot = queued.entry(idx).or_insert(0);
                    *slot = (*slot).saturating_add(1);
                    break;
                }
            });
        }

        self.limit_ok.clear();
        self.limit_ok.reserve(self.catalog.len());
        for i in 0..self.catalog.len() {
            let limit = self.limit_caps.get(i).copied().unwrap_or(0);
            let ok = if !limit_needs_roster_tally(limit) {
                let life = if limit < 0 {
                    self.lifetime_of(&self.catalog[i].type_id)
                } else {
                    0
                };
                admits_build_limit(limit, 0, 0, life)
            } else {
                let techno = self.limit_techno.get(i).copied().flatten();
                let owned = techno
                    .and_then(|idx| self.limit_owned.get(&idx).copied())
                    .unwrap_or(0);
                let q = techno
                    .and_then(|idx| self.limit_queued.get(&idx).copied())
                    .unwrap_or(0);
                admits_build_limit(limit, owned, q, 0)
            };
            self.limit_ok.push(ok);
        }
    }

    fn lifetime_of(&self, type_id: &str) -> u32 {
        self.lifetime_built
            .get(type_id)
            .copied()
            .or_else(|| {
                self.lifetime_built
                    .iter()
                    .find(|(k, _)| eq_id(k, type_id))
                    .map(|(_, v)| *v)
            })
            .unwrap_or(0)
    }

    /// Requirements for a new order before the factory checks queue space.
    fn can_order(&self, i: usize, credits: u32) -> bool {
        let card = &self.catalog[i];
        card.unlocked
            && self.limit_ok.get(i).copied().unwrap_or(true)
            // Progressive production charges per tick.
            && (self.progressive || credits >= card.cost)
    }

    fn apply_enabled(&mut self, b: &Battle) {
        let credits = b.credits();
        let cap = self.queue_capacity;
        let air = self.air_slots;
        let full = [
            self.tabs[0].len() >= fifo_capacity(0, cap, air),
            self.tabs[1].len() >= fifo_capacity(1, cap, air),
            self.tabs[2].len() >= fifo_capacity(2, cap, air),
            self.tabs[3].len() >= fifo_capacity(3, cap, air),
            self.tabs[4].len() >= fifo_capacity(4, cap, air),
            self.tabs[5].len() >= fifo_capacity(5, cap, air),
        ];
        for i in 0..self.catalog.len() {
            let qi = self.prod_queue.get(i).copied().unwrap_or(0) as usize;
            let queue_full = full.get(qi).copied().unwrap_or(true);
            self.catalog[i].unlocked = self.gate_ok.get(i).copied().unwrap_or(false);
            self.catalog[i].enabled = !queue_full && self.can_order(i, credits);
        }
    }

    /// Seed default rallies for new producers (BuildingType / AircraftType skip per baseline).
    fn ensure_default_rallies(&mut self, b: &Battle, rules: &Rules, meta: &HashMap<u32, UnitMeta>) {
        for &id in &self.live_factories {
            if self.rallies.initialized(id) {
                continue;
            }
            let Some(tid) = meta.get(&id).and_then(|m| m.type_id.as_deref()) else {
                continue;
            };
            let Some(techno) = rules.get(tid) else {
                continue;
            };
            // Baseline FactoryTrait: BuildingType and AircraftType do not auto-rally.
            if eq_id(&techno.factory, FACTORY_BUILDING) || is_aircraft_factory(techno) {
                continue;
            }
            let Some(idx) = b.units().binary_search_by_key(&id, |u| u.id).ok() else {
                continue;
            };
            let u = &b.units()[idx];
            let target = default_rally_for(b, rules, id, u.x, u.y, techno);
            self.rallies.store(id, target, false);
        }
    }

    /// Takeoff releases pad docks; return reclaim occupies free cells.
    fn sync_pads(&mut self, b: &Battle, rules: &Rules, meta: &HashMap<u32, UnitMeta>) {
        self.pads.retain_live_craft(b);
        self.pads.release_departed(b, rules, meta);
        self.pads.reclaim_landed(b, rules, meta);
    }

    /// Apply ExtraPower bonus then spy blackout (no frame decay — see [`Self::decay_blackout`]).
    fn finalize_power(&self, mut power: Power, drained: bool) -> Power {
        if self.extra_output > 0 {
            power.output = power.output.saturating_add(self.extra_output);
        } else if self.extra_output < 0 {
            // Exotic negative ExtraPower trims rated output (floor at 0).
            power.output = power.output.saturating_add(self.extra_output).max(0);
        }
        if drained || self.blackout.remaining() > 0 {
            power.output = 0;
        }
        power
    }

    /// The house clock advances before this tick's new outages and grid refresh.
    pub(super) fn decay_blackout(&mut self) {
        self.blackout.advance();
    }
}

pub(super) fn ticks_for(cost: u32) -> u32 {
    // TODO(compat): bare rules without BuildSpeed; fixed cost→ticks only.
    // Progressive path uses BuildRate::charge_ticks instead. Replace when material
    // rules always carry General.BuildSpeed.
    (cost.saturating_mul(45) / 100).max(15)
}

/// Own producers by factory class (no type dedup; includes buildup; excludes dead/allies).
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct ProducerCounts {
    building: u32,
    infantry: u32,
    war: u32,
    ship: u32,
    air: u32,
}

impl ProducerCounts {
    fn for_techno(self, rules: &Rules, techno: &Techno) -> u32 {
        match techno.kind {
            KIND_BUILDING => self.building,
            KIND_INFANTRY => self.infantry,
            KIND_VEHICLE if is_aircraft_product(rules, techno) => self.air.max(1),
            KIND_VEHICLE if needs_shipyard(techno) => self.ship,
            KIND_VEHICLE => self.war,
            _ => 1,
        }
    }
}

/// One scan pass: power / producers / PROC / air slots / primary; owned idx compared in place.
struct WorldScan {
    power: Power,
    producers: ProducerCounts,
    proc_alt: bool,
    owned_changed: bool,
    air_slots: usize,
    primary: PrimaryState,
}

impl Factory {
    /// Acquisition grants production capacity, prerequisites and power on the placement tick.
    /// Reuses `owned_idx_scratch`; rebuilds `owned_sig` strings only when the index set changes.
    fn scan_world(
        &mut self,
        b: &Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
    ) -> WorldScan {
        self.owned_idx_scratch.clear();
        let mut prices = PriceBook::for_country(rules, self.country.as_deref());
        let mut power = Power::default();
        self.rated_power = 0;
        let mut producers = ProducerCounts::default();
        let mut primary = PrimaryState::default();
        self.live_factories.clear();
        let mut proc_alt = false;
        let mut air_capacity = 0usize;
        let mut roster = 0usize;
        let air_queue = &self.tabs[Q_AIRCRAFT];
        let mut needs_pad = air_queue
            .head()
            .filter(|_| !air_queue.paused)
            .and_then(|job| rules.get(&job.type_id));
        for (ui, unit) in b.units_on_side(b.human_side()) {
            if unit.hp <= 0 {
                continue;
            }
            let Some(info) = meta.get(&unit.id) else {
                continue;
            };
            let Some(tid) = info.type_id.as_ref() else {
                continue;
            };
            if unit.kind == KIND_VEHICLE || unit.kind == KIND_INFANTRY {
                // An aircraft in flight still counts against the house limit.
                if unit.kind == KIND_VEHICLE && rules.is_pad_aircraft(tid) {
                    roster += 1;
                }
                // Alternate vehicles satisfy PROC only; never enter owned building signature.
                if unit.kind == KIND_VEHICLE && !proc_alt && rules.is_proc_alternate(tid) {
                    proc_alt = true;
                }
                continue;
            }
            if unit.kind != KIND_BUILDING {
                continue;
            }
            let Some(techno) = rules.get(tid) else {
                continue;
            };
            // Speed counts the plant as soon as it exists (including BuildUp).
            if eq_id(&techno.factory, FACTORY_BUILDING) {
                producers.building = producers.building.saturating_add(1);
            }
            if eq_id(&techno.factory, FACTORY_INFANTRY) {
                producers.infantry = producers.infantry.saturating_add(1);
            }
            if is_war_factory(techno) {
                producers.war = producers.war.saturating_add(1);
            }
            if is_shipyard(techno) {
                producers.ship = producers.ship.saturating_add(1);
            }
            if let Some(ability) = rules.abilities(techno.index)
                && ability.helipad
            {
                // Capacity is house-wide. A queued craft still needs a compatible
                // producer before it may start spending the player's credits.
                air_capacity += usize::from(ability.number_of_docks.max(1));
                if let Some(product) = needs_pad
                    && self
                        .pads
                        .production_dock(b, rules, unit.id, techno, ability, product)
                        .is_some()
                {
                    needs_pad = None;
                }
            }
            if is_aircraft_factory(techno) {
                producers.air = producers.air.saturating_add(1);
            }
            if let Some(slot) = producer_slot(techno) {
                // Primary crowns any living producer, including under construction.
                primary.note(slot, unit.id);
                self.live_factories.push(unit.id);
            }
            // Price modifiers belong to operational facilities. The house
            // already owns the foundation while its construction art plays.
            if b.buildup(unit.id).is_none() {
                prices.consider(rules, techno);
            }
            self.owned_idx_scratch.push(techno.index);
            self.rated_power = self
                .rated_power
                .saturating_add(techno.power.saturating_abs());
            if techno.power > 0 {
                let max_hp = info.max_hp.filter(|&h| h > 0).unwrap_or(unit.hp);
                let output = super::facilities::facility_scaled_power(
                    techno.power,
                    0,
                    b.grid_health(ui),
                    max_hp,
                );
                power.output = power.output.saturating_add(output);
            } else if techno.power < 0 {
                power.drain = power.drain.saturating_add(techno.power.saturating_neg());
            }
        }
        debug_assert!(self.live_factories.is_sorted());
        self.live_factories.dedup();
        self.owned_idx_scratch.sort_unstable();
        self.owned_idx_scratch.dedup();
        // Exact index equality — not a collision-prone hash fingerprint.
        // Multiple plants of the same type stack even when the set of type ids is unchanged.
        let owned_changed = self.owned_idx_scratch != self.owned_idx || prices != self.prices;
        self.prices = prices;
        if owned_changed {
            self.owned_idx.clear();
            self.owned_idx.extend_from_slice(&self.owned_idx_scratch);
            self.owned_sig.clear();
            self.owned_sig.reserve(self.owned_idx.len());
            for &idx in &self.owned_idx {
                if let Some(techno) = rules.get_by_index(idx) {
                    self.owned_sig.push(techno.id.clone());
                }
            }
        }
        if needs_pad.is_some() {
            self.tabs[Q_AIRCRAFT].paused = true;
        }
        if rules.general.pad_aircraft.is_empty() {
            roster = self.pads.used_total() as usize;
        }
        let air_slots = air_capacity.saturating_sub(roster);
        WorldScan {
            power,
            producers,
            proc_alt,
            owned_changed,
            air_slots,
            primary,
        }
    }
}

fn catalog_charge_ticks(
    rules: &Rules,
    techno: &Techno,
    producers: &ProducerCounts,
    output: i32,
    drain: i32,
) -> u32 {
    match rules.build_rate.as_ref() {
        Some(rate) => rate.charge_ticks(
            &techno.id,
            techno.cost,
            producers.for_techno(rules, techno),
            output,
            drain,
        ),
        None => ticks_for(techno.cost),
    }
}

pub(super) fn foundation_of(type_id: &str, kind: u8) -> (i32, i32) {
    if kind != KIND_BUILDING {
        return (1, 1);
    }
    let id = type_id.to_ascii_uppercase();
    match id.as_str() {
        "GACNST" | "NACNST" | "YACNST" => (4, 4),
        "GAPOWR" | "YAPOWR" => (2, 2),
        "NAPOWR" => (3, 2),
        "GAPILE" => (3, 2),
        "NAHAND" => (2, 2),
        "YABRCK" => (2, 3),
        "GAREFN" | "NAREFN" => (4, 3),
        "YAREFN" => (2, 2),
        "GAWEAP" | "NAWEAP" | "YAWEAP" => (5, 3),
        "GAYARD" | "NAYARD" | "YAYARD" => (4, 4),
        "GAAIRC" | "AMRADR" => (3, 2),
        "NARADR" => (2, 2),
        "GATECH" | "YATECH" => (3, 2),
        "NATECH" => (3, 3),
        "GADEPT" | "NADEPT" | "YADEPT" => (3, 3),
        "YAPSYT" => (3, 3),
        "NANRCT" => (4, 4),
        "YAGRND" => (3, 3),
        // Explicit 1×1 defenses (also the default); kept for roster clarity.
        "NASAM" | "ATESLA" | "NAFLAK" | "TESLA" | "YAGGUN" => (1, 1),
        _ => (1, 1),
    }
}

/// Rules `Foundation` when present; else classic id/kind table.
pub(super) fn techno_foundation(techno: &Techno) -> (i32, i32) {
    techno
        .foundation
        .unwrap_or_else(|| foundation_of(&techno.id, techno.kind))
}

/// Reserved battle footprint for a living id, else classic type-id fallback.
pub(super) fn live_foundation(b: &Battle, id: u32, type_id: Option<&str>) -> (i32, i32) {
    if let Some(size) = b.structure_size(id) {
        return size;
    }
    match type_id {
        Some(tid) => foundation_of(tid, KIND_BUILDING),
        None => (1, 1),
    }
}

/// Rules FreeUnit target for a just-built building type (Vehicle, else Infantry).
pub(super) fn free_unit_for<'a>(rules: &'a Rules, building_type: &str) -> Option<&'a Techno> {
    rules.free_unit_of(building_type)
}

/// Direct placements know the producer's country. A pending grant can
/// change hands, so session settlement resolves its current owner on demand.
pub(super) enum FreeCredit<'a> {
    Player(Option<&'a str>),
    Ai {
        side: u8,
        country: Option<&'a str>,
        balance: &'a mut u32,
    },
    Sides {
        income: &'a mut [u32; 256],
        abilities: &'a SessionAbilities,
    },
}

impl<'a> FreeCredit<'a> {
    pub(super) fn sides(income: &'a mut [u32; 256], abilities: &'a SessionAbilities) -> Self {
        Self::Sides { income, abilities }
    }

    fn country(&self, b: &Battle, owner: &Unit) -> Option<&str> {
        match self {
            Self::Sides { abilities, .. } => abilities.unit_country(b, owner.id, owner.side),
            Self::Player(country) if owner.side == b.human_side() => *country,
            Self::Ai { side, country, .. } if owner.side == *side => *country,
            _ => None,
        }
    }

    fn refund(&mut self, b: &mut Battle, owner_side: u8, amount: u32) {
        if amount == 0 || owner_side == SIDE_NEUTRAL {
            return;
        }
        if b.grant_human(owner_side, amount) {
            return;
        }
        let balance = match self {
            Self::Ai { side, balance, .. } if *side == owner_side => &mut **balance,
            Self::Sides { income, .. } => &mut income[usize::from(owner_side)],
            _ => return,
        };
        *balance = balance.saturating_add(amount);
    }
}

/// Living unit by sorted id (binary search); hp must be > 0.
pub(super) fn live_unit(b: &Battle, id: u32) -> Option<Unit> {
    let units = b.units();
    let i = units.binary_search_by_key(&id, |u| u.id).ok()?;
    let u = units[i];
    (u.hp > 0).then_some(u)
}

/// Sparse pending FreeUnit: keep capacity, drop dead/sold/neutral, deliver Ready once.
pub(super) fn sweep_pending_free(
    pending: &mut Vec<u32>,
    live: &mut LiveBattle<'_>,
    credit: &mut FreeCredit<'_>,
) {
    if pending.is_empty() {
        return;
    }
    let mut keep = 0usize;
    let end = pending.len();
    for idx in 0..end {
        let building_id = pending[idx];
        let Some(unit) = live_unit(live.battle, building_id) else {
            continue;
        };
        if unit.side == SIDE_NEUTRAL {
            continue;
        }
        if live.battle.buildup(building_id).is_some() {
            pending[keep] = building_id;
            keep = keep.saturating_add(1);
            continue;
        }
        deliver_free_unit(live, building_id, credit);
    }
    pending.truncate(keep);
}

impl Factory {
    /// Register sparse FreeUnit for a just-placed building; deliver now if already Ready.
    fn note_free_unit(&mut self, live: &mut LiveBattle<'_>, building_id: u32) {
        let rules = live.rules;
        let Some(unit) = live_unit(live.battle, building_id) else {
            return;
        };
        if unit.side == SIDE_NEUTRAL {
            return;
        }
        let tid = live
            .meta
            .get(&building_id)
            .and_then(|m| m.type_id.as_deref())
            .unwrap_or("");
        if free_unit_for(rules, tid).is_none() {
            return;
        }
        // Zero-length buildup is already Ready — deliver once immediately.
        if live.battle.buildup(building_id).is_none() {
            let mut credit = FreeCredit::Player(self.country.as_deref());
            deliver_free_unit(live, building_id, &mut credit);
        } else {
            self.pending_free.push(building_id);
        }
    }
}

/// Deliver FreeUnit once for a Ready non-neutral building, or refund Soylent/Cost when blocked.
pub(super) fn deliver_free_unit(
    live: &mut LiveBattle<'_>,
    building_id: u32,
    credit: &mut FreeCredit<'_>,
) {
    let rules = live.rules;
    let Some(unit) = live_unit(live.battle, building_id) else {
        return;
    };
    if unit.side == SIDE_NEUTRAL || unit.kind != KIND_BUILDING {
        return;
    }
    let tid = live
        .meta
        .get(&building_id)
        .and_then(|m| m.type_id.as_deref())
        .unwrap_or("");
    let Some(free) = free_unit_for(rules, tid) else {
        return;
    };
    let foundation = live_foundation(live.battle, building_id, Some(tid));
    let anchor = (unit.x, unit.y);
    if free.kind == KIND_VEHICLE && free.mobility == rera21_sim::battle::MOBILITY_LAND {
        let speed = free.speed_class.unwrap_or(match free.locomotor {
            Some(rera21_sim::battle::LocomotorKind::Drive) => SpeedClass::Track,
            _ => SpeedClass::Wheel,
        });
        let walls = match rules.abilities(free.index) {
            Some(a) if a.crusher || a.omni_crusher => {
                if a.crush_walls {
                    WallPass::All
                } else {
                    WallPass::Crushable
                }
            }
            _ => WallPass::Blocked,
        };
        // A search yields just one candidate. A refusal starts the next search
        // from the anchor, without consuming an id or spiralling from that cell.
        enum Site {
            Apron,
            BareGround,
            AnyGround,
        }
        for site in [Site::Apron, Site::BareGround, Site::AnyGround] {
            let (width, height) = foundation;
            let cell = match site {
                Site::Apron => (unit.x + width / 2, unit.y + height / 2 + 1),
                Site::BareGround | Site::AnyGround => {
                    let bare = matches!(site, Site::BareGround);
                    let Some(at) = live.battle.nearby_free_vehicle_cell(anchor, walls, bare) else {
                        continue;
                    };
                    at
                }
            };
            if !live.battle.free_vehicle_cell_open(cell, speed) {
                continue;
            }
            match spawn_named_exact_side(live, &free.id, cell, unit.side) {
                Ok(id) => {
                    live.battle
                        .orient_free_vehicle(id, matches!(site, Site::Apron));
                    return;
                }
                Err("cannot_place") => continue,
                Err(_) => break,
            }
        }
    } else if radial_back_first_tile(live.battle, anchor, foundation, free.mobility)
        .is_some_and(|at| spawn_named_exact_side(live, &free.id, at, unit.side).is_ok())
    {
        return;
    }
    let prices = PriceBook::for_country(rules, credit.country(live.battle, &unit));
    let plants = live
        .battle
        .completed_structures_of(building_id)
        .filter_map(|id| super::techno_for(live.meta, rules, id));
    let amount = prices.free_unit_refund(rules, free, plants);
    credit.refund(live.battle, unit.side, amount);
}

/// Infantry and non-land grants retain the perimeter order for their layer.
fn radial_back_first_tile(
    b: &mut Battle,
    (x, y): (i32, i32),
    (width, height): (i32, i32),
    mode: u8,
) -> Option<(i32, i32)> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let _ = b.spawn_cell_open(x, y, mode);
    let (left, top, right, bottom) = (x - 1, y - 1, x + width, y + height);
    (y..bottom)
        .map(|row| (left, row))
        .chain((left..right).map(|col| (col, top)))
        .chain((top..bottom).rev().map(|row| (right, row)))
        .chain((left..=right).rev().map(|col| (col, bottom)))
        .find(|&(x, y)| b.spawn_cell_open_ready(x, y, mode))
}

/// AI / shared callers: building ownership only (classic category fallback, no PROC vehicle).
pub(super) fn meets_prerequisites(owned: &[String], techno: &Techno) -> bool {
    if techno.prerequisites.is_empty() {
        return true;
    }
    for req in &techno.prerequisites {
        if !classic_prereq_satisfied(owned, req, false) {
            return false;
        }
    }
    true
}

fn classic_prereq_satisfied(owned: &[String], req: &str, proc_alt: bool) -> bool {
    let upper = req.to_ascii_uppercase();
    match upper.as_str() {
        "POWER" => classic_owned_intersects(owned, &["GAPOWR", "NAPOWR", "NANRCT", "YAPOWR"]),
        "BARRACKS" => classic_owned_intersects(owned, &["NAHAND", "GAPILE", "YABRCK"]),
        "PROC" => classic_owned_intersects(owned, &["GAREFN", "NAREFN", "YAREFN"]) || proc_alt,
        "FACTORY" => classic_owned_intersects(owned, &["GAWEAP", "NAWEAP", "YAWEAP"]),
        "RADAR" => classic_owned_intersects(owned, &["GAAIRC", "NARADR", "AMRADR", "NAPSIS"]),
        "TECH" => classic_owned_intersects(owned, &["GATECH", "NATECH", "YATECH"]),
        _ => owned.iter().any(|id| eq_id(id, req)),
    }
}

fn classic_owned_intersects(owned: &[String], names: &[&str]) -> bool {
    names.iter().any(|n| owned.iter().any(|id| eq_id(id, n)))
}

/// True when foundations are within Adjacent=1 place reach (touch or one-cell gap).
#[cfg(test)]
fn rects_adjacent(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> bool {
    rects_within(a, b, 1)
}

impl super::BattleSession {
    /// Whether only MaximumQueuedObjects blocks a new order for this product.
    /// Land and naval units share a sidebar tab but have separate queues.
    pub fn build_blocked_by_queue(&self, type_id: &str) -> bool {
        let f = &self.factory;
        let Some(i) = f.catalog.iter().position(|c| eq_id(&c.type_id, type_id)) else {
            return false;
        };
        let Some(&queue) = f.prod_queue.get(i) else {
            return false;
        };
        let qi = usize::from(queue);
        matches!(qi, queues::Q_INFANTRY | queues::Q_LAND | queues::Q_NAVAL)
            && f.tabs[qi].len() >= fifo_capacity(qi, f.queue_capacity, f.air_slots)
            && self
                .battle
                .as_ref()
                .is_some_and(|b| f.can_order(i, b.credits()))
    }

    /// Sidebar tab for the products of each factory of the player. The
    /// factories are in the order in which they were created.
    pub fn factory_tabs(&self) -> impl Iterator<Item = u8> + '_ {
        let rules = self.rules.as_ref();
        self.factory.live_factories.iter().filter_map(move |&id| {
            let factory = super::techno_for(&self.unit_meta, rules?, id)?;
            Some(match producer_slot(factory)? {
                catalog::P_BUILDING => TAB_STRUCTURES,
                catalog::P_INFANTRY => TAB_INFANTRY,
                catalog::P_AIR => TAB_AIRCRAFT,
                _ => TAB_VEHICLES,
            })
        })
    }

    /// Changes when production prerequisites are reevaluated, independent of
    /// queue progress, funds and selection.
    pub fn catalog_revision(&self) -> u64 {
        self.factory.catalog_revision
    }

    /// Skirmish menu ally-build: place beside eligible allied buildings.
    /// Host wires this from setup flags; default off. Does not alter production queues.
    pub fn drain_doorway_births(&mut self) -> impl Iterator<Item = (u32, i32, i32)> + '_ {
        let exits = self.battle.as_mut().map(Battle::drain_shelter_exits);
        self.factory
            .doorway_births
            .drain(..)
            .chain(exits.into_iter().flatten())
    }

    pub fn set_ally_build(&mut self, enabled: bool) {
        self.factory.set_ally_build(enabled);
        for human in self.humans.values_mut() {
            human.factory.set_ally_build(enabled);
        }
    }

    /// Whether ally-build placement anchors are enabled.
    pub fn ally_build(&self) -> bool {
        self.factory.ally_build()
    }

    /// Per-cell placement marker, without exposing concealed ground occupants.
    pub fn placement_cell_clear(&self, x: i32, y: i32, water: bool) -> bool {
        self.explored_cell(x, y)
            && self.battle.as_ref().is_some_and(|battle| {
                battle.placement_cell_clear(x, y, water, |u| {
                    super::unit_visible(u, self.vision.as_ref(), battle)
                })
            })
    }

    /// Shared place/preview adjacency: BaseNormal + optional ally-build eligibility.
    /// Returns false when no live battle / rules are loaded.
    pub fn placement_adjacent(&self, x: i32, y: i32, w: i32, h: i32, adjacent: i32) -> bool {
        let Some(battle) = self.battle.as_ref() else {
            return false;
        };
        let Some(rules) = self.rules.as_ref() else {
            return false;
        };
        adjacent_to_own(
            battle,
            rules,
            &self.unit_meta,
            Foundation { x, y, w, h },
            adjacent,
            self.factory.ally_build(),
        )
    }
}

fn commit_place(
    live: &mut LiveBattle<'_>,
    cell: (i32, i32),
    job: &Job,
    ally_build: bool,
    veteran_types: u8,
) -> Result<Option<u32>, &'static str> {
    let rules = live.rules;
    let (x, y) = cell;
    let w = job.w;
    let h = job.h;
    let techno = rules.get(&job.type_id).ok_or("invalid_type")?;
    let water = techno.water_bound;
    let place_ok = if water {
        live.battle.can_place_water(x, y, w, h)
    } else {
        live.battle.can_build(x, y, w, h)
    };
    if !place_ok {
        return Err("cannot_place");
    }
    let site = Foundation { x, y, w, h };
    if !adjacent_to_own(
        live.battle,
        rules,
        live.meta,
        site,
        techno.adjacent,
        ally_build,
    ) {
        return Err("cannot_place");
    }
    // The queue paid once for the origin. Fillers do not allocate unit IDs,
    // activate building traits, or draw additional credits.
    if let Some(wall) = rules.wall_material(techno) {
        if !live.battle.build_wall(wall, live.battle.human_side(), x, y) {
            return Err("cannot_place");
        }
        live.battle
            .score_production(live.battle.human_side(), techno.kind);
        return Ok(None);
    }
    if !advance_next_id(live.battle, live.meta, live.next_id) {
        return Err("unit_cap");
    }
    let id = *live.next_id;
    let hp = techno.strength.max(1);
    let unit = Unit {
        id,
        side: live.battle.human_side(),
        x,
        y,
        hp,
        kind: KIND_BUILDING,
    };
    let mobility = if water { MOBILITY_WATER } else { 0 };
    if !live.battle.reinforce_as(unit, mobility) {
        return Err("cannot_place");
    }
    let placed = live.battle.units().iter().find(|u| u.id == id);
    if placed.map(|u| u.x != x || u.y != y).unwrap_or(true) {
        let _ = live.battle.remove_structure(id);
        live.meta.remove(&id);
        return Err("cannot_place");
    }
    if !live.battle.place_structure_with_access(
        id,
        w,
        h,
        super::construction::foundation_access(rules, techno),
    ) {
        let _ = live.battle.remove_structure(id);
        live.meta.remove(&id);
        return Err("cannot_place");
    }
    live.meta.insert(
        id,
        UnitMeta {
            type_id: Some(techno.id.clone()),
            max_hp: Some(hp),
            sight: Some(techno.sight),
        },
    );
    let _ = configure_techno(live.battle, id, techno);
    promote_if_veteran(live.battle, rules, techno, id, veteran_types);
    super::construction::Placement::Player.begin(live.battle, id, rules, techno);
    live.battle
        .score_production(live.battle.human_side(), techno.kind);
    *live.next_id = live.next_id.saturating_add(1);
    Ok(Some(id))
}

/// The available airfield and the dock cell that belongs to it.
pub(super) fn available_pad(
    battle: &Battle,
    rules: &Rules,
    product: &Techno,
    side: u8,
    producer: Option<u32>,
) -> Option<(u32, (i32, i32))> {
    let allowed = rules.dock_allow_list(&product.id);
    battle
        .open_airfield_slots(side)
        .find(|&(id, kind, _, _)| {
            producer.is_none_or(|pad| pad == id) && allowed.is_none_or(|list| list.contains(&kind))
        })
        .map(|(id, _, _, cell)| (id, cell))
}

fn release_aircraft(
    live: &mut LiveBattle<'_>,
    product: &Techno,
    side: u8,
    producer: Option<u32>,
) -> Result<u32, &'static str> {
    let (pad, cell) =
        available_pad(live.battle, live.rules, product, side, producer).ok_or("cannot_place")?;
    let id = spawn_named_exact_side(live, &product.id, cell, side)?;
    live.battle.dock_new_aircraft(id, pad);
    live.battle.note_unit_created(pad, id);
    Ok(id)
}

fn launch_vessel(
    live: &mut LiveBattle<'_>,
    product: &Techno,
    side: u8,
    (x, y, producer): (i32, i32, u32),
    assigned: Option<(i32, i32)>,
    automatic: Option<(i32, i32)>,
) -> Result<u32, &'static str> {
    let berth = (x, y);
    let id = spawn_named_at(live, &product.id, berth, side, Placement::Berth)?;
    live.battle.note_unit_created(producer, id);
    live.battle.face_factory_exit(id);
    let destination = assigned
        .or_else(|| automatic.and_then(|point| live.battle.shipyard_departure(berth, point)));
    if let Some((x, y)) = destination {
        if side == live.battle.human_side() {
            live.battle.move_to(&[id], x, y);
        } else {
            live.battle.ai_move_for(side, &[id], x, y);
        }
    }
    Ok(id)
}

/// Campaign requests use their own producer even when several houses share
/// a tactical side. AircraftTypes are separate from flying VehicleTypes.
pub(super) fn campaign_slot(rules: &Rules, product: &Techno) -> Option<usize> {
    if rules.aircraft_type(product.index) {
        Some(catalog::P_AIR)
    } else {
        catalog::product_primary_slot(rules, product)
    }
}

impl Factory {
    pub(super) fn release_campaign_product(
        &mut self,
        live: &mut LiveBattle<'_>,
        product: &Techno,
        producer: u32,
        lane: usize,
        base: Option<HomeBase>,
        on_copy: impl FnMut(&mut Battle, u32),
    ) -> Result<u32, ExitRefusal> {
        let building = live_unit(live.battle, producer).ok_or(ExitRefusal::Sealed)?;
        let side = building.side;
        let anchor = (building.x, building.y, producer);
        match lane {
            catalog::P_INFANTRY => barracks_release_with_copies(
                live,
                product,
                producer,
                side,
                RecruitOrders::Guard(base),
                &mut self.doorway_births,
                on_copy,
            )
            .map_err(|reason| match reason {
                EXIT_BUSY => ExitRefusal::Busy,
                _ => ExitRefusal::Sealed,
            }),
            catalog::P_WAR => {
                match spawn_via_war_factory(live, product, side, Some(producer), None) {
                    WarExit::Spawned { vehicle } => Ok(vehicle),
                    WarExit::Compat => release_near(live, &product.id, anchor, side)
                        .map_err(|_| ExitRefusal::Sealed),
                    WarExit::Busy => Err(ExitRefusal::Busy),
                    WarExit::Blocked => Err(ExitRefusal::Sealed),
                }
            }
            catalog::P_SHIP => {
                let (w, h) = live
                    .battle
                    .structure_size(producer)
                    .ok_or(ExitRefusal::Sealed)?;
                let (x, y) = live
                    .battle
                    .shipyard_exit_for(
                        (building.x, building.y, w, h),
                        None,
                        product.mobility,
                        product.speed_class,
                    )
                    .ok_or(ExitRefusal::Sealed)?;
                let id = launch_vessel(live, product, side, (x, y, producer), None, None)
                    .map_err(|_| ExitRefusal::Sealed)?;
                self.record_launch(producer, live.battle.tick_count());
                Ok(id)
            }
            catalog::P_AIR => {
                release_aircraft(live, product, side, Some(producer)).map_err(|_| ExitRefusal::Busy)
            }
            _ => Err(ExitRefusal::Sealed),
        }
    }
}

pub(super) fn release_computer_product(
    live: &mut LiveBattle<'_>,
    product: &Techno,
    side: u8,
    base: Option<HomeBase>,
    births: &mut Vec<(u32, i32, i32)>,
    launch: &mut Option<u32>,
) -> Result<u32, &'static str> {
    let rules = live.rules;
    let slot = catalog::product_primary_slot(rules, product).ok_or("invalid_type")?;
    if slot == catalog::P_AIR {
        return release_aircraft(live, product, side, None);
    }
    if product.kind == KIND_INFANTRY {
        return computer_barracks_release(live, product, side, base, births);
    }
    let factory = naval::find_preferred_anchor(
        live.battle,
        live.meta,
        rules,
        side,
        None,
        |t| producer_slot(t) == Some(slot),
        |unit, tid, _| {
            if slot == catalog::P_SHIP {
                let (w, h) = live_foundation(live.battle, unit.id, Some(tid));
                live.battle.shipyard_exit_for(
                    (unit.x, unit.y, w, h),
                    None,
                    product.mobility,
                    product.speed_class,
                )
            } else {
                Some((unit.x, unit.y))
            }
        },
    )
    .ok_or_else(|| match slot {
        catalog::P_SHIP => naval::launch_refusal(live.battle, live.meta, rules, side),
        _ => "cannot_place",
    })?;
    if slot == catalog::P_SHIP {
        let producer = factory.2;
        let yard = live_unit(live.battle, producer).ok_or("no_factory")?;
        let rally = live.battle.shipyard_rendezvous(producer, yard.x, yard.y);
        let id = launch_vessel(live, product, side, factory, None, rally)?;
        *launch = Some(producer);
        return Ok(id);
    }
    match spawn_via_war_factory(live, product, side, Some(factory.2), None) {
        WarExit::Spawned { vehicle } => Ok(vehicle),
        WarExit::Busy => Err(EXIT_BUSY),
        WarExit::Blocked => Err("cannot_place"),
        WarExit::Compat => release_near(live, &product.id, factory, side),
    }
}

/// A computer house trains in one queue for all its barracks. The first one,
/// in the order of their ids, that can let the recruit out delivers it.
fn computer_barracks_release(
    live: &mut LiveBattle<'_>,
    techno: &Techno,
    side: u8,
    base: Option<HomeBase>,
    births: &mut Vec<(u32, i32, i32)>,
) -> Result<u32, &'static str> {
    let rules = live.rules;
    let mut refusal = None;
    let mut after = 0;
    loop {
        let trains = |u: &&Unit| {
            let source = live.meta.get(&u.id).and_then(|m| m.type_id.as_deref());
            let slot = source.and_then(|id| rules.get(id)).and_then(producer_slot);
            slot == Some(catalog::P_INFANTRY) && live.battle.buildup(u.id).is_none()
        };
        let next = live
            .battle
            .units()
            .iter()
            .filter(|u| u.id > after && u.side == side && u.hp > 0 && u.kind == KIND_BUILDING)
            .find(trains);
        let Some(producer) = next.map(|u| u.id) else {
            return Err(refusal.unwrap_or("cannot_place"));
        };
        let orders = RecruitOrders::Guard(base);
        match barracks_release(live, techno, producer, side, orders, births) {
            // Waiting makes sense as long as one of them is only busy.
            Err(why @ (EXIT_BUSY | EXIT_SEALED)) => {
                if refusal != Some(EXIT_BUSY) {
                    refusal = Some(why);
                }
            }
            result => return result,
        }
        after = producer;
    }
}

/// What a recruit does once it is born.
#[derive(Clone, Copy)]
enum RecruitOrders<'a> {
    /// Go to the point assigned to the producer, or make room in front of it.
    Rally(Option<&'a RallyBook>),
    /// Guard a part of the base of a computer house.
    Guard(Option<HomeBase>),
}

fn barracks_release(
    live: &mut LiveBattle<'_>,
    techno: &Techno,
    producer: u32,
    side: u8,
    orders: RecruitOrders<'_>,
    doorway_births: &mut Vec<(u32, i32, i32)>,
) -> Result<u32, &'static str> {
    barracks_release_with_copies(
        live,
        techno,
        producer,
        side,
        orders,
        doorway_births,
        |_, _| {},
    )
}

fn barracks_release_with_copies(
    live: &mut LiveBattle<'_>,
    techno: &Techno,
    producer: u32,
    side: u8,
    orders: RecruitOrders<'_>,
    doorway_births: &mut Vec<(u32, i32, i32)>,
    mut on_copy: impl FnMut(&mut Battle, u32),
) -> Result<u32, &'static str> {
    let rules = live.rules;
    // Only the purchased recruit completes a paid queue.
    // Commit its door first so a refusal cannot mint a set of copies.
    let recruit = release_infantry(live, techno, producer, side, orders, doorway_births)?;
    live.battle.note_unit_created(producer, recruit);
    let source = live
        .meta
        .get(&producer)
        .and_then(|m| m.type_id.as_deref())
        .and_then(|id| rules.get(id));
    if source.is_some_and(|t| {
        producer_slot(t) == Some(catalog::P_INFANTRY)
            && !rules.abilities(t.index).is_some_and(|a| a.cloning)
    }) {
        let owner = live.battle.mission_house(producer);
        let mut cursor = 0;
        while let Some(site) = live.battle.next_cloning_site(side, &mut cursor) {
            // Several campaign houses can share a tactical side.
            if live.battle.mission_house(site.id) != owner {
                continue;
            }
            // A refused copy has no paid queue to hold or retry.
            if let Ok(copy) = release_infantry(live, techno, site.id, side, orders, doorway_births)
            {
                on_copy(live.battle, copy);
            }
        }
    }
    Ok(recruit)
}

/// The producer is still seeing off its previous product.
pub(super) const EXIT_BUSY: &str = "exit_busy";
/// Every cell around the producer is closed to the product.
pub(super) const EXIT_SEALED: &str = "exit_sealed";

fn release_infantry(
    live: &mut LiveBattle<'_>,
    techno: &Techno,
    producer: u32,
    side: u8,
    orders: RecruitOrders<'_>,
    doorway_births: &mut Vec<(u32, i32, i32)>,
) -> Result<u32, &'static str> {
    let rules = live.rules;
    let source = live
        .meta
        .get(&producer)
        .and_then(|m| m.type_id.as_deref())
        .and_then(|id| rules.get(id));
    let door = source
        .map(|t| rules.barracks_door(t.index))
        .unwrap_or_default();
    let trainee = Trainee {
        mobility: techno.mobility,
        speed: techno.speed_class,
    };
    // Scenery next to a building in a map file can keep it from reserving its
    // foundation. Its rules still tell where the exits are.
    let reserved = live.battle.structure_size(producer);
    let size = reserved
        .or_else(|| source.map(techno_foundation))
        .unwrap_or((1, 1));
    let way = live
        .battle
        .barracks_exit(producer, size, door, trainee)
        .map_err(|refusal| match refusal {
            ExitRefusal::Busy => EXIT_BUSY,
            ExitRefusal::Sealed => EXIT_SEALED,
        })?;
    // A trainee is born inside and walks out. It never appears on the rim.
    // Without a reserved foundation there is no inside to walk out of.
    let (birth, placement) = if reserved.is_some() {
        (way.doorway, Placement::Door(producer, way.spot))
    } else {
        (way.outside, Placement::Exact)
    };
    let id = spawn_named_at(live, &techno.id, birth, side, placement)?;
    live.battle.face_recruit(id, producer, way);
    if reserved.is_some() && techno.jumpjet.is_none() {
        doorway_births.push((id, birth.0, birth.1));
    }
    match orders {
        RecruitOrders::Guard(base) => {
            let copy = source
                .and_then(|t| rules.abilities(t.index))
                .is_some_and(|a| a.cloning);
            live.battle.post_recruit(id, producer, base, copy);
        }
        RecruitOrders::Rally(book) => {
            let rally = book.and_then(|book| book.assigned(producer));
            // Whoever flies or teleports leaves the doorway straight for an
            // assigned rally. Others reach it through the exit. Without a
            // rally, a recruit only makes room in front of the building.
            let direct = techno.jumpjet.is_some()
                || rules.abilities(techno.index).is_some_and(|a| a.teleporter);
            let first = if direct {
                rally
            } else {
                rally.and(Some(way.outside))
            };
            live.battle.send_recruit(id, producer, first);
            if let Some((x, y)) = rally.filter(|&cell| !direct && cell != way.outside) {
                live.battle.order_move(&[id], x, y, true);
            }
        }
    }
    Ok(id)
}

/// Apply a factory grant without disturbing the newly configured unit.
pub(super) fn promote_if_veteran(
    b: &mut Battle,
    rules: &Rules,
    techno: &Techno,
    id: u32,
    veteran_types: u8,
) {
    if !veteran_covers(veteran_types, rules, techno) {
        return;
    }
    // Production grants a starting rank. Keep the full loadout and skip combat announcements.
    b.seed_veterancy(id, 100);
}

/// A factory without a defined exit releases its product near the anchor.
fn release_near(
    live: &mut LiveBattle<'_>,
    type_id: &str,
    (x, y, producer): (i32, i32, u32),
    side: u8,
) -> Result<u32, &'static str> {
    let id = spawn_named_at(live, type_id, (x, y), side, Placement::Near)?;
    live.battle.note_unit_created(producer, id);
    Ok(id)
}

/// FreeUnit path: exact cell only (no reinforce spiral beyond the chosen ring cell).
fn spawn_named_exact_side(
    live: &mut LiveBattle<'_>,
    type_id: &str,
    cell: (i32, i32),
    side: u8,
) -> Result<u32, &'static str> {
    spawn_named_at(live, type_id, cell, side, Placement::Exact)
}

enum Placement {
    Berth,
    Near,
    Exact,
    /// Inside this producer, on an infantry spot of the doorway cell.
    Door(u32, u8),
}

fn spawn_named_at(
    live: &mut LiveBattle<'_>,
    type_id: &str,
    cell: (i32, i32),
    side: u8,
    placement: Placement,
) -> Result<u32, &'static str> {
    let rules = live.rules;
    let techno = rules.get(type_id).ok_or("invalid_type")?;
    if !advance_next_id(live.battle, live.meta, live.next_id) {
        return Err("unit_cap");
    }
    let id = *live.next_id;
    let hp = techno.strength.max(1);
    let kind = techno.kind.min(2);
    let (x, y) = cell;
    let unit = Unit {
        id,
        side,
        x,
        y,
        hp,
        kind,
    };
    let placed = match placement {
        Placement::Berth => live
            .battle
            .launch_at(unit, techno.mobility, techno.speed_class),
        Placement::Exact => live.battle.reinforce_exact(unit, techno.mobility),
        Placement::Near => live.battle.reinforce_as(unit, techno.mobility),
        Placement::Door(producer, spot) => {
            let layer = if techno.jumpjet.is_some() {
                rera21_sim::battle::MOBILITY_LAND
            } else {
                techno.mobility
            };
            live.battle
                .spawn_barracks_infantry(unit, layer, producer, spot)
        }
    };
    if !placed {
        return Err("cannot_place");
    }
    live.meta.insert(
        id,
        UnitMeta {
            type_id: Some(techno.id.clone()),
            max_hp: Some(hp),
            sight: Some(techno.sight),
        },
    );
    let _ = configure_techno(live.battle, id, techno);
    *live.next_id = live.next_id.saturating_add(1);
    Ok(id)
}

fn advance_next_id(b: &Battle, meta: &HashMap<u32, UnitMeta>, next_id: &mut u32) -> bool {
    loop {
        if *next_id == u32::MAX {
            return false;
        }
        let taken =
            meta.contains_key(next_id) || super::unit_by_sorted_id(b.units(), *next_id).is_some();
        if !taken {
            return true;
        }
        *next_id = next_id.saturating_add(1);
    }
}

pub(super) fn eq_id(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

#[cfg(test)]
mod tests;
