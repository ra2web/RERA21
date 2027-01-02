//! Support / superweapon catalog: charge, grant, activate, and effect drive.
//! Paradrop flights stay in [`flights`]; other SW effects live under powers/*.

mod automatic;
mod chrono;
mod flights;
mod nuclear;
mod powers;
pub use nuclear::NuclearSample;
mod strikes;
mod weather;

use std::collections::{BTreeMap, HashMap, HashSet};

use rera21_sim::battle::{Battle, KIND_BASE, SIDE_ALLY, SIDE_ENEMY, SIDE_PLAYER};
use serde::Serialize;

use self::chrono::{ChronoEffect, ChronoGlobals};
use self::flights::Flights;
use self::nuclear::launch_silo;
use self::powers::{PowerGlobals, Powers};
pub use powers::PowerKind;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum PowerCue {
    Ready(PowerKind),
    /// The target warning belongs to acceptance, not to the silo animation.
    MissileWarning {
        x: i32,
        y: i32,
    },
    Detected {
        list_index: u32,
    },
}
use self::strikes::{
    ForceShieldEffect, GeneticEffect, IronCurtainEffect, NukeEffect, PsychicDominatorEffect,
    PsychicRevealEffect, SpyPlaneEffect, StrikeGlobals,
};
use self::weather::{LightningEffect, WeatherGlobals};
use super::UnitMeta;
use super::live::LiveBattle;
use crate::rules::{
    Rules, Sections, clamp_name, eq_key, parse_bool, parse_i32_floor, parse_ini_i32, parse_number,
};

pub(crate) use self::powers::SkyOverlay;

/// In-flight paradrop descent markers for the battle snapshot ABI.
pub use flights::DescentView;
/// Running non-paradrop effect snapshot rows.
#[cfg(test)]
use powers::EffectView;

/// `RechargeTime` minutes → ticks (`60 * 15`).
const TICKS_PER_MINUTE: u32 = 900;
/// Scratch cap for allocation-free building-id lookup. Longer ids compare in place.
const GRANT_KEY_CAP: usize = 256;

/// One HUD / snapshot entry for an owned paradrop support power.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct SupportView {
    pub key: String,
    pub kind: &'static str,
    pub icon: String,
    pub remaining: u32,
    pub total: u32,
    pub ready: bool,
    pub paused: bool,
}

#[derive(Clone, Debug)]
struct WeaponDef {
    key: String,
    icon: String,
    /// Rules `RechargeTime` minutes → ticks (before trigger override).
    total: u32,
    /// Sequential index in `SuperWeaponTypes` (gaps from skipped names still count).
    rules_index: u32,
    is_powered: bool,
    auxiliary: Option<String>,
    alert_defenders: bool,
    show_timer: bool,
    kind: PowerKind,
    missile: Option<std::sync::Arc<nuclear::MissileRules>>,
    /// Authored tactical display parameters only, never part of simulation damage.
    range: f32,
    line_multiplier: u32,
}

#[derive(Clone, Debug)]
struct Charge {
    /// The mission house that owns the granting building.
    house: Option<u32>,
    order: u64,
    remaining: u32,
    ready: bool,
    paused: bool,
    /// Baseline `chargeTimerRunning`: action 129 restarts even while power-held.
    timer: bool,
    /// The timer has never run. No weapon can start its first charge while the
    /// house is short of power, not even one with `IsPowered=no`.
    fresh: bool,
}

/// Result of a team requesting one of its own support powers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TeamSuperStep {
    Fired,
    Waiting,
    Skipped,
}

/// Charge snapshot for TeamType IronCurtain / ChronoAttack gates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct TeamSuperGate {
    pub present: bool,
    pub ready: bool,
    pub nearly: bool,
}

/// Campaign computers sharing a tactical side have separate power grids,
/// charges and scripts. Local input and skirmish seats address their side.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct PowerOwner {
    pub(super) side: u8,
    pub(super) house: Option<u32>,
}

impl From<u8> for PowerOwner {
    fn from(side: u8) -> Self {
        Self { side, house: None }
    }
}

impl From<(u8, Option<u32>)> for PowerOwner {
    fn from((side, house): (u8, Option<u32>)) -> Self {
        Self {
            side,
            house: house.filter(|_| side != SIDE_PLAYER),
        }
    }
}

/// A power held by a house in this step.
#[derive(Clone, Copy)]
struct Grant {
    key: (PowerOwner, usize),
    house: Option<u32>,
    /// Power state of that house, where it is known apart from its side.
    online: Option<bool>,
}

struct Housing {
    key: (PowerOwner, usize),
    limit: u32,
    open: bool,
    transition: Option<u32>,
    present: bool,
}

/// One exposure. Coordinates use the ground cell and height above that cell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Scan {
    pub side: u8,
    pub x: i32,
    pub y: i32,
    pub radius: i32,
    pub height: i32,
}

/// Per-session support powers. `sync` owns grants; `tick` charges + effects.
#[derive(Default)]
pub(crate) struct Support {
    human_side: u8,
    /// Notification recipient, independent of the current command issuer.
    pub(super) viewer: u8,
    /// `SuperWeaponTypes` order among accepted weapons.
    catalog: Vec<WeaponDef>,
    /// Lowercased weapon id → catalog index.
    by_id: HashMap<String, usize>,
    /// Rules-list index → catalog index.
    by_rule: HashMap<u32, usize>,
    /// Indices that have a rules section (actions 129/132/133 resolve against these).
    known_rules: HashSet<u32>,
    /// Trigger 132/133 overlays keyed by `(owner, rules_index)`.
    /// Baseline: each House owns its own SuperWeapon.rechargeTimeOverride.
    overrides: BTreeMap<(PowerOwner, u32), u32>,
    /// Gifted / scripted ownership without a mounting building: `(owner, catalog_idx)`.
    /// `true` = one-time (ready immediately; removed after fire).
    gifts: BTreeMap<(PowerOwner, usize), bool>,
    /// Lowercased building type → catalog indices from SuperWeapon / SuperWeapon2.
    building_grants: HashMap<String, Vec<usize>>,
    /// A captured airfield supplies the squad of its current owner.
    squad_faction: HashMap<u8, u8>,
    house_faction: HashMap<u32, u8>,
    /// Owned charges keyed by `(owner, catalog_index)` (BTree → stable order).
    owned: BTreeMap<(PowerOwner, usize), Charge>,
    flights: Flights,
    powers: Powers,
    globals: PowerGlobals,
    /// Lowercased building id → NukeSilo.
    nuke_silos: HashMap<String, bool>,
    /// Lowercased type id → MissileSpawn.
    missile_spawn: HashMap<String, bool>,
    warhead_intro_ticks: u32,
    primary_hosts: HashMap<String, (usize, Option<u32>)>,
    completed_hosts: HashSet<u32>,
    live_hosts: HashSet<u32>,
    initialized: bool,
    strategy: automatic::Strategy,
    grant_order: u64,
    pub(super) cues: Vec<PowerCue>,
    housings: BTreeMap<u32, Housing>,
    /// ChronoSphere source pending a ChronoWarp / second click: (catalog_idx, x, y, side).
    pub(super) pending_chrono: Option<(usize, i32, i32, PowerOwner)>,
    /// Catalog index of ChronoWarp (post-click), if any.
    chrono_warp_idx: Option<usize>,
    /// Sorted distinct grants, reused across ticks in side and catalog order.
    sync_granted: Vec<Grant>,
    /// See [`Self::newly_granted`].
    granted: bool,
    /// General.AIMinorSuperReadyPercent (0..=1 millipercent as 0..=1000). Default 120.
    minor_super_ready_1000: u32,
    /// CombatDamage.IronCurtainDuration ticks for script fallback clocks.
    iron_frames: u32,
}

