//! Campaign trigger world mutations applied against the live battle.

mod construction;

use std::collections::{HashMap, HashSet};

use super::factory;
use super::field;
use super::live::{LiveBattle, MissionHouses};
use super::sale::{Sale, SaleOrder};
use super::support::Support;
use super::{Battle, Rules, Unit, UnitMeta, advance_next_id, configure_techno};
use crate::mission::{Arrival, Mission, WorldEffect};
use crate::rules::WarheadProfile;
use rera21_sim::battle::{CampaignEvent, WarheadEffects};
use rera21_sim::combat::debris::Blast;

const KIND_INFANTRY: u8 = 0;
const KIND_BUILDING: u8 = 2;
const SIDE_PLAYER: u8 = 0;

fn c4_warhead(rules: Option<&Rules>) -> Option<&WarheadProfile> {
    rules.and_then(|r| r.warhead(&r.general.combat.c4_warhead))
}

/// Without a configured warhead, apply absolute damage at the point.
fn scripted_blast(warhead: Option<&WarheadProfile>, damage: i32) -> (Blast, WarheadEffects) {
    let mut blast = Blast {
        damage,
        verses: [1000; 11],
        edge_1000: 1000,
        affects_allies: true,
        infantry_death: 1,
        ..Blast::default()
    };
    let Some(warhead) = warhead else {
        return (blast, WarheadEffects::default());
    };
    for (v, &value) in blast.verses.iter_mut().zip(&warhead.verses) {
        *v = value;
    }
    blast.infantry_death = warhead.infantry_death;
    blast.spread_256 = warhead.spread_256;
    blast.edge_1000 = warhead.edge_1000;
    blast.wall = warhead.wall;
    blast.wall_absolute = warhead.wall_absolute_destroyer;
    blast.wood = warhead.wood;
    (blast, super::bindings::warhead_effects(warhead))
}

/// Disjoint live state borrowed for the duration of one trigger walk.
pub(super) struct ActionPass<'a> {
    pub sales: &'a mut Vec<Sale>,
    pub harvest: &'a mut super::Harvest,
    pub battle: &'a mut Battle,
    pub rules: Option<&'a mut Rules>,
    pub meta: &'a mut HashMap<u32, UnitMeta>,
    pub next_id: &'a mut u32,
    pub registered: &'a mut HashSet<u32>,
    pub support: &'a mut Support,
    pub bindings: &'a mut super::bindings::SessionBindings,
    pub factory: &'a mut super::Factory,
}

#[derive(Default)]
pub(super) struct Changes {
    pub reveal: Vec<u32>,
    pub arrivals: bool,
    sea_entries: super::reinforcement::SeaEntries,
}

