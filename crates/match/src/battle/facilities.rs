//! Building cash wells, house self-heal, absorb-cargo headcount, Quarters binding,
//! spy infiltrate settlement, and bio-reactor ExtraPower.
//! Oil wells / InfantryGainSelfHeal / UnitsGainSelfHeal parse once at start.
//! Hospital enter-heal, grinder refund, tank bunker dock, and spy approach live in
//! `rera21_sim::battle` entry / engineers; this layer settles follow-up effects.

mod energy;
mod infiltration;
pub use infiltration::{InfiltrationCue, InfiltrationKind};

use std::collections::{BTreeMap, HashMap};

#[cfg(test)]
use rera21_sim::battle::SIDE_ENEMY;
use rera21_sim::battle::{
    Battle, BuildingPulse, KIND_BASE, KIND_INFANTRY, KIND_TANK, Quarters, SIDE_NEUTRAL, SIDE_PLAYER,
};

use super::UnitMeta;
use crate::rules::{Sections, eq_key, parse_bool, parse_i32_floor, parse_number};

use energy::{
    CargoHeads, grid_power_adjust, index_cargo_heads, passenger_extra_power, scaled_power_output,
};
use infiltration::{
    InfiltrateEffects, InfiltrateTarget, SpyGlobals, apply_infiltrated, parse_build_tech,
    parse_infiltrate_target, parse_spy_globals,
};

pub(super) use energy::scaled_power_output as facility_scaled_power;

#[derive(Clone, Copy, Debug)]
struct CashRules {
    startup: u32,
    amount: u32,
    needs_engineer: bool,
    /// A payout occurs when the countdown reaches one.
    delay: u32,
}

#[derive(Clone, Copy, Debug, Default)]
struct TypeBonus {
    cash: Option<CashRules>,
    infantry_gain: u32,
    units_gain: u32,
}

/// Rules-bound facility admission / power marks (merged into sim [`Quarters`]).
#[derive(Clone, Copy, Debug, Default)]
struct FacilityMarks {
    repairable: Option<bool>,
    too_big_to_fit_under_bridge: bool,
    spyable: bool,
    hospital: bool,
    grinding: bool,
    cloning: bool,
    bunker: bool,
    infantry_absorb: bool,
    unit_absorb: bool,
    infiltrate: bool,
    bunkerable: bool,
    refund: u32,
    extra_power: i32,
    /// Rated `Power=` for HP-scaled ExtraPower pairing.
    power: i32,
    any: bool,
}

/// Mobile type flags for house self-heal arm selection (parsed once).
/// AircraftTypes never receive house self-heal; Organic vehicles use the infantry arm.
#[derive(Clone, Copy, Debug, Default)]
struct MobileTraits {
    organic: bool,
    aircraft: bool,
}

#[derive(Clone, Copy, Debug)]
struct Well {
    side: u8,
    cooldown: u32,
    rules: CashRules,
    /// Distinct campaign owners may share a tactical side.
    house: Option<u32>,
    /// A transfer always starts a fresh period, including a zero grant.
    capture_grant: Option<u32>,
    /// Last `sync_wells` epoch that observed this well (stale → retain drop).
    epoch: u32,
}

impl Well {
    fn passive(&self, battle: &Battle) -> bool {
        self.side == SIDE_NEUTRAL || self.house.is_some_and(|slot| battle.passive_house(slot))
    }
}

/// The roster is immutable until this block and its neighbours are committed.
/// Only rows that change admission or grant a benefit need to be retained.
#[derive(Default)]
struct FacilityBlock {
    changes: Vec<(usize, FacilityMarks)>,
    providers: Vec<(usize, TypeBonus)>,
}

#[derive(Clone, Copy, Debug)]
struct HealRules {
    infantry_frames: u32,
    infantry_amount: i32,
    unit_frames: u32,
    unit_amount: i32,
}

impl Default for HealRules {
    fn default() -> Self {
        Self {
            infantry_frames: 1000,
            infantry_amount: 1,
            unit_frames: 1000,
            unit_amount: 1,
        }
    }
}

/// Per-session oil income + house self-heal + facility follow-ups.
/// Built once at start; `tick` each economy frame.
pub(super) struct Facilities {
    /// Lowercased type id → building bonus fields (parsed once).
    types: HashMap<String, TypeBonus>,
    /// Lowercased type id → facility / Quarters marks (parsed once).
    facilities: HashMap<String, FacilityMarks>,
    /// One reused buffer per roster block, in roster order. The offsets are
    /// valid only until this binding pass commits.
    blocks: Vec<FacilityBlock>,
    /// Lowercased type id → infiltrate resolution marks.
    infiltrate_targets: HashMap<String, InfiltrateTarget>,
    /// Lowercased vehicle / aircraft type id → organic / aircraft flags (parsed once).
    mobile: HashMap<String, MobileTraits>,
    /// Living cash wells by unit id (BTree for stable grant order).
    wells: BTreeMap<u32, Well>,
    /// Reused heal target buffer (cleared after each heal pass).
    heal_targets: Vec<(u32, i32)>,
    /// Reused carrier → cargo heads (one passenger pass per economy tick).
    cargo_heads: HashMap<u32, CargoHeads>,
    spy: SpyGlobals,
    pending: InfiltrateEffects,
    /// Per-side GetPowerOutput delta vs HP-scaled `Power=` scan (ExtraPower buildings).
    extra_power_by_side: [i32; 256],
    /// Non-player credit balances for spy money-steal (session snapshots each tick).
    side_purse: [u32; 256],
    heal: HealRules,
    healing: [[u32; 2]; 256],
    active_healing: bool,
    any_cash: bool,
    any_heal: bool,
    any_facility: bool,
    /// Membership epoch for active wells.
    sync_epoch: u32,
}