/// Public tactical clocks. A hidden ability never exposes its cooldown.
pub struct TacticalClock<'a> {
    pub side: u8,
    /// The mission house whose color the line takes.
    pub house: Option<u32>,
    pub order: u64,
    pub weapon: Option<&'a str>,
    pub remaining: u32,
}

impl super::BattleSession {
    pub fn tactical_clocks(&self) -> impl Iterator<Item = TacticalClock<'_>> {
        let support = &self.support;
        let powers = support
            .owned
            .iter()
            .filter_map(move |(&(owner, idx), charge)| {
                let def = &support.catalog[idx];
                if !def.show_timer
                    || (self.mission.is_some()
                        && charge.paused
                        && charge.remaining == support.full_total(owner, idx))
                {
                    return None;
                }
                Some(TacticalClock {
                    side: self.view_side(owner.side),
                    house: charge.house,
                    order: charge.order,
                    weapon: Some(&def.key),
                    remaining: charge.remaining,
                })
            });
        let outages = std::iter::once((SIDE_PLAYER, self.factory.blackout_frames()))
            .chain(
                self.humans
                    .iter()
                    .map(|(&side, human)| (side, human.factory.blackout_frames())),
            )
            .chain(
                self.opponents
                    .iter()
                    .map(|o| (o.side(), o.blackout_frames())),
            )
            .filter(|&(_, remaining)| remaining > 0)
            .map(|(side, remaining)| TacticalClock {
                side,
                house: None,
                order: u64::MAX,
                weapon: None,
                remaining,
            });
        let mission_outages = self.battle.iter().flat_map(Battle::mission_blackouts).map(
            |(side, slot, remaining)| TacticalClock {
                side,
                house: Some(slot),
                order: u64::MAX,
                weapon: None,
                remaining,
            },
        );
        powers.chain(outages).chain(mission_outages)
    }

    pub fn drain_power_cues(&mut self) -> impl Iterator<Item = PowerCue> + '_ {
        self.support.cues.drain(..)
    }

    /// Bind weather artwork, impact materials and animation lifetimes at scenario load.
    pub fn configure_lightning(
        &mut self,
        bolts: Vec<u32>,
        explosion: &str,
        duration: u32,
        debris: impl FnOnce(&Rules) -> rera21_sim::combat::debris::Profile,
    ) {
        let weather = &mut self.support.globals.weather;
        weather.bolt_count = bolts.len();
        weather.bolt_ticks = bolts;
        weather.explosion_ticks = duration;
        if let Some(rules) = self.rules.as_ref() {
            weather.metallic = debris(rules);
        }
        self.ground_marks.lightning(explosion);
    }

    /// Only buildings with an active power animation need a sound visit.
    pub fn visible_super_structures(&self) -> impl Iterator<Item = u32> + '_ {
        self.support.housings.keys().copied().filter(|&id| {
            self.battle.as_ref().is_some_and(|battle| {
                super::unit_by_sorted_id(battle.units(), id)
                    .is_some_and(|u| super::unit_visible(u, self.vision.as_ref(), battle))
            })
        })
    }
}

/// Number unique entries in rules order, including names without a loaded section.
pub(super) fn weapon_ids(list: &[(String, String)]) -> impl Iterator<Item = (u32, &str, String)> {
    let mut seen = HashSet::with_capacity(list.len());
    list.iter().filter_map(move |(_, name)| {
        let id = name.trim();
        if id.is_empty() {
            return None;
        }
        let lower = id.to_ascii_lowercase();
        let idx = seen.len() as u32;
        seen.insert(lower.clone()).then_some((idx, id, lower))
    })
}

impl Support {
    pub(super) fn select_human(&mut self, side: u8) {
        self.human_side = side;
    }

    pub(super) fn sortie_edge(&self, b: &mut Battle, side: u8) -> (i32, i32) {
        self.flights.edge(b, side)
    }

    pub(super) fn bind_air_routes(&self, battle: &mut Battle) {
        self.flights.bind_routes(battle);
    }

    pub(super) fn reopen_edges(&mut self, view: super::MapView, battle: &mut Battle) {
        self.flights.reopen(view);
        self.flights.rebind_map(battle);
    }

    pub(super) fn configure_airspace(&mut self, req: &super::StartRequest, rules: Option<&Rules>) {
        self.flights.configure(req);
        let Some(rules) = rules else { return };
        let faction = |country: &str| {
            let side = rules.country(country)?.side;
            (0..=2).find(|&i| crate::rules::faction_side(i) == Some(side))
        };
        if let Some(f) = req.player_country.as_deref().and_then(faction) {
            self.squad_faction.insert(SIDE_PLAYER, f);
        }
        for (side, country) in &req.skirmish_countries {
            if let Some(f) = faction(country) {
                self.squad_faction.insert(*side, f);
            }
        }
        if let Some(map) = req.scenario.as_ref() {
            let mut seen = HashSet::new();
            for u in &req.units {
                if !seen.insert(u.side) {
                    continue;
                }
                let Some(owner) = req.owners.get(&u.id.to_string()) else {
                    seen.remove(&u.side);
                    continue;
                };
                let country = super::section_entry(map, owner, "Country").unwrap_or(owner);
                if let Some(f) = faction(country) {
                    self.squad_faction.insert(u.side, f);
                }
            }
        }
    }

    pub(super) fn bind_house_factions(&mut self, mission: &super::Mission, rules: &Rules) {
        for (name, country) in mission.houses.countries() {
            let Some(slot) = mission.house_slot(name) else {
                continue;
            };
            self.flights.bind_house_edge(slot, name);
            if let Some(country) = rules.country(country)
                && let Some(faction) =
                    (0..=2).find(|&i| crate::rules::faction_side(i) == Some(country.side))
            {
                self.house_faction.insert(slot, faction);
            }
        }
    }

    pub(super) fn lightning_at(&mut self, battle: &mut Battle, x: i32, y: i32) {
        if battle.power_in_bounds(x, y) {
            self.powers
                .lightning_at(battle, x, y, &self.globals.weather);
        }
    }

    pub(super) fn discharge_clouds(&mut self, battle: &mut Battle, rules: &Rules) {
        self.powers
            .discharge_clouds(battle, rules, &self.globals.weather);
    }

    pub(super) fn bind_power_art(
        &mut self,
        clouds: &[(u32, u32)],
        bolts: usize,
        lift: u16,
        rise: (u32, u32),
        second: u32,
    ) {
        let weather = &mut self.globals.weather;
        weather.cloud_ticks.clear();
        weather.strike_ticks.clear();
        weather.bolt_count = bolts;
        weather.cloud_lift = lift;
        for &(frames, step) in clouds {
            weather.cloud_ticks.push(frames.saturating_mul(step));
            weather
                .strike_ticks
                .push((frames / 2 + 1).saturating_mul(step));
        }
        let strike = &mut self.globals.strike;
        let (frames, step) = rise;
        strike.dominator_rise_ticks = frames.saturating_mul(step);
        strike.dominator_fire_tick = Some(
            frames
                .saturating_mul(strike.dominator_fire_pct)
                .div_ceil(100)
                .saturating_mul(step),
        );
        strike.dominator_second_ticks = second;
    }

    pub(super) fn sky_overlay(&self) -> SkyOverlay {
        self.powers.sky_overlay()
    }

    /// Use simulation ticks even with no rendering client attached.
    pub(super) fn configure_sky(&mut self, interval: u32, step: i32, ambient: i32) {
        let sky = &mut self.globals.strike;
        sky.dominator_interval = interval.max(1);
        sky.ambient_step_1000 = step.max(0);
        sky.dominator_ambient_1000 = ambient;
    }