impl ActionPass<'_> {
    pub fn advance(&mut self, mission: &mut Mission, changes: &mut Changes) {
        let tick = self.battle.tick_count();
        if let Some(rules) = self.rules.as_deref() {
            super::houses::sample_capacity(mission, self.battle, rules, self.meta);
        }
        mission.advance_with(
            tick,
            self,
            |host, m, arrivals| host.commit(m, arrivals, changes),
            Self::deliver_production,
        );
        while let Some(owner) = mission.houses.take_fire_sale(tick) {
            let ids = house_building_targets(self.battle, mission, &owner);
            start_sales(
                self.battle,
                self.rules.as_deref(),
                self.meta,
                mission,
                self.sales,
                ids,
                SaleOrder::FireSale,
            );
            send_house_hunt(
                self.battle,
                self.rules.as_deref(),
                self.meta,
                self.harvest,
                mission,
                &owner,
            );
        }
        // Houses choose the next jobs after receiving this step's events.
        let first = *self.next_id;
        construction::update(
            self.battle,
            self.rules.as_deref(),
            self.meta,
            self.next_id,
            mission,
            self.registered,
        );
        self.bind_new_units(first);
    }

    fn deliver_production(&mut self, mission: &mut Mission) {
        let Some(rules) = self.rules.as_deref() else {
            return;
        };
        let first = *self.next_id;
        let tick = self.battle.tick_count();
        construction::deliver_products(
            &mut LiveBattle::new(self.battle, rules, self.meta, self.next_id),
            &mut MissionHouses {
                mission,
                registered: self.registered,
            },
            self.factory,
            tick,
        );
        self.bind_new_units(first);
    }

    fn bind_new_units(&mut self, first: u32) {
        if first < *self.next_id && self.bindings.is_live() {
            let start = self.battle.units().partition_point(|unit| unit.id < first);
            for index in start..self.battle.units().len() {
                let id = self.battle.units()[index].id;
                self.bindings
                    .bind_unit(self.battle, self.rules.as_deref(), self.meta, id);
            }
        }
    }

    pub fn discover(&mut self, mission: &mut Mission, changes: &mut Changes) -> bool {
        mission.deliver_discovery(self.battle.tick_count(), &mut |m, arrivals| {
            self.commit(m, arrivals, changes)
        })
    }

    fn commit(
        &mut self,
        mission: &mut Mission,
        arrivals: &mut Vec<Arrival>,
        changes: &mut Changes,
    ) {
        mission.roll_delays(self.battle);
        let prior_events = self.battle.campaign_events().len();
        let prior_health = self.battle.pending_health_changes().len();
        let refresh = !arrivals.is_empty() || mission.roster_effect_pending();
        let first = *self.next_id;
        let tech_changed = apply_with_sales(
            self.sales,
            self.harvest,
            self.battle,
            self.rules.as_deref_mut(),
            self.meta,
            self.next_id,
            mission,
            self.registered,
            self.support,
        );
        // Structure actions can create both a site and its unit before
        // reinforcements arrive. Bind the new roster entries exactly once.
        if *self.next_id > first {
            self.bind_new_units(first);
            let units = self.battle.units();
            let start = units.partition_point(|u| u.id < first);
            changes.reveal.extend(units[start..].iter().map(|u| u.id));
        }
        if tech_changed && let Some(rules) = self.rules.as_deref() {
            self.factory
                .refresh_after_tech_change(self.battle, rules, self.meta);
        }
        changes.reveal.extend(
            self.battle.campaign_events()[prior_events..]
                .iter()
                .filter_map(|e| match *e {
                    CampaignEvent::OwnerChanged { id } => Some(id),
                    _ => None,
                }),
        );
        if !arrivals.is_empty() {
            let max_before = self.battle.units().last().map_or(0, |u| u.id);
            let mut bare = None;
            let known = self
                .rules
                .as_deref()
                .unwrap_or_else(|| &*bare.insert(Rules::default()));
            super::spawn_bound_arrivals(
                &mut LiveBattle::new(self.battle, known, self.meta, self.next_id),
                Some(MissionHouses {
                    mission,
                    registered: self.registered,
                }),
                self.support,
                self.bindings,
                std::mem::take(arrivals),
                &mut changes.sea_entries,
            );
            let units = self.battle.units();
            let first = units.partition_point(|u| u.id <= max_before);
            changes.reveal.extend(units[first..].iter().map(|u| u.id));
            changes.arrivals = true;
        }
        mission.withhold_from_running_tag(self.battle, prior_events, prior_health);
        if refresh {
            mission.refresh_roster(self.battle, self.registered, self.rules.as_deref(), |id| {
                self.meta.get(&id)?.type_id.as_deref()
            });
        }
    }
}

#[cfg(test)]
fn apply(
    battle: &mut Battle,
    rules: Option<&mut Rules>,
    meta: &mut HashMap<u32, UnitMeta>,
    next_id: &mut u32,
    mission: &mut Mission,
    registered: &mut HashSet<u32>,
    support: &mut Support,
) -> bool {
    apply_with_sales(
        &mut Vec::new(),
        &mut super::Harvest::new(&[]),
        battle,
        rules,
        meta,
        next_id,
        mission,
        registered,
        support,
    )
}