impl Default for Facilities {
    fn default() -> Self {
        Self {
            types: HashMap::new(),
            facilities: HashMap::new(),
            blocks: Vec::new(),
            infiltrate_targets: HashMap::new(),
            mobile: HashMap::new(),
            wells: BTreeMap::new(),
            heal_targets: Vec::new(),
            cargo_heads: HashMap::new(),
            spy: SpyGlobals::default(),
            pending: InfiltrateEffects::default(),
            extra_power_by_side: [0; 256],
            side_purse: [0; 256],
            heal: HealRules::default(),
            healing: [[0; 2]; 256],
            active_healing: false,
            any_cash: false,
            any_heal: false,
            any_facility: false,
            sync_epoch: 0,
        }
    }
}

impl Facilities {
    pub(super) fn stamp_income(&self, state: &mut rera21_sim::battle::SyncStamp) {
        state.word(self.wells.len() as u32);
        for (&id, well) in &self.wells {
            state.word(id);
            state.word(u32::from(well.side));
            state.word(well.cooldown);
            state.word(well.capture_grant.unwrap_or_default());
            state.word(u32::from(well.capture_grant.is_some()));
            state.word(well.house.unwrap_or(u32::MAX));
        }
    }

    /// Parse building bonus fields once; seed wells from the opening roster.
    /// Caller should run [`Self::bind_quarters`] once after construction so spy /
    /// hospital / grind marks are live before the first order.
    pub(super) fn new(
        sections: Option<&Sections>,
        battle: &Battle,
        meta: &HashMap<u32, UnitMeta>,
    ) -> Self {
        let mut fac = Self::default();
        if let Some(sections) = sections {
            fac.ingest(sections);
        }
        if fac.any_cash || fac.any_heal {
            fac.observe(battle, meta);
            fac.sync_wells(battle);
        }
        fac
    }

    /// Bind rules facility marks into sim Quarters for the current roster.
    /// Safe to call after reinforce / morph; also runs each [`Self::tick_by_side`].
    pub(super) fn bind_quarters(&mut self, battle: &mut Battle, meta: &HashMap<u32, UnitMeta>) {
        self.sync_quarters(battle, meta);
    }

    /// One economy step: oil income + stacked self-heal. Returns side-1 oil credits this frame.
    /// Test / legacy adapter over [`Self::tick_by_side`].
    #[cfg(test)]
    pub(super) fn tick(&mut self, battle: &mut Battle, meta: &HashMap<u32, UnitMeta>) -> u32 {
        let mut income = [0u32; 256];
        self.tick_by_side(battle, meta, &mut income);
        income[usize::from(SIDE_ENEMY)]
    }

    /// Multi-side oil + heal + Quarters bind + infiltrate/recycle settle + ExtraPower.
    /// Player grants hit the ledger; other combatants add into `income[side]`.
    #[cfg(test)]
    pub(super) fn tick_by_side(
        &mut self,
        battle: &mut Battle,
        meta: &HashMap<u32, UnitMeta>,
        income: &mut [u32; 256],
    ) {
        self.tick_accounts(battle, meta, income, None);
    }

    fn tick_accounts(
        &mut self,
        battle: &mut Battle,
        meta: &HashMap<u32, UnitMeta>,
        income: &mut [u32; 256],
        mission: Option<&mut crate::mission::Mission>,
    ) {
        // Observe the post-harvest roster once, after crew insertions and morphs.
        if self.any_facility || self.any_cash || self.any_heal {
            self.observe(battle, meta);
            Self::commit_admission(battle, &mut self.blocks);
        }

        let tick = battle.tick_count();
        let oil = self.any_cash;
        let heal = self.heal_due(tick);
        self.sync_wells(battle);
        if oil {
            self.tick_wells(battle, income);
        }
        if heal {
            self.tick_heal(battle, meta, tick);
        }

        self.settle_building_pulses(battle, meta, income, mission);
        self.refresh_extra_power(battle, meta);
    }

    /// Snapshot a combatant purse for spy Storage steal (player still uses the ledger).
    pub(super) fn set_side_purse(&mut self, side: u8, credits: u32) {
        if let Some(slot) = self.side_purse.get_mut(usize::from(side)) {
            *slot = credits;
        }
    }

    /// Drain pending infiltrate follow-ups for session vision / AI purse / AI unlock wiring.
    /// After [`Self::tick_with_factory`], player stolen-tech / veteran / blackout are already
    /// applied; the session must consume `shroud_reset` + remaining `side_credits` (and any
    /// AI blackout / stolen / veteran rows) each economy tick.
    pub(super) fn take_infiltrate_effects(&mut self) -> InfiltrateEffects {
        self.pending.take()
    }

    pub(super) fn set_spy_profile(&mut self, base_game: bool) {
        self.spy.base_game = base_game;
    }