    #[cfg(test)]
    pub(crate) fn new(sections: Option<&Sections>, faction: u8) -> Self {
        Self::for_session(sections, faction, None)
    }

    /// Keep rule indices stable even when the lobby removes a power.
    pub(super) fn for_session(
        sections: Option<&Sections>,
        faction: u8,
        rules: Option<&Rules>,
    ) -> Self {
        let mut support = Self {
            minor_super_ready_1000: 120,
            iron_frames: 750,
            ..Self::default()
        };
        let Some(sections) = sections else {
            return support;
        };
        let index = section_index(sections);
        support.ingest_weapons(&index, rules);
        support.ingest_buildings(&index);
        if !support.catalog.is_empty() {
            support.strategy = automatic::Strategy::load(&index);
        }
        support.ingest_flags(&index);
        support.ingest_globals(&index);
        support.squad_faction.insert(SIDE_PLAYER, faction);
        support
    }

    /// IronCurtainDuration ticks for script iron clocks when Support fires.
    pub(crate) fn iron_frames(&self) -> u32 {
        self.iron_frames.max(1)
    }

    /// Live charge gate for TeamType IronCurtain (55) / ChronoAttack (56/57).
    pub(crate) fn team_super_gate(
        &self,
        owner: impl Into<PowerOwner>,
        iron: bool,
    ) -> TeamSuperGate {
        let owner = owner.into();
        let want = if iron {
            PowerKind::IronCurtain
        } else {
            PowerKind::ChronoSphere
        };
        let mut found: Option<(usize, &Charge)> = None;
        for (&(s, idx), charge) in &self.owned {
            if s != owner {
                continue;
            }
            if self.catalog.get(idx).is_some_and(|d| d.kind == want) {
                found = Some((idx, charge));
                break;
            }
        }
        let Some((cat, charge)) = found else {
            return TeamSuperGate {
                present: false,
                ready: false,
                nearly: false,
            };
        };
        let total = self.full_total(owner, cat);
        let ready = !charge.paused && charge.ready && charge.remaining == 0;
        let nearly = if ready || total == 0 {
            false
        } else {
            // charge/recharge ≤ 1 − aiMinorSuperReadyPercent
            let threshold_1000 = 1000u32.saturating_sub(self.minor_super_ready_1000);
            u64::from(charge.remaining) * 1000 <= u64::from(total) * u64::from(threshold_1000)
        };
        TeamSuperGate {
            present: true,
            ready,
            nearly,
        }
    }

    fn team_weapon_idx(&self, owner: PowerOwner, want: PowerKind) -> Option<usize> {
        for &(s, idx) in self.owned.keys() {
            if s == owner && self.catalog.get(idx).is_some_and(|d| d.kind == want) {
                return Some(idx);
            }
        }
        None
    }

    /// Team IronCurtainTeam (55): fire real IronCurtain at team center when ready.
    pub(crate) fn team_iron_curtain(
        &mut self,
        owner: impl Into<PowerOwner>,
        x: i32,
        y: i32,
    ) -> TeamSuperStep {
        let owner = owner.into();
        let gate = self.team_super_gate(owner, true);
        if !gate.present {
            return TeamSuperStep::Skipped;
        }
        if gate.ready {
            let Some(idx) = self.team_weapon_idx(owner, PowerKind::IronCurtain) else {
                return TeamSuperStep::Skipped;
            };
            self.powers
                .add_iron(IronCurtainEffect::new(owner.side, x, y));
            self.reset_charge(owner, idx);
            return TeamSuperStep::Fired;
        }
        if gate.nearly {
            return TeamSuperStep::Waiting;
        }
        TeamSuperStep::Skipped
    }

    /// Team ChronoAttack (56/57): fire real ChronoSphere source→dest when combat-ready.
    pub(crate) fn team_chronoshift(
        &mut self,
        owner: impl Into<PowerOwner>,
        sx: i32,
        sy: i32,
        dx: i32,
        dy: i32,
    ) -> TeamSuperStep {
        let owner = owner.into();
        let gate = self.team_super_gate(owner, false);
        if !gate.present {
            return TeamSuperStep::Skipped;
        }
        if gate.ready {
            let Some(idx) = self.team_weapon_idx(owner, PowerKind::ChronoSphere) else {
                return TeamSuperStep::Skipped;
            };
            self.commit_chrono(owner, idx, sx, sy, dx, dy);
            if self
                .pending_chrono
                .is_some_and(|(_, _, _, pending)| pending == owner)
            {
                self.pending_chrono = None;
            }
            return TeamSuperStep::Fired;
        }
        if gate.nearly {
            return TeamSuperStep::Waiting;
        }
        TeamSuperStep::Skipped
    }

    /// Refresh ownership from living non-mind-controlled buildings of every combatant,
    /// plus scripted gifts. The caller supplies the current grid state per house.
    /// Does not advance charge timers.
    pub(super) fn sync(&mut self, battle: &Battle, meta: &HashMap<u32, UnitMeta>, powered: bool) {
        self.sync_grid(battle, meta, |side| side != SIDE_PLAYER || powered);
    }

    pub(super) fn sync_grid(
        &mut self,
        battle: &Battle,
        meta: &HashMap<u32, UnitMeta>,
        powered: impl Fn(u8) -> bool,
    ) {
        if self.catalog.is_empty() {
            self.owned.clear();
            self.sync_granted.clear();
            return;
        }

        self.granted = false;
        self.sync_granted.clear();
        for shell in self.housings.values_mut() {
            shell.present = false;
        }
        self.live_hosts.clear();
        let mut lower_buf = [0u8; GRANT_KEY_CAP];
        for unit in battle.units() {
            if unit.hp <= 0 || unit.kind != KIND_BASE {
                continue;
            }
            // Any combatant / ally / enemy seat — not player-only.
            let side_ok = battle.is_combatant(unit.side)
                || matches!(unit.side, SIDE_PLAYER | SIDE_ENEMY | SIDE_ALLY);
            if !side_ok {
                continue;
            }
            let Some(type_id) = meta.get(&unit.id).and_then(|m| m.type_id.as_deref()) else {
                continue;
            };
            let Some(indices) = lookup_grants(&self.building_grants, type_id, &mut lower_buf)
            else {
                continue;
            };
            let primary = lookup_type(&self.primary_hosts, type_id, &mut lower_buf).copied();
            if let Some((idx, _)) = primary
                && battle.buildup(unit.id).is_none()
            {
                self.live_hosts.insert(unit.id);
                if self.initialized
                    && !self.completed_hosts.contains(&unit.id)
                    && battle.skirmish_configured()
                    && !battle.skirmish_eliminated(self.viewer)
                    && unit.side != self.viewer
                    && !battle.orders_allied(unit.side, self.viewer)
                    && !battle.is_controlled(unit.id)
                {
                    let def = &self.catalog[idx];
                    if def.auxiliary.as_ref().is_none_or(|aux| {
                        battle.units().iter().any(|other| {
                            other.kind == KIND_BASE
                                && other.hp > 0
                                && other.side == unit.side
                                && meta
                                    .get(&other.id)
                                    .and_then(|m| m.type_id.as_deref())
                                    .is_some_and(|id| id.eq_ignore_ascii_case(aux))
                        })
                    }) {
                        self.cues.push(PowerCue::Detected {
                            list_index: def.rules_index,
                        });
                    }
                }
            }
            if battle.is_controlled(unit.id) {
                continue;
            }
            let house = battle.mission_house(unit.id);
            let owner = PowerOwner::from((unit.side, house));
            let online = battle.mission_grid_online(unit.id);
            self.sync_granted.extend(indices.iter().map(|&idx| Grant {
                key: (owner, idx),
                house,
                online,
            }));
            if let Some((idx, Some(limit))) = primary {
                let key = (owner, idx);
                // A scenario building precedes the weapon of its house. It
                // stands open until the countdown exists and then closes.
                let open = self.catalog[idx].total < 15;
                let closing = !open && !self.initialized && !self.owned.contains_key(&key);
                let shell = self.housings.entry(unit.id).or_insert_with(|| Housing {
                    key,
                    limit,
                    open,
                    transition: closing.then(|| battle.tick_count()),
                    present: true,
                });
                shell.key = key;
                shell.limit = limit;
                shell.present = true;
            }
        }
        std::mem::swap(&mut self.live_hosts, &mut self.completed_hosts);
        self.initialized = true;
        self.housings.retain(|_, shell| shell.present);
        self.sync_granted
            .extend(self.gifts.keys().map(|&key| Grant {
                key,
                house: key.0.house,
                online: None,
            }));
        // Multiple hosts grant a single charge per owner. A physical host
        // supplies the grid status even when a script grants the same weapon.
        self.sync_granted.sort_unstable_by_key(|grant| {
            let dark = grant.online == Some(false);
            (
                grant.key,
                grant.online.is_none(),
                grant.house.is_none(),
                dark,
                grant.house,
            )
        });
        self.sync_granted.dedup_by_key(|grant| grant.key);
        let granted = &self.sync_granted;
        self.owned
            .retain(|key, _| granted.binary_search_by_key(key, |grant| grant.key).is_ok());

        for &Grant {
            key: (owner, idx),
            house,
            online,
        } in granted
        {
            let side_powered = online.unwrap_or_else(|| powered(owner.side));
            if idx >= self.catalog.len() {
                continue;
            }
            let total = self.full_total(owner, idx);
            let key = (owner, idx);
            let gift = self.gifts.get(&key).copied();
            let gift_ready = gift == Some(true);
            let is_powered = self.catalog[idx].is_powered;
            match self.owned.get_mut(&key) {
                Some(charge) => {
                    charge.house = house;
                    // The grid does not touch a weapon from a trigger or crate.
                    if gift.is_none() {
                        apply_power(charge, is_powered || charge.fresh, side_powered);
                    }
                }
                None => {
                    self.grant_order += 1;
                    let mut charge = Charge {
                        house,
                        order: self.grant_order,
                        remaining: if gift_ready { 0 } else { total },
                        ready: gift_ready,
                        paused: false,
                        timer: true,
                        fresh: true,
                    };
                    if gift.is_none() {
                        self.granted = true;
                        apply_power(&mut charge, true, side_powered);
                    }
                    self.owned.insert(key, charge);
                }
            }
        }
    }

