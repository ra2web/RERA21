//! Deterministic skirmish opponent (per combat side).
//! Wired as `battle::opponent` by the integrator; owns a separate credit ledger.
//!
//! Call [`Opponent::prepare_strategy_share`] once per frame, then
//! [`Opponent::tick_with_share`] per seat, so base indices, living unit rosters,
//! and faction hit buckets are not rebuilt per AI — including production plan
//! frames. Strategy evaluation and gap rolls run only when the house strategy
//! clock expires; combat wounds still apply the same tick.
//! The side table covers every registered owner and preserves wound order.

mod defense;
mod plan;
mod production;
mod recruitment;
mod sites;
mod spatial;
mod strategy;
mod tactics;
pub(crate) use tactics::under_strength;
mod threat;
mod triggers;

use rera21_sim::battle::houses::PowerBlackout;
use std::collections::HashMap;

use super::factory::catalog::{
    P_AIR, P_BUILDING, P_INFANTRY, P_SHIP, P_WAR, producer_slot, product_primary_slot,
};
use super::factory::{
    FreeCredit, deliver_free_unit, free_unit_for, live_unit, meets_prerequisites,
    sweep_pending_free, techno_foundation, ticks_for,
};
use super::gatherers::{GathererPolicy, OreFleet, starts_in_vain};
use super::live::LiveBattle;
use super::response::{
    Answered, DefenseSelection, combat_speed_lepton, commit, defense_score, response_budget,
};
use super::sale::{Sale, SaleOrder};
use super::{Battle, Rules, Techno, Unit, UnitMeta, advance_next_id, configure_techno};

use self::defense::{
    DefenseBuilding, DefenseChoice, DefenseType, accumulate_force, choose_defense, force_category,
    posed_threat,
};
use self::strategy::seat_in_range;
use self::strategy::{
    AiRuleKit, EconomyResources, HouseStrategy, SellCandidate, ai_sell_refund, can_make_money,
    opening_grant, pick_liquidation_sales, pick_recovery_sales, recovery_rebuild_target,
};
use self::tactics::{SquadProduction, UnitNeed, assign_fire_targets, choose_unit};
use self::threat::ThreatState;

/// Session-reused multi-seat strategy scratch (bases + roster + faction hits).
/// Re-exported so `battle::BattleSession` can own one instance per match.
pub(in crate::battle) use self::threat::StrategyShare;
use self::triggers::{
    DEFAULT_ASSAULT_INF, DEFAULT_ASSAULT_VEH, ScriptContext, TriggerEngine, TriggerObs,
};

const SIDE_ENEMY: u8 = 1;
const SIDE_NEUTRAL: u8 = 3;
const KIND_INFANTRY: u8 = 0;
const KIND_VEHICLE: u8 = 1;
const KIND_BUILDING: u8 = 2;

/// Frames between full ownership / next-action planning (legacy unconfigured only).
const PLAN_INTERVAL: u32 = 15;
/// Configured skirmish: production choice cadence in battle logic ticks.
const SKIRMISH_PLAN_MOD: u32 = 8;
/// Built-in assault TaskForce sizes (also used by legacy tests as team quotas).
const WAVE_INF: u32 = DEFAULT_ASSAULT_INF;
const WAVE_VEH: u32 = DEFAULT_ASSAULT_VEH;
#[derive(Clone)]
struct Job {
    /// Build-plan slot a finished building was last offered to.
    slot: Option<usize>,
    type_id: String,
    producer: Option<u32>,
    factory_slot: usize,
    kind: u8,
    cost: u32,
    /// Credits already taken from the seat ledger (refund this on cancel / factory loss).
    /// One-shot start sets `paid == cost`; progressive ticks raise it toward `cost`.
    paid: u32,
    remaining: u32,
    ready: bool,
    /// Ticks to wait before a blocked producer is asked again.
    retry: u32,
    w: i32,
    h: i32,
}

/// One strategy decision. Sale proceeds and completed orders invalidate these
/// observations, so they are never carried into the next planning visit.
#[derive(Clone, Copy)]
struct Economy<'a> {
    fleet: OreFleet,
    refinery: Option<&'a Techno>,
    miner: Option<&'a Techno>,
    war: Option<&'a Techno>,
    has_war_factory: bool,
}

/// Skirmish AI controller for one combat side. Credits are local — never touch player ledger.
#[derive(Default)]
pub(super) struct Opponent {
    credits: u32,
    next_repair: u32,
    side: u8,
    level: u8,
    job: Option<Job>,
    mobiles: [Option<Job>; 3],
    pub(super) ship_launch: Option<u32>,
    pub(super) doorway_births: Vec<(u32, i32, i32)>,
    pub(super) liquidation_sales: Vec<Sale>,
    low_power_skip: bool,
    ticks_since_plan: u32,
    /// Frozen at session creation. A defeat never changes another house's turn.
    schedule_rank: u32,
    faction: u8,
    country: Option<String>,
    observed_types: Vec<[i32; 3]>,
    air_slots: Vec<u16>,
    owned: Vec<String>,
    capacity: production::Capacity,
    build_plan: plan::BuildPlan,
    area: sites::BaseArea,
    /// A finished shipyard found no water within reach.
    inland: bool,
    prices: super::factory::PriceBook,
    /// Where recruits are posted. It changes only with the buildings.
    base: Option<rera21_sim::battle::HomeBase>,
    base_settled: bool,
    /// Plants still expanding, used only for construction planning.
    expanding: Vec<String>,
    power_out: i32,
    power_drain: i32,
    produced_inf: u32,
    produced_veh: u32,
    /// Sparse building ids awaiting one-shot FreeUnit on BuildUp→Ready.
    pending_free: Vec<u32>,
    /// Anger / selected rival (strategy clock on battle ticks).
    threat: ThreatState,
    /// Production bias / emergency / building-attack latch.
    strategy: HouseStrategy,
    /// Entries expire when the attacker is eligible to trigger a response again.
    answered: Answered,
    response_roles: Vec<(u32, bool)>,
    defenses: Vec<DefenseBuilding>,
    defense_choices: Vec<DefenseType>,
    /// Reused cooperative-fire assignment scratch (shooter → target cell).
    fire_out: Vec<(u32, u32, i32, i32)>,
    shooters: Vec<(u32, i32, i32)>,
    candidates: Vec<(u32, i32, i32, i32)>,
    assigned_round: Vec<usize>,
    dispatch_ids: Vec<u32>,
    /// Difficulty / IQ / tech / hate kit (from Rules when bound).
    kit: AiRuleKit,
    /// Scenario / trigger squad production choices.
    squad: SquadProduction,
    /// Skirmish AITriggerTypes engine (replaces preset wave gates).
    triggers: TriggerEngine,
    /// Ordered plan node object ids for recovery sell order (newest last).
    plan_ids: Vec<u32>,
    /// Ready building ids from the last ownership check.
    owned_building_ids: Vec<u32>,
    blackout: PowerBlackout,
    /// Stolen-tech planning sides (bit0 Allied / bit1 Soviet / bit2 Third).
    stolen_mask: u8,
    /// Spy factory veteran unlocks: bit0 infantry / bit1 vehicle.
    veteran_mask: u8,
    /// See [`GathererPolicy::ore_short`].
    ore_short: bool,
    /// Type of the ore gatherer that waits for a War Factory.
    gatherer_order: Option<u16>,
    /// Seat-local logic clock (increments every AI frame). AITrigger delays and
    /// team re-picks use this so legacy `drive` paths that never call `Battle::tick`
    /// still advance recruitment after the first TaskForce.
    ai_clock: u32,
    /// Sealed-base placement miss gate (skips identical full site walks).
    site_miss: sites::SiteMiss,
}

impl Opponent {
    /// Legacy single-CPU seat: side 1, medium difficulty.
    pub(super) fn new(credits: u32) -> Self {
        Self::for_side(credits, SIDE_ENEMY, 2)
    }

    pub(super) fn for_side(credits: u32, side: u8, level: u8) -> Self {
        let level = match level {
            1..=3 => level,
            _ => 2,
        };
        let kit = AiRuleKit::default();
        let mut threat = ThreatState::default();
        threat.apply_rules(&kit);
        Self {
            credits,
            side,
            level,
            // Force an immediate first plan on the opening tick (legacy cadence).
            ticks_since_plan: PLAN_INTERVAL,
            strategy: HouseStrategy::new(),
            threat,
            kit,
            ..Self::default()
        }
    }

    /// Freeze phases in ascending computer-owner order. Remote humans occupy
    /// seats but do not consume planning turns.
    pub(super) fn set_plan_order(ais: &mut [Self], seats: usize) {
        ais.sort_unstable_by_key(Self::side);
        for (rank, ai) in ais.iter_mut().enumerate() {
            ai.schedule_rank = if seats > rera21_profiles::seats::CLASSIC_MAX_SEATS {
                rank as u32
            } else {
                0
            };
        }
    }

    fn planning_due(&self, tick: u32) -> bool {
        // Keep the common opening turn. Starting with the next complete
        // planning window, each controller is visited once per window.
        if tick < 2 * SKIRMISH_PLAN_MOD {
            tick.is_multiple_of(SKIRMISH_PLAN_MOD)
        } else {
            tick % SKIRMISH_PLAN_MOD == self.schedule_rank % SKIRMISH_PLAN_MOD
        }
    }