    /// Forward computer acquisitions to the owning production queues later.
    fn apply_stolen_tech(&mut self, factory: &mut super::factory::Factory) {
        self.pending.stolen_tech.retain(|&(side, tech)| {
            if side != SIDE_PLAYER {
                return true;
            }
            factory.add_stolen_tech(tech);
            false
        });
    }

    /// Push spy factory infiltrations into veteran production unlocks.
    pub(super) fn apply_veteran_factory(&mut self, factory: &mut super::factory::Factory) {
        let mut keep = Vec::new();
        for (spy_side, kind) in self.pending.veteran_factory.drain(..) {
            // Player production catalog owns the human arm; AI seats stay in pending.
            if spy_side == SIDE_PLAYER {
                factory.add_veteran_type(kind);
            } else {
                keep.push((spy_side, kind));
            }
        }
        self.pending.veteran_factory = keep;
    }

    /// Apply pending player-side power blackouts and fold ExtraPower into the grid.
    pub(super) fn apply_power_to_factory(&mut self, factory: &mut super::factory::Factory) {
        factory.set_extra_output(self.extra_power(SIDE_PLAYER));
        self.pending.power_blackout.retain(|&(owner, frames)| {
            if owner.side != SIDE_PLAYER {
                return true;
            }
            factory.apply_power_blackout(frames);
            false
        });
    }

    /// Full facility economy step: stolen tech, veteran unlocks, ExtraPower, blackout.
    /// Prefer this over [`Self::tick_by_side`] once the session passes `factory`.
    pub(super) fn tick_with_factory(
        &mut self,
        battle: &mut Battle,
        meta: &HashMap<u32, UnitMeta>,
        income: &mut [u32; 256],
        factory: &mut super::factory::Factory,
        mission: Option<&mut crate::mission::Mission>,
    ) {
        self.tick_accounts(battle, meta, income, mission);
        self.apply_stolen_tech(factory);
        self.apply_veteran_factory(factory);
        self.apply_power_to_factory(factory);
    }

    /// Grid fold for `side`: GetPowerOutput − HP-scaled `Power=` (updated each tick).
    pub(super) fn extra_power(&self, side: u8) -> i32 {
        self.extra_power_by_side
            .get(usize::from(side))
            .copied()
            .unwrap_or(0)
    }

    /// Share the settlement index. Only keyed lookups are used, so the
    /// sequence of simulation changes stays in roster order.
    pub(super) fn absorber_loaded(&self, id: u32, meta: &HashMap<u32, UnitMeta>) -> Option<bool> {
        let marks = self.lookup_facility(meta.get(&id)?.type_id.as_deref()?)?;
        (marks.infantry_absorb && marks.extra_power > 0).then(|| self.cargo_heads.contains_key(&id))
    }

    /// HP-scaled power for one absorb building: `(Power + ExtraPower×cargo) × hp/max`.
    /// Uses the last [`Self::refresh_extra_power`] cargo index
    /// when present; otherwise counts that carrier once via `Battle::cargo_count`.
    pub(super) fn absorb_power_output(
        &self,
        battle: &Battle,
        meta: &HashMap<u32, UnitMeta>,
        building: u32,
    ) -> i32 {
        let Some(ui) = crate::battle::Unit::index_in_sorted(battle.units(), building) else {
            return 0;
        };
        let unit = &battle.units()[ui];
        if unit.hp <= 0 || unit.kind != KIND_BASE {
            return 0;
        }
        let Some(marks) = meta
            .get(&building)
            .and_then(|m| m.type_id.as_deref())
            .and_then(|tid| self.lookup_facility(tid))
        else {
            return 0;
        };
        let passengers = self
            .cargo_heads
            .get(&building)
            .map(|h| h.total)
            .unwrap_or_else(|| battle.cargo_count(building) as u32);
        let passenger = if marks.infantry_absorb || marks.unit_absorb {
            passenger_extra_power(marks.extra_power.max(0), passengers)
        } else {
            0
        };
        let max_hp = meta
            .get(&building)
            .and_then(|m| m.max_hp)
            .filter(|&h| h > 0)
            .unwrap_or_else(|| unit.hp.max(1));
        scaled_power_output(marks.power, passenger, battle.grid_health(ui), max_hp)
    }