    /// Passenger releases and departure visits are unit missions. They precede
    /// house decisions, while grants and power effects remain after the AI.
    pub(super) fn visit_transports(&mut self, live: &mut LiveBattle<'_>) {
        self.flights.tick(live);
    }

    /// Advance charge when the timer is running, then drive effects.
    /// Power-held charges stay paused for HUD, but action 129 can restart the timer.
    pub(super) fn tick(&mut self, live: &mut LiveBattle<'_>) {
        // A building reads the countdown before the house advances it.
        for shell in self.housings.values_mut() {
            if let Some(charge) = self.owned.get(&shell.key) {
                let open = charge.remaining <= shell.limit;
                if open != shell.open {
                    shell.open = open;
                    shell.transition = Some(live.battle.tick_count());
                }
            }
        }
        for (&(owner, idx), charge) in &mut self.owned {
            if !charge.timer {
                continue;
            }
            charge.fresh = false;
            if charge.remaining > 0 {
                charge.remaining -= 1;
            }
            if !charge.paused && !charge.ready && charge.remaining == 0 {
                charge.ready = true;
                if owner.side == self.viewer {
                    self.cues.push(PowerCue::Ready(self.catalog[idx].kind));
                }
            }
        }
        self.powers
            .tick(live, &self.globals, &self.missile_spawn, &self.flights);
    }

    pub(super) fn housing(&self, id: u32, tick: u32) -> Option<(bool, Option<u32>)> {
        let shell = self.housings.get(&id)?;
        Some((
            shell.open,
            shell.transition.map(|start| tick.saturating_sub(start)),
        ))
    }

