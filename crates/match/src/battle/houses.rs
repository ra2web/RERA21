//! Bind map houses to campaign strategy clocks and recruit factory requests.

use super::factory::catalog::{PRIMARY_SLOTS, producer_slot};
use super::gatherers::{DEFAULT_IQ_HARVESTER, GathererPolicy, OreFleet};
use super::{Battle, Mission, MissionSections, Rules, StartRequest, Unit, UnitMeta, section_entry};
use crate::rules::Techno;
use rera21_sim::battle::houses::{CampaignHouse, FactoryClass, Need, ProductionCadence};
use std::collections::{BTreeMap, HashMap};

/// Index the admitted cargo once per observation. Multiple reactors, production
/// lanes and power events can then share the same passenger counts.
#[derive(Default)]
pub(crate) struct Supply {
    /// The local factory owns this clock. Sample it with the campaign ledger.
    pub(crate) player_blackout: bool,
    // Extra power per passenger and current total.
    absorbed: HashMap<u32, (i32, i32)>,
}

impl Supply {
    pub(super) fn observe(
        &mut self,
        battle: &Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
    ) {
        self.absorbed.clear();
        for (id, passenger) in battle.passengers() {
            if passenger.hp <= 0 {
                continue;
            }
            let (rate, total) = self.absorbed.entry(id).or_insert_with(|| {
                let bonus = super::techno_for(meta, rules, id)
                    .and_then(|site| rules.abilities(site.index))
                    .filter(|a| a.infantry_absorb || a.unit_absorb)
                    .map_or(0, |a| a.extra_power.max(0));
                (bonus, 0)
            });
            *total = total.saturating_add(*rate);
        }
    }

    pub(crate) fn blacked_out(&self, battle: &Battle, side: u8, slot: u32) -> bool {
        if side == super::SIDE_PLAYER {
            self.player_blackout
        } else {
            battle.mission_blacked_out(slot)
        }
    }

    pub(crate) fn net(&self, unit: &Unit, site: &Techno) -> i32 {
        if site.power < 0 {
            return site.power;
        }
        let extra = self.absorbed.get(&unit.id).map_or(0, |&(_, total)| total);
        super::facilities::facility_scaled_power(site.power, extra, unit.hp, site.strength)
    }
}

/// The house owns the power connection as soon as a structure is placed.
/// Production and factory bonuses require a completed facility.
#[derive(Default, Clone, Copy)]
pub(super) struct Capacity {
    counts: [u32; PRIMARY_SLOTS],
    output: i32,
    drain: i32,
}

impl Capacity {
    pub(super) fn include(
        &mut self,
        supply: &Supply,
        battle: &Battle,
        unit: &Unit,
        site: &Techno,
    ) -> Option<usize> {
        if !battle.is_building_turned_on(unit.id) {
            return None;
        }
        let net = supply.net(unit, site);
        if net > 0 {
            if !battle
                .mission_house(unit.id)
                .is_some_and(|slot| supply.blacked_out(battle, unit.side, slot))
            {
                self.output = self.output.saturating_add(net);
            }
        } else {
            self.drain = self.drain.saturating_sub(net);
        }
        let slot = producer_slot(site)?;
        if battle.buildup(unit.id).is_some() {
            return None;
        }
        self.counts[slot] += 1;
        Some(slot)
    }

    pub(super) fn duration(&self, rules: &Rules, product: &Techno, lane: usize) -> Option<u32> {
        let rate = rules.build_rate.as_ref()?;
        Some(rate.charge_ticks(
            &product.id,
            product.cost,
            self.counts[lane],
            self.output,
            self.drain,
        ))
    }
}

/// A paid product leaves on the house visit after its last installment.
/// Bare rules without a build rate retain the single payment on delivery.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CampaignCharge {
    cost: u32,
    ticks: u32,
    billing: super::factory::Billing,
    flat_due: Option<u32>,
}

impl CampaignCharge {
    pub(super) fn new(cost: u32, duration: Option<u32>, tick: u32) -> Self {
        Self {
            cost,
            ticks: duration.unwrap_or_default(),
            billing: Default::default(),
            flat_due: duration
                .is_none()
                .then(|| tick.saturating_add(super::factory::ticks_for(cost))),
        }
    }

    fn due(&self) -> bool {
        self.billing.due(self.ticks)
    }

    pub(super) fn advance(
        &mut self,
        credits: &mut u32,
        tick: u32,
        next: impl FnOnce() -> Option<u32>,
    ) -> bool {
        if let Some(due) = self.flat_due {
            return tick >= due && *credits >= self.cost;
        }
        if self.billing.ready() {
            return true;
        }
        let reload = self.due();
        *credits -= self.billing.advance(self.cost, self.ticks, *credits);
        // A rate change applies when the current timer expires, even if
        // the house cannot afford this installment and must try it again.
        if reload
            && !self.billing.ready()
            && let Some(ticks) = next()
        {
            self.ticks = ticks;
        }
        false
    }