    fn ingest(&mut self, sections: &Sections) {
        // One lowercase section index for warmup (avoids per-building linear scans).
        let mut index: HashMap<String, &[(String, String)]> = HashMap::new();
        for (k, v) in sections.iter() {
            let key = k.trim().to_ascii_lowercase();
            index.entry(key).or_insert(v.as_slice());
        }
        self.heal = parse_heal_rules_indexed(&index);
        self.spy = parse_spy_globals(&index);
        let build_tech = parse_build_tech(&index);
        let powers: HashMap<String, u32> =
            super::support::weapon_ids(index.get("superweapontypes").copied().unwrap_or_default())
                .map(|(idx, _, lower)| (lower, idx))
                .collect();
        let refund_1000 = parse_refund_percent_1000(&index);

        let mut building_ids: Vec<String> = Vec::new();
        if let Some(list) = index.get("buildingtypes") {
            for (_k, name) in *list {
                let id = name.trim();
                if id.is_empty() {
                    continue;
                }
                building_ids.push(id.to_ascii_lowercase());
            }
        }
        let mut infantry_ids: Vec<String> = Vec::new();
        if let Some(list) = index.get("infantrytypes") {
            for (_k, name) in *list {
                let id = name.trim();
                if id.is_empty() {
                    continue;
                }
                infantry_ids.push(id.to_ascii_lowercase());
            }
        }
        let mut vehicle_ids: Vec<String> = Vec::new();
        if let Some(list) = index.get("vehicletypes") {
            for (_k, name) in *list {
                let id = name.trim();
                if id.is_empty() {
                    continue;
                }
                vehicle_ids.push(id.to_ascii_lowercase());
            }
        }

        for id in &building_ids {
            let bonus = parse_type_bonus_indexed(&index, id);
            if bonus.cash.is_some() {
                self.any_cash = true;
            }
            if bonus.infantry_gain > 0 || bonus.units_gain > 0 {
                self.any_heal = true;
            }
            if bonus.cash.is_some() || bonus.infantry_gain > 0 || bonus.units_gain > 0 {
                self.types.insert(id.clone(), bonus);
            }
            let marks = parse_facility_marks_indexed(&index, id, refund_1000, false, false);
            if marks.any {
                self.any_facility = true;
                self.facilities.insert(id.clone(), marks);
            }
            let target = parse_infiltrate_target(&index, id, &build_tech, &powers);
            if target.radar
                || target.power != 0
                || target.storage > 0
                || target.factory_kind != 0
                || target.super_weapon.is_some()
                || target.lab.is_some()
            {
                self.infiltrate_targets.insert(id.clone(), target);
            }
        }
        // Spies / recyclable mobiles: infiltrate + refund marks.
        for id in &infantry_ids {
            let marks = parse_facility_marks_indexed(&index, id, refund_1000, true, false);
            if marks.any {
                self.any_facility = true;
                self.facilities.insert(id.clone(), marks);
            }
        }
        for id in &vehicle_ids {
            let marks = parse_facility_marks_indexed(&index, id, refund_1000, true, true);
            if marks.any {
                self.any_facility = true;
                self.facilities.insert(id.clone(), marks);
            }
        }
        // Vehicle / Aircraft type flags once — house heal arms never re-scan rules.
        ingest_mobile_list(&mut self.mobile, &index, "vehicletypes", false);
        ingest_mobile_list(&mut self.mobile, &index, "aircrafttypes", true);
    }

    fn lookup_facility(&self, type_id: &str) -> Option<FacilityMarks> {
        Self::lookup_mark(&self.facilities, type_id).copied()
    }