    pub(super) fn drain_sight(&mut self) -> impl Iterator<Item = Scan> + '_ {
        self.powers.drain_sight()
    }

    /// Ground-targeted orders use the playable area even under shroud. Only
    /// the normal sight pass may reveal units at the destination.
    pub(super) fn allows_unexplored(&self, key: &str) -> bool {
        self.catalog.iter().any(|w| {
            w.key.eq_ignore_ascii_case(key)
                && matches!(
                    w.kind,
                    PowerKind::PsychicReveal
                        | PowerKind::SpyPlane
                        | PowerKind::MultiMissile
                        | PowerKind::ParaDrop
                        | PowerKind::AmerParaDrop
                        | PowerKind::LightningStorm
                        | PowerKind::PsychicDominator
                        | PowerKind::IronCurtain
                )
        })
    }

    pub(super) fn drain_captures(&mut self) -> impl Iterator<Item = (u8, u32)> + '_ {
        self.powers.captures.drain(..)
    }

    pub(super) fn drain_blackouts(&mut self) -> impl Iterator<Item = (PowerOwner, u32)> + '_ {
        self.powers.blackout_pending.drain(..)
    }

    pub(super) fn support_preview(&self, key: &str) -> Option<(f32, u32)> {
        self.catalog
            .iter()
            .find(|s| s.key.eq_ignore_ascii_case(key) && s.range > 0.0)
            .map(|s| (s.range, s.line_multiplier))
    }

    /// Running effects.
    #[cfg(test)]
    pub(super) fn effect_views(&self) -> Option<Box<[EffectView]>> {
        self.powers.views()
    }

    /// Campaign actions 129 / 132 / 133 for the trigger house `side`.
    /// 132/133 overlays are House-isolated; unknown index → no-op.
    pub(super) fn apply_charge_action(
        &mut self,
        kind: u32,
        rule_index: u32,
        value: i32,
        owner: impl Into<PowerOwner>,
    ) {
        let owner = owner.into();
        if !self.known_rules.contains(&rule_index) {
            return;
        }
        match kind {
            129 => {
                self.set_charge_percentage(owner, rule_index, value);
            }
            132 => {
                self.set_recharge_time(owner, rule_index, value);
            }
            133 => {
                self.reset_recharge_time(owner, rule_index);
            }
            _ => {}
        }
    }

    /// Action 132: overlay full recharge ticks for `side` (or clear when `frames < 0`).
    fn set_recharge_time(&mut self, owner: PowerOwner, rule_index: u32, frames: i32) {
        let key = (owner, rule_index);
        if frames < 0 {
            self.overrides.remove(&key);
        } else {
            self.overrides.insert(key, frames as u32);
        }
        // Override alone does not rewrite an existing remaining timer (baseline).
    }

    /// Action 133: drop this House's recharge overlay; remaining charge stays put.
    fn reset_recharge_time(&mut self, owner: PowerOwner, rule_index: u32) {
        self.overrides.remove(&(owner, rule_index));
    }

    /// Action 129: set remaining from integer percent of current full recharge.
    fn set_charge_percentage(&mut self, owner: PowerOwner, rule_index: u32, percent: i32) {
        if !(0..=100).contains(&percent) {
            return;
        }
        let Some(&idx) = self.by_rule.get(&rule_index) else {
            return;
        };
        let total = self.full_total(owner, idx);
        let Some(charge) = self.owned.get_mut(&(owner, idx)) else {
            return;
        };
        let remaining = remaining_from_percent(total, percent as u32);
        charge.remaining = remaining;
        if remaining == 0 {
            if !charge.ready && owner.side == self.viewer && !charge.paused {
                self.cues.push(PowerCue::Ready(self.catalog[idx].kind));
            }
            charge.ready = true;
        }
        // Sticky ready: baseline uses `isReady ||= remaining === 0` only.
        charge.timer = true;
    }

    fn full_total(&self, owner: PowerOwner, catalog_idx: usize) -> u32 {
        let def = &self.catalog[catalog_idx];
        self.overrides
            .get(&(owner, def.rules_index))
            .copied()
            .unwrap_or(def.total)
    }

    /// A crate grants the first missile in catalog order. An existing charge,
    /// including a silo still counting down, keeps its timer and ownership.
    pub(super) fn gift_icbm_missile(&mut self, owner: impl Into<PowerOwner>) {
        let owner = owner.into();
        if let Some((idx, missile)) = self
            .catalog
            .iter()
            .enumerate()
            .find(|(_, def)| def.kind == PowerKind::MultiMissile)
            && !self.owned.contains_key(&(owner, idx))
        {
            self.gift_by_index(owner, missile.rules_index, true);
        }
    }

    /// Script gift (action AddSuperWeapon): grant by rules index without a building.
    /// `one_time` → ready immediately and removed from gifts after fire.
    pub(super) fn gift_by_index(
        &mut self,
        owner: impl Into<PowerOwner>,
        rule_index: u32,
        one_time: bool,
    ) -> bool {
        let owner = owner.into();
        let Some(&idx) = self.by_rule.get(&rule_index) else {
            return false;
        };
        self.gifts.insert((owner, idx), one_time);
        let total = self.full_total(owner, idx);
        let key = (owner, idx);
        if one_time && owner.side == self.viewer && self.owned.get(&key).is_none_or(|c| !c.ready) {
            self.cues.push(PowerCue::Ready(self.catalog[idx].kind));
        }
        match self.owned.get_mut(&key) {
            Some(charge) if one_time => {
                charge.remaining = 0;
                charge.ready = true;
                charge.paused = false;
                charge.timer = true;
            }
            Some(_) => {}
            None => {
                self.grant_order += 1;
                self.owned.insert(
                    key,
                    Charge {
                        house: owner.house,
                        order: self.grant_order,
                        remaining: if one_time { 0 } else { total },
                        ready: one_time,
                        paused: false,
                        timer: true,
                        fresh: true,
                    },
                );
            }
        }
        true
    }

    /// The last ownership pass gave a house a weapon that it did not have.
    pub(super) fn newly_granted(&self) -> bool {
        self.granted
    }

    pub(super) fn chrono_recovery(&self) -> u32 {
        self.globals.chrono.delay
    }

    pub(super) fn chrono_preview(&self, key: &str, destination: bool) -> Option<(f32, u32)> {
        let source = self
            .catalog
            .iter()
            .find(|s| s.kind == PowerKind::ChronoSphere && s.key.eq_ignore_ascii_case(key))?;
        let def = if destination {
            self.chrono_warp_idx
                .and_then(|i| self.catalog.get(i))
                .unwrap_or(source)
        } else {
            source
        };
        Some((def.range, def.line_multiplier))
    }

    pub(super) fn ready_sphere(&self, key: &str) -> Option<usize> {
        let &idx = self.by_id.get(&key.to_ascii_lowercase())?;
        let charge = self.owned.get(&(self.human_side.into(), idx))?;
        (self.catalog[idx].kind == PowerKind::ChronoSphere
            && charge.ready
            && !charge.paused
            && charge.remaining == 0)
            .then_some(idx)
    }

    pub(super) fn shift_pair(&mut self, idx: usize, source: [i32; 2], target: [i32; 2]) {
        let [x, y] = source;
        let [dx, dy] = target;
        self.pending_chrono = None;
        self.commit_chrono(self.human_side.into(), idx, x, y, dx, dy);
    }

    /// Fire a ready owned support at `(x, y)` for the player side.
    /// ChronoSphere stores the source; ChronoWarp / second ChronoSphere click settles.
    pub(super) fn activate(
        &mut self,
        key: &str,
        x: i32,
        y: i32,
        live: &mut LiveBattle<'_>,
    ) -> bool {
        self.activate_for(self.human_side, key, x, y, live)
    }

    /// AI / campaign reuse: activate for an arbitrary combatant `side`.
    pub(super) fn activate_for(
        &mut self,
        side: u8,
        key: &str,
        x: i32,
        y: i32,
        live: &mut LiveBattle<'_>,
    ) -> bool {
        let Some(&idx) = self.by_id.get(&key.to_ascii_lowercase()) else {
            return false;
        };
        self.activate_index(side.into(), idx, x, y, live)
    }

    fn activate_index(
        &mut self,
        owner: PowerOwner,
        idx: usize,
        x: i32,
        y: i32,
        live: &mut LiveBattle<'_>,
    ) -> bool {
        let kind = self.catalog[idx].kind;

        // ChronoWarp post-click completes a pending ChronoSphere source.
        if kind == PowerKind::ChronoWarp {
            return self.complete_chrono(owner, x, y);
        }
        // ChronoSphere: first click parks source; second click (same key) or Warp finishes.
        if kind == PowerKind::ChronoSphere {
            if let Some((src_idx, sx, sy, sside)) = self.pending_chrono
                && src_idx == idx
                && sside == owner
            {
                self.pending_chrono = None;
                self.commit_chrono(owner, idx, sx, sy, x, y);
                return true;
            }
            let Some(charge) = self.owned.get(&(owner, idx)) else {
                return false;
            };
            if charge.paused || !charge.ready || charge.remaining != 0 {
                return false;
            }
            self.pending_chrono = Some((idx, x, y, owner));
            return true;
        }

        let Some(charge) = self.owned.get(&(owner, idx)) else {
            return false;
        };
        if charge.paused || !charge.ready || charge.remaining != 0 {
            return false;
        }

        if (kind == PowerKind::PsychicDominator && self.powers.dominator_busy())
            || (kind == PowerKind::LightningStorm && self.powers.storm_owner().is_some())
        {
            return false;
        }

        let launched = if kind.is_paradrop() {
            self.launch_paradrop(owner, idx, x, y, live, false)
        } else {
            self.launch_effect(owner, idx, x, y, live, false)
        };
        if !launched {
            return false;
        }
        if self.catalog[idx].alert_defenders {
            self.strategy.alert(live.battle, live.meta, (x, y));
        }
        self.reset_charge(owner, idx);
        true
    }

    /// Campaign / script force-cast: launch by catalog key or type alias without
    /// requiring ownership or a ready charge (baseline `activateEffect(..., true)`).
    /// Does not reset timers. Works for every combatant side — not player-only.
    pub(super) fn force_activate(
        &mut self,
        owner: impl Into<PowerOwner>,
        key: &str,
        x: i32,
        y: i32,
        live: &mut LiveBattle<'_>,
    ) -> bool {
        let owner = owner.into();
        let side = owner.side;
        let lower = key.to_ascii_lowercase();
        let idx = if let Some(&i) = self.by_id.get(&lower) {
            i
        } else if let Some(i) = self.catalog.iter().position(|d| {
            d.kind.view_kind().eq_ignore_ascii_case(key)
                || d.key.eq_ignore_ascii_case(key)
                || power_kind_aliases(d.kind)
                    .iter()
                    .any(|a| a.eq_ignore_ascii_case(key))
        }) {
            i
        } else {
            return false;
        };
        let kind = self.catalog[idx].kind;
        if kind == PowerKind::ChronoWarp || kind == PowerKind::ChronoSphere {
            // Force chrono needs an explicit pair; single-cell force uses source=dest.
            // Do not reset charge timers (baseline activateEffect force path).
            let delay = self.globals.chrono.delay;
            self.powers
                .add_chrono(ChronoEffect::new(side, x, y, x, y, delay));
            return true;
        }
        if kind.is_paradrop() {
            return self.launch_paradrop(owner, idx, x, y, live, true);
        }
        if (kind == PowerKind::PsychicDominator && self.powers.dominator_busy())
            || (kind == PowerKind::LightningStorm && self.powers.storm_owner().is_some())
        {
            return false;
        }
        self.launch_effect(owner, idx, x, y, live, true)
    }

    pub(super) fn sabotage(&mut self, owner: impl Into<PowerOwner>, rule: u32) {
        let owner = owner.into();
        if let Some(&idx) = self.by_rule.get(&rule) {
            self.restart_charge(owner, idx);
        }
    }

    fn restart_charge(&mut self, owner: PowerOwner, idx: usize) {
        let total = self.full_total(owner, idx);
        if let Some(charge) = self.owned.get_mut(&(owner, idx)) {
            charge.remaining = total;
            charge.ready = false;
        }
    }

    fn reset_charge(&mut self, owner: PowerOwner, idx: usize) {
        self.restart_charge(owner, idx);
        // One-time gifts drop after fire (baseline remove + re-add from building).
        if self.gifts.get(&(owner, idx)).copied().unwrap_or(false) {
            self.gifts.remove(&(owner, idx));
            self.owned.remove(&(owner, idx));
        }
    }

    fn launch_paradrop(
        &mut self,
        owner: PowerOwner,
        idx: usize,
        x: i32,
        y: i32,
        live: &mut LiveBattle<'_>,
        forced: bool,
    ) -> bool {
        let rules = live.rules;
        let host = grant_host(live.battle, live.meta, &self.building_grants, idx, owner);
        if host.is_none() && !forced && !self.gifts.contains_key(&(owner, idx)) {
            return false;
        }
        let para = &rules.general.paradrop;
        let infantry = if self.catalog[idx].kind == PowerKind::AmerParaDrop {
            &para.amer[..]
        } else {
            let Some(&faction) = owner
                .house
                .and_then(|h| self.house_faction.get(&h))
                .or_else(|| self.squad_faction.get(&owner.side))
                .or_else(|| self.squad_faction.get(&SIDE_PLAYER))
            else {
                return false;
            };
            para.squad_for_faction(faction)
        };
        self.flights.launch_for(owner, host, (x, y), infantry, live)
    }

    fn launch_effect(
        &mut self,
        owner: PowerOwner,
        idx: usize,
        x: i32,
        y: i32,
        live: &mut LiveBattle<'_>,
        scripted: bool,
    ) -> bool {
        let rules = live.rules;
        let side = owner.side;
        match self.catalog[idx].kind {
            PowerKind::MultiMissile => {
                let Some(missile) = self.catalog[idx].missile.as_ref() else {
                    return false;
                };
                let launch = if scripted {
                    nuclear::Launch::Waypoint
                } else if self.gifts.get(&(owner, idx)) == Some(&true) {
                    nuclear::Launch::Gift
                } else {
                    let Some((id, cell)) =
                        launch_silo(live.battle, live.meta, owner, &self.nuke_silos)
                    else {
                        return false;
                    };
                    nuclear::Launch::Silo(id, cell)
                };
                let intro = self.warhead_intro_ticks;
                let Some(effect) =
                    NukeEffect::new(live.battle, rules, owner, (x, y), missile, launch, intro)
                else {
                    return false;
                };
                self.powers.add_nuke(effect);
                self.cues.push(PowerCue::MissileWarning { x, y });
                true
            }
            PowerKind::IronCurtain => {
                self.powers.add_iron(IronCurtainEffect::new(side, x, y));
                true
            }
            PowerKind::LightningStorm => {
                self.powers.add_storm(
                    LightningEffect::new(side, x, y, &self.globals.weather),
                    side,
                );
                if self.globals.weather.deferment == 0 {
                    live.battle
                        .begin_storm_outage(side, self.globals.weather.duration);
                }
                true
            }
            PowerKind::ForceShield => {
                self.powers
                    .add_force_shield(ForceShieldEffect::new(owner, x, y));
                true
            }
            PowerKind::PsychicDominator => {
                self.powers
                    .add_dominator(PsychicDominatorEffect::new(side, x, y));
                true
            }
            PowerKind::GeneticConverter => {
                self.powers.add_mutate(GeneticEffect::new(owner, x, y));
                true
            }
            PowerKind::PsychicReveal => {
                self.powers.add_reveal(PsychicRevealEffect::new(side, x, y));
                true
            }
            PowerKind::SpyPlane => {
                let Some(plane) = SpyPlaneEffect::launch(side, (x, y), live, &self.flights) else {
                    return false;
                };
                self.powers.add_spy(plane);
                true
            }
            PowerKind::ParaDrop
            | PowerKind::AmerParaDrop
            | PowerKind::ChronoSphere
            | PowerKind::ChronoWarp => false,
        }
    }

    fn complete_chrono(&mut self, owner: PowerOwner, x2: i32, y2: i32) -> bool {
        let Some((src_idx, x, y, sside)) = self.pending_chrono else {
            return false;
        };
        if sside != owner {
            return false;
        }
        let Some(charge) = self.owned.get(&(owner, src_idx)) else {
            return false;
        };
        if charge.paused || !charge.ready || charge.remaining != 0 {
            return false;
        }
        // Warp itself need not be owned/ready in stock; PreDependent gates UI.
        self.pending_chrono = None;
        self.commit_chrono(owner, src_idx, x, y, x2, y2);
        true
    }

    fn commit_chrono(&mut self, owner: PowerOwner, idx: usize, x: i32, y: i32, x2: i32, y2: i32) {
        let delay = self.globals.chrono.delay;
        self.powers
            .add_chrono(ChronoEffect::new(owner.side, x, y, x2, y2, delay));
        self.reset_charge(owner, idx);
        // Also reset ChronoWarp charge when present for this owner.
        if let Some(w) = self.chrono_warp_idx
            && self.owned.contains_key(&(owner, w))
        {
            self.reset_charge(owner, w);
        }
    }

    /// Stable player-owned views; `None` when empty (caller omits JSON field).
    /// AI charges are tracked but omitted from the local HUD snapshot.
    pub(super) fn view(&self) -> Option<Box<[SupportView]>> {
        let mut out = Vec::new();
        for (&(owner, idx), charge) in &self.owned {
            if owner.side != self.human_side {
                continue;
            }
            let def = &self.catalog[idx];
            out.push(SupportView {
                key: def.key.clone(),
                kind: def.kind.view_kind(),
                icon: def.icon.clone(),
                remaining: charge.remaining,
                total: self.full_total(owner, idx),
                ready: charge.ready && !charge.paused,
                paused: charge.paused,
            });
        }
        if out.is_empty() {
            None
        } else {
            Some(out.into_boxed_slice())
        }
    }

    #[cfg(test)]
    pub(super) fn ready_keys(&self, side: u8, out: &mut Vec<String>) {
        out.clear();
        for (&(s, idx), charge) in &self.owned {
            if s.side != side || charge.paused || !charge.ready || charge.remaining != 0 {
                continue;
            }
            out.push(self.catalog[idx].key.clone());
        }
    }

    pub(super) fn released_at(&self, tick: u32) -> impl Iterator<Item = (&DescentView, u64)> {
        self.flights.released_at(tick)
    }

    /// Active player descents; `None` when empty (caller omits JSON field).
    pub(super) fn descents(
        &self,
        battle: &Battle,
        vision: Option<&super::VisionState>,
    ) -> Option<Box<[DescentView]>> {
        self.flights
            .descents(|d| Self::visible_descent(d, battle, vision))
    }

    pub(super) fn visible_descent(
        d: &DescentView,
        battle: &Battle,
        vision: Option<&super::VisionState>,
    ) -> bool {
        super::sight_contributor(battle, d.side) || vision.is_none_or(|v| v.is_explored(d.x, d.y))
    }

    fn ingest_weapons(
        &mut self,
        index: &HashMap<String, &[(String, String)]>,
        rules: Option<&Rules>,
    ) {
        let Some(list) = index.get("superweapontypes") else {
            return;
        };
        for (idx, id, lower) in weapon_ids(list) {
            let Some(entries) = index.get(lower.as_str()) else {
                continue;
            };
            if rules.is_some_and(|r| !r.power_access.granted(&lower)) {
                continue;
            }
            self.known_rules.insert(idx);
            let type_raw = entry_value(entries, "Type").unwrap_or("");
            let Some(kind) = PowerKind::parse(type_raw) else {
                continue;
            };
            let total = entry_value(entries, "RechargeTime")
                .and_then(minutes_to_ticks)
                .unwrap_or(0);
            let icon = entry_value(entries, "SidebarImage")
                .map(|v| clamp_name(v.trim()))
                .unwrap_or_default();
            let is_powered = entry_value(entries, "IsPowered")
                .map(|v| parse_bool(v, true))
                .unwrap_or(true);
            let missile = (kind == PowerKind::MultiMissile)
                .then(|| nuclear::MissileRules::read(index, entries))
                .flatten();
            let catalog_idx = self.catalog.len();
            if kind == PowerKind::ChronoWarp {
                self.chrono_warp_idx = Some(catalog_idx);
            }
            self.catalog.push(WeaponDef {
                key: clamp_name(id),
                icon,
                total,
                rules_index: idx,
                show_timer: entry_value(entries, "ShowTimer").is_some_and(|v| parse_bool(v, false)),
                alert_defenders: entry_value(entries, "AIDefendAgainst")
                    .is_some_and(|v| parse_bool(v, false)),
                auxiliary: entry_value(entries, "AuxBuilding")
                    .map(str::trim)
                    .filter(|id| {
                        !id.is_empty()
                            && !id.eq_ignore_ascii_case("<none>")
                            && !id.eq_ignore_ascii_case("none")
                    })
                    .map(str::to_owned),
                is_powered,
                kind,
                missile,
                range: entry_value(entries, "Range")
                    .and_then(|s| s.trim().parse::<f32>().ok())
                    .filter(|r| r.is_finite() && *r > 0.0)
                    .unwrap_or(0.0),
                line_multiplier: entry_value(entries, "LineMultiplier")
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(0),
            });
            self.by_id.insert(lower, catalog_idx);
            self.by_rule.insert(idx, catalog_idx);
        }
    }

    fn ingest_flags(&mut self, index: &HashMap<String, &[(String, String)]>) {
        for (name, entries) in index {
            let nuke = entry_value(entries, "NukeSilo")
                .map(|v| parse_bool(v, false))
                .unwrap_or(false);
            if nuke {
                self.nuke_silos.insert(name.clone(), true);
            }
            let missile = entry_value(entries, "MissileSpawn")
                .map(|v| parse_bool(v, false))
                .unwrap_or(false);
            if missile {
                self.missile_spawn.insert(name.clone(), true);
            }
        }
    }

    fn ingest_globals(&mut self, index: &HashMap<String, &[(String, String)]>) {
        let general = index.get("general").copied().unwrap_or(&[]);
        let combat = index.get("combatdamage").copied().unwrap_or(&[]);
        let chrono_delay = entry_value(general, "ChronoDelay")
            .and_then(parse_i32_floor)
            .filter(|&v| v >= 0)
            .map(|v| v as u32);
        self.globals.chrono = ChronoGlobals {
            delay: chrono_delay.unwrap_or(60),
        };

        self.globals.weather = WeatherGlobals::read(general);

        if let Some(p) = entry_value(general, "AIMinorSuperReadyPercent").and_then(parse_number) {
            // Store as 0..=1000 millipercent of 1.0.
            self.minor_super_ready_1000 = (p.clamp(0.0, 1.0) * 1000.0).round() as u32;
        }
        let mut strike = StrikeGlobals {
            iron_frames: entry_value(combat, "IronCurtainDuration")
                .and_then(parse_i32_floor)
                .filter(|&v| v > 0)
                .map(|v| v as u32)
                .unwrap_or(0),
            force_frames: entry_value(general, "ForceShieldDuration")
                .and_then(parse_i32_floor)
                .filter(|&v| v > 0)
                .map(|v| v as u32)
                .unwrap_or(0),
            force_radius: entry_value(general, "ForceShieldRadius")
                .and_then(parse_i32_floor)
                .unwrap_or(0),
            force_blackout: entry_value(general, "ForceShieldBlackoutDuration")
                .and_then(parse_ini_i32)
                .unwrap_or(800)
                .max(0) as u32,
            force_fade: entry_value(general, "ForceShieldPlayFadeSoundTime")
                .and_then(parse_i32_floor)
                .unwrap_or(50)
                .max(0) as u32,
            dominator_range: entry_value(general, "DominatorCaptureRange")
                .and_then(parse_i32_floor)
                .unwrap_or(2),
            dominator_damage: entry_value(general, "DominatorDamage")
                .and_then(parse_i32_floor)
                .unwrap_or(50),
            dominator_warhead: entry_value(general, "DominatorWarhead")
                .map(|v| clamp_name(v.trim()))
                .unwrap_or_default(),
            dominator_fire_pct: entry_value(general, "DominatorFireAtPercentage")
                .or_else(|| {
                    index
                        .get("audiovisual")
                        .and_then(|e| entry_value(e, "DominatorFireAtPercentage"))
                })
                .and_then(parse_i32_floor)
                .filter(|&v| v > 0)
                .map(|v| v as u32)
                .unwrap_or(75),
            ..StrikeGlobals::default()
        };
        self.iron_frames = if strike.iron_frames == 0 {
            750
        } else {
            strike.iron_frames
        };
        let audiovisual = index.get("audiovisual").copied().unwrap_or(&[]);
        self.globals.weather.sound_count = entry_value(audiovisual, "LightningSounds")
            .map_or(0, |v| v.split(',').filter(|s| !s.trim().is_empty()).count());
        if let Some(step) = entry_value(audiovisual, "AmbientChangeStep").and_then(parse_number)
            && step.is_finite()
            && step > 0.0
        {
            strike.ambient_step_1000 = (step * 1000.0).round() as i32;
        }
        let lighting = index.get("lighting").copied().unwrap_or(&[]);
        if let Some(rate) =
            entry_value(lighting, "DominatorAmbientChangeRate").and_then(parse_number)
            && rate.is_finite()
            && rate > 0.0
        {
            strike.dominator_interval = ((rate * 1000.0).trunc() as u32).max(1);
        }
        if let Some(amb) = entry_value(lighting, "DominatorAmbient").and_then(parse_number)
            && amb.is_finite()
        {
            strike.dominator_ambient_1000 = (amb * 1000.0).round() as i32;
        }
        strike.psychic_reveal_radius = entry_value(combat, "PsychicRevealRadius")
            .or_else(|| entry_value(general, "PsychicRevealRadius"))
            .and_then(parse_i32_floor)
            .unwrap_or(0);
        strike.mutate_explosion = entry_value(general, "MutateExplosion")
            .map(|v| parse_bool(v, false))
            .unwrap_or(false);
        strike.mutate_warhead = entry_value(
            index.get("specialweapons").copied().unwrap_or(&[]),
            "MutateWarhead",
        )
        .or_else(|| entry_value(general, "MutateWarhead"))
        .map(|v| clamp_name(v.trim()))
        .unwrap_or_default();
        strike.mutate_explosion_warhead = entry_value(
            index.get("specialweapons").copied().unwrap_or(&[]),
            "MutateExplosionWarhead",
        )
        .map(|v| clamp_name(v.trim()))
        .unwrap_or_default();
        strike.camera_frames = entry_value(audiovisual, "SpyPlaneCameraFrames")
            .and_then(parse_i32_floor)
            .and_then(|frames| u32::try_from(frames).ok())
            .unwrap_or_default();
        strike.spy_flyby = index
            .get("spyp")
            .and_then(|entries| entry_value(entries, "FlyBy"))
            .is_some_and(|v| parse_bool(v, false));
        strike.apply_defaults();
        self.globals.strike = strike;
    }

    fn ingest_buildings(&mut self, index: &HashMap<String, &[(String, String)]>) {
        if self.catalog.is_empty() {
            return;
        }
        let Some(list) = index.get("buildingtypes") else {
            return;
        };
        for (_k, name) in *list {
            let id = name.trim();
            if id.is_empty() {
                continue;
            }
            let lower = id.to_ascii_lowercase();
            let Some(entries) = index.get(lower.as_str()) else {
                continue;
            };
            let mut granted = Vec::new();
            for field in ["SuperWeapon", "SuperWeapon2"] {
                let Some(raw) = entry_value(entries, field) else {
                    continue;
                };
                let Some(idx) = weapon_name_index(&self.by_id, raw) else {
                    continue;
                };
                if field == "SuperWeapon" {
                    let limit = entry_value(entries, "ChargedAnimTime")
                        .and_then(minutes_to_ticks)
                        .filter(|&ticks| ticks <= 990 * TICKS_PER_MINUTE);
                    self.primary_hosts.insert(lower.clone(), (idx, limit));
                }
                if !granted.contains(&idx) {
                    granted.push(idx);
                }
            }
            if !granted.is_empty() {
                self.building_grants.insert(lower, granted);
            }
        }
    }
}