    // Scripted missions run immediately on entry. Subsequent checks keep
    // their own period, independent of construction and recruitment.
    fn mission_refresh_due(&self, tick: u32) -> bool {
        use rera21_sim::battle::TICKS_PER_SECOND;
        tick % TICKS_PER_SECOND == self.schedule_rank % TICKS_PER_SECOND
    }

    /// Refresh parsed seat parameters without resetting active teams or timers.
    pub(super) fn bind_rules(&mut self, rules: &Rules) {
        self.kit.bind_loaded(&rules.general);
        self.kit.max_tech = i32::from(rules.mp.tech_level);
        self.triggers.bind_loaded(&rules.general);
        self.threat.apply_rules(&self.kit);
    }

    pub(super) fn crew_prices(&self) -> (super::factory::PriceBook, u8, Option<&str>) {
        (self.prices, self.faction, self.country.as_deref())
    }

    pub(super) fn virtual_purifiers(&self, rules: &Rules) -> u32 {
        rules.general.ai_virtual_purifiers[difficulty_row(self.level)]
    }

    pub(super) fn ore_is_short(&self) -> bool {
        self.ore_short
    }

    /// Include private purchases and planning clocks before they produce
    /// visible units. Never hash spatial caches or temporary candidate lists.
    pub(super) fn stamp_decisions(&self, state: &mut rera21_sim::battle::SyncStamp) {
        state.word(u32::from(self.side));
        state.word(u32::from(self.level));
        state.word(self.credits);
        state.word(self.next_repair);
        state.word(self.schedule_rank);
        self.triggers.stamp_team_queue(state);
        state.word(self.ticks_since_plan);
        state.word(self.threat.next_strategy_tick());
        state.optional(self.threat.enemy().map(u32::from));
        for job in std::iter::once(&self.job).chain(&self.mobiles) {
            state.word(u32::from(job.is_some()));
            if let Some(job) = job {
                state.optional(job.producer);
                state.word(job.type_id.len() as u32);
                for byte in job.type_id.bytes() {
                    state.word(u32::from(byte));
                }
                state.word(job.cost);
                state.word(job.paid);
                state.word(job.remaining);
                state.word(job.retry);
                state.word(u32::from(job.ready));
            }
        }
    }

    #[cfg(feature = "skirmish-probe")]
    pub(super) fn opening_team_times(&self) -> (Option<u32>, Option<u32>) {
        (self.triggers.first_check, self.triggers.first_order)
    }

    pub(super) fn side(&self) -> u8 {
        self.side
    }

    pub(super) fn repair_account(&mut self, minimum_iq: u8) -> Option<(&mut u32, &mut u32, usize)> {
        (self.kit.iq >= minimum_iq).then_some((
            &mut self.credits,
            &mut self.next_repair,
            difficulty_row(self.level),
        ))
    }

    pub(super) fn balance_mut(&mut self) -> &mut u32 {
        &mut self.credits
    }

    /// Local AI credit ledger (never the player bank).
    pub(super) fn credits(&self) -> u32 {
        self.credits
    }

    /// Apply a signed credit delta from spy steal / refunds (session economy).
    pub(super) fn apply_credit_delta(&mut self, delta: i32) {
        if delta >= 0 {
            self.credits = self.credits.saturating_add(delta as u32);
        } else {
            self.credits = self.credits.saturating_sub((-delta) as u32);
        }
    }

    pub(super) fn capture_decision(&self, id: u32, rules: &Rules) -> u8 {
        self.triggers
            .controller_team(id)
            .and_then(|i| rules.ai_plan.as_ref()?.programs.teams.get(i))
            .map_or(0, |team| team.capture_decision)
    }

    fn grid_output(&self) -> i32 {
        if self.blackout.remaining() > 0 {
            0
        } else {
            self.power_out
        }
    }

    /// House power is independent of whether a production job exists.
    pub(super) fn grid_online(&self) -> bool {
        self.grid_output() >= self.power_drain
    }

    pub(super) fn apply_power_blackout(&mut self, frames: u32) {
        self.blackout.restart(frames);
    }

    pub(super) fn blackout_frames(&self) -> u32 {
        self.blackout.remaining()
    }

    pub(super) fn decay_blackout(&mut self) {
        self.blackout.advance();
    }

    pub(super) fn note_stolen_tech(&mut self, tech: crate::rules::StolenTech) {
        self.stolen_mask |= tech as u8;
    }

    /// Spy factory infiltrate → veteran production preference.
    pub(super) fn note_veteran_factory(&mut self, kind: u8) {
        if let Some(bit) = super::factory::veteran_bit_for_factory_kind(kind) {
            self.veteran_mask |= bit;
        }
    }

    /// Rebuild shared base index + living roster + faction hit buckets once per
    /// battle tick. Integrator should call this before the per-seat loop; seats
    /// also ensure on the single-seat path.
    pub(super) fn prepare_strategy_share(share: &mut StrategyShare, b: &Battle) {
        share.ensure(b, b.tick_count());
        debug_assert!(
            share.ready_for(b.tick_count()),
            "strategy share must be stamped for the current battle tick"
        );
    }

    /// One step of a single seat with its own share and no support powers.
    #[cfg(test)]
    pub(super) fn tick(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &mut HashMap<u32, UnitMeta>,
        next_id: &mut u32,
        income: u32,
    ) {
        let mut share = StrategyShare::default();
        Self::prepare_strategy_share(&mut share, b);
        self.tick_with_share(
            &mut LiveBattle::new(b, rules, meta, next_id),
            income,
            &share,
            &mut super::support::Support::default(),
        );
    }

    /// One AI economy / production / attack step. `income` is this side's ore
    /// unload this frame. All seats of a frame read the same `share`.
    pub(super) fn tick_with_share(
        &mut self,
        live: &mut LiveBattle<'_>,
        income: u32,
        share: &StrategyShare,
        powers: &mut super::support::Support,
    ) {
        // Keep live ownership separate from the frozen threat sample. Ordinary
        // construction and transfers update these rows without a global scan.
        live.battle.prepare_side_rows();
        let rules = live.rules;
        self.settle_base(live.battle, rules, live.meta);
        self.act(live, income, share, powers);
        self.settle_base(live.battle, rules, live.meta);
    }

    /// Follow the last change to the buildings of this house.
    fn settle_base(&mut self, b: &mut Battle, rules: &Rules, meta: &HashMap<u32, UnitMeta>) {
        let refresh = b.take_base_refresh(self.side);
        if refresh.is_some() || !self.base_settled {
            self.base = super::home::computer_base(b, rules, meta, self.prices, self.side, refresh);
            self.base_settled = true;
        }
    }

    fn act(
        &mut self,
        live: &mut LiveBattle<'_>,
        income: u32,
        share: &StrategyShare,
        powers: &mut super::support::Support,
    ) {
        let rules = live.rules;
        debug_assert!(
            seat_in_range(self.side),
            "opponent side out of skirmish table: {}",
            self.side
        );
        self.ai_clock = self.ai_clock.saturating_add(1);
        // Opening grant once on the pre-income wallet.
        self.bind_rules(rules);
        self.apply_opening_grant();
        self.credits = self.credits.saturating_add(income);
        // FreeUnit after battle.tick (session) or same-frame place with zero buildup.
        // Session path may have already swept via [`Self::sweep_pending_into`]; empty is a no-op.
        self.deliver_pending_free(live);
        self.guard_job(live.battle, rules, live.meta);
        self.progress_job(live);
        if self.job.as_ref().is_some_and(|j| j.ready) {
            self.try_place(live);
        }
        // Damage packets → anger / building-attack latch (faction bucket; timely).
        self.triggers.settle_responses(live.battle, self.side);
        self.apply_combat_wounds_from(live.battle, rules, live.meta, share);
        if self.advance_threat_with(live.battle, share) {
            self.refresh(live.battle, rules, live.meta);
            // Ownership refresh may move the yard — prefer shared index, else one side.
            self.threat.sync_base_from(&share.bases, self.side);
            if !self.threat.has_base() {
                self.threat.rebuild_base(live.battle, self.side);
            }
            let enemy = self.threat.enemy();
            let base = share.bases.cell(enemy.unwrap_or(self.side));
            powers.fire_strategy(
                live,
                self.side,
                difficulty_row(self.level),
                enemy,
                base.unwrap_or_default(),
                self.grid_online(),
            );
            let has_factory =
                self.capacity.building || self.capacity.infantry || self.capacity.vehicle;
            if self
                .strategy
                .advance_emergency(self.credits, live.battle.tick_count(), has_factory)
            {
                // Fire-sale then hunt with whatever combatants remain.
                self.triggers.record_outcome(false);
                self.liquidate_buildings(live.battle, rules, live.meta);
                self.issue_attack(live.battle, rules, live.meta, share);
            } else {
                let fleet = ore_fleet(live.battle, rules, live.meta, self.side);
                let economy = self.economy(rules, fleet);
                if !self.economy_viable(live.battle, rules, economy)
                    && self.recover_economy_sales(economy, live.battle, rules, live.meta)
                {
                    self.issue_attack(live.battle, rules, live.meta, share);
                }
            }
            self.finish_strategy(live.battle);
        }
        if self.strategy.emergency.liquidating() {
            return;
        }
        if live.battle.skirmish_configured() {
            // Real battle clock only — do not advance a local counter past the gate.
            if self.planning_due(live.battle.tick_count()) {
                self.plan(live.battle, rules, live.meta, share);
            }
        } else {
            self.ticks_since_plan = self.ticks_since_plan.saturating_add(1);
            if self.ticks_since_plan >= PLAN_INTERVAL {
                self.ticks_since_plan = 0;
                self.plan(live.battle, rules, live.meta, share);
            }
        }
        if let Some(plan) = rules.ai_plan.as_ref()
            && self.triggers.run_scripts(&mut ScriptContext {
                refresh_missions: self.mission_refresh_due(live.battle.tick_count()),
                b: live.battle,
                rules,
                programs: &plan.programs,
                meta: live.meta,
                powers,
                side: self.side,
                enemy: self.threat.enemy(),
                share,
            })
        {
            self.refresh_recruit_needs();
        }
    }

