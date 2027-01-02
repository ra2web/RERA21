//! Yard, vehicle and infantry factories own distinct in-flight products.
//! All factories share a house ledger and advance in stable category order.
use super::strategy::ProductionMode;
use super::*;

pub(super) fn separate_lanes(rules: &Rules) -> bool {
    rules.ai_plan.is_some()
}

impl Job {
    fn advance(&mut self, credits: &mut u32, skip: bool) -> bool {
        if self.ready {
            let waiting = self.retry != 0;
            self.retry = self.retry.saturating_sub(1);
            return !waiting && self.kind != KIND_BUILDING;
        }
        if skip {
            return false;
        }
        if self.paid < self.cost {
            let due = (self.cost - self.paid).div_ceil(self.remaining.max(1));
            let charge = due.min(*credits);
            if charge == 0 {
                return false;
            }
            self.paid += charge;
            *credits -= charge;
        }
        self.remaining = self.remaining.saturating_sub(1);
        self.ready = self.remaining == 0 && self.paid == self.cost;
        self.ready && self.kind != KIND_BUILDING
    }
}

// War factories and yards consume the same vehicle choice but cannot
// transfer a job between land and water. Aircraft have a separate choice.
pub(super) fn mobile_class(slot: usize) -> u8 {
    match slot {
        P_INFANTRY => KIND_INFANTRY,
        P_WAR | P_SHIP => KIND_VEHICLE,
        P_AIR => 2,
        _ => unreachable!("structure in mobile queue"),
    }
}

pub(super) fn recruit_class(rules: &Rules, product: &Techno) -> u8 {
    match product_primary_slot(rules, product) {
        Some(P_AIR) => mobile_class(P_AIR),
        _ => product.kind,
    }
}

/// Derived from the same ownership sample as prerequisites, never used to
/// authorize a live job. Its producer can still be captured between visits.
#[derive(Default)]
pub(super) struct Capacity {
    counts: [u32; super::super::factory::catalog::PRIMARY_SLOTS],
    pub(super) yard: bool,
    pub(super) building: bool,
    pub(super) infantry: bool,
    pub(super) vehicle: bool,
}

impl Capacity {
    pub(super) fn observe(&mut self, t: &Techno, count: u32) {
        self.yard |= t.construction_yard;
        if let Some(slot) = producer_slot(t) {
            self.counts[slot] += count.max(1);
            if !t.water_bound {
                self.building |= slot == P_BUILDING;
                self.infantry |= slot == P_INFANTRY;
                self.vehicle |= slot == P_WAR;
            }
        }
    }
}

impl Opponent {
    pub(super) fn factory_count(&self, slot: usize) -> u32 {
        self.capacity.counts[slot]
    }

    pub(super) fn product_slot(&mut self, rules: &Rules, slot: usize) -> &mut Option<Job> {
        if separate_lanes(rules) && slot != P_BUILDING {
            &mut self.mobiles[usize::from(mobile_class(slot))]
        } else {
            &mut self.job
        }
    }

    pub(super) fn guard_job(&mut self, b: &Battle, rules: &Rules, meta: &HashMap<u32, UnitMeta>) {
        for slot in core::iter::once(&mut self.job).chain(self.mobiles.iter_mut()) {
            let Some(job) = slot.as_mut() else { continue };
            let need = job.factory_slot;
            let matches = |unit: &Unit| {
                unit.side == self.side
                    && unit.hp > 0
                    && unit.kind == KIND_BUILDING
                    && meta
                        .get(&unit.id)
                        .and_then(|info| info.type_id.as_deref())
                        .and_then(|name| rules.get(name))
                        .is_some_and(|t| producer_slot(t) == Some(need))
            };
            // Production can transfer to a replacement. Only search the roster
            // on the first charge or after a loss, capture or conversion.
            if job
                .producer
                .and_then(|id| live_unit(b, id))
                .as_ref()
                .is_some_and(matches)
            {
                continue;
            }
            job.producer = b
                .units_on_side(self.side)
                .map(|(_, u)| u)
                .find(|unit| matches(unit))
                .map(|unit| unit.id);
            if job.producer.is_none() {
                self.credits = self.credits.saturating_add(job.paid);
                *slot = None;
            }
        }
    }

    pub(super) fn refund_all_jobs(&mut self) {
        self.refund_job();
        for slot in &mut self.mobiles {
            if let Some(job) = slot.take() {
                self.credits = self.credits.saturating_add(job.paid);
            }
        }
    }

    pub(super) fn progress_job(&mut self, live: &mut LiveBattle<'_>) {
        let rules = live.rules;
        if self.job.is_none() && self.mobiles.iter().all(Option::is_none) {
            return;
        }
        // BuildRate already includes the power factor at admission. The
        // classic cadence only applies when no rate table is present.
        let skip =
            !self.grid_online() && (rules.build_rate.is_none() || self.blackout_frames() > 0);
        self.low_power_skip = skip && !self.low_power_skip;
        for factory in [P_BUILDING, P_WAR, P_INFANTRY, P_AIR] {
            let slot = if factory == P_BUILDING {
                &mut self.job
            } else {
                &mut self.mobiles[usize::from(mobile_class(factory))]
            };
            if slot
                .as_mut()
                .is_some_and(|job| job.advance(&mut self.credits, self.low_power_skip))
            {
                let finished = slot.take().expect("finished product");
                self.deliver_mobile(live, finished);
            }
        }
    }

    pub(super) fn plan_factories(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &mut HashMap<u32, UnitMeta>,
        share: &StrategyShare,
        fleet: OreFleet,
    ) {
        // Team clocks and roster repairs run even while a factory is busy.
        self.recruit(b, rules, meta, share);
        self.try_reclaim_lost(b, rules, meta);
        if self.triggers.launch_ready(rules, b) {
            self.produced_inf = 0;
            self.produced_veh = 0;
            self.refresh_recruit_needs();
        }
        let mode = self.strategy.production;
        if mode == ProductionMode::Starved {
            return;
        }
        if mode != ProductionMode::UnitsFirst && self.job.is_none() {
            self.plan_building(b, rules, meta, share);
        }
        if mode == ProductionMode::Mixed && self.job.is_some() {
            return;
        }
        if self.mobiles[usize::from(KIND_VEHICLE)].is_none() {
            self.try_queue_economy_harvester(rules, fleet);
        }
        let mining = self.mobiles[usize::from(KIND_VEHICLE)]
            .as_ref()
            .and_then(|job| rules.get(&job.type_id))
            .is_some_and(|t| t.harvester);
        if mode != ProductionMode::UnitsFirst || !mining {
            self.try_queue_squad(b, rules, meta, 0);
        }
        if mode == ProductionMode::UnitsFirst
            && self.job.is_none()
            && self.mobiles.iter().all(Option::is_none)
        {
            self.plan_building(b, rules, meta, share);
        }
    }
}