/// Case-insensitive grant lookup. Keys are stored lowercased; the scratch buffer
/// avoids `to_ascii_lowercase` when the live type id is not already that key.
fn lookup_grants<'a>(
    grants: &'a HashMap<String, Vec<usize>>,
    type_id: &str,
    lower: &mut [u8; GRANT_KEY_CAP],
) -> Option<&'a [usize]> {
    lookup_type(grants, type_id, lower).map(Vec::as_slice)
}

fn lookup_type<'a, T>(
    grants: &'a HashMap<String, T>,
    type_id: &str,
    lower: &mut [u8; GRANT_KEY_CAP],
) -> Option<&'a T> {
    if type_id.is_empty() {
        return None;
    }
    if let Some(found) = grants.get(type_id) {
        return Some(found);
    }
    let bytes = type_id.as_bytes();
    if bytes.len() > GRANT_KEY_CAP {
        return grants
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(type_id))
            .map(|(_, indices)| indices);
    }
    if !bytes.iter().any(|b| b.is_ascii_uppercase()) {
        return None;
    }
    for (i, &b) in bytes.iter().enumerate() {
        lower[i] = b.to_ascii_lowercase();
    }
    let key = std::str::from_utf8(&lower[..bytes.len()]).ok()?;
    grants.get(key)
}