    /// Session economy: deliver Ready FreeUnits from this queue into side income slots
    /// so blocked refunds follow the building's owner at completion (including after
    /// A→B transfer or when the original seat is skipped as defeated).
    pub(super) fn sweep_pending_into(
        &mut self,
        live: &mut LiveBattle<'_>,
        mut credit: FreeCredit<'_>,
    ) {
        if self.pending_free.is_empty() {
            return;
        }
        sweep_pending_free(&mut self.pending_free, live, &mut credit);
    }
}

impl Opponent {
    fn plan(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &mut HashMap<u32, UnitMeta>,
        share: &StrategyShare,
    ) {
        // Production frame reuses the same tick's base / roster index.
        self.threat.sync_base_from(&share.bases, self.side);
        let mut fleet = self.refresh_for_plan(b, rules, meta);
        if !production::separate_lanes(rules) && self.job.is_some() {
            return;
        }
        if self.strategy.emergency.liquidating() {
            return;
        }

        // Configured skirmish: expand idle MCV before any build-chain work.
        // Gate on ConstructionYard, never substitute a generic BuildingType factory.
        if b.skirmish_configured() && !self.capacity.yard {
            super::deploy::deploy_idle_ai(b, rules, meta, self.side);
            self.refresh(b, rules, meta);
            // The unfolded type can itself accept ore or gather resources.
            fleet = ore_fleet(b, rules, meta, self.side);
        }

        if production::separate_lanes(rules) {
            self.plan_factories(b, rules, meta, share, fleet);
            return;
        }
        let units_first = self.strategy.production.prioritize_units();
        let economy_ok = self.economy_viable(b, rules, self.economy(rules, fleet));

        // Broke / can't fund economy: prefer recovery mobiles before expansion.
        if !economy_ok && !self.strategy.emergency.defers_expansion() {
            if b.skirmish_configured() {
                if self.try_queue_economy_harvester(rules, fleet) {
                    return;
                }
            } else if !has_harvester(b, rules, meta, self.side)
                && harvester_type(self.faction).is_some_and(|harv| self.try_start(rules, harv))
            {
                return;
            }
        }

        // Build-first (or mixed): rebuild missing core structures before army work.
        if !units_first && self.plan_building(b, rules, meta, share) {
            return;
        }

        // Harvester top-up: configured uses resource marks + economy lists; else legacy.
        if b.skirmish_configured() {
            if self.try_queue_economy_harvester(rules, fleet) {
                return;
            }
        } else if self.kit.allows_harvester()
            && !has_harvester(b, rules, meta, self.side)
            && harvester_type(self.faction).is_some_and(|harv| self.try_start(rules, harv))
        {
            // Unconfigured legacy path: one missing faction miner by Harvester=yes id.
            return;
        }

        // AITrigger team pick → squad needs (replaces preset wave seeding).
        self.recruit(b, rules, meta, share);

        // Engineer reclaim for captured / transferred buildings.
        if self.try_reclaim_lost(b, rules, meta) {
            return;
        }

        // Prefer the shared roster so production frames do not re-walk every unit.
        let combat = count_army_roster(&share.roster, b, rules, meta, self.side);

        // Release a filled assault team before queuing another mobile.
        if self.triggers.team_ready_to_attack(combat) && self.release_assault(b, rules, meta, share)
        {
            return;
        }

        // Defense recruit: form in place (no hunt) so MinimumAIDefensiveTeams can clear.
        if self.triggers.defense_team_formed() {
            self.triggers.record_outcome(true);
            self.produced_inf = 0;
            self.produced_veh = 0;
            self.squad.clear_choices();
            return;
        }

        // Squad / team production from active AITrigger recruit.
        if self.try_queue_squad(b, rules, meta, combat) {
            return;
        }

        // Active assault recruit but dry budget: release whatever is already fielded.
        let recruit_stalled = self.triggers.active_desired().is_some()
            && !self.triggers.active_is_defense()
            && self.triggers.active_produced() > 0
            && !self.squad_need_affordable(rules);
        if recruit_stalled && self.release_assault(b, rules, meta, share) {
            return;
        }

        // Units-first: try army before remaining build nodes.
        if !self.triggers.is_authored() && self.try_queue_army(b, rules, meta, combat) {
            return;
        }

        // Units-first still owes the build chain when mobiles cannot start.
        if units_first && self.plan_building(b, rules, meta, share) {
            return;
        }

        // No active recruit: partial funded batch still hunts (budget edge).
        if !self.triggers.is_authored() && self.triggers.active_desired().is_none() {
            let batch = self.produced_inf.saturating_add(self.produced_veh);
            let (inf, veh) = army_types(self.faction);
            let can_more = self.can_start_wave_unit(rules, inf, veh);
            if batch > 0 && !can_more && self.issue_attack(b, rules, meta, share) > 0 {
                self.produced_inf = 0;
                self.produced_veh = 0;
            }
        }
    }

    pub(super) fn refresh(&mut self, b: &Battle, rules: &Rules, meta: &HashMap<u32, UnitMeta>) {
        self.refresh_ownership::<false>(b, rules, meta);
    }

    fn refresh_for_plan(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
    ) -> OreFleet {
        self.dispatch_ids.clear();
        let fleet = self.refresh_ownership::<true>(b, rules, meta);
        for id in self.dispatch_ids.drain(..) {
            b.set_worker(id, true);
        }
        fleet
    }

    /// Resolve each living type once on a planning visit. Other ownership
    /// refreshes need only buildings and leave worker assignments alone.
    fn refresh_ownership<const PLANNING: bool>(
        &mut self,
        b: &Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
    ) -> OreFleet {
        let mut fleet = OreFleet::default();
        let mut owned = 0;
        let mut expanding = 0;
        self.build_plan.refresh();
        self.prices.reset_plants();
        self.power_out = 0;
        self.power_drain = 0;
        if let Some(plan) = &rules.ai_plan {
            self.area.sync(b, rules, plan, meta, self.side);
        }
        let mut yard_faction = None;
        for (ui, unit) in b.units_on_side(self.side) {
            if unit.hp <= 0 || (!PLANNING && unit.kind != KIND_BUILDING) {
                continue;
            }
            let Some(info) = meta.get(&unit.id) else {
                continue;
            };
            let Some(tid) = info.type_id.as_ref() else {
                continue;
            };
            let techno = rules.get(tid);
            if PLANNING && let Some(t) = techno {
                fleet.note(rules, t);
                if unit.kind != KIND_BUILDING && t.harvester {
                    self.dispatch_ids.push(unit.id);
                }
            }
            if unit.kind != KIND_BUILDING {
                continue;
            }
            if let Some(f) = faction_from_yard(tid) {
                yard_faction = Some(f);
            }
            if let Some(techno) = techno {
                if rules.ai_plan.is_some() {
                    self.build_plan.note_at(techno.index, unit.x, unit.y);
                }
                if b.buildup(unit.id).is_some() {
                    record_name(&mut self.expanding, &mut expanding, tid);
                } else {
                    self.prices.consider(rules, techno);
                }
                if techno.power >= 0 {
                    let max_hp = info.max_hp.filter(|&h| h > 0).unwrap_or(unit.hp);
                    let output = super::facilities::facility_scaled_power(
                        techno.power,
                        0,
                        b.grid_health(ui),
                        max_hp,
                    );
                    self.power_out = self.power_out.saturating_add(output);
                } else {
                    self.power_drain = self
                        .power_drain
                        .saturating_add(techno.power.saturating_neg());
                }
            }
            record_name(&mut self.owned, &mut owned, tid);
        }
        if b.grid_drained(self.side) {
            self.power_out = 0;
        }
        self.owned.truncate(owned);
        self.owned.dedup_by(|a, b| eq_id(a, b));
        // A plan can evaluate many products and team members against this
        // exact sample. Preserve per-type counts even with multiple producers.
        self.capacity = production::Capacity::default();
        for id in &self.owned {
            if let Some(t) = rules.get(id) {
                self.capacity.observe(t, self.build_plan.count(t.index));
            }
        }
        self.expanding.truncate(expanding);
        self.expanding.dedup_by(|a, b| eq_id(a, b));
        self.faction = self.house_faction(rules, yard_faction);
        fleet
    }