    pub(super) fn unpaid(&self) -> u32 {
        self.cost.saturating_sub(self.billing.paid())
    }

    pub(super) fn cancel(&self, credits: &mut u32) {
        *credits = credits.saturating_add(self.billing.paid());
    }
}

struct House {
    name: String,
    country: String,
    passive: bool,
    wall_owner: bool,
    tech_level: i32,
    state: CampaignHouse,
    next_repair: u32,
    plan: Option<usize>,
    needs: [Vec<Need>; 3],
    /// Land and naval producers share a vehicle choice. A different building
    /// cannot consume a replacement choice in the turn the old one left.
    released_at: [u32; 3],
    /// See [`GathererPolicy::ore_short`].
    ore_short: bool,
    /// Counted only in a frame in which the house decides on a vehicle.
    fleet: Option<OreFleet>,
    /// Living sites in the order of the current population census.
    buildings: Vec<u32>,
    capacity: Option<Capacity>,
    /// No factory could take the ordered ore gatherer.
    postponed: bool,
}

/// Snapshot before map actions change ownership. Only houses reloading a
/// production timer need a visit, shared by all their factories this step.
pub(super) fn sample_capacity(
    mission: &mut Mission,
    battle: &Battle,
    rules: &Rules,
    meta: &HashMap<u32, UnitMeta>,
) {
    // A map action may force a second population census during this step.
    // Invalidate here so that census cannot discard the pre-action rates.
    for house in &mut mission.houses.rows {
        house.capacity = None;
    }
    let mut sample = |slot: usize| {
        let Some(&Some(index)) = mission.houses.by_slot.get(slot) else {
            return;
        };
        let house = &mut mission.houses.rows[index];
        house.capacity.get_or_insert_with(|| {
            let mut capacity = Capacity::default();
            for &id in &house.buildings {
                if let Some(unit) = super::factory::live_unit(battle, id)
                    && let Some(site) = super::techno_for(meta, rules, id)
                {
                    capacity.include(&mission.houses.supply, battle, &unit, site);
                }
            }
            capacity
        });
    };
    for job in &mission.recruit_jobs {
        if job.charge.due() {
            sample(job.house_slot as usize);
        }
    }
    for plan in &mission.plans {
        if let Some((_, id, charge)) = &plan.job
            && charge.due()
            && let Some(slot) = battle.mission_house(*id)
        {
            sample(slot as usize);
        }
    }
}

impl House {
    fn available(&self, class: FactoryClass, frame: Option<u32>) -> bool {
        frame.is_none_or(|f| self.released_at[class as usize] != f + 1)
    }

    fn can_train(&self, level: i32) -> bool {
        (0..=self.tech_level).contains(&level)
    }
}

#[derive(Default)]
pub(crate) struct Houses {
    pub(crate) supply: Supply,
    cadence: ProductionCadence,
    ore_types: Vec<String>,
    ore_candidates: Vec<u32>,
    rows: Vec<House>,
    by_slot: Vec<Option<usize>>,
    plan_count: usize,
    catalog: BTreeMap<String, (FactoryClass, usize)>,
    difficulty: usize,
    last_frame: Option<u32>,
    order: Vec<usize>,
    power_visits: Vec<(u8, u32)>,
    fire_sales: Vec<(u32, String)>,
}

fn entries<'a>(sections: &'a MissionSections, key: &str) -> &'a [(String, String)] {
    sections
        .iter()
        .find(|(s, _)| s.eq_ignore_ascii_case(key))
        .map_or(&[], |(_, rows)| rows.as_slice())
}