/// A sufficient grid ends any hold. A shortage only holds the weapons that
/// need power, so the others keep the state that they already have.
fn apply_power(charge: &mut Charge, needs_power: bool, powered: bool) {
    if powered {
        // Resume only clears the hold; `tick` marks ready when remaining hits 0.
        charge.paused = false;
        charge.timer = true;
    } else if needs_power {
        charge.paused = true;
        charge.timer = false;
    }
}

/// SuperClass::SetPercentage fixed-point: `percent * total * 0.01` truncated.
fn remaining_from_percent(total: u32, percent: u32) -> u32 {
    let recharge = u128::from(total);
    let elapsed = u128::from(percent) * recharge * 5_368_709u128 / 536_870_912u128;
    let elapsed = if elapsed > recharge {
        recharge
    } else {
        elapsed
    };
    total.saturating_sub(elapsed as u32)
}

fn grant_host(
    battle: &Battle,
    meta: &HashMap<u32, UnitMeta>,
    building_grants: &HashMap<String, Vec<usize>>,
    idx: usize,
    owner: PowerOwner,
) -> Option<u32> {
    let mut best = None;
    let mut lower = [0u8; GRANT_KEY_CAP];
    for unit in battle.units() {
        if unit.hp <= 0
            || unit.kind != KIND_BASE
            || unit.side != owner.side
            || owner.house.is_some_and(|slot| {
                battle.mission_house(unit.id) != Some(slot)
                    || battle.buildup(unit.id).is_some()
                    || !battle.is_building_turned_on(unit.id)
            })
        {
            continue;
        }
        if battle.is_controlled(unit.id) {
            continue;
        }
        let Some(type_id) = meta.get(&unit.id).and_then(|m| m.type_id.as_deref()) else {
            continue;
        };
        let Some(indices) = lookup_grants(building_grants, type_id, &mut lower) else {
            continue;
        };
        if !indices.contains(&idx) {
            continue;
        }
        best = Some(match best {
            Some(id) if id < unit.id => id,
            _ => unit.id,
        });
    }
    best
}