    fn lookup_mark<'a, T>(table: &'a HashMap<String, T>, type_id: &str) -> Option<&'a T> {
        if table.is_empty() {
            return None;
        }
        // Metadata normally keeps the authored casing. This lookup is made
        // for every changing type in the active roster, every economy step.
        if !type_id.bytes().any(|b| b.is_ascii_uppercase()) {
            return table.get(type_id);
        }
        if type_id.len() > crate::rules::MAX_NAME {
            return table.get(&type_id.to_ascii_lowercase());
        }
        let mut buf = [0; crate::rules::MAX_NAME];
        let key = &mut buf[..type_id.len()];
        key.copy_from_slice(type_id.as_bytes());
        key.make_ascii_lowercase();
        table.get(std::str::from_utf8(key).ok()?)
    }

    /// Merge rules facility marks into live sim Quarters (preserves shelter / claim).
    fn sync_quarters(&mut self, battle: &mut Battle, meta: &HashMap<u32, UnitMeta>) {
        if !self.any_facility {
            return;
        }
        self.observe(battle, meta);
        Self::commit_admission(battle, &mut self.blocks);
    }

    fn observe(&mut self, battle: &Battle, meta: &HashMap<u32, UnitMeta>) {
        let types = &self.facilities;
        let bonuses = &self.types;
        super::parallel::for_each_chunk(battle.units().len(), &mut self.blocks, |rows, block| {
            Self::observe_admission(battle, meta, types, bonuses, rows, block)
        });
    }

    /// Apply the observed changes in roster order, whichever block finished
    /// first. Income providers remain queued for the following settlement.
    fn commit_admission(battle: &mut Battle, blocks: &mut [FacilityBlock]) {
        debug_assert!(
            blocks
                .iter()
                .flat_map(|block| &block.changes)
                .is_sorted_by(|a, b| a.0 < b.0),
            "admission blocks must follow the roster without overlap"
        );
        // Registering a cloning site appends to the production visit order.
        // Neither the unit list nor its indices change while binding marks.
        for (i, marks) in blocks.iter_mut().flat_map(|block| block.changes.drain(..)) {
            let mut q = battle.quarters_at(i).copied().unwrap_or_default();
            apply_marks_to_quarters(&mut q, marks);
            let id = battle.units()[i].id;
            let _ = battle.configure_quarters(id, q);
        }
    }

    fn observe_admission(
        battle: &Battle,
        meta: &HashMap<u32, UnitMeta>,
        types: &HashMap<String, FacilityMarks>,
        bonuses: &HashMap<String, TypeBonus>,
        rows: std::ops::Range<usize>,
        block: &mut FacilityBlock,
    ) {
        block.changes.clear();
        block.providers.clear();
        // A direct-mapped table borrows only from this immutable pass. Always
        // compare full names, including when two authored names share a slot.
        let mut recent = [None; 64];
        for i in rows {
            let unit = &battle.units()[i];
            if unit.hp <= 0 {
                continue;
            }
            let Some(tid) = meta.get(&unit.id).and_then(|m| m.type_id.as_deref()) else {
                continue;
            };
            let hash = tid.bytes().fold(0u8, |h, c| h.rotate_left(3) ^ c);
            let slot = usize::from(hash) % recent.len();
            let entry = &mut recent[slot];
            let (marks, bonus) = match *entry {
                Some((name, marks, bonus)) if name == tid => (marks, bonus),
                _ => {
                    let marks = Self::lookup_mark(types, tid);
                    let bonus = Self::lookup_mark(bonuses, tid);
                    *entry = Some((tid, marks, bonus));
                    (marks, bonus)
                }
            };
            if let Some(marks) = marks
                && battle.quarters_at(i).is_none_or(|q| !marks.bound_to(q))
            {
                block.changes.push((i, *marks));
            }
            if unit.kind == KIND_BASE
                && let Some(bonus) = bonus
            {
                block.providers.push((i, *bonus));
            }
        }
    }

    fn settle_building_pulses(
        &mut self,
        battle: &mut Battle,
        meta: &HashMap<u32, UnitMeta>,
        income: &mut [u32; 256],
        mut mission: Option<&mut crate::mission::Mission>,
    ) {
        // Each pulse is Copy. Economy changes cannot append to this buffer.
        let end = battle.building_pulses().len();
        if end == 0 {
            return;
        }
        for index in 0..end {
            let pulse = battle.building_pulses()[index];
            match pulse {
                BuildingPulse::Infiltrated { .. } => {
                    apply_infiltrated(
                        battle,
                        meta,
                        &self.infiltrate_targets,
                        self.spy,
                        pulse,
                        &mut self.pending,
                        infiltration::SpyAccounts {
                            sides: &mut self.side_purse,
                            mission: mission.as_deref_mut(),
                        },
                    );
                }
                BuildingPulse::Recycled {
                    actor: _,
                    side,
                    refund,
                    grinding: _,
                } => {
                    // Player refund already granted in sim; AI refunds land in income.
                    if side != SIDE_PLAYER && refund > 0 {
                        let i = usize::from(side);
                        if i < income.len() {
                            income[i] = income[i].saturating_add(refund);
                        }
                    }
                }
                BuildingPulse::Repaired { .. } | BuildingPulse::Healed { .. } => {}
            }
        }
        debug_assert_eq!(battle.building_pulses().len(), end);
        battle.clear_building_pulses();
        // Fold spy credit *gains* into this-frame income. Victim *losses* stay in
        // `pending.side_credits` for [`Self::take_infiltrate_effects`] so the session
        // can debit opponent purses (income alone cannot represent a full wallet).
        for (side, delta) in self.pending.side_credits.iter_mut().enumerate() {
            if *delta > 0 {
                if side < income.len() {
                    income[side] = income[side].saturating_add(*delta as u32);
                }
                *delta = 0;
            }
        }
    }

    fn refresh_extra_power(&mut self, battle: &Battle, meta: &HashMap<u32, UnitMeta>) {
        self.extra_power_by_side = [0; 256];
        // One passenger index for every absorb building — not once per side / building.
        index_cargo_heads(battle, &mut self.cargo_heads);
        if self.cargo_heads.is_empty() {
            return;
        }
        for (ui, unit) in battle.building_rows() {
            if unit.hp <= 0 {
                continue;
            }
            let Some(passengers) = self.cargo_heads.get(&unit.id).map(|heads| heads.total) else {
                continue;
            };
            if !battle.is_combatant(unit.side) || !battle.is_building_turned_on(unit.id) {
                continue;
            }
            let Some(marks) = meta
                .get(&unit.id)
                .and_then(|m| m.type_id.as_deref())
                .and_then(|tid| self.lookup_facility(tid))
            else {
                continue;
            };
            if marks.extra_power <= 0 || !(marks.infantry_absorb || marks.unit_absorb) {
                continue;
            }
            let passenger = passenger_extra_power(marks.extra_power, passengers);
            let max_hp = meta
                .get(&unit.id)
                .and_then(|m| m.max_hp)
                .filter(|&h| h > 0)
                .unwrap_or_else(|| unit.hp.max(1));
            // Factory scan already added HP-scaled max(0, Power=); fold the GetPowerOutput delta.
            let adjust = grid_power_adjust(marks.power, passenger, battle.grid_health(ui), max_hp);
            if adjust == 0 {
                continue;
            }
            let si = usize::from(unit.side);
            if si < self.extra_power_by_side.len() {
                self.extra_power_by_side[si] = self.extra_power_by_side[si].saturating_add(adjust);
            }
        }
    }

    fn heal_due(&self, tick: u32) -> bool {
        if !self.any_heal {
            return false;
        }
        let h = &self.heal;
        let inf = h.infantry_frames > 0
            && h.infantry_amount > 0
            && tick.is_multiple_of(h.infantry_frames);
        let unt = h.unit_frames > 0 && h.unit_amount > 0 && tick.is_multiple_of(h.unit_frames);
        inf || unt
    }

    pub(super) fn healing_period(&self, side: u8, organic: bool) -> Option<u32> {
        let column = usize::from(!organic);
        if self.healing[usize::from(side)][column] == 0 {
            return None;
        }
        Some(if organic {
            self.heal.infantry_frames
        } else {
            self.heal.unit_frames
        })
    }

    /// Map ownership and readiness once for both healing and resource income.
    fn sync_wells(&mut self, battle: &Battle) {
        if !self.any_cash && !self.any_heal {
            return;
        }
        if self.active_healing {
            self.healing.fill([0; 2]);
            self.active_healing = false;
        }
        let epoch = self.sync_epoch.wrapping_add(1);
        self.sync_epoch = epoch;

        for (index, bonus) in self
            .blocks
            .iter_mut()
            .flat_map(|block| block.providers.drain(..))
        {
            let unit = &battle.units()[index];
            if (bonus.infantry_gain > 0 || bonus.units_gain > 0)
                && battle.is_combatant(unit.side)
                && battle.buildup(unit.id).is_none()
            {
                let counts = &mut self.healing[usize::from(unit.side)];
                counts[0] = counts[0].saturating_add(bonus.infantry_gain);
                counts[1] = counts[1].saturating_add(bonus.units_gain);
                self.active_healing = true;
            }
            let Some(rules) = bonus.cash else {
                continue;
            };
            let side = unit.side;
            let house = battle.mission_house_at(index);
            let well = self.wells.entry(unit.id).or_insert(Well {
                side,
                house,
                cooldown: rules.delay,
                rules,
                capture_grant: None,
                epoch,
            });
            well.epoch = epoch;
            if well.side != side || well.house != house {
                let was_passive = well.passive(battle);
                well.side = side;
                well.house = house;
                well.cooldown = rules.delay;
                well.capture_grant = Some(
                    if was_passive && battle.is_combatant(side) && !well.passive(battle) {
                        rules.startup
                    } else {
                        0
                    },
                );
            }
            well.rules = rules;
        }
        self.wells.retain(|_, w| w.epoch == epoch);
    }

    fn tick_wells(&mut self, battle: &mut Battle, income: &mut [u32; 256]) {
        for (&id, well) in &mut self.wells {
            if let Some(grant) = well.capture_grant.take() {
                credit_side(battle, income, well.side, grant);
                continue;
            }
            let rules = well.rules;
            // Inactive structures still cycle. A missed payout cannot accrue.
            if well.cooldown <= 1 {
                continue;
            }
            well.cooldown -= 1;
            if well.cooldown == 1 {
                well.cooldown = rules.delay;
                if rules.amount != 0
                    && battle.is_combatant(well.side)
                    && !well.passive(battle)
                    && battle.building_operational(id, rules.needs_engineer) == Some(true)
                {
                    credit_side(battle, income, well.side, rules.amount);
                }
            }
        }
    }

    fn tick_heal(&mut self, battle: &mut Battle, meta: &HashMap<u32, UnitMeta>, tick: u32) {
        let h = self.heal;
        // Interval 0 / amount 0 pauses that arm (RepairRules trunc defaults still apply at parse).
        let heal_inf = h.infantry_frames > 0
            && h.infantry_amount > 0
            && tick.is_multiple_of(h.infantry_frames);
        let heal_unt = h.unit_frames > 0 && h.unit_amount > 0 && tick.is_multiple_of(h.unit_frames);
        if !heal_inf && !heal_unt {
            return;
        }

        if !self.active_healing {
            return;
        }

        // Collect (id, amount) then apply — heal_mobile mutates; skip full-HP / dead via API.
        self.heal_targets.clear();
        for unit in battle.units() {
            if unit.hp <= 0 {
                continue;
            }
            if !battle.is_combatant(unit.side) {
                continue;
            }
            let si = usize::from(unit.side);
            let amount = match unit.kind {
                KIND_INFANTRY if heal_inf && self.healing[si][0] > 0 => h
                    .infantry_amount
                    .saturating_mul(i32::try_from(self.healing[si][0]).unwrap_or(i32::MAX)),
                KIND_TANK => {
                    let tid = meta.get(&unit.id).and_then(|m| m.type_id.as_deref());
                    let mobile = tid
                        .and_then(|name| Self::lookup_mark(&self.mobile, name))
                        .copied()
                        .unwrap_or_default();
                    // Aircraft types never receive house self-heal.
                    if mobile.aircraft {
                        0
                    } else if mobile.organic {
                        // Organic vehicles share the infantry arm / interval / amount.
                        if heal_inf && self.healing[si][0] > 0 {
                            h.infantry_amount.saturating_mul(
                                i32::try_from(self.healing[si][0]).unwrap_or(i32::MAX),
                            )
                        } else {
                            0
                        }
                    } else if heal_unt && self.healing[si][1] > 0 {
                        h.unit_amount
                            .saturating_mul(i32::try_from(self.healing[si][1]).unwrap_or(i32::MAX))
                    } else {
                        0
                    }
                }
                _ => 0,
            };
            if amount > 0 {
                self.heal_targets.push((unit.id, amount));
            }
        }
        for &(id, amount) in &self.heal_targets {
            // Heal adds absolute hit points, not a percent of max HP.
            // No-op at full HP, dead, or non-mobile.
            let _ = battle.heal_mobile(id, amount);
        }
        self.heal_targets.clear();
    }
}