    fn owns(&self, type_id: &str) -> bool {
        self.owned.iter().any(|id| eq_id(id, type_id))
    }

    fn can_start_wave_unit(&self, rules: &Rules, inf: &str, veh: &str) -> bool {
        (self.produced_inf < WAVE_INF && self.can_afford(rules, inf))
            || (self.produced_veh < WAVE_VEH && self.can_afford(rules, veh))
    }

    /// Check the production requirements before spending or selling anything.
    fn production_slot(&self, rules: &Rules, techno: &Techno) -> Option<(usize, u32)> {
        let legal = if techno.kind == KIND_BUILDING && rules.ai_plan.is_some() {
            self.plans(techno)
        } else {
            legal_produce_with(&self.kit, techno)
        };
        if !legal || !rules.available_to_country(techno, self.country.as_deref()) {
            return None;
        }
        let slot = product_primary_slot(rules, techno)?;
        let factories = self.factory_count(slot);
        (factories != 0
            && self.prerequisites_met(rules, techno)
            && rules.meets_stolen_tech(techno, self.stolen_mask))
        .then_some((slot, factories))
    }

    fn can_afford(&self, rules: &Rules, type_id: &str) -> bool {
        let Some(techno) = rules.get(type_id) else {
            return false;
        };
        self.production_slot(rules, techno).is_some()
            && (rules.build_rate.is_some() || self.credits >= self.prices.price(rules, techno))
    }

    fn try_start(&mut self, rules: &Rules, type_id: &str) -> bool {
        let Some(techno) = rules.get(type_id) else {
            return false;
        };
        let Some((slot, factories)) = self.production_slot(rules, techno) else {
            return false;
        };
        if self.product_slot(rules, slot).is_some() {
            return false;
        }
        let kind = techno.kind.min(2);
        let progressive = rules.build_rate.is_some();
        // Progressive: may queue without the full purse (charge per tick).
        let price = self.prices.price(rules, techno);
        if !progressive && self.credits < price {
            return false;
        }
        let (w, h) = techno_foundation(techno);
        let ticks = rules
            .build_rate
            .as_ref()
            .map(|br| {
                br.charge_ticks(
                    techno.id.as_str(),
                    techno.cost,
                    factories.max(1),
                    self.grid_output(),
                    self.power_drain,
                )
            })
            .unwrap_or_else(|| ticks_for(techno.cost));
        let paid = if progressive {
            0
        } else {
            self.credits -= price;
            price
        };
        *self.product_slot(rules, slot) = Some(Job {
            slot: None,
            factory_slot: slot,
            type_id: techno.id.clone(),
            producer: None,
            kind,
            cost: price,
            paid,
            remaining: ticks,
            ready: false,
            retry: 0,
            w,
            h,
        });
        if !production::separate_lanes(rules) {
            self.low_power_skip = false;
        }
        true
    }

    fn refund_job(&mut self) {
        if let Some(job) = self.job.take() {
            self.credits = self.credits.saturating_add(job.paid.min(job.cost));
        }
        self.low_power_skip = false;
    }

    fn deliver_mobile(&mut self, live: &mut LiveBattle<'_>, mut finished: Job) {
        let rules = live.rules;
        let product = rules.get(&finished.type_id);
        let released = product.ok_or("invalid_type").and_then(|product| {
            super::factory::release_computer_product(
                live,
                product,
                self.side,
                self.base,
                &mut self.doorway_births,
                &mut self.ship_launch,
            )
        });
        match released {
            Ok(id) => {
                live.battle.score_production(self.side, finished.kind);
                let harvester = product.is_some_and(|t| t.harvester);
                if product.is_some_and(|t| starts_in_vain(rules, t)) {
                    self.note_ore_shortage(live.battle, rules, live.meta);
                }
                match finished.kind {
                    KIND_INFANTRY => self.produced_inf = self.produced_inf.saturating_add(1),
                    KIND_VEHICLE if !harvester => {
                        self.produced_veh = self.produced_veh.saturating_add(1);
                    }
                    _ => {}
                }
                if let Some(product) = product {
                    super::factory::promote_if_veteran(
                        live.battle,
                        rules,
                        product,
                        id,
                        self.veteran_mask,
                    );
                }
                self.triggers
                    .accept_delivery(&finished.type_id, harvester, id);
                self.note_production_exit(live.battle, false);
            }
            Err("cannot_place" | super::factory::EXIT_BUSY) => {
                // A passing obstacle. The product waits before the next attempt.
                let delay = rules
                    .ai_plan
                    .as_ref()
                    .map_or(0, |plan| plan.placement_delay);
                finished.retry = delay.saturating_sub(1);
                let slot = self.product_slot(rules, finished.factory_slot);
                *slot = Some(finished);
            }
            Err(_) => {
                // The producer is walled in, or it is no longer available.
                self.credits = self
                    .credits
                    .saturating_add(finished.paid.min(finished.cost));
            }
        }
        self.low_power_skip = false;
    }

    fn try_place(&mut self, live: &mut LiveBattle<'_>) {
        let rules = live.rules;
        let Some(job) = self.job.as_ref() else {
            return;
        };
        if job.kind != KIND_BUILDING || !job.ready {
            return;
        }
        let w = job.w;
        let h = job.h;
        let Some(techno) = rules.get(&job.type_id) else {
            self.refund_job();
            return;
        };
        let (x, y) = if techno.water_bound {
            let Some(site) = self.claim_dock(live.battle, rules, live.meta, techno) else {
                return;
            };
            site
        } else if let Some(plan) = &rules.ai_plan {
            let Some(site) = self.claim_site(live.battle, rules, plan, techno) else {
                return;
            };
            site
        } else {
            let Some(site) = sites::find_site(
                live.battle,
                live.meta,
                w,
                h,
                self.side,
                self.ai_clock,
                &mut self.site_miss,
            ) else {
                return;
            };
            site
        };
        if let Some(wall) = rules.wall_material(techno) {
            if live.battle.build_wall(wall, self.side, x, y) {
                live.battle.score_production(self.side, techno.kind);
                self.fill_slot(true);
                self.job = None;
                self.low_power_skip = false;
                self.note_production_exit(live.battle, true);
                self.refresh(live.battle, rules, live.meta);
            } else if rules.ai_plan.is_some() {
                self.give_up_site(true);
            }
            return;
        }
        if !advance_next_id(live.battle, live.meta, live.next_id) {
            return;
        }
        let id = *live.next_id;
        let hp = techno.strength.max(1);
        let unit = Unit {
            id,
            side: self.side,
            x,
            y,
            hp,
            kind: KIND_BUILDING,
        };
        if !live.battle.reinforce_as(unit, u8::from(techno.water_bound)) {
            return;
        }
        let placed = super::unit_by_sorted_id(live.battle.units(), id);
        if placed.map(|u| u.x != x || u.y != y).unwrap_or(true) {
            // Enemy structures cannot use remove_structure; leave orphan only if spiral drifts
            // (should not happen after can_place). Drop the job refund path via meta-less unit
            // is avoided by requiring exact anchor — keep job ready for another site.
            return;
        }
        if !live.battle.place_structure_with_access(
            id,
            w,
            h,
            super::construction::foundation_access(rules, techno),
        ) {
            return;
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
        super::factory::promote_if_veteran(live.battle, rules, techno, id, self.veteran_mask);
        super::construction::Placement::Computer.begin(live.battle, id, rules, techno);
        live.battle.score_production(self.side, techno.kind);
        *live.next_id = live.next_id.saturating_add(1);
        self.remember_plan_id(id);
        self.fill_slot(false);
        self.job = None;
        self.low_power_skip = false;
        self.note_free_unit(live, id);
        self.note_production_exit(live.battle, true);

        // Keep power / ownership current for the same frame's follow-up plan gates.
        self.refresh(live.battle, rules, live.meta);
    }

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
        if live.battle.buildup(building_id).is_none() {
            let mut credit = FreeCredit::Ai {
                side: self.side,
                country: self.country.as_deref(),
                balance: &mut self.credits,
            };
            deliver_free_unit(live, building_id, &mut credit);
        } else {
            self.pending_free.push(building_id);
        }
    }

    fn deliver_pending_free(&mut self, live: &mut LiveBattle<'_>) {
        let mut credit = FreeCredit::Ai {
            side: self.side,
            country: self.country.as_deref(),
            balance: &mut self.credits,
        };
        sweep_pending_free(&mut self.pending_free, live, &mut credit);
    }

    /// A harvester of this side found no ore to drive to. Without a refinery it
    /// does not even search.
    pub(super) fn note_ore_shortage(
        &mut self,
        b: &Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
    ) {
        self.ore_short = self.ore_short || ore_fleet(b, rules, meta, self.side).refineries > 0;
    }