/// Drain and apply queued mission effects in order.
/// Returns true when at least one action-106 tech level actually changed.
#[allow(clippy::too_many_arguments)]
fn apply_with_sales(
    sales: &mut Vec<Sale>,
    harvest: &mut super::Harvest,
    battle: &mut Battle,
    mut rules: Option<&mut Rules>,
    meta: &mut HashMap<u32, UnitMeta>,
    next_id: &mut u32,
    mission: &mut Mission,
    registered: &mut HashSet<u32>,
    support: &mut Support,
) -> bool {
    let mut tech_changed = false;
    let effects = mission.drain_effects();
    for effect in effects {
        match effect {
            WorldEffect::Destroy(mut ids) => {
                // A tag stays on a passenger, but action 32 visits only objects on the map.
                ids.retain(|&id| {
                    super::unit_by_sorted_id(battle.units(), id)
                        .is_some_and(|unit| !unit.in_parasite_limbo())
                });
                let death = c4_warhead(rules.as_deref()).map_or(1, |wh| wh.infantry_death);
                battle.scenario_destroy_with(&ids, death);
            }
            WorldEffect::Transfer { ids, owner, side } => {
                finish_transfer(battle, mission, registered, &ids, &owner, side);
            }
            WorldEffect::Purge { owner, kind } => {
                let ids = purge_targets(battle, rules.as_deref(), meta, mission, &owner, kind);
                let death = c4_warhead(rules.as_deref()).map_or(1, |wh| wh.infantry_death);
                battle.scenario_destroy_with(&ids, death);
            }
            WorldEffect::TransferHouse { from, owner, side } => {
                let ids = house_targets(battle, mission, &from);
                finish_transfer(battle, mission, registered, &ids, &owner, side);
            }
            WorldEffect::Damage { x, y, amount } => {
                let (blast, effects) = scripted_blast(c4_warhead(rules.as_deref()), amount);
                battle.scenario_blast(x, y, blast, effects);
            }
            WorldEffect::Create {
                type_id,
                owner,
                side,
                x,
                y,
            } => {
                if let Some(rules) = rules.as_deref() {
                    let live = &mut LiveBattle::new(battle, rules, meta, next_id);
                    let houses = &mut MissionHouses {
                        mission,
                        registered,
                    };
                    create_building(
                        live,
                        houses,
                        &type_id,
                        &owner,
                        side,
                        (x, y),
                        BuildingPlacement::Trigger,
                    );
                }
            }
            WorldEffect::Teleport { owner, x, y } => {
                // A flying vehicle is still a vehicle. Pad aircraft belong to
                // a different roster even when parked at ground level.
                let moved = battle.scenario_teleport(x, y, support.chrono_recovery(), |id| {
                    mission.owns(id, &owner)
                        && !rules.as_deref().is_some_and(|r| {
                            meta.get(&id)
                                .and_then(|m| m.type_id.as_deref())
                                .and_then(|name| r.get(name))
                                .is_some_and(|t| r.aircraft_type(t.index))
                        })
                });
                mission.detach_orders(&moved);
            }
            WorldEffect::Restore { owner, side } => {
                restore_bases(
                    battle,
                    rules.as_deref(),
                    meta,
                    next_id,
                    &mut MissionHouses {
                        mission,
                        registered,
                    },
                    &owner,
                    side,
                );
            }
            WorldEffect::Wake(ids) => {
                // Action 81: only the tagged ids; sim leaves unrelated units alone.
                battle.scenario_wake(&ids);
            }
            WorldEffect::Hunt { owner } => {
                send_house_hunt(battle, rules.as_deref(), meta, harvest, mission, &owner);
            }
            WorldEffect::Sell(ids) => {
                start_sales(
                    battle,
                    rules.as_deref(),
                    meta,
                    mission,
                    sales,
                    ids,
                    SaleOrder::Tagged,
                );
            }
            WorldEffect::FireSale { owner } => {
                mission.houses.request_fire_sale(owner);
            }
            WorldEffect::Evict(ids) => {
                // Action 111: evacuate only; never sell or grant credits.
                let _ = battle.scenario_evict(&ids);
            }
            WorldEffect::SetObjectTechLevel { type_id, level } => {
                // Unknown / missing rules → consume effect, no invent, no tech_changed.
                if let Some(rules) = rules.as_deref_mut()
                    && rules.set_object_tech_level(&type_id, level)
                {
                    tech_changed = true;
                }
            }
            WorldEffect::SuperWeaponCharge {
                kind,
                rule_index,
                value,
                side,
                house,
            } => {
                support.apply_charge_action(kind, rule_index, value, (side, house));
            }
            WorldEffect::TurnPower { ids, on } => {
                // Actions 61 / 62: per-building poweredTrait.setTurnedOn.
                let _ = battle.set_buildings_turned_on(&ids, on);
            }
            WorldEffect::AddSuperWeapon {
                rule_index,
                side,
                house,
                one_time,
            } => {
                let _ = support.gift_by_index((side, house), rule_index, one_time);
            }
            WorldEffect::DetonateWarhead { weapon_id, x, y } => {
                // Action 42: P2 is WeaponTypes ordinal → weapon.damage + warhead verses.
                detonate_warhead_action(battle, rules.as_deref(), weapon_id, x, y);
            }
            WorldEffect::Lightning { x, y } => support.lightning_at(battle, x, y),
            WorldEffect::Strike {
                kind,
                side,
                house,
                x,
                y,
            } => {
                if let Some(rules) = rules.as_deref() {
                    let live = &mut LiveBattle::new(battle, rules, meta, next_id);
                    apply_strike(support, live, kind, (side, house), x, y);
                }
            }
            WorldEffect::CreateCrate { crate_type, x, y } => {
                // Action 108: spawn powerup crate at waypoint cell (no regen in campaign).
                let ty = if crate_type < 0 {
                    u32::MAX
                } else {
                    crate_type as u32
                };
                let _ = field::spawn_crate_action(battle, ty, x, y, false);
            }
            WorldEffect::Cheer { owner } => {
                let ids = house_units(battle, mission, &owner, |kind| kind == KIND_INFANTRY);
                battle.cheer(&ids);
            }
            WorldEffect::Alliance { owner, other, form } => {
                if let (Some(a), Some(b)) = (mission.house_slot(&owner), mission.house_slot(&other))
                {
                    battle.set_house_alliance(a, b, form);
                } else {
                    let from = mission.house_effect_side(&owner);
                    let to = mission.house_effect_side(&other);
                    let _ = battle.set_campaign_alliance(from, to, form);
                }
            }
            WorldEffect::IonStorm {
                active,
                duration,
                side,
            } => {
                // Duration latched on Mission. Lighting snaps like MapLightingTrait.setLighting —
                // not ambient-step retint timing (71–73 / 142–144).
                let _ = (duration, side, &support);
                mission.apply_ion_storm_lighting(active, battle);
            }
            WorldEffect::Particles { system, x, y } => match system {
                Some(id) => battle.start_scenario_smoke(id, x, y),
                None => {
                    battle.stop_cell_smoke(x, y);
                    harvest.stop_cell_smoke(x, y);
                }
            },
            WorldEffect::ClearSmudges => {
                // Action 118: remove every map smudge / residue mark.
                battle.field_clear_smudges();
            }
        }
    }
    tech_changed
}