/// House constructors run in map order, before placing any of the map's units.
/// A missing Country uses the first country type, even for a named civilian house.
pub(super) fn initialize(battle: &mut Battle, req: &StartRequest, continuous: bool) -> Houses {
    let mut houses = Houses {
        cadence: if continuous {
            ProductionCadence::EveryStep
        } else {
            ProductionCadence::EveryEighthStep
        },
        ..Houses::default()
    };
    let Some(map) = req.scenario.as_ref().filter(|_| req.campaign) else {
        return houses;
    };
    let list = entries(map, "Houses");
    if list.is_empty() {
        return houses;
    }
    let rules = req.rules.as_ref();
    let value = |section: &str, key: &str| {
        section_entry(map, section, key)
            .or_else(|| rules.and_then(|r| section_entry(r, section, key)))
            .map(str::trim)
    };
    let delay = value("AI", "AttackDelay")
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(0.5);
    let player = section_entry(map, "Basic", "Player").unwrap_or("").trim();
    let countries = rules.map_or(&[][..], |r| entries(r, "Countries"));
    houses.difficulty = match req.difficulty.as_str() {
        "hard" => 0,
        "easy" => 2,
        _ => 1,
    };
    for (_, name) in list {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        let country = crate::rules::house_country(section_entry(map, name, "Country"), countries);
        let player_control = section_entry(map, name, "PlayerControl")
            .is_some_and(|v| crate::rules::parse_bool(v, false));
        let passive = !country.is_empty()
            && value(country, "MultiplayPassive")
                .is_some_and(|v| crate::rules::parse_bool(v, false));
        let automated = !player.eq_ignore_ascii_case(name) && !player_control && !passive;
        let state = CampaignHouse::new(battle, automated, |base| {
            (f64::from(base) * f64::from(delay)) as u32
        })
        .with_production_cadence(houses.cadence);
        houses.rows.push(House {
            name: name.to_ascii_uppercase(),
            country: country.to_owned(),
            passive,
            wall_owner: value(country, "WallOwner")
                .is_none_or(|v| crate::rules::parse_bool(v, true)),
            // A new campaign scenario starts at level one. Its house overrides
            // are independent of the multiplayer lobby and the country type.
            tech_level: section_entry(map, name, "TechLevel")
                .and_then(crate::rules::parse_i32_floor)
                .unwrap_or(1),
            state,
            next_repair: 0,
            plan: None,
            needs: Default::default(),
            released_at: [0; 3],
            ore_short: false,
            fleet: None,
            buildings: Vec::new(),
            capacity: None,
            postponed: false,
        });
    }
    // Catalog membership matters: flying infantry and jumpjet vehicles keep
    // their own factories. Movement type alone cannot identify aircraft.
    if let Some(rules) = rules {
        for (section, class) in [
            ("VehicleTypes", FactoryClass::Vehicle),
            ("InfantryTypes", FactoryClass::Infantry),
            ("AircraftTypes", FactoryClass::Aircraft),
        ] {
            for (index, (_, id)) in entries(rules, section).iter().enumerate() {
                houses
                    .catalog
                    .entry(id.trim().to_ascii_uppercase())
                    .or_insert((class, index));
            }
        }
    }
    houses
}

/// Invoked even when construction is disabled. The initial mission pass at
/// tick zero only binds orders; the first completed object pass is frame zero.
pub(super) fn advance(
    battle: &mut Battle,
    mission: &mut Mission,
    rules: Option<&Rules>,
    meta: &HashMap<u32, UnitMeta>,
) {
    let Some(frame) = battle.tick_count().checked_sub(1) else {
        return;
    };
    if mission.houses.rows.is_empty() || mission.houses.last_frame == Some(frame) {
        return;
    }
    if mission.houses.plan_count != mission.plans.len() {
        bind_plans(mission);
    }
    let mut houses = std::mem::take(&mut mission.houses);
    houses.last_frame = Some(frame);
    if let Some(rules) = rules {
        houses.count_fleets(battle, rules, meta, frame);
    }
    houses.update(battle, mission, rules, frame);
    mission.houses = houses;
}

/// Bind before the first object turn, including orders executed on map load.
pub(super) fn bind_plans(mission: &mut Mission) {
    let mut houses = std::mem::take(&mut mission.houses);
    houses.plan_count = mission.plans.len();
    for (index, house) in houses.rows.iter_mut().enumerate() {
        house.plan = mission
            .plans
            .iter()
            .position(|plan| plan.owner == house.name);
        if let Some(slot) = mission.production_house_slot(&house.name) {
            if slot >= houses.by_slot.len() {
                houses.by_slot.resize(slot + 1, None);
            }
            houses.by_slot[slot].get_or_insert(index);
        }
    }
    mission.houses = houses;
}

impl Houses {
    pub(super) fn repair_account(&mut self, slot: u32) -> Option<(usize, &mut u32, usize)> {
        let index = (*self.by_slot.get(slot as usize)?)?;
        let house = &mut self.rows[index];
        house.state.next_strategy_frame()?;
        Some((house.plan?, &mut house.next_repair, self.difficulty))
    }