    /// Configured skirmish: queue the ore gatherer that the house lacks. The
    /// order stands until a War Factory takes it. A new refinery without its
    /// free harvester therefore gives the house one more, at every difficulty.
    /// Skips when a job is already open (caller gates).
    fn try_queue_economy_harvester(&mut self, rules: &Rules, fleet: OreFleet) -> bool {
        if self.gatherer_order.is_none() {
            let policy = GathererPolicy {
                miner: rules.standard_miner_for(self.faction),
                refinery: self.refinery(rules),
                row: difficulty_row(self.level),
                replaces: self.kit.allows_harvester(),
                ore_short: self.ore_short,
                tech_level: self.kit.max_tech,
            };
            self.gatherer_order = policy.wanted(rules, fleet).map(|product| product.index);
        }
        let product = self.gatherer_order.and_then(|id| rules.get_by_index(id));
        let started = product.is_some_and(|product| self.try_start(rules, &product.id));
        if started {
            self.gatherer_order = None;
        }
        started
    }

    /// Prefer the seat base cache; fall back to a single-side index rebuild.
    fn own_base_cell(&self, b: &Battle) -> Option<(i32, i32)> {
        self.threat
            .base_cell()
            .or_else(|| threat::base_center(b, self.side))
    }

    /// Centre of the build plan: the yard this house put up last. It stays
    /// where it is when the yard is lost.
    fn base_focus(&self, b: &Battle) -> Option<(i32, i32)> {
        self.area.center().or_else(|| self.own_base_cell(b))
    }

    #[cfg(test)]
    fn advance_threat(&mut self, b: &mut Battle) {
        let mut share = StrategyShare::default();
        Self::prepare_strategy_share(&mut share, b);
        if self.advance_threat_with(b, &share) {
            self.finish_strategy(b);
        }
    }

    fn advance_threat_with(&mut self, b: &Battle, share: &StrategyShare) -> bool {
        let tick = b.tick_count();
        self.threat.sync_base_from(&share.bases, self.side);
        if self.threat.strategy_pending(tick) {
            self.threat.age_anger(tick);
            return false;
        }
        if !self.threat.has_base() {
            self.threat.rebuild_base(b, self.side);
        }
        self.threat.begin_strategy(
            b,
            self.side,
            self.level,
            tick,
            self.threat.has_base(),
            Some(&share.bases),
        )
    }

    /// Draw once after targeting and emergency orders have consumed their choices.
    fn finish_strategy(&mut self, b: &mut Battle) {
        self.threat
            .schedule(b.tick_count(), b.next_ai_choice(1..=7));
    }

    /// Note incoming damage for anger (combat hook). Safe when peer is unknown.
    pub(super) fn note_damage(&mut self, attacker_side: u8, damage: i32, strength: i32, cost: u32) {
        if attacker_side == self.side {
            return;
        }
        self.threat
            .record_damage(attacker_side, damage, strength, cost);
    }

    /// Keep each seat's incoming hits in simulation order, independently of
    /// the factory planner. Damage may arrive while every production lane is busy.
    fn apply_combat_wounds_from(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        share: &StrategyShare,
    ) {
        let tick = b.tick_count();
        let hits = &share.hits;
        let mut roles_ready = false;
        for hit in hits.for_side(self.side) {
            if hit.firer_side == self.side || hit.damage <= 0 {
                continue;
            }
            if !b.hostile(self.side, hit.firer_side) {
                continue;
            }
            let (strength, cost) = meta
                .get(&hit.victim_id)
                .and_then(|m| m.type_id.as_deref())
                .and_then(|tid| rules.get(tid))
                .map(|t| (t.strength, t.cost))
                .unwrap_or_else(|| {
                    let hp = meta
                        .get(&hit.victim_id)
                        .and_then(|m| m.max_hp)
                        .unwrap_or(hit.damage.max(1));
                    (hp, 100)
                });
            self.note_damage(hit.firer_side, hit.damage, strength, cost);
            if hit.victim_kind == KIND_BUILDING {
                self.strategy.note_building_attack(tick, hit.firer_side);
                if !b.ai_team_target(self.side, hit.firer_id)
                    || !live_unit(b, hit.firer_id)
                        .is_some_and(|a| a.side == hit.firer_side && a.kind != KIND_BUILDING)
                    || !live_unit(b, hit.victim_id)
                        .is_some_and(|v| v.side == self.side && v.kind == KIND_BUILDING)
                    || super::techno_for(meta, rules, hit.victim_id).is_none_or(|v| v.insignificant)
                {
                    continue;
                }
                if !roles_ready {
                    self.answered.expire(tick);
                    self.triggers.response_roles(&mut self.response_roles);
                    roles_ready = true;
                }
                if !self.answered.contains(hit.firer_id, tick) {
                    self.respond_to_hit(b, rules, meta, share, hit.victim_id, hit.firer_id);
                }
            }
        }
    }

    fn apply_opening_grant(&mut self) {
        if self.strategy.opening_applied {
            return;
        }
        self.strategy.opening_applied = true;
        let bonus = opening_grant(self.kit.opening_coefficient(self.level), self.credits);
        self.credits = self.credits.saturating_add(bonus);
    }

    fn note_production_exit(&mut self, b: &mut Battle, building_exit: bool) {
        let has_power = self.grid_online();
        let has_pair = self.capacity.infantry && self.capacity.vehicle && has_power;
        let roll_bit = self.strategy.production.prioritize_units()
            && self.credits < self.kit.credit_cutoff
            && has_pair
            && b.next_ai_choice(0..=1) != 0;
        self.strategy.on_production_exit(
            building_exit,
            self.credits,
            self.kit.credit_cutoff,
            has_pair,
            roll_bit,
        );
        self.squad.clear_choices();
    }