/// Player oil hits the ledger; other combatants accumulate by raw side.
fn credit_side(battle: &mut Battle, income: &mut [u32; 256], side: u8, amount: u32) {
    if amount == 0 {
        return;
    }
    if side == SIDE_PLAYER {
        battle.grant(amount);
        return;
    }
    let i = usize::from(side);
    if i < income.len() {
        income[i] = income[i].saturating_add(amount);
    }
}

fn section_value_indexed<'a>(
    index: &HashMap<String, &'a [(String, String)]>,
    section_lower: &str,
    key: &str,
) -> Option<&'a str> {
    let entries = *index.get(section_lower)?;
    entries
        .iter()
        .rev()
        .find(|(k, _)| eq_key(k, key))
        .map(|(_, v)| v.as_str())
}

fn ingest_mobile_list(
    mobile: &mut HashMap<String, MobileTraits>,
    index: &HashMap<String, &[(String, String)]>,
    list_key: &str,
    aircraft_list: bool,
) {
    let Some(list) = index.get(list_key) else {
        return;
    };
    for (_k, name) in *list {
        let id = name.trim();
        if id.is_empty() {
            continue;
        }
        let key = id.to_ascii_lowercase();
        let organic = section_value_indexed(index, &key, "Organic")
            .map(|v| parse_bool(v, false))
            .unwrap_or(false);
        let entry = mobile.entry(key).or_default();
        if organic {
            entry.organic = true;
        }
        if aircraft_list {
            entry.aircraft = true;
        }
    }
}