    /// A house liquidates on its next strategy visit. Resolve the roster
    /// then, since buildings and teams can change hands in the meantime.
    pub(super) fn request_fire_sale(&mut self, owner: String) {
        if self
            .fire_sales
            .iter()
            .any(|(_, name)| name.eq_ignore_ascii_case(&owner))
        {
            return;
        }
        let due = self
            .rows
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case(&owner))
            .and_then(|h| h.state.next_strategy_frame())
            .unwrap_or(0);
        self.fire_sales.push((due, owner));
    }

    pub(super) fn take_fire_sale(&mut self, tick: u32) -> Option<String> {
        let i = self
            .fire_sales
            .iter()
            .position(|(frame, _)| *frame <= tick)?;
        Some(self.fire_sales.remove(i).1)
    }

    pub(super) fn sale_account(&self, slot: u32) -> Option<(usize, &str)> {
        let index = (*self.by_slot.get(slot as usize)?)?;
        let house = &self.rows[index];
        Some((house.plan?, &house.country))
    }

    pub(crate) fn automated(&self, owner: &str) -> bool {
        self.rows
            .iter()
            .any(|house| house.name == owner && house.state.next_strategy_frame().is_some())
    }

    /// Empty city buildings belong to the first house of the civilian side.
    /// A passive country need not be civilian, and its house name is map data.
    pub(super) fn civilian_slot(&self, mission: &Mission, rules: &Rules) -> Option<u32> {
        self.countries()
            .find(|&(_, country)| {
                rules
                    .country(country)
                    .is_some_and(|c| c.side == crate::rules::CountrySide::Civilian)
            })
            .and_then(|(house, _)| mission.house_slot(house))
    }

    pub(super) fn passive_slots<'a>(
        &'a self,
        mission: &'a Mission,
    ) -> impl Iterator<Item = u32> + 'a {
        self.rows
            .iter()
            .filter(|h| h.passive)
            .filter_map(|h| mission.house_slot(&h.name))
    }

    pub(super) fn excluded_wall_owners<'a>(
        &'a self,
        mission: &'a Mission,
    ) -> impl Iterator<Item = u32> + 'a {
        self.rows
            .iter()
            .filter(|h| !h.wall_owner)
            .filter_map(|h| mission.house_slot(&h.name))
    }

    pub(super) fn countries(&self) -> impl Iterator<Item = (&str, &str)> {
        self.rows
            .iter()
            .map(|h| (h.name.as_str(), h.country.as_str()))
    }

    pub(crate) fn bind_ore_types(&mut self, rules: &Rules) {
        self.ore_types.clear();
        for techno in rules.iter() {
            let mut fleet = OreFleet::default();
            fleet.note(rules, techno);
            if fleet != OreFleet::default() {
                self.ore_types.push(techno.id.clone());
            }
        }
    }

    pub(crate) fn begin_census(&mut self) {
        self.ore_candidates.clear();
        for house in &mut self.rows {
            house.buildings.clear();
        }
    }

    pub(super) fn capacity(&self, slot: usize) -> Option<Capacity> {
        self.rows[(*self.by_slot.get(slot)?)?].capacity
    }

    pub(crate) fn note_building(&mut self, slot: usize, id: u32) {
        if let Some(&Some(index)) = self.by_slot.get(slot) {
            self.rows[index].buildings.push(id);
        }
    }

    pub(super) fn buildings(&self, slot: usize) -> Option<&[u32]> {
        let index = (*self.by_slot.get(slot)?)?;
        Some(&self.rows[index].buildings)
    }

    pub(crate) fn note_ore_candidate<'a>(
        &mut self,
        id: u32,
        resolve: impl FnOnce() -> Option<&'a str>,
    ) {
        if !self.ore_types.is_empty()
            && let Some(name) = resolve()
            && self.ore_types.iter().any(|t| t.eq_ignore_ascii_case(name))
        {
            self.ore_candidates.push(id);
        }
    }

    /// The shared census found the candidates. Check the current controller
    /// here, after captures and deliveries, and ignore embarked units.
    fn count_fleets(
        &mut self,
        battle: &Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        frame: u32,
    ) {
        let mut open = false;
        for house in &mut self.rows {
            let decides = house.state.decides(FactoryClass::Vehicle, frame);
            house.fleet = decides.then(OreFleet::default);
            open |= decides;
        }
        if !open {
            return;
        }
        for &id in &self.ore_candidates {
            if let Some(slot) = battle.mission_house(id)
                && let Some(&Some(index)) = self.by_slot.get(slot as usize)
                && let Some(fleet) = &mut self.rows[index].fleet
                && let Some(techno) = super::techno_for(meta, rules, id)
            {
                fleet.note(rules, techno);
            }
        }
    }

    fn update(
        &mut self,
        battle: &mut Battle,
        mission: &mut Mission,
        rules: Option<&Rules>,
        frame: u32,
    ) {
        self.power_visits.clear();
        let rows = mission.recruit_production_rows();
        self.order.clear();
        self.order.extend(0..rows.len());
        let fill = rules
            .and_then(|r| r.general.skirmish_ai.fill_earliest[self.difficulty])
            .unwrap_or(100)
            .clamp(0, 100) as u8;
        for house in &mut self.rows {
            for lane in &mut house.needs {
                lane.clear();
            }
        }
        if let Some(rules) = rules {
            for (ri, &(slot, product, quantity)) in rows.iter().enumerate() {
                let Some(&Some(index)) = self.by_slot.get(slot as usize) else {
                    continue;
                };
                let house = &mut self.rows[index];
                if quantity == 0 || house.state.next_strategy_frame().is_none() {
                    continue;
                }
                let Some(name) = mission.recruit_type_name(product) else {
                    continue;
                };
                let Some(&(class, _)) = self.catalog.get(name) else {
                    continue;
                };
                let credits = house
                    .plan
                    .and_then(|i| mission.plans.get(i))
                    .map_or(0, |p| p.credits);
                // Only filter requests for new production. A team may still
                // recruit a placed unit whose type cannot be built here.
                if rules
                    .get(name)
                    .is_none_or(|t| t.cost > credits || !house.can_train(t.tech_level))
                {
                    continue;
                }
                let lane = &mut house.needs[class as usize];
                if let Some(need) = lane.iter_mut().find(|n| n.product == product) {
                    need.quantity = need.quantity.saturating_add(u32::from(quantity));
                } else {
                    let Ok(first_request) = u32::try_from(ri) else {
                        continue;
                    };
                    lane.push(Need {
                        product,
                        quantity: u32::from(quantity),
                        first_request,
                    });
                }
            }
        }
        for house in &mut self.rows {
            let Some(due) = house.state.next_strategy_frame() else {
                continue;
            };
            let plan = house.plan.and_then(|i| mission.plans.get(i));
            if frame >= due
                && let Some(plan) = plan
                && let Some(threshold) = rules.and_then(|r| r.general.skirmish_ai.iq_super_weapons)
                && plan.iq >= threshold
                && let Some(slot) = mission.production_house_slot(&house.name)
            {
                self.power_visits.push((plan.side, slot as u32));
            }
            let credits = plan.map_or(0, |p| p.credits);
            for lane in &mut house.needs {
                lane.sort_unstable_by_key(|need| {
                    mission
                        .recruit_type_name(need.product)
                        .and_then(|id| self.catalog.get(id))
                        .map(|(_, rank)| *rank)
                });
            }
            let gatherer = house
                .fleet
                .zip(rules)
                .zip(plan)
                .and_then(|((fleet, rules), plan)| {
                    let types = rules.ore_types_of(&house.country);
                    let threshold = rules.general.skirmish_ai.iq_harvester;
                    GathererPolicy {
                        miner: types.miner,
                        refinery: types.refinery,
                        row: self.difficulty,
                        replaces: plan.iq >= threshold.unwrap_or(DEFAULT_IQ_HARVESTER),
                        ore_short: house.ore_short,
                        tech_level: house.tech_level,
                    }
                    .wanted(rules, fleet)
                });
            let gatherer = gatherer.and_then(|t| mission.recruit_type_index(&t.id));
            mission.visit_team_clock(battle, frame, &house.name);
            let [vehicles, infantry, aircraft] = &house.needs;
            house.state.advance(
                battle,
                frame,
                credits,
                fill,
                gatherer,
                [vehicles, infantry, aircraft],
            );
            // Keep other houses, factories, and script order intact. Existing
            // funding, producer ownership and queue checks still decide admission.
            for class in [
                FactoryClass::Vehicle,
                FactoryClass::Infantry,
                FactoryClass::Aircraft,
            ] {
                let Some(pick) = house.state.choice(class) else {
                    continue;
                };
                let lane = &house.needs[class as usize];
                let first = lane.iter().map(|n| n.first_request).min();
                let chosen = lane.iter().find(|n| n.product == pick);
                if let (Some(first), Some(chosen)) = (first, chosen) {
                    self.order
                        .swap(first as usize, chosen.first_request as usize);
                }
            }
        }
    }

    pub(super) fn chose(&self, slot: u32, name: &str, product: u32, level: i32) -> bool {
        let Some(&Some(index)) = self.by_slot.get(slot as usize) else {
            return false;
        };
        // Trigger actions can change a type after the last strategy visit.
        let house = &self.rows[index];
        house.can_train(level)
            && self.catalog.get(name).is_some_and(|&(class, _)| {
                house.available(class, self.last_frame)
                    && house.state.choice(class) == Some(product)
            })
    }

    /// Reuse the house strategy clock. The economy pass precedes effect settlement.
    pub(super) fn power_visits(&self, tick: u32) -> impl Iterator<Item = (u8, u32, usize)> + '_ {
        let current = self.last_frame.is_some_and(|frame| frame + 1 == tick);
        self.power_visits
            .iter()
            .filter(move |_| current)
            .map(|&(side, slot)| (side, slot, self.difficulty))
    }

    pub(super) fn production_turn(&self, tick: u32) -> bool {
        tick.checked_sub(1)
            .is_some_and(|frame| self.cadence.due(frame))
    }

    pub(super) fn production_row(&self, index: usize) -> usize {
        self.order.get(index).copied().unwrap_or(index)
    }

    fn house_mut(&mut self, slot: u32) -> Option<&mut House> {
        let index = (*self.by_slot.get(slot as usize)?)?;
        self.rows.get_mut(index)
    }

    /// House slots with the ore gatherers that no factory has started yet. A
    /// postponed order only tries again on a production `turn`.
    pub(super) fn ordered_gatherers(&self, turn: bool) -> impl Iterator<Item = (u32, u32)> + '_ {
        (0..)
            .zip(&self.by_slot)
            .filter_map(|(slot, &index)| Some((slot, &self.rows[index?])))
            .filter(move |(_, house)| turn || !house.postponed)
            .filter(|(_, house)| house.available(FactoryClass::Vehicle, self.last_frame))
            .filter_map(|(slot, house)| Some((slot, house.state.ordered_gatherer()?)))
    }

    pub(super) fn postpone_gatherer(&mut self, slot: u32) {
        if let Some(house) = self.house_mut(slot) {
            house.postponed = true;
        }
    }

    pub(super) fn ore_is_short(&self, slot: u32) -> bool {
        self.by_slot[slot as usize].is_some_and(|index| self.rows[index].ore_short)
    }

    pub(super) fn started(&mut self, slot: u32, product: u32) {
        if let Some(house) = self.house_mut(slot) {
            house.postponed = false;
            house.state.started(product);
        }
    }

    /// The factory opens its door, or it is lost with the product.
    pub(super) fn finished(&mut self, slot: u32, product: u32, tick: u32) {
        if let Some(house) = self.house_mut(slot) {
            for class in [
                FactoryClass::Vehicle,
                FactoryClass::Infantry,
                FactoryClass::Aircraft,
            ] {
                if house.state.choice(class) == Some(product) {
                    house.released_at[class as usize] = tick;
                }
            }
            house.state.finished(product);
        }
    }

    /// A harvester of this house found no ore to drive to. Without a refinery
    /// it does not even search.
    pub(super) fn note_ore_shortage(
        &mut self,
        battle: &Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        slot: u32,
    ) {
        if let Some(house) = self.house_mut(slot).filter(|house| !house.ore_short) {
            let owned = |unit: &Unit| battle.mission_house(unit.id) == Some(slot);
            house.ore_short = OreFleet::of(battle, rules, meta, owned).refineries > 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scene() -> Battle {
        let mut battle = Battle::new(4, 4, vec![], vec![false; 16]);
        battle.set_campaign(true);
        battle.seed_scenario(3);
        battle
    }

    #[test]
    fn wall_ownership_uses_country_defaults_and_scenario_overrides() {
        let map = serde_json::from_value(json!({
            "Basic": [["Player", "Local"]],
            "Houses": [["0", "Local"], ["1", "Town"], ["2", "Aid"], ["3", "Away"]],
            "Local": [["Country", "Blue"]],
            "Town": [["Country", "City"]],
            "Aid": [["Country", "Group"]],
            "Away": [["Country", "Red"]],
            "City": [["WallOwner", "yes"]],
            "Red": [["WallOwner", "no"]]
        }))
        .unwrap();
        let defs = serde_json::from_value(json!({
            "Countries": [["0","Blue"], ["1","City"], ["2","Group"], ["3","Red"]],
            "Blue": [["Side", "GDI"]],
            "City": [["Side", "Civilian"], ["WallOwner", "no"]],
            "Group": [["Side", "GDI"], ["WallOwner", "no"]],
            "Red": [["Side", "Nod"]]
        }))
        .unwrap();
        let mission = Mission::with_rules(&map, Some(&defs), "normal");
        let req = StartRequest {
            campaign: true,
            scenario: Some(map),
            rules: Some(defs),
            ..Default::default()
        };
        let houses = initialize(&mut scene(), &req, false);
        assert_eq!(
            houses.excluded_wall_owners(&mission).collect::<Vec<_>>(),
            [
                mission.house_slot("Aid").unwrap(),
                mission.house_slot("Away").unwrap()
            ]
        );
    }

    #[test]
    fn city_owner_is_the_first_civilian_side_in_house_order() {
        let map = serde_json::from_value(json!({
            "Basic": [["Player", "Local"]],
            "Houses": [["0", "Local"], ["1", "Relief"], ["2", "Town"], ["3", "Village"]],
            "Local": [["Country", "Blue"]],
            "Relief": [["Country", "Observer"]],
            "Town": [["Country", "County"]],
            "Village": [["Country", "City"]]
        }))
        .unwrap();
        let defs = serde_json::from_value(json!({
            "Countries": [["0","Blue"], ["1","City"], ["2","County"], ["3","Observer"]],
            "Blue": [["Side", "GDI"]],
            "Observer": [["Side", "Nod"], ["MultiplayPassive", "yes"]],
            "City": [["Side", "Civilian"]],
            "County": [["Side", "Civilian"], ["ParentCountry", "Blue"]]
        }))
        .unwrap();
        let mission = Mission::with_rules(&map, Some(&defs), "normal");
        let rules = Rules::new(&defs);
        let req = StartRequest {
            campaign: true,
            scenario: Some(map),
            rules: Some(defs),
            ..Default::default()
        };
        let houses = initialize(&mut scene(), &req, false);
        assert_eq!(
            houses.civilian_slot(&mission, &rules),
            Some(mission.house_slot("Town").unwrap())
        );
    }

    #[test]
    fn campaign_power_scales_the_loaded_reactor_once_and_clears_on_exit() {
        let rules = Rules::new(
            &serde_json::from_value(json!({
                "BuildingTypes": [["0", "Reactor"]],
                "Reactor": [["Strength","800"], ["Power","151"], ["ExtraPower","101"],
                            ["InfantryAbsorb","yes"]]
            }))
            .unwrap(),
        );
        let meta = HashMap::from([(
            1,
            UnitMeta {
                type_id: Some("Reactor".to_owned()),
                max_hp: Some(800),
                sight: None,
            },
        )]);
        let building = Unit {
            id: 1,
            side: 1,
            kind: 2,
            hp: 400,
            x: 2,
            y: 2,
        };
        let walker = Unit {
            id: 2,
            side: 1,
            kind: 0,
            hp: 100,
            x: 1,
            y: 2,
        };
        let mut battle = Battle::new(5, 5, vec![building, walker], vec![false; 25]);
        battle.set_campaign(true);
        assert!(battle.configure_lift(1, 2, 1, 1));
        assert!(battle.configure_lift(2, 0, 1, 1));
        let mut supply = Supply::default();
        let reactor = rules.get("Reactor").unwrap();
        supply.observe(&battle, &rules, &meta);
        assert_eq!(supply.net(&building, reactor), 75);
        assert!(battle.script_facility_enter(1, 2, 1, 62, 4));
        supply.observe(&battle, &rules, &meta);
        assert_eq!(supply.net(&building, reactor), 126);
        assert!(battle.script_exit(1, 1));
        supply.observe(&battle, &rules, &meta);
        assert_eq!(supply.net(&building, reactor), 75);
    }

    #[test]
    fn house_iq_starts_only_computer_plans_at_the_configured_threshold() {
        let map: MissionSections = serde_json::from_value(json!({
            "Basic": [["Player", "Local"]],
            "Houses": [["0", "Local"], ["1", "Partner"], ["2", "Other"],
                       ["3", "Low"], ["4", "High"], ["5", "Invalid"], ["6", "NoIQ"]],
            "Local": [["IQ", "3"], ["Allies", "High"]],
            "Partner": [["IQ", "3"], ["PlayerControl", "yes"]],
            "Other": [["IQ", "3"], ["Country", "Civil"]],
            "Low": [["IQ", "2"]],
            "High": [["iQ", "3"]],
            "Invalid": [["IQ", "8"]],
            "NoIQ": [["Credits", "50"]]
        }))
        .unwrap();
        let defs: MissionSections = serde_json::from_value(json!({
            "Countries": [["0", "First"], ["1", "Civil"]],
            "Civil": [["MultiplayPassive", "yes"]],
            "IQ": [["MaxIQLevels", "7"], ["Production", "3"]]
        }))
        .unwrap();
        let mut mission = Mission::with_rules(&map, Some(&defs), "normal");
        let rules = Rules::new(&defs);
        let mut battle = scene();
        let req = StartRequest {
            campaign: true,
            scenario: Some(map),
            rules: Some(defs),
            ..Default::default()
        };
        mission.houses = initialize(&mut battle, &req, false);
        mission.bind_house_iq(&rules);
        let plans: Vec<_> = mission.plans.iter().map(|p| (p.iq, p.enabled)).collect();
        assert_eq!(
            plans,
            [
                (3, false),
                (3, false),
                (3, false),
                (2, false),
                (3, true),
                (1, false),
                (0, false)
            ]
        );
        assert_eq!(mission.plans[4].side, 2);
    }

    #[test]
    fn initial_reports_and_guard_precede_the_first_house_production_pass() {
        use rera21_sim::battle::{KIND_TANK, Unit};

        let map = MissionSections::from([
            ("Basic".into(), vec![("Player".into(), "Side0".into())]),
            (
                "Houses".into(),
                (0..13)
                    .map(|i| (i.to_string(), format!("Side{i}")))
                    .collect(),
            ),
        ]);
        let units = (1..=6)
            .map(|id| Unit {
                id,
                side: 0,
                kind: KIND_TANK,
                x: id as i32,
                y: 2,
                hp: 100,
            })
            .collect();
        let mut b = Battle::new(8, 8, units, vec![false; 64]);
        b.set_campaign(true);
        b.seed_scenario(3);
        let mut mission = Mission::new(&map);
        let req = StartRequest {
            campaign: true,
            scenario: Some(map),
            ..Default::default()
        };
        mission.houses = initialize(&mut b, &req, false);
        b.initialize_reports(&[(2, 0), (4, 0), (5, 0), (6, 0), (1, 0), (3, 0)]);
        assert_eq!(b.report_index(2, 65536), Some(55788));
        assert_eq!(b.report_index(3, 65536), Some(40741));
        b.scenario_ground_guard(2, 26);
        b.tick();
        advance(&mut b, &mut mission, None, &HashMap::new());
        let due: Vec<_> = mission
            .houses
            .rows
            .iter()
            .filter_map(|h| h.state.next_strategy_frame())
            .collect();
        assert_eq!(
            due,
            [112, 108, 111, 108, 112, 112, 106, 112, 110, 106, 111, 109]
        );
        for _ in 0..8 {
            b.tick();
            advance(&mut b, &mut mission, None, &HashMap::new());
        }
        let later = CampaignHouse::new(&mut b, false, |span| span);
        assert_eq!(later.first_attack_frame(), 1345);
    }

    #[test]
    fn roster_is_independent_of_base_plans_and_uses_country_zero_when_absent() {
        let map: MissionSections = serde_json::from_value(json!({
            "Basic": [["Player", "Local"]],
            "Houses": [["0", "Local"], ["1", "Other"], ["2", "Civil"],
                       ["3", "Partner"], ["4", "Empty"]],
            "Other": [["Country", "Civil"]],
            "Partner": [["PlayerControl", "yes"]],
            "AI": [["AttackDelay", "0.25"]]
        }))
        .unwrap();
        let rules = serde_json::from_value(json!({
            "Countries": [["0", "First"], ["1", "Civil"]],
            "Civil": [["MultiplayPassive", "yes"]],
            "AI": [["AttackDelay", "1.0"]]
        }))
        .unwrap();
        let mut m = Mission::new(&map);
        let mut b = scene();
        let mut req = StartRequest {
            scenario: Some(map),
            rules: Some(rules),
            ..Default::default()
        };
        assert!(initialize(&mut b, &req, false).rows.is_empty());
        req.campaign = true;
        m.houses = initialize(&mut b, &req, false);
        let timers: Vec<_> = m
            .houses
            .rows
            .iter()
            .map(|h| h.state.first_attack_frame())
            .collect();
        assert_eq!(timers, [128, 441, 350, 169, 278]);
        advance(&mut b, &mut m, None, &HashMap::new());
        assert_eq!(m.houses.last_frame, None);
        b.tick();
        advance(&mut b, &mut m, None, &HashMap::new());
        let due: Vec<_> = m
            .houses
            .rows
            .iter()
            .map(|h| h.state.next_strategy_frame())
            .collect();
        assert_eq!(due, [None, None, Some(108), None, Some(111)]);
        assert!(m.plans.iter().all(|p| !p.enabled));
        advance(&mut b, &mut m, None, &HashMap::new());
        // The next constructor must see the same stream after a repeated visit.
        let mut control = scene();
        let mut other = Mission::new(req.scenario.as_ref().unwrap());
        other.houses = initialize(&mut control, &req, false);
        control.tick();
        advance(&mut control, &mut other, None, &HashMap::new());
        let next =
            |b: &mut Battle| CampaignHouse::new(b, false, |ticks| ticks).first_attack_frame();
        assert_eq!(next(&mut b), next(&mut control));
    }

    #[test]
    fn factory_choice_reorders_live_team_demands_and_clears_on_acceptance() {
        let map: MissionSections = serde_json::from_value(json!({
            "Basic": [["Player", "Local"]],
            "Houses": [["0", "Local"], ["1", "Remote"]],
            "Remote": [["Credits", "50"]],
            "ScriptTypes": [["0", "move"]],
            "move": [["0", "42,2"]],
            "TaskForces": [["0", "fill"]],
            "fill": [["0", "1,Scout"], ["1", "3,Heavy"]],
            "TeamTypes": [["0", "team"]],
            "team": [["House", "Remote"], ["TaskForce", "fill"], ["Script", "move"], ["Full", "yes"]],
            "Tags":[["tagstart","0,n,start"]],
            "Triggers": [["start", "Remote,<none>,training,0,1,1,1,0"]],
            "Events": [["start", "1,8,0,0"]],
            "Actions": [["start", "2,3,0,1,0,0,0,0,A,4,0,team,0,0,0,0,A"]]
        })).unwrap();
        let defs: MissionSections = serde_json::from_value(json!({
            "General": [["FillEarliestTeamProbability", "100,0,100"]],
            "VehicleTypes": [["0", "Scout"], ["1", "Heavy"]],
            "Scout": [["Strength", "100"], ["Cost", "100"]],
            "Heavy": [["Strength", "200"], ["Cost", "200"]]
        }))
        .unwrap();
        let rules = Rules::new(&defs);
        let mut m = Mission::new(&map);
        let mut b = scene();
        let req = StartRequest {
            campaign: true,
            scenario: Some(map),
            rules: Some(defs),
            ..Default::default()
        };
        m.houses = initialize(&mut b, &req, false);
        m.advance(0);
        m.tick_teams(&mut b);
        assert_eq!(m.recruit_production_row_count(), 2);
        b.tick();
        advance(&mut b, &mut m, Some(&rules), &HashMap::new());
        assert_eq!(m.houses.production_row(0), 1);
        assert_eq!(m.houses.production_row(1), 0);
        let (slot, product, _) = m.recruit_production_row(1).unwrap();
        assert_eq!(
            m.houses.rows[1].state.choice(FactoryClass::Vehicle),
            Some(product)
        );
        assert!(m.houses.chose(slot, "HEAVY", product, 1));
        assert!(!m.houses.chose(slot, "HEAVY", product, 2));
        assert!(!m.houses.chose(slot, "HEAVY", product, -1));
        m.houses.started(slot, product);
        assert!(m.houses.chose(slot, "HEAVY", product, 1));
        m.houses.finished(slot, product, b.tick_count());
        let house = &m.houses.rows[1];
        assert_eq!(house.state.choice(FactoryClass::Vehicle), None);
        assert!(!house.available(FactoryClass::Vehicle, Some(0)));
        assert!(house.available(FactoryClass::Infantry, Some(0)));
        assert!(house.available(FactoryClass::Vehicle, Some(1)));
    }
}