    fn economy<'a>(&self, rules: &'a Rules, fleet: OreFleet) -> Economy<'a> {
        let (refinery, miner, war) = self.economy_products(rules);
        Economy {
            fleet,
            refinery,
            miner,
            war,
            has_war_factory: self.capacity.vehicle,
        }
    }

    fn economy_viable(&self, b: &Battle, rules: &Rules, economy: Economy<'_>) -> bool {
        let Economy {
            fleet,
            refinery,
            miner,
            war,
            has_war_factory,
        } = economy;
        let has_base = self.capacity.yard || self.own_base_cell(b).is_some();
        can_make_money(EconomyResources {
            credits: self.credits,
            has_base,
            has_destination: fleet.refineries > 0,
            has_gatherer: fleet.gatherers > 0,
            has_war_factory,
            refinery_cost: refinery.map(|t| self.prices.price(rules, t)),
            war_factory_cost: war.map(|t| self.prices.price(rules, t)),
            miner_cost: miner.map(|t| self.prices.price(rules, t)),
        })
    }

    /// Army chooser: fill-earliest / largest-need draw over faction infantry+vehicle.
    fn try_queue_army(
        &mut self,
        b: &Battle,
        rules: &Rules,
        _meta: &HashMap<u32, UnitMeta>,
        _army: u32,
    ) -> bool {
        // Active AITrigger recruit owns mobile production via try_queue_squad.
        if self.triggers.active_desired().is_some() {
            return false;
        }
        let (inf, veh) = army_types(self.faction);
        // Soft under-strength top-up using default assault TaskForce sizes.
        let need_inf = WAVE_INF.saturating_sub(self.produced_inf) as i32;
        let need_veh = WAVE_VEH.saturating_sub(self.produced_veh) as i32;
        if need_inf <= 0 && need_veh <= 0 {
            return false;
        }
        let mut needs = [UnitNeed {
            index: 0,
            count: 0,
            created_tick: 0,
        }; 2];
        let mut n = 0usize;
        if need_inf > 0 && self.can_afford(rules, inf) {
            needs[n] = UnitNeed {
                index: 0,
                count: need_inf,
                created_tick: self.produced_inf,
            };
            n += 1;
        }
        if need_veh > 0 && self.can_afford(rules, veh) {
            needs[n] = UnitNeed {
                index: 1,
                count: need_veh,
                created_tick: self.produced_veh,
            };
            n += 1;
        }
        if n == 0 {
            return (need_inf > 0 && self.try_start(rules, inf))
                || (need_veh > 0 && self.try_start(rules, veh));
        }
        let fill = self.kit.fill_earliest_percent(self.level);
        let tick = b.tick_count();
        let side = self.side;
        let mut draw = |lo: i32, hi: i32| {
            if hi <= lo {
                return lo;
            }
            let span = (hi - lo) as u32;
            let mut x = u32::from(side)
                .wrapping_mul(33)
                .wrapping_add(tick)
                .wrapping_add(self.produced_inf.wrapping_mul(7));
            x ^= x >> 16;
            x = x.wrapping_mul(33);
            lo + (x % (span + 1)) as i32
        };
        let Some(pick) = choose_unit(&needs[..n], fill, &mut draw) else {
            return false;
        };
        let tid = if pick == 0 { inf } else { veh };
        self.try_start(rules, tid)
    }

    /// Weakest-quadrant base defense type when core chain is complete.
    fn select_defense(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        share: &StrategyShare,
    ) -> Option<DefenseChoice> {
        let plan = rules.ai_plan.as_ref()?;
        if !self.capacity.building {
            return None;
        }
        let center = self.base_focus(b)?;
        let enemy = if plan.uniform_defense {
            None
        } else {
            self.threat.enemy()
        };
        let mut force = [0i32; 3];
        if let Some(peer) = enemy {
            let peer_units = share.roster.for_side(peer);
            if peer_units.is_empty() {
                for (_, u) in b.units_on_side(peer) {
                    if u.hp <= 0 || u.kind == KIND_BUILDING {
                        continue;
                    }
                    let techno = meta
                        .get(&u.id)
                        .and_then(|m| m.type_id.as_deref())
                        .and_then(|tid| rules.get(tid));
                    let cost = techno.map(|t| t.cost).unwrap_or(100);
                    let aircraft = techno.is_some_and(|t| techno_is_airborne(t, rules));
                    accumulate_force(&mut force, force_category(u.kind, aircraft), cost);
                }
            } else {
                for e in peer_units {
                    if e.kind == KIND_BUILDING {
                        continue;
                    }
                    let techno = meta
                        .get(&e.id)
                        .and_then(|m| m.type_id.as_deref())
                        .and_then(|tid| rules.get(tid));
                    let cost = techno.map(|t| t.cost).unwrap_or(100);
                    let aircraft = techno.is_some_and(|t| techno_is_airborne(t, rules));
                    accumulate_force(&mut force, force_category(e.kind, aircraft), cost);
                }
            }
        }
        self.defenses.clear();
        let own = share.roster.for_side(self.side);
        let mut push_building = |id: u32, x: i32, y: i32| {
            let Some(techno) = meta
                .get(&id)
                .and_then(|m| m.type_id.as_deref())
                .and_then(|tid| rules.get(tid))
            else {
                return;
            };
            if (x, y) == center {
                return;
            }
            if let Some(row) = DefenseBuilding::new((x, y), plan.defense(techno.index)) {
                self.defenses.push(row);
            }
        };
        if own.is_empty() {
            for (_, u) in b.units_on_side(self.side) {
                if u.hp <= 0 || u.kind != KIND_BUILDING {
                    continue;
                }
                push_building(u.id, u.x, u.y);
            }
        } else {
            for e in own {
                if e.kind != KIND_BUILDING {
                    continue;
                }
                push_building(e.id, e.x, e.y);
            }
        }
        self.defense_choices.clear();
        let faction = self.faction;
        let mut consider = |techno: &Techno| {
            let values = plan.defense(techno.index);
            if values.iter().all(|&v| v <= 0)
                || !self.admits_building(rules, plan, techno)
                || !self.plans(techno)
                || !self.prerequisites_met(rules, techno)
                || !rules.meets_stolen_tech(techno, self.stolen_mask)
                || !self.within_build_limit(rules, techno)
                || (rules.build_rate.is_none() && self.credits < self.prices.price(rules, techno))
            {
                return;
            }
            self.defense_choices.push(DefenseType {
                index: techno.index,
                values,
            });
        };
        for &id in &plan.defenses[usize::from(faction)] {
            if let Some(t) = rules.get_by_index(id) {
                consider(t);
            }
        }
        if self.defense_choices.is_empty() {
            return None;
        }
        let mut draw = |lo: i32, hi: i32| {
            if hi <= lo {
                return lo;
            }
            lo.wrapping_add(b.next_ai_choice(0..=hi.abs_diff(lo)) as i32)
        };
        let enemy_force = if enemy.is_some() { Some(force) } else { None };
        choose_defense(
            center,
            &self.defenses,
            &self.defense_choices,
            enemy_force,
            plan.prediction_fudge[difficulty_row(self.level)],
            &mut draw,
        )
    }

    fn release_assault(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        share: &StrategyShare,
    ) -> bool {
        let moving = self.issue_attack(b, rules, meta, share);
        // Keep manual weapons out of the formation and its target scoring.
        // Only the recruits of this team may receive a direct order.
        self.dispatch_ids.clear();
        for id in self.triggers.recruits() {
            let Some(unit) = meta
                .get(&id)
                .and_then(|m| m.type_id.as_deref())
                .and_then(|t| rules.get(t))
            else {
                continue;
            };
            if !unit.harvester
                && b.direct_assault_member(
                    self.side,
                    id,
                    unit.sight,
                    self.candidates.iter().map(|c| c.0),
                )
            {
                self.dispatch_ids.push(id);
            }
        }
        if moving == 0 && self.dispatch_ids.is_empty() {
            return false;
        }
        self.dispatch_ids.sort_unstable();
        // Only actual recipients keep the team's active slot occupied.
        self.triggers.retain_dispatched(|id| {
            self.dispatch_ids.binary_search(&id).is_ok()
                || (self.shooters.binary_search_by_key(&id, |s| s.0).is_ok() && !b.order_idle(id))
        });
        self.triggers.record_outcome(true);
        self.produced_inf = 0;
        self.produced_veh = 0;
        self.squad.clear_choices();
        true
    }

    fn issue_attack(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        _share: &StrategyShare,
    ) -> usize {
        self.shooters.clear();
        self.candidates.clear();
        let Some(enemy) = self.threat.enemy() else {
            return 0;
        };
        if enemy == self.side || b.allied(self.side, enemy) {
            return 0;
        }
        let Some((ox, oy)) = self.own_base_cell(b) else {
            return 0;
        };
        // Read the current roster, including transfers since the last strategy
        // sample. Each id occurs once. Score ties retain distance and id order.
        for (index, u) in b.units_on_side(self.side).chain(b.units_on_side(enemy)) {
            if u.hp <= 0 {
                continue;
            }
            let definition = || {
                meta.get(&u.id)
                    .and_then(|m| m.type_id.as_deref())
                    .and_then(|tid| rules.get(tid))
            };
            if u.side == self.side {
                if self.triggers.eligible_for_assault(u.id)
                    && b.can_ai_attack_move(self.side, u.id)
                    && !definition().is_some_and(|t| t.harvester)
                {
                    self.shooters.push((u.id, u.x, u.y));
                }
            } else if (!b.is_cloaked(u.id) || b.cloak_detected_by(self.side, index))
                && (!b.is_disguised(u.id) || b.disguise_detected_by(self.side, u.id))
            {
                let threat = definition().map(techno_posed_threat).unwrap_or(1);
                self.candidates.push((u.id, u.x, u.y, threat));
            }
        }
        if self.candidates.is_empty() {
            return 0;
        }
        self.candidates
            .sort_unstable_by_key(|&(id, x, y, _)| (x.abs_diff(ox).max(y.abs_diff(oy)), id));
        if self.shooters.is_empty() {
            return 0;
        }
        assign_fire_targets(
            &self.shooters,
            &self.candidates,
            &mut self.fire_out,
            &mut self.assigned_round,
        );
        if self.fire_out.is_empty() {
            let (_, x, y, _) = self.candidates[0];
            self.dispatch_ids.clear();
            self.dispatch_ids.extend(self.shooters.iter().map(|s| s.0));
            return b.ai_attack_move_for(self.side, &self.dispatch_ids, x, y);
        }
        self.fire_out
            .sort_unstable_by_key(|&(sid, _, x, y)| (x, y, sid));
        let mut accepted = 0;
        for group in self.fire_out.chunk_by(|a, b| a.2 == b.2 && a.3 == b.3) {
            self.dispatch_ids.clear();
            self.dispatch_ids.extend(group.iter().map(|s| s.0));
            accepted += b.ai_attack_move_for(self.side, &self.dispatch_ids, group[0].2, group[0].3);
        }
        accepted
    }

    fn respond_to_hit(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        share: &StrategyShare,
        victim: u32,
        attacker: u32,
    ) {
        let Some(source) = super::techno_for(meta, rules, attacker) else {
            return;
        };
        let budget = response_budget(techno_posed_threat(source), self.kit.defense_response);
        if budget <= 0 {
            return;
        }
        let mut selection = DefenseSelection::new(budget);
        let role = |id: u32| {
            self.response_roles
                .binary_search_by_key(&id, |r| r.0)
                .ok()
                .map(|n| self.response_roles[n].1)
        };
        let own = share.roster.for_side(self.side);
        for kind in [KIND_INFANTRY, KIND_VEHICLE] {
            for member in own.iter().filter(|u| u.kind == kind) {
                let id = member.id;
                if role(id) == Some(false) {
                    continue;
                }
                let Some(t) = super::techno_for(meta, rules, id) else {
                    continue;
                };
                if t.harvester {
                    continue;
                }
                let threat = techno_posed_threat(t);
                let score = if b.ai_team_attacking(self.side, id, attacker) {
                    -threat
                } else {
                    let Some(distance) = b.response_distance(self.side, id, attacker) else {
                        continue;
                    };
                    let range = b.current_weapon_range_256(id).unwrap_or(0).max(0);
                    defense_score(distance, range, combat_speed_lepton(t.speed), threat)
                };
                selection.consider(id, score, kind == KIND_INFANTRY, false);
                if selection.budget() <= 0 {
                    return;
                }
            }
        }
        let sufficient = commit(selection.ranked(), selection.budget(), |id| {
            let t = super::techno_for(meta, rules, id)?;
            self.triggers
                .respond(b, self.side, id, attacker, victim, role(id) == Some(true))
                .then(|| techno_posed_threat(t))
        });
        if sufficient {
            let until = b.tick_count().saturating_add(self.kit.defense_delay);
            self.answered.insert(attacker, until);
        }
    }

    fn remember_plan_id(&mut self, id: u32) {
        self.plan_ids.push(id);
    }

    /// Collect sellable Ready buildings for this seat.
    /// `fire_sale`: Sell_Back(1) bypasses Unsellable; recovery keeps the gate.
    fn sell_candidates(
        &self,
        b: &Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        fire_sale: bool,
    ) -> Vec<SellCandidate> {
        let candidate = |u: &Unit, plan_order| {
            if u.side != self.side
                || u.hp <= 0
                || u.kind != KIND_BUILDING
                || b.buildup(u.id).is_some()
                || b.is_temporary_garrison(u.id)
                || b.is_controlled(u.id)
                || b.charged(u.id)
            {
                return None;
            }
            let techno = rules.get(meta.get(&u.id)?.type_id.as_deref()?)?;
            if (!techno.undeploys_into.is_empty() && !techno.construction_yard)
                || (!fire_sale && techno.unsellable)
            {
                return None;
            }
            let purchase = self.prices.refund(rules, techno, false);
            let refund = ai_sell_refund(purchase, techno.wall, !fire_sale && techno.unsellable);
            Some(SellCandidate {
                id: u.id,
                refund,
                plan_order,
            })
        };
        if fire_sale {
            b.units_on_side(self.side)
                .filter_map(|(_, u)| candidate(u, 0))
                .collect()
        } else {
            // A starting yard or captured structure without a plan node must
            // never enter a recovery sale, even if it was built most recently.
            self.plan_ids
                .iter()
                .enumerate()
                .filter_map(|(i, &id)| candidate(&live_unit(b, id)?, i))
                .collect()
        }
    }

    /// Credit only accepted quotes whose structures actually left the roster.
    pub(super) fn commit_sales(
        &mut self,
        b: &mut Battle,
        ids: &[u32],
        quotes: &mut [(u32, u32)],
    ) -> Vec<u32> {
        let sold = b.sell_owned_structures(self.side, ids);
        if sold.is_empty() {
            return sold;
        }
        quotes.sort_unstable_by_key(|q| q.0);
        for &id in &sold {
            let i = quotes
                .binary_search_by_key(&id, |q| q.0)
                .expect("accepted sale quote");
            self.credits = self.credits.saturating_add(quotes[i].1);
            self.threat.clear_lost_building(id);
        }
        self.plan_ids.retain(|id| sold.binary_search(id).is_err());
        self.squad.clear_choices();
        sold
    }

    fn liquidate_buildings(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
    ) {
        let mut candidates = self.sell_candidates(b, rules, meta, true);
        pick_liquidation_sales(&mut candidates);
        for candidate in candidates {
            let id = candidate.id;
            let kind = SaleOrder::Liquidation {
                refund: candidate.refund,
            };
            if let Some(t) = super::techno_for(meta, rules, id)
                && let Some(order) = Sale::begin(b, id, t, kind)
            {
                self.liquidation_sales.push(order);
            }
        }
        // Production stops now, but each structure pays only after its reverse sequence.
        self.refund_all_jobs();
        self.squad.clear_choices();
        self.triggers.clear_active();
    }

    /// True when the plan ran out of sale nodes and combatants should attack.
    fn recover_economy_sales(
        &mut self,
        economy: Economy<'_>,
        b: &mut Battle,
        rules: &Rules,
        meta: &mut HashMap<u32, UnitMeta>,
    ) -> bool {
        if self.plan_ids.is_empty() {
            return false;
        }
        // A refinery under construction can already owe this house a miner.
        if self.pending_free.iter().any(|&id| {
            live_unit(b, id).is_some_and(|u| u.side == self.side)
                && meta
                    .get(&id)
                    .and_then(|m| m.type_id.as_deref())
                    .and_then(|name| free_unit_for(rules, name))
                    .is_some_and(|t| t.harvester)
        }) {
            return false;
        }
        let Some(target) = recovery_rebuild_target(
            economy.refinery,
            economy.miner,
            economy.war,
            economy.has_war_factory,
            economy.fleet.refineries > 0,
        ) else {
            return false;
        };
        let Some((slot, mut producers)) = self.production_slot(rules, target) else {
            return false;
        };
        let need = self.prices.price(rules, target);
        let active = self
            .product_slot(rules, slot)
            .as_ref()
            .filter(|j| eq_id(&j.type_id, &target.id))
            .map(|j| j.cost.saturating_sub(j.paid));
        // An affordable balance on an existing order needs no intervention.
        // Other orders are refundable only after the sale decision.
        if self.credits >= active.unwrap_or(need)
            || (active.is_none()
                && target.kind == KIND_BUILDING
                && !self.within_build_limit(rules, target))
        {
            return false;
        }

        let mut candidates = self.sell_candidates(b, rules, meta, false);
        let mut ids = vec![0; candidates.len()];
        let mut sold = HashMap::<u16, u32>::new();
        let mut legacy = rules.ai_plan.is_none().then(|| self.owned.clone());
        let mut protected_at_cost = false;
        let (take, projected) = pick_recovery_sales(
            &mut candidates,
            self.credits,
            need,
            &mut ids,
            |id, at_cost| {
                let Some(t) = meta
                    .get(&id)
                    .and_then(|m| m.type_id.as_deref())
                    .and_then(|id| rules.get(id))
                else {
                    return false;
                };
                let producer = producer_slot(t) == Some(slot);
                // Do not fund an order by selling its last producer or one
                // of its mandatory inputs. Duplicate suppliers are expendable.
                if producer && producers == 1 {
                    protected_at_cost = at_cost;
                    return false;
                }
                let keep = if let Some(plan) = &rules.ai_plan {
                    plan.prerequisites(target.index, false, |i| {
                        let removed = sold.get(&i).copied().unwrap_or(0);
                        self.build_plan.count(i) > removed + u32::from(i == t.index)
                    })
                } else if let Some(owned) = &mut legacy {
                    let Some(idx) = owned.iter().position(|name| eq_id(name, &t.id)) else {
                        return false;
                    };
                    let name = owned.swap_remove(idx);
                    if meets_prerequisites(owned, target) {
                        true
                    } else {
                        owned.push(name);
                        false
                    }
                } else {
                    false
                };
                if keep {
                    producers -= u32::from(producer);
                    *sold.entry(t.index).or_default() += 1;
                } else {
                    protected_at_cost = at_cost;
                }
                keep
            },
        );
        if take == 0 {
            return false;
        }
        let exhausted = ids[take - 1] == self.plan_ids[0];
        let mut refunds: Vec<_> = candidates.iter().map(|c| (c.id, c.refund)).collect();
        let sold = self.commit_sales(b, &ids[..take], &mut refunds);
        for id in &sold {
            meta.remove(id);
        }
        if sold.len() != take {
            return false;
        }
        self.refresh(b, rules, meta);
        if projected < need || (projected == need && !protected_at_cost) {
            return true;
        }
        self.refund_all_jobs();
        self.strategy.production = if target.kind == KIND_BUILDING {
            strategy::ProductionMode::Mixed
        } else {
            strategy::ProductionMode::UnitsFirst
        };
        !self.try_start(rules, &target.id) || exhausted
    }

    /// A new recruit or a factory exit invalidates both the cached selection
    /// and the old row quantities. Refill directly from the current request.
    fn refresh_recruit_needs(&mut self) {
        self.squad.clear_choices();
        let squad = &mut self.squad;
        self.triggers.emit_needs(&mut |need| squad.offer_need(need));
    }

    /// Squad / AITrigger team production via [`SquadProduction`].
    fn try_queue_squad(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        _meta: &HashMap<u32, UnitMeta>,
        _combat: u32,
    ) -> bool {
        // Feed open slots from assembling teams and deployed teams with casualties.
        if self.squad.need_len() == 0 {
            self.refresh_recruit_needs();
        }
        if self.squad.need_len() == 0 {
            return false;
        }
        let fill = self.kit.fill_earliest_percent(self.level);
        let mut draw = |lo: i32, hi: i32| {
            if hi <= lo {
                lo
            } else {
                lo + b.next_ai_choice(0..=hi.abs_diff(lo)) as i32
            }
        };
        let mut started = false;
        for slot in [P_WAR, P_INFANTRY, P_AIR] {
            if self.product_slot(rules, slot).is_some() {
                continue;
            }
            let class = production::mobile_class(slot);
            if let Some(pick) = self
                .squad
                .choose_for_class(class, self.credits, fill, &mut draw)
            {
                if self
                    .squad
                    .type_for_choice(class, pick)
                    .is_some_and(|id| self.try_start(rules, &id))
                {
                    started = true;
                } else {
                    self.squad.clear_class(class);
                }
            }
        }
        started
    }

    /// True when any active squad need is affordable right now.
    fn squad_need_affordable(&self, rules: &Rules) -> bool {
        let mut affordable = false;
        self.triggers.emit_needs(&mut |need| {
            if need.cost > 0
                && self.credits >= need.cost
                && let Some(tid) = need.type_id()
                && self.can_afford(rules, tid)
            {
                affordable = true;
            }
        });
        affordable
    }

    /// Compare the last ready building ids with the current sorted roster.
    fn detect_building_losses(&mut self, b: &Battle, _meta: &HashMap<u32, UnitMeta>) {
        self.threat.refresh_lost_buildings(b, self.side);
        self.plan_ids.retain(|&id| {
            super::unit_by_sorted_id(b.units(), id)
                .is_some_and(|u| u.hp > 0 && u.side == self.side && u.kind == KIND_BUILDING)
        });
        for &id in &self.owned_building_ids {
            if let Some(u) = super::unit_by_sorted_id(b.units(), id)
                && u.hp > 0
                && u.side != self.side
            {
                self.threat.note_lost_building(id, u.side, u.x, u.y);
            }
        }
        self.owned_building_ids.clear();
        self.owned_building_ids.extend(
            b.units_on_side(self.side)
                .map(|(_, u)| u)
                .filter(|u| u.hp > 0 && u.kind == KIND_BUILDING && b.buildup(u.id).is_none())
                .map(|u| u.id),
        );
    }

    /// Move an idle engineer toward a lost capturable building (real order).
    fn try_reclaim_lost(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
    ) -> bool {
        let Some((lost_id, owner, x, y)) = self.threat.lost_building() else {
            return false;
        };
        // Confirm still living under a hostile / foreign owner.
        let Some(target) = super::unit_by_sorted_id(b.units(), lost_id).filter(|u| u.hp > 0) else {
            self.threat.clear_lost_building(lost_id);
            return false;
        };
        if target.side == self.side {
            self.threat.clear_lost_building(lost_id);
            return false;
        }
        let _ = owner;
        let engineer_name = rules.general.engineer_type.as_str();
        let mut eng_id = None;
        for (_, u) in b.units_on_side(self.side) {
            if u.hp <= 0 || u.kind != KIND_INFANTRY {
                continue;
            }
            if !b.free_for_task(u.id) {
                continue;
            }
            let tid = meta
                .get(&u.id)
                .and_then(|m| m.type_id.as_deref())
                .unwrap_or("");
            let is_eng = if engineer_name.is_empty() {
                eq_id(tid, "ENGINEER") || eq_id(tid, "SENGINEER") || eq_id(tid, "YENGINEER")
            } else {
                eq_id(tid, engineer_name)
            };
            if is_eng {
                eng_id = Some(u.id);
                break;
            }
        }
        let Some(id) = eng_id else {
            return false;
        };
        b.ai_move_for(self.side, &[id], x, y);
        true
    }
}