impl FacilityMarks {
    /// Compare only fields written by the facility rules. Weapon profiles,
    /// passengers and pending claims stay in the simulation.
    fn bound_to(&self, q: &Quarters) -> bool {
        self.repairable.is_none_or(|v| q.repairable == v)
            && q.too_big_to_fit_under_bridge == self.too_big_to_fit_under_bridge
            && q.spyable == self.spyable
            && q.hospital == self.hospital
            && q.grinding == self.grinding
            && q.cloning == self.cloning
            && q.bunker == self.bunker
            && q.infantry_absorb == self.infantry_absorb
            && q.unit_absorb == self.unit_absorb
            && q.infiltrate == self.infiltrate
            && q.bunkerable == self.bunkerable
            && (self.refund == 0 || q.refund == self.refund)
    }
}

fn apply_marks_to_quarters(q: &mut Quarters, marks: FacilityMarks) {
    if let Some(repairable) = marks.repairable {
        q.repairable = repairable;
    }
    q.too_big_to_fit_under_bridge = marks.too_big_to_fit_under_bridge;
    q.spyable = marks.spyable;
    q.hospital = marks.hospital;
    q.grinding = marks.grinding;
    q.cloning = marks.cloning;
    q.bunker = marks.bunker;
    q.infantry_absorb = marks.infantry_absorb;
    q.unit_absorb = marks.unit_absorb;
    q.infiltrate = marks.infiltrate;
    q.bunkerable = marks.bunkerable;
    if marks.refund > 0 {
        q.refund = marks.refund;
    }
}

fn parse_refund_percent_1000(index: &HashMap<String, &[(String, String)]>) -> u32 {
    let Some(raw) = section_value_indexed(index, "general", "RefundPercent") else {
        return 500; // classic default half-cost when unset at facility bind
    };
    match parse_number(raw) {
        None => 500,
        Some(n) if !n.is_finite() || n < 0.0 => 0,
        Some(n) if n <= 1.0 => ((n * 1000.0).trunc() as i64).clamp(0, 1000) as u32,
        Some(n) => ((n * 10.0).trunc() as i64).clamp(0, 1000) as u32,
    }
}

fn parse_facility_marks_indexed(
    index: &HashMap<String, &[(String, String)]>,
    type_id_lower: &str,
    refund_1000: u32,
    with_refund: bool,
    vehicle_bunkerable_default: bool,
) -> FacilityMarks {
    let Some(entries) = index.get(type_id_lower).copied() else {
        return FacilityMarks::default();
    };
    let mut m = FacilityMarks::default();
    let mut cost = 0u32;
    let mut soylent = 0u32;
    let mut saw_bunkerable = false;
    for (k, v) in entries {
        if eq_key(k, "Repairable") {
            m.repairable = Some(parse_bool(v, true));
            m.any = true;
        } else if eq_key(k, "TooBigToFitUnderBridge") {
            m.too_big_to_fit_under_bridge = parse_bool(v, false);
            m.any = true;
        } else if eq_key(k, "Spyable") {
            m.spyable = parse_bool(v, false);
            m.any = true;
        } else if eq_key(k, "Hospital") {
            m.hospital = parse_bool(v, false);
            m.any = true;
        } else if eq_key(k, "Grinding") {
            m.grinding = parse_bool(v, false);
            m.any = true;
        } else if eq_key(k, "Cloning") {
            m.cloning = parse_bool(v, false);
            m.any = true;
        } else if eq_key(k, "Bunker") {
            m.bunker = parse_bool(v, false);
            m.any = true;
        } else if eq_key(k, "InfantryAbsorb") {
            m.infantry_absorb = parse_bool(v, false);
            m.any = true;
        } else if eq_key(k, "UnitAbsorb") {
            m.unit_absorb = parse_bool(v, false);
            m.any = true;
        } else if eq_key(k, "Infiltrate") {
            m.infiltrate = parse_bool(v, false);
            m.any = true;
        } else if eq_key(k, "Bunkerable") {
            saw_bunkerable = true;
            m.bunkerable = parse_bool(v, vehicle_bunkerable_default);
            m.any = true;
        } else if eq_key(k, "ExtraPower") {
            m.extra_power = parse_i32_floor(v).unwrap_or(0);
            if m.extra_power != 0 {
                m.any = true;
            }
        } else if eq_key(k, "Power") {
            m.power = parse_i32_floor(v).unwrap_or(0);
        } else if eq_key(k, "Cost") {
            cost = clamp_u32_trunc(v, 0, u32::MAX);
        } else if eq_key(k, "Soylent") {
            soylent = clamp_u32_trunc(v, 0, u32::MAX);
        }
    }
    if vehicle_bunkerable_default && !saw_bunkerable {
        m.bunkerable = true;
        m.any = true;
    }
    if m.bunkerable {
        let value = |key| section_value_indexed(index, type_id_lower, key);
        let weapon = value("Primary").or_else(|| value("Weapon1"));
        m.bunkerable = value("Turret").is_some_and(|v| parse_bool(v, false))
            && weapon.is_some_and(|v| !v.trim().is_empty() && !eq_key(v, "none"))
            && !value("SpeedType").is_some_and(|v| eq_key(v, "Hover"));
    }
    // Mobile refund: Soylent when set, else Cost × RefundPercent.
    if with_refund {
        m.refund = if soylent != 0 {
            soylent
        } else {
            ((u64::from(cost) * u64::from(refund_1000)) / 1000) as u32
        };
        m.any |= m.refund > 0;
    }
    m
}