fn weapon_name_index(by_id: &HashMap<String, usize>, raw: &str) -> Option<usize> {
    let name = raw.trim();
    if name.is_empty() || eq_key(name, "none") {
        return None;
    }
    by_id.get(&name.to_ascii_lowercase()).copied()
}

fn minutes_to_ticks(raw: &str) -> Option<u32> {
    let n = parse_number(raw)?;
    if !n.is_finite() || n < 0.0 {
        return None;
    }
    let ticks = (n * f64::from(TICKS_PER_MINUTE)).floor();
    if ticks <= 0.0 {
        Some(0)
    } else if ticks >= f64::from(u32::MAX) {
        Some(u32::MAX)
    } else {
        Some(ticks as u32)
    }
}

fn section_index(sections: &Sections) -> HashMap<String, &[(String, String)]> {
    let mut index = HashMap::with_capacity(sections.len());
    for (name, entries) in sections {
        index.insert(name.to_ascii_lowercase(), entries.as_slice());
    }
    index
}

fn entry_value<'a>(entries: &'a [(String, String)], key: &str) -> Option<&'a str> {
    entries
        .iter()
        .rev()
        .find(|(k, _)| eq_key(k, key))
        .map(|(_, v)| v.as_str())
}

fn power_kind_aliases(kind: PowerKind) -> &'static [&'static str] {
    match kind {
        PowerKind::MultiMissile => &["Nuke", "NuclearMissile", "NukeDummy", "MultiMissile"],
        PowerKind::IronCurtain => &["IronCurtain", "IRONCURTAIN"],
        PowerKind::LightningStorm => &["LightningStorm", "Lightning", "WeatherStorm"],
        PowerKind::ForceShield => &["ForceShield"],
        PowerKind::PsychicDominator => &["PsychicDominator"],
        PowerKind::GeneticConverter => &["GeneticConverter", "GeneticMutator"],
        PowerKind::PsychicReveal => &["PsychicReveal"],
        PowerKind::SpyPlane => &["SpyPlane"],
        PowerKind::ChronoSphere | PowerKind::ChronoWarp => &["ChronoSphere", "ChronoWarp"],
        PowerKind::ParaDrop => &["ParaDrop"],
        PowerKind::AmerParaDrop => &["AmerParaDrop"],
    }
}

#[cfg(test)]
mod tests;