/// Action 42: resolve WeaponTypes ordinal → weapon damage + warhead verses / spread.
/// Skip an unknown weapon or warhead.
fn detonate_warhead_action(
    battle: &mut Battle,
    rules: Option<&Rules>,
    weapon_id: i32,
    x: i32,
    y: i32,
) {
    let Some(rules) = rules else {
        return;
    };
    let Some((damage, wh)) = rules.weapon_by_ordinal(weapon_id) else {
        return;
    };
    let (blast, effects) = scripted_blast(Some(wh), damage);
    battle.scenario_detonate(x, y, blast, effects);
}

/// Map trigger strike actions onto Support force-cast (bypasses charge / ownership).
/// Baseline IronCurtainAt / Nuke / LightningStrike call `activateEffect(..., true)`.
fn apply_strike(
    support: &mut Support,
    live: &mut LiveBattle<'_>,
    kind: u32,
    owner: (u8, Option<u32>),
    x: i32,
    y: i32,
) {
    for key in strike_aliases(kind) {
        if support.force_activate(owner, key, x, y, live) {
            return;
        }
    }
}

fn strike_aliases(kind: u32) -> &'static [&'static str] {
    match kind {
        // IronCurtainAt
        109 => &["IronCurtain", "IRONCURTAIN", "IronCurtainSpecial"],
        // NukeStrike
        95 => &["Nuke", "MultiMissile", "NukeDummy", "NuclearMissile"],
        // LightningStorm
        102 => &["LightningStorm", "Lightning", "WeatherStorm"],
        _ => &[],
    }
}