fn parse_heal_rules_indexed(index: &HashMap<String, &[(String, String)]>) -> HealRules {
    let mut heal = HealRules::default();
    if let Some(v) = section_value_indexed(index, "general", "SelfHealInfantryFrames") {
        heal.infantry_frames = clamp_u32_trunc(v, 1000, u32::MAX);
    }
    if let Some(v) = section_value_indexed(index, "general", "SelfHealInfantryAmount") {
        heal.infantry_amount = clamp_i32_trunc(v, 1, i32::MAX);
    }
    if let Some(v) = section_value_indexed(index, "general", "SelfHealUnitFrames") {
        heal.unit_frames = clamp_u32_trunc(v, 1000, u32::MAX);
    }
    if let Some(v) = section_value_indexed(index, "general", "SelfHealUnitAmount") {
        heal.unit_amount = clamp_i32_trunc(v, 1, i32::MAX);
    }
    heal
}

fn parse_type_bonus_indexed(
    index: &HashMap<String, &[(String, String)]>,
    type_id_lower: &str,
) -> TypeBonus {
    let Some(entries) = index.get(type_id_lower).copied() else {
        return TypeBonus::default();
    };

    let mut startup = None;
    let mut amount = None;
    let mut delay = None;
    let mut infantry_gain = 0u32;
    let mut units_gain = 0u32;
    let mut saw_cash = false;
    let mut needs_engineer = false;
    for (k, v) in entries {
        if eq_key(k, "NeedsEngineer") {
            needs_engineer = parse_bool(v, false);
        } else if eq_key(k, "ProduceCashStartup") {
            saw_cash = true;
            startup = Some(clamp_u32_trunc(v, 0, u32::MAX));
        } else if eq_key(k, "ProduceCashAmount") {
            saw_cash = true;
            amount = Some(clamp_u32_trunc(v, 0, u32::MAX));
        } else if eq_key(k, "ProduceCashDelay") {
            saw_cash = true;
            delay = Some(clamp_u32_trunc(v, 0, u32::MAX));
        } else if eq_key(k, "InfantryGainSelfHeal") {
            infantry_gain = clamp_u32_trunc(v, 0, u32::MAX);
        } else if eq_key(k, "UnitsGainSelfHeal") {
            units_gain = clamp_u32_trunc(v, 0, u32::MAX);
        }
    }

    let cash = if saw_cash {
        Some(CashRules {
            needs_engineer,
            startup: startup.unwrap_or(0),
            amount: amount.unwrap_or(0),
            delay: delay.unwrap_or(0),
        })
    } else {
        None
    };
    TypeBonus {
        cash,
        infantry_gain,
        units_gain,
    }
}

fn clamp_u32_trunc(raw: &str, default: u32, max: u32) -> u32 {
    match parse_number(raw) {
        None => default,
        Some(n) => {
            let v = n.trunc() as i64;
            if v <= 0 {
                0
            } else if v as u64 >= u64::from(max) {
                max
            } else {
                v as u32
            }
        }
    }
}

fn clamp_i32_trunc(raw: &str, default: i32, max: i32) -> i32 {
    match parse_i32_floor(raw) {
        None => default,
        Some(v) => v.clamp(0, max),
    }
}

impl super::BattleSession {
    /// An unavailable course still provides a refusal cursor to infantry.
    pub fn armory_refused(&self, ids: &[u32], target: u32) -> bool {
        let Some(battle) = self.visible_capacity_owner(target) else {
            return false;
        };
        battle.quarters(target).is_some_and(|q| q.armory.is_some())
            && ids.iter().any(|&id| {
                super::unit_by_sorted_id(battle.units(), id)
                    .is_some_and(|u| u.kind == KIND_INFANTRY && u.side == SIDE_PLAYER)
            })
    }

    /// Remaining training charges and initial capacity, subject to owner visibility.
    pub fn armory_ammo(&self, id: u32) -> Option<(u32, u32)> {
        let q = self.visible_capacity_owner(id)?.quarters(id)?;
        let capacity = q.armory?;
        Some((capacity.saturating_sub(q.courses_used), capacity))
    }
}

#[cfg(test)]
mod tests;