/// Mirror player catalog gates: no negative/over-cap tech, no zero-cost spam.
fn legal_produce_with(kit: &AiRuleKit, techno: &Techno) -> bool {
    techno.cost > 0 && kit.admits_tech(techno.tech_level)
}

fn techno_armed(techno: &Techno) -> bool {
    techno.primary.as_ref().is_some_and(|w| w.damage > 0)
        || techno.secondary.as_ref().is_some_and(|w| w.damage > 0)
}

fn techno_posed_threat(techno: &Techno) -> i32 {
    // Stripped test / partial catalogs often omit Primary; treat living combat
    // mobiles (non-building, non-harvester) as armed for response / fire scores.
    let armed = techno_armed(techno) || (!techno.harvester && techno.kind != KIND_BUILDING);
    posed_threat(
        techno.threat_posed,
        techno.cost,
        armed,
        techno.harvester,
        techno.search.barred || techno.search.insignificant,
    )
}

fn techno_is_airborne(techno: &Techno, rules: &Rules) -> bool {
    techno.mobility == 2 || rules.considered_aircraft(techno.index)
}

/// Difficulty row into Rules 难/中/易 arrays: hard=0, medium=1, easy=2.
pub(super) fn difficulty_row(level: u8) -> usize {
    match level {
        3 => 0,
        1 => 2,
        _ => 1,
    }
}