/// House orders follow current control. The census retains the permanent
/// owner so a released unit can resume its former duties.
fn house_units(
    battle: &Battle,
    mission: &Mission,
    owner: &str,
    wanted: impl Fn(u8) -> bool,
) -> Vec<u32> {
    let mut ids = Vec::new();
    let Some(house) = mission.house_slot(owner) else {
        return ids;
    };
    for (index, unit) in battle.units().iter().enumerate() {
        if !unit.has_combat_position() || !wanted(unit.kind) {
            continue;
        }
        if battle
            .mission_house_at(index)
            .map_or_else(|| mission.owns(unit.id, owner), |current| current == house)
        {
            ids.push(unit.id);
        }
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn send_house_hunt(
    battle: &mut Battle,
    rules: Option<&Rules>,
    meta: &mut HashMap<u32, UnitMeta>,
    harvest: &mut super::Harvest,
    mission: &mut Mission,
    owner: &str,
) {
    let ids = house_units(battle, mission, owner, |kind| kind != KIND_BUILDING);
    mission.detach_orders(&ids);
    dispatch_hunt(battle, rules, meta, harvest, ids, mission.hunt_center);
}

/// Placed orders and house-wide orders share the same destination and
/// deployment rules. Only the latter detach existing team assignments.
pub(super) fn dispatch_hunt(
    battle: &mut Battle,
    rules: Option<&Rules>,
    meta: &mut HashMap<u32, UnitMeta>,
    harvest: &mut super::Harvest,
    mut ids: Vec<u32>,
    center: Option<(i32, i32)>,
) {
    if ids.is_empty() {
        return;
    }
    let tick = battle.tick_count();
    let base = rules.and_then(|rules| {
        ids.retain(|&id| {
            let Some(unit) = super::unit_by_sorted_id(battle.units(), id) else {
                return false;
            };
            let side = unit.side;
            if side == SIDE_PLAYER
                || battle.is_controlled(id)
                || !super::techno_for(meta, rules, id)
                    .and_then(|t| rules.get(&t.deploys_into))
                    .is_some_and(|t| t.construction_yard)
            {
                return true;
            }
            battle.script_stop(side, &[id]);
            super::deploy::deploy_ai_vehicle(battle, rules, meta, side, id);
            false
        });
        // A live yard authorizes the trip, but the destination is the
        // weighted centre of the whole base, not the primary yard.
        let (_, yard) = battle.units_on_side(SIDE_PLAYER).find(|(_, u)| {
            u.hp > 0
                && u.kind == KIND_BUILDING
                && super::techno_for(meta, rules, u.id).is_some_and(|t| t.construction_yard)
        })?;
        battle
            .base_center_cell(SIDE_PLAYER)
            .or(center)
            .or(Some((yard.x, yard.y)))
    });
    harvest.interrupt_ordered(battle.scenario_hunt_at(&ids, base), tick);
}

/// On-map living buildings registered to `owner` (action 9 / FireSale).
fn house_building_targets(battle: &Battle, mission: &Mission, owner: &str) -> Vec<u32> {
    let mut ids = Vec::new();
    for unit in battle.units() {
        if unit.hp <= 0 || unit.kind != KIND_BUILDING {
            continue;
        }
        if mission.owns(unit.id, owner) {
            ids.push(unit.id);
        }
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn start_sales(
    battle: &mut Battle,
    rules: Option<&Rules>,
    meta: &mut HashMap<u32, UnitMeta>,
    mission: &mut Mission,
    sales: &mut Vec<Sale>,
    mut ids: Vec<u32>,
    order: SaleOrder,
) {
    ids.sort_unstable();
    ids.dedup();
    ids.retain(|&id| {
        let Some(t) = rules.and_then(|r| super::techno_for(meta, r, id)) else {
            return true;
        };
        // Catalogs without either a reverse animation or a crew can settle immediately.
        if t.construction.is_none()
            && !rules
                .and_then(|r| r.abilities(t.index))
                .is_some_and(|a| a.crewed)
        {
            return true;
        }
        if battle.buildup(id).is_none()
            && !battle.is_temporary_garrison(id)
            && !battle.is_controlled(id)
            && let Some(order) = Sale::begin(battle, id, t, order)
        {
            sales.push(order);
        }
        false
    });
    finish_sale(battle, rules, meta, mission, &ids);
}

/// Capture ownership before removal and refund only successfully sold buildings.
pub(super) fn finish_sale(
    battle: &mut Battle,
    rules: Option<&Rules>,
    meta: &mut HashMap<u32, UnitMeta>,
    mission: &mut Mission,
    ids: &[u32],
) {
    if ids.is_empty() {
        return;
    }
    let mut quotes = Vec::new();
    if let Some(rules) = rules {
        for &id in ids {
            let Some(u) = super::unit_by_sorted_id(battle.units(), id) else {
                continue;
            };
            let Some(t) = super::techno_for(meta, rules, id) else {
                continue;
            };
            let (plan, country) = battle
                .mission_house(id)
                .and_then(|slot| mission.houses.sale_account(slot))
                .unzip();
            let prices = factory::PriceBook::for_country(rules, country);
            let local = u.side == SIDE_PLAYER;
            let amount = if t.wall {
                0
            } else {
                prices.refund(rules, t, local)
            };
            quotes.push((id, local, plan, amount));
        }
    }
    quotes.sort_unstable_by_key(|q| q.0);
    for id in battle.scenario_sell(ids) {
        if let Ok(i) = quotes.binary_search_by_key(&id, |q| q.0) {
            let (_, local, plan, amount) = quotes[i];
            if local {
                battle.grant(amount);
            } else if let Some(plan) = plan.and_then(|i| mission.plans.get_mut(i)) {
                plan.credits = plan.credits.saturating_add(amount);
            }
        }
        battle.record_campaign_event(CampaignEvent::Sold { id });
        mission.forget_sale(id);
        meta.remove(&id);
    }
}

fn finish_transfer(
    battle: &mut Battle,
    mission: &mut Mission,
    registered: &mut HashSet<u32>,
    ids: &[u32],
    owner: &str,
    side: u8,
) {
    let transferred = battle.scenario_transfer_to_house(ids, side, mission.house_slot(owner));
    if !owner.is_empty() {
        for &id in &transferred {
            // Permanent house flip only; unknown / same house / empty skip the event.
            if mission.known_owner_differs(id, owner) {
                battle.record_campaign_event(CampaignEvent::OwnerChanged { id });
            }
            mission.bind_battle_owner(battle, id, owner);
            registered.insert(id);
        }
    }
    mission.detach_orders(&transferred);
}

fn purge_targets(
    battle: &Battle,
    rules: Option<&Rules>,
    meta: &HashMap<u32, UnitMeta>,
    mission: &Mission,
    owner: &str,
    kind: u32,
) -> Vec<u32> {
    let mut ids = Vec::new();
    for unit in battle.units() {
        if unit.hp <= 0
            || (kind != 119 && unit.in_parasite_limbo())
            || !mission.owns(unit.id, owner)
        {
            continue;
        }
        if purge_match(unit, rules, meta, kind) {
            ids.push(unit.id);
        }
    }
    // Scope 119 includes limbo passengers; other scopes stay on-map only.
    if kind == 119 {
        for (_, unit) in battle.passengers() {
            if unit.hp <= 0 || !mission.owns(unit.id, owner) {
                continue;
            }
            if purge_match(unit, rules, meta, kind) {
                ids.push(unit.id);
            }
        }
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn house_targets(battle: &Battle, mission: &Mission, from: &str) -> Vec<u32> {
    let mut ids = Vec::new();
    for unit in battle.units() {
        if unit.hp > 0 && mission.owns(unit.id, from) {
            ids.push(unit.id);
        }
    }
    for (_, unit) in battle.passengers() {
        if unit.hp > 0 && mission.owns(unit.id, from) {
            ids.push(unit.id);
        }
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn purge_match(
    unit: &Unit,
    rules: Option<&Rules>,
    meta: &HashMap<u32, UnitMeta>,
    kind: u32,
) -> bool {
    let building = unit.kind == KIND_BUILDING;
    let naval = is_naval(unit.id, rules, meta);
    match kind {
        119 => true,
        120 => building,
        121 => !building && !naval,
        122 => !building && naval,
        _ => false,
    }
}

fn is_naval(id: u32, rules: Option<&Rules>, meta: &HashMap<u32, UnitMeta>) -> bool {
    let Some(tid) = meta.get(&id).and_then(|m| m.type_id.as_deref()) else {
        return false;
    };
    rules
        .and_then(|rules| rules.get(tid))
        .is_some_and(|techno| techno.naval.naval)
}

/// Heal same-side same-type bases in place; rebuild only when the anchor is clear.
fn restore_bases(
    battle: &mut Battle,
    rules: Option<&Rules>,
    meta: &mut HashMap<u32, UnitMeta>,
    next_id: &mut u32,
    houses: &mut MissionHouses<'_>,
    owner: &str,
    side: u8,
) {
    for (type_id, x, y) in houses.mission.starting_bases(owner) {
        let resident = battle
            .units()
            .iter()
            .find(|u| u.hp > 0 && u.kind == KIND_BUILDING && u.x == x && u.y == y)
            .map(|u| (u.id, u.side));
        if let Some((id, unit_side)) = resident {
            let same_type = meta
                .get(&id)
                .and_then(|m| m.type_id.as_deref())
                .is_some_and(|tid| tid.eq_ignore_ascii_case(&type_id));
            if unit_side == side && same_type && houses.mission.owns(id, owner) {
                let _ = battle.scenario_heal_base(id);
            }
            continue;
        }
        if let Some(rules) = rules {
            let live = &mut LiveBattle::new(battle, rules, meta, next_id);
            create_building(
                live,
                houses,
                &type_id,
                owner,
                side,
                (x, y),
                BuildingPlacement::Constructed,
            );
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum BuildingPlacement {
    Constructed,
    Trigger,
}

pub(super) fn create_building(
    live: &mut LiveBattle<'_>,
    houses: &mut MissionHouses<'_>,
    type_id: &str,
    owner: &str,
    side: u8,
    (x, y): (i32, i32),
    placement: BuildingPlacement,
) -> Option<u32> {
    let rules = live.rules;
    let techno = rules.get(type_id)?;
    if techno.kind != KIND_BUILDING {
        return None;
    }
    let (w, h) = factory::techno_foundation(techno);
    let mut id = *live.next_id;
    if !advance_next_id(live.battle, live.meta, &mut id) {
        return None;
    }
    let hp = techno.strength.max(1);
    let unit = Unit {
        id,
        side,
        x,
        y,
        hp,
        kind: KIND_BUILDING,
    };
    match placement {
        BuildingPlacement::Trigger => {
            if !live.battle.create_scenario_structure(unit, w, h) {
                return None;
            }
        }
        BuildingPlacement::Constructed => {
            if !live.battle.can_build(x, y, w, h) || !live.battle.reinforce_as(unit, 0) {
                return None;
            }
            let placed = live.battle.units().last();
            if placed.is_none_or(|u| u.id != id || u.x != x || u.y != y)
                || !live.battle.place_structure(id, w, h)
            {
                // Roll back without firing a death weapon or reporting a loss.
                let _ = live.battle.scenario_sell(&[id]);
                return None;
            }
        }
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
    houses.assign(live.battle, id, owner);
    *live.next_id = id.saturating_add(1);
    if matches!(placement, BuildingPlacement::Trigger) {
        // A script creates a fresh site without a production order or
        // the map's per-structure permission for computer repairs.
        live.battle.disable_computer_repair(id);
        super::construction::Placement::Scenario.begin(live.battle, id, rules, techno);
        // Scripted placement opens the site immediately. Its grant is due
        // now, even while its body is still being built.
        if factory::free_unit_for(rules, type_id).is_some() {
            construction::grant_unit(live, houses, id, side);
        }
    }
    Some(id)
}

impl super::BattleSession {
    /// Select the panic strip for a visible, living infantryman reacting to
    /// fear or to a script. Hidden actors never expose this action.
    pub fn unit_panicked(&self, id: u32) -> bool {
        let Some(battle) = self.battle.as_ref() else {
            return false;
        };
        let Some(unit) = super::unit_by_sorted_id(battle.units(), id) else {
            return false;
        };
        if unit.hp <= 0 {
            return false;
        }
        if !super::unit_visible(unit, self.vision.as_ref(), battle) {
            return false;
        }
        battle.panic_animation(id)
    }

    /// Visible attack sequence, including the recovery cels after release.
    pub fn infantry_fire_stage(&self, id: u32) -> Option<u16> {
        self.infantry_fire_pose(id).map(|pose| pose.0)
    }

    /// Current stage, weapon slot and stance for a visible infantry attack.
    pub fn infantry_fire_pose(&self, id: u32) -> Option<(u16, u8, bool)> {
        let battle = self.battle.as_ref()?;
        let stage = battle.infantry_fire_pose(id)?;
        let unit = super::unit_by_sorted_id(battle.units(), id)?;
        (unit.kind == KIND_INFANTRY
            && unit.hp > 0
            && super::unit_visible(unit, self.vision.as_ref(), battle))
        .then_some(stage)
    }

    pub fn infantry_posture(&self, id: u32) -> Option<(bool, u32)> {
        let battle = self.battle.as_ref()?;
        let posture = battle.infantry_posture(id)?;
        let unit = super::unit_by_sorted_id(battle.units(), id)?;
        super::unit_visible(unit, self.vision.as_ref(), battle).then_some(posture)
    }

    /// Rotor and landing transitions use the same visibility gate as other unit poses.
    pub fn rotor_pose(&self, id: u32) -> Option<(u32, Option<(bool, u32)>)> {
        let battle = self.battle.as_ref()?;
        let state = battle.rotor_pose(id)?;
        let unit = super::unit_by_sorted_id(battle.units(), id)?;
        super::unit_visible(unit, self.vision.as_ref(), battle).then_some(state)
    }

    /// Living, visible infantry deploy / undeploy age for native sprites.
    ///
    /// Probes sim `Battle::infantry_stance` first so never-swapped ids exit after
    /// one lookup; living / kind gates stay inside sim, then this session still
    /// withholds fogged ids. Includes undeploy transitions (`deployed == false`)
    /// after a successful swap; never-swapped units stay `None`.
    pub fn infantry_stance(&self, id: u32) -> Option<super::InfantryStance> {
        let battle = self.battle.as_ref()?;
        let stance = battle.infantry_stance(id)?;
        let unit = super::unit_by_sorted_id(battle.units(), id)?;
        if unit.hp <= 0 {
            return None;
        }
        if !super::unit_visible(unit, self.vision.as_ref(), battle) {
            return None;
        }
        Some(stance)
    }
}

#[cfg(test)]
mod teleport_tests;

#[cfg(test)]
mod scripted_loss_tests;

#[cfg(test)]
mod unit_panicked_tests;

#[cfg(test)]
mod infantry_stance_tests;

#[cfg(test)]
mod set_object_tech_level_tests;

#[cfg(test)]
mod superweapon_charge_apply_tests;

#[cfg(test)]
mod campaign_owner_sale_tests;

#[cfg(test)]
mod lightning_tests;

#[cfg(test)]
mod cheer_tests;