fn ore_fleet(b: &Battle, rules: &Rules, meta: &HashMap<u32, UnitMeta>, side: u8) -> OreFleet {
    let mut fleet = OreFleet::default();
    for (_, u) in b.units_on_side(side) {
        if u.hp > 0
            && let Some(t) = super::techno_for(meta, rules, u.id)
        {
            fleet.note(rules, t);
        }
    }
    fleet
}

fn has_harvester(b: &Battle, rules: &Rules, meta: &HashMap<u32, UnitMeta>, side: u8) -> bool {
    count_harvesters(b, rules, meta, side) > 0
}

fn count_harvesters(b: &Battle, rules: &Rules, meta: &HashMap<u32, UnitMeta>, side: u8) -> u32 {
    let mut n = 0u32;
    for (_, unit) in b.units_on_side(side) {
        if unit.hp <= 0 || unit.kind == KIND_BUILDING {
            continue;
        }
        let harvester = meta
            .get(&unit.id)
            .and_then(|m| m.type_id.as_deref())
            .and_then(|tid| rules.get(tid))
            .is_some_and(|t| t.harvester);
        if harvester {
            n = n.saturating_add(1);
        }
    }
    n
}

fn count_army(b: &Battle, rules: &Rules, meta: &HashMap<u32, UnitMeta>, side: u8) -> u32 {
    let mut n = 0u32;
    for (_, unit) in b.units_on_side(side) {
        if unit.hp <= 0 || unit.kind == KIND_BUILDING {
            continue;
        }
        let harvester = meta
            .get(&unit.id)
            .and_then(|m| m.type_id.as_deref())
            .and_then(|tid| rules.get(tid))
            .is_some_and(|t| t.harvester);
        if !harvester {
            n = n.saturating_add(1);
        }
    }
    n
}

/// Same as [`count_army`] over a shared side roster (falls back when empty).
fn count_army_roster(
    roster: &threat::SideRoster,
    b: &Battle,
    rules: &Rules,
    meta: &HashMap<u32, UnitMeta>,
    side: u8,
) -> u32 {
    let slice = roster.for_side(side);
    if slice.is_empty() {
        return count_army(b, rules, meta, side);
    }
    let mut n = 0u32;
    for e in slice {
        if e.kind == KIND_BUILDING {
            continue;
        }
        let harvester = meta
            .get(&e.id)
            .and_then(|m| m.type_id.as_deref())
            .and_then(|tid| rules.get(tid))
            .is_some_and(|t| t.harvester);
        if !harvester {
            n = n.saturating_add(1);
        }
    }
    n
}

fn harvester_type(faction: u8) -> Option<&'static str> {
    match faction {
        1 => Some("HARV"),
        2 => Some("SMIN"),
        _ => Some("CMIN"),
    }
}

fn build_chain(faction: u8) -> &'static [&'static str] {
    match faction {
        1 => &["NAPOWR", "NAREFN", "NAHAND", "NAWEAP"],
        2 => &["YAPOWR", "YAREFN", "YABRCK", "YAWEAP"],
        _ => &["GAPOWR", "GAREFN", "GAPILE", "GAWEAP"],
    }
}

fn army_types(faction: u8) -> (&'static str, &'static str) {
    match faction {
        1 => ("E2", "HTNK"),
        2 => ("INIT", "LTNK"),
        _ => ("E1", "MTNK"),
    }
}

fn faction_from_yard(type_id: &str) -> Option<u8> {
    match type_id.to_ascii_uppercase().as_str() {
        "GACNST" => Some(0),
        "NACNST" => Some(1),
        "YACNST" => Some(2),
        _ => None,
    }
}

#[cfg(test)]
fn spawn_named_near(
    b: &mut Battle,
    rules: &Rules,
    meta: &mut HashMap<u32, UnitMeta>,
    next_id: &mut u32,
    type_id: &str,
    (x, y): (i32, i32),
    side: u8,
) -> Option<u32> {
    let techno = rules.get(type_id)?;
    if !advance_next_id(b, meta, next_id) {
        return None;
    }
    let id = *next_id;
    let hp = techno.strength.max(1);
    let kind = techno.kind.min(2);
    let unit = Unit {
        id,
        side,
        x,
        y,
        hp,
        kind,
    };
    if !b.reinforce_as(unit, techno.mobility) {
        return None;
    }
    meta.insert(
        id,
        UnitMeta {
            type_id: Some(techno.id.clone()),
            max_hp: Some(hp),
            sight: Some(techno.sight),
        },
    );
    let _ = configure_techno(b, id, techno);
    *next_id = next_id.saturating_add(1);
    Some(id)
}

/// The sorted prefix holds each exact spelling once. Reuse the previous
/// refresh's strings in the tail. Case folding still follows lexical order.
fn record_name(names: &mut Vec<String>, used: &mut usize, id: &str) {
    let Err(position) = names[..*used].binary_search_by(|name| name.as_str().cmp(id)) else {
        return;
    };
    if let Some(spare) = names.get_mut(*used) {
        if spare != id {
            id.clone_into(spare);
        }
    } else {
        names.push(id.to_owned());
    }
    names[position..=*used].rotate_right(1);
    *used += 1;
}

fn eq_id(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

#[cfg(test)]
mod tests;

#[cfg(feature = "skirmish-probe")]
impl super::BattleSession {
    /// Inspect a running skirmish without lifting the fog or changing ownership.
    pub fn skirmish_roster(
        &self,
        side: u8,
    ) -> impl Iterator<Item = (&Unit, &Techno, impl Iterator<Item = &Unit>)> {
        self.battle.iter().flat_map(move |b| {
            b.units_on_side(side).filter_map(move |(_, u)| {
                let t = super::techno_for(&self.unit_meta, self.rules.as_ref()?, u.id)?;
                u.has_combat_position()
                    .then(|| (u, t, b.passengers_of(u.id)))
            })
        })
    }
}
