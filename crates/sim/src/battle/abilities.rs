//! Unit ability active / passive state, lifecycle, and condition triggers.
//! Covers veterancy, self-heal, dock / auto repair, powered units, overpower,
//! cloak, disguise, health bands (残员), mutation delayed birth, crew survivors,
//! and delayed child spawns.
//!
//! # Integrator wiring (outside this card's write set)
//! In `crates/sim/src/battle.rs`:
//! - `mod abilities;`
//! - `pub use abilities::{
//!       ability_bits, AbilityGlobals, AbilityPulse, CloakState, CrewTables,
//!       DelayedSpawn, DetectProfile, DisguiseKind, DisguiseState, HealthBand,
//!       MutationJob, OverpowerState, PowerCenter, PoweredUnitState, RepairGlobals,
//!       RepairStatus, SurvivorPlan, UnitAbilityBind, VeteranLevel, VeteranRules,
//!       VeteranState,
//!   };`
//! - field `abilities: abilities::Abilities`
//! - `abilities: abilities::Abilities::default()` in `Battle::new`
//! - keep `abilities.rows` parallel to `units` / `agents`:
//!   - on insert: `self.abilities.on_insert(pos);`
//!   - on remove: `self.abilities.take_row(pos);`
//! - each tick after control / heal-related passes: `self.tick_abilities();`
//! - on damage apply (after HP drop): `self.abilities_on_damage(ui);`
//! - on destroy of crewed: `self.record_crew_site(ui)`
//! - on sale of crewed: `self.queue_sale_crew(id, refund, house_side)`
//!
//! # Role-type registration matrix (what the main file must expose)
//! | Role | Bind / state | Tick / trigger |
//! |---|---|---|
//! | Infantry | veteran, self-heal, cloak, disguise, house-heal arm, detect | XP on kill, cloak/disguise tick, mutation death, health band |
//! | Vehicle / tank | veteran, self-heal, cloak, disguise, powered-unit, crewed survivors | same + powered center scan, survivor eject |
//! | Aircraft (fly) | veteran (no house self-heal), cloak optional, air delayed spawn | regen / pause delayed spawn |
//! | Building / base | auto-repair, dock repair, power center, overpower, crewed survivors | dock heal pass, charger prune, survivor eject |
//! | Organic vehicle | infantry house-heal arm (match facilities); veteran bits | — |
//! | Naval dive | cloak `needs_submerge` gate via [`NavalProfile::underwater`] | cloak tick |
//!
//! Mind-control overload damage clocks live in [`super::control`]; this module
//! owns prism-style [`OverpowerState`] chargers only.
//!
//! House self-heal stacking (InfantryGainSelfHeal / UnitsGainSelfHeal) stays in
//! match `facilities`; call [`Battle::heal_mobile`] from there as today.

mod cloak_scatter;
mod electric;
mod mirage;
mod mutation;
mod prism;
pub(super) use prism::FireTarget;
mod repair;
mod stealth;
mod veterancy;

use alloc::vec::Vec;
pub use prism::{LaserProfile, LaserSplit, LaserTrace, PrismSupport};

use super::{
    Ballistics, Battle, KIND_BASE, KIND_INFANTRY, KIND_TANK, Order, SIDE_NEUTRAL, WeaponSpec,
};

pub use mutation::{
    CrewTables, DelayedSpawn, MutationJob, MutationQueue, MutationVictim, SurvivorPlan,
    survivor_count,
};
pub use repair::{
    DockRepairState, OverpowerState, PowerCenter, PoweredUnitState, RepairGlobals, RepairStatus,
    SelfHealState,
};
pub use stealth::{CloakState, DetectProfile, DisguiseKind, DisguiseState, HealthBand};
pub use veterancy::{
    Q16, VeteranLevel, VeteranRate, VeteranRules, VeteranState, fresh_passive_bits, gain_xp,
    kill_xp, mark_granted, promote, set_level,
};

/// VeteranAbility bit positions (aligned with match `rules::veteran_bit`).
pub mod ability_bits {
    pub const FASTER: u16 = 1 << 0;
    pub const STRONGER: u16 = 1 << 1;
    pub const FIREPOWER: u16 = 1 << 2;
    pub const SCATTER: u16 = 1 << 3;
    pub const ROF: u16 = 1 << 4;
    pub const SIGHT: u16 = 1 << 5;
    pub const SELF_HEAL: u16 = 1 << 6;
    pub const CLOAK: u16 = 1 << 7;
    pub const EXPLODES: u16 = 1 << 8;
    pub const RADAR_INVISIBLE: u16 = 1 << 9;
    pub const SENSORS: u16 = 1 << 10;
    pub const FEARLESS: u16 = 1 << 11;
    pub const C4: u16 = 1 << 12;
    pub const GUARD_AREA: u16 = 1 << 13;
    pub const CRUSHER: u16 = 1 << 14;
}

/// One-shot observations for match / UI (drain via [`Battle::ability_pulses`]).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AbilityPulse {
    Promoted {
        id: u32,
        level: VeteranLevel,
    },
    CloakChanged {
        id: u32,
        cloaked: bool,
    },
    DisguiseChanged {
        id: u32,
        active: bool,
    },
    RepairStarted {
        unit: u32,
        pad: u32,
    },
    RepairFinished {
        unit: u32,
        pad: u32,
    },
    PowerOffline {
        id: u32,
        offline: bool,
        from_center: bool,
    },
    OverpowerChanged {
        id: u32,
        active: bool,
    },
    /// Match should spawn crew infantry from [`SurvivorPlan`] drained separately.
    SurvivorsQueued {
        source: u32,
        count: u8,
    },
    /// Match should spawn mutant infantry from drained mutation jobs.
    MutationReady {
        victim: u32,
        infantry_type: u16,
    },
    DelayedSpawnReady {
        parent: u32,
        child_type: u16,
    },
}

/// Default threat-score coefficients (Q16).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThreatGlobals {
    pub my_effectiveness_q16: i64,
    pub target_effectiveness_q16: i64,
    pub target_special_threat_q16: i64,
    pub target_strength_q16: i64,
    pub target_distance_q16: i64,
    pub enemy_house_bonus_q16: i64,
}

/// Battle-wide ability globals (from rules General / AudioVisual).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AbilityGlobals {
    pub threat: ThreatGlobals,
    pub hunt_ticks: Option<u32>,
    pub veteran: VeteranRules,
    pub repair: RepairGlobals,
    /// ConditionYellow millipercent (default 500 = 50%).
    pub condition_yellow_1000: u16,
    /// ConditionRed millipercent (default 250 = 25%).
    pub condition_red_1000: u16,
    /// CloakDelay minutes already converted to ticks.
    pub cloak_delay_ticks: u16,
    /// Scenario fuse for infantry gaining demolition through veterancy.
    pub c4_delay_ticks: u32,
    /// InfantryBlinkDisguiseTime ticks.
    pub disguise_blink_ticks: u16,
    /// Number of ordered terrain entries in the current rules.
    pub mirage_len: u32,
    /// Default infantry disguise by side: [GDI, Nod, unused, unused, Third].
    pub infantry_disguise: [u16; 5],
    pub crew: CrewTables,
}

impl Default for AbilityGlobals {
    fn default() -> Self {
        Self {
            threat: ThreatGlobals::default(),
            hunt_ticks: None,
            veteran: VeteranRules::default(),
            repair: RepairGlobals::default(),
            condition_yellow_1000: 500,
            condition_red_1000: 250,
            cloak_delay_ticks: 0,
            c4_delay_ticks: 0,
            disguise_blink_ticks: 0,
            mirage_len: 0,
            infantry_disguise: [0; 5],
            crew: CrewTables::default(),
        }
    }
}

/// Pre-resolved ElitePrimary/Secondary pack applied when rank reaches Elite.
/// Built once at match bind — never from string names on the tick path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EliteWeaponPack {
    pub primary: WeaponSpec,
    pub secondary: Option<WeaponSpec>,
    pub ballistics: [Ballistics; 2],
}

impl Default for EliteWeaponPack {
    fn default() -> Self {
        Self {
            primary: WeaponSpec {
                targets: 0,
                range_256: 0,
                damage: 0,
                rof: 0,
                verses: [1000; 11],
            },
            secondary: None,
            ballistics: [Ballistics::default(); 2],
        }
    }
}

/// Bind profile applied when a unit is configured / spawned.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct UnitAbilityBind {
    pub cost: u32,
    pub purchase: u32,
    pub trainable: bool,
    pub veteran_bits: u16,
    pub elite_bits: u16,
    pub self_healing: bool,
    pub cloakable: bool,
    pub needs_submerge: bool,
    pub can_disguise: bool,
    pub disguise_when_still: bool,
    pub perma_disguise: bool,
    pub house_side: u8,
    pub type_key: u16,
    pub damage_immune: bool,
    pub type_immune: bool,
    pub powered_unit: bool,
    pub powers_key: u16,
    pub unit_repair: bool,
    pub unit_reload: bool,
    pub crewed: bool,
    pub not_human: bool,
    pub construction_yard: bool,
    pub overpower: bool,
    pub sensors: bool,
    pub sensor_range: u16,
    pub detect_disguise: bool,
    pub detect_disguise_range: u16,
    pub radar_invisible: bool,
    pub organic: bool,
    pub explodes: bool,
    pub eligible_for_delay_kill: bool,
    pub no_retaliation: bool,
    pub fearless: bool,
    pub crusher: bool,
    pub c4: bool,
    pub guard_area: bool,
    pub stupid_hunt: bool,
    pub hold_distance: bool,
    pub fixed_approach: bool,
    /// AttackFriendlies: auto / ordered fire ignores alliance.
    pub attack_friendlies: bool,
    pub opportunity_fire: bool,
    pub distributed_fire: bool,
    /// BerserkFriendly: immune to berserk auto / fire targeting.
    pub berserk_friendly: bool,
    pub special_threat_q16: i32,
    /// DontScore: kill awards no organic XP.
    pub dont_score: bool,
    /// Insignificant: kill awards no organic XP.
    pub insignificant: bool,
    /// Scenario / country initial rank (None = rookie).
    pub initial_level: VeteranLevel,
    /// ElitePrimary/Secondary swap pack (None = no elite weapon override).
    pub elite_weapons: Option<EliteWeaponPack>,
}

impl UnitAbilityBind {
    /// Attach a once-resolved ElitePrimary/Secondary pack (no string names).
    pub fn set_elite_weapons(
        &mut self,
        primary: WeaponSpec,
        secondary: Option<WeaponSpec>,
        primary_ballistics: Ballistics,
        secondary_ballistics: Ballistics,
    ) {
        self.elite_weapons = Some(EliteWeaponPack {
            primary,
            secondary,
            ballistics: [primary_ballistics, secondary_ballistics],
        });
    }
}

/// Dense per-unit ability row (parallel to `Battle::units`).
#[derive(Clone, Copy, Debug)]
pub struct UnitAbility {
    pub(crate) crate_bonus: super::CrateBonuses,
    pub veteran: VeteranState,
    pub self_heal: SelfHealState,
    pub dock: DockRepairState,
    pub cloak: CloakState,
    pub disguise: DisguiseState,
    pub powered: PoweredUnitState,
    pub overpower: OverpowerState,
    pub detect: DetectProfile,
    pub purchase: u32,
    /// Packed techno type key (disguise / PowersUnit match); 0 = unset.
    pub type_key: u16,
    pub damage_immune: bool,
    pub type_immune: bool,
    /// First visit of this building's active animation, including restarts.
    active_since: u32,
    last_kill_credit: u64,
    pub(super) captured: bool,
    /// Cached at weapon bind time, one bit per slot.
    pub(super) psychedelic_slots: u8,
    pub(super) electric_charger: bool,
    pub(super) entered_cell_at: u32,
    pub crewed: bool,
    pub not_human: bool,
    pub construction_yard: bool,
    pub powers_key: u16,
    pub organic: bool,
    pub explodes: bool,
    pub eligible_for_delay_kill: bool,
    pub no_retaliation: bool,
    pub fearless: bool,
    pub crusher: bool,
    pub wall_zone: Option<crate::map::terrain::WallPass>,
    pub crushable: Option<bool>,
    pub deployed_crushable: bool,
    pub omni_crush_resistant: bool,
    pub c4: bool,
    pub guard_area: bool,
    pub stupid_hunt: bool,
    pub hold_distance: bool,
    pub fixed_approach: bool,
    pub radar_invisible: bool,
    pub attack_friendlies: bool,
    pub berserk_friendly: bool,
    pub special_threat_q16: i32,
    pub dont_score: bool,
    pub insignificant: bool,
    /// Building poweredTrait.turnedOn (actions 61 / 62). Default on.
    pub turned_on: bool,
    /// Elite weapon override; applied once when rank first reaches Elite.
    pub elite_weapons: Option<EliteWeaponPack>,
    /// True after ElitePrimary/Secondary have been written onto the agent.
    pub elite_weapons_applied: bool,
}

impl UnitAbility {
    /// Rank immunity can be acquired while a fear reaction is already active.
    pub(super) fn resists_fear(&self) -> bool {
        self.fearless || self.veteran.has_ability(ability_bits::FEARLESS)
    }

    /// Combine persistent bonuses before converting the final speed or damage to whole units.
    #[inline]
    pub(super) fn effective_rate(&self, bit: u16, rules: &VeteranRules) -> VeteranRate {
        let rank = self.veteran.multiplier(bit, rules);
        let factor = match bit {
            ability_bits::FASTER => self.crate_bonus.speed_1000,
            ability_bits::FIREPOWER => self.crate_bonus.firepower_1000,
            ability_bits::STRONGER => self.crate_bonus.armor_1000,
            _ => return rank,
        };
        if factor == 1000 {
            return rank;
        }
        VeteranRate::from_parts(rank.parts().saturating_mul(i64::from(factor)) / 1000)
    }
}

impl Default for UnitAbility {
    fn default() -> Self {
        Self {
            veteran: VeteranState::default(),
            crate_bonus: super::CrateBonuses::default(),
            self_heal: SelfHealState::default(),
            dock: DockRepairState::default(),
            cloak: CloakState::default(),
            disguise: DisguiseState::default(),
            powered: PoweredUnitState::default(),
            overpower: OverpowerState::default(),
            detect: DetectProfile::default(),
            purchase: 0,
            type_key: 0,
            damage_immune: false,
            type_immune: false,
            active_since: 0,
            last_kill_credit: u64::MAX,
            captured: false,
            psychedelic_slots: 0,
            electric_charger: false,
            entered_cell_at: 0,
            crewed: false,
            not_human: false,
            construction_yard: false,
            powers_key: 0,
            organic: false,
            explodes: false,
            eligible_for_delay_kill: false,
            no_retaliation: false,
            fearless: false,
            crusher: false,
            wall_zone: None,
            crushable: None,
            deployed_crushable: true,
            omni_crush_resistant: false,
            c4: false,
            guard_area: false,
            stupid_hunt: false,
            hold_distance: false,
            fixed_approach: false,
            radar_invisible: false,
            attack_friendlies: false,
            berserk_friendly: false,
            special_threat_q16: 0,
            dont_score: false,
            insignificant: false,
            turned_on: true,
            elite_weapons: None,
            elite_weapons_applied: false,
        }
    }
}

/// Contiguous ability tables owned by [`Battle`].
#[derive(Default)]
pub(super) struct Abilities {
    pub(super) lasers: Vec<LaserProfile>,
    pub(super) threat_overrides: alloc::collections::BTreeMap<u16, ThreatGlobals>,
    prism_support: Option<PrismSupport>,
    electric_links: Vec<(u32, u32)>,
    prism_charges: alloc::collections::BTreeMap<u32, prism::Charge>,
    prism_links: alloc::collections::BTreeMap<u32, u32>,
    prism_heads: Vec<prism::Head>,
    prism_candidates: Vec<(i64, u32, usize)>,
    pub rows: Vec<UnitAbility>,
    /// Stable ids survive factory insertions and transport removals later in the step.
    disguise_visits: Vec<u32>,
    /// Reused during the object pass, in unit ID order.
    pub(super) repair_sites: Vec<(u32, u8, Option<u32>)>,
    /// Fast rejection for matches without any infantry uniforms.
    has_uniforms: bool,
    pub globals: AbilityGlobals,
    pub centers: Vec<PowerCenter>,
    /// Bound provider ids survive unit compaction. Keys are resolved at type binding.
    power_sources: Vec<u32>,
    online_types: Vec<(u8, u16)>,
    next_online: Vec<(u8, u16)>,
    pub mutation: MutationQueue,
    /// Match / detection may append cloak / disguise pulses.
    pub(super) pulses: Vec<AbilityPulse>,
    scratch_ids: Vec<u32>,
    /// One-pass dock cargo index: `(carrier_id, passenger_id)`.
    scratch_pairs: Vec<(u32, u32)>,
    scratch_mutations: Vec<MutationJob>,
    crew_houses: Vec<HouseQuotes>,
    mission_crew: alloc::collections::BTreeMap<u32, HouseQuotes>,
    crew_types: Vec<Option<CrewType>>,
    crew_arrivals: alloc::collections::VecDeque<CrewArrival>,
    scratch_delayed: Vec<DelayedSpawn>,
    /// A single generation marks all victims credited before the next cull.
    kill_epoch: u64,
}

#[derive(Default)]
struct HouseQuotes {
    faction: u8,
    // Indexed by the same packed type key as UnitAbility.
    quotes: Vec<Option<CrewQuote>>,
    experience: Vec<Option<u32>>,
}

impl HouseQuotes {
    fn value(house: Option<&Self>, row: &UnitAbility) -> u32 {
        house
            .and_then(|h| h.experience.get(usize::from(row.type_key)))
            .copied()
            .flatten()
            .unwrap_or(row.veteran.cost)
    }

    fn replace_prices(&mut self, prices: impl IntoIterator<Item = (u16, u32)>) {
        self.experience.clear();
        for (key, cost) in prices {
            let k = usize::from(key);
            if self.experience.len() <= k {
                self.experience.resize(k + 1, None);
            }
            self.experience[k] = Some(cost);
        }
    }

    fn replace(&mut self, faction: u8, quotes: impl IntoIterator<Item = (u16, u32, bool)>) {
        self.faction = faction;
        self.quotes.clear();
        for (key, refund, armed) in quotes {
            let k = usize::from(key);
            if self.quotes.len() <= k {
                self.quotes.resize(k + 1, None);
            }
            self.quotes[k] = Some(CrewQuote { refund, armed });
        }
    }
}

#[derive(Clone, Copy)]
struct CrewQuote {
    refund: u32,
    armed: bool,
}

#[derive(Clone, Copy)]
struct CrewType {
    strength: i32,
    mobility: u8,
}

/// All choices belong to the loss, before any later blast or fragment.
/// Actual insertion waits for the boundary of the damage pass. This keeps
/// the active damage iterator from striking its own newly created units.
struct CrewArrival {
    after_effect: Option<u64>,
    side: u8,
    owner: Option<u32>,
    kind: u16,
    cell: (i32, i32),
    site: CrewSite,
    slot: u8,
    report: u16,
    hp: i32,
    mobility: u8,
    scatter: u8,
}

#[derive(Clone, Copy)]
enum CrewSite {
    Building(i32, i32, i32, i32),
    Vehicle { deck: bool },
}

impl Abilities {
    pub fn on_insert(&mut self, pos: usize) {
        if pos > self.rows.len() {
            return;
        }
        self.rows.insert(pos, UnitAbility::default());
    }

    /// Ordered remove matching `units.remove` / embark (keeps id alignment).
    pub fn take_row(&mut self, pos: usize) -> UnitAbility {
        if pos < self.rows.len() {
            self.rows.remove(pos)
        } else {
            UnitAbility::default()
        }
    }

    pub fn ensure_len(&mut self, n: usize) {
        if self.rows.len() < n {
            self.rows.resize(n, UnitAbility::default());
        } else if self.rows.len() > n {
            self.rows.truncate(n);
        }
    }
}

impl Battle {
    /// Replace battle-wide ability globals (veteran / repair / cloak / crew).
    pub fn set_ability_globals(&mut self, globals: AbilityGlobals) {
        self.abilities.globals = globals;
    }

    /// Replace the sparse weights keyed by the same type keys as the ability rows.
    pub fn set_threat_overrides(
        &mut self,
        entries: impl IntoIterator<Item = (u16, ThreatGlobals)>,
    ) {
        self.abilities.threat_overrides.clear();
        self.abilities.threat_overrides.extend(entries);
    }

    /// Read ability globals.
    pub fn ability_globals(&self) -> &AbilityGlobals {
        &self.abilities.globals
    }

    /// Bind ability profile on a living unit. Returns false if missing / dead.
    pub fn configure_abilities(&mut self, id: u32, bind: UnitAbilityBind) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].hp <= 0 {
            return false;
        }
        self.abilities.ensure_len(self.units.len());
        let g = self.abilities.globals;
        let house = self.controlling_house(ui);
        let row = &mut self.abilities.rows[ui];
        row.veteran.bind(
            bind.cost,
            bind.trainable,
            bind.veteran_bits,
            bind.elite_bits,
            &g.veteran,
        );
        if !row.veteran.authored && bind.initial_level > row.veteran.level {
            set_level(&mut row.veteran, bind.initial_level, &g.veteran);
        }
        row.purchase = if bind.purchase == 0 {
            bind.cost
        } else {
            bind.purchase
        };
        // Rebuild base flags first. One grant path adds rank effects for newly
        // promoted, restored, and rebound actors, including inherited abilities.
        row.self_heal.enabled = bind.self_healing;
        let cloakable = bind.cloakable || row.veteran.has_ability(ability_bits::CLOAK);
        row.cloak
            .bind(cloakable, g.cloak_delay_ticks, bind.needs_submerge);
        if bind.needs_submerge && !cloakable && self.agents[ui].naval.dive_enabled() {
            self.agents[ui].naval.reset_dive();
        }
        row.disguise.bind(
            bind.can_disguise,
            bind.disguise_when_still,
            bind.perma_disguise,
            g.disguise_blink_ticks,
            bind.house_side,
        );
        let kind = self.units[ui].kind;
        let dock_period = if bind.unit_reload {
            g.repair.reload_period
        } else {
            g.repair.u_repair_period
        };
        row.dock.bind(
            bind.unit_repair && kind == KIND_BASE,
            bind.unit_reload,
            dock_period,
            g.repair.repair_step,
            g.repair.repair_percent_1000,
            true,
        );
        row.powered.bind(bind.powered_unit, bind.type_key);
        if kind == KIND_BASE && row.type_key != bind.type_key {
            // A newly placed building is visited for the first time next tick.
            // Refreshing the same rule binding must not rephase a live head.
            row.active_since = self.tick.saturating_add(1);
        }
        row.type_key = bind.type_key;
        row.damage_immune = bind.damage_immune;
        row.type_immune = bind.type_immune;
        row.overpower
            .bind(bind.overpower && kind == KIND_BASE, true);
        row.detect = DetectProfile {
            sensors: bind.sensors,
            sensor_range: bind.sensor_range,
            detect_disguise: bind.detect_disguise,
            detect_disguise_range: bind.detect_disguise_range,
            radar_invisible: bind.radar_invisible,
        };
        row.crewed = bind.crewed;
        row.not_human = bind.not_human;
        row.construction_yard = bind.construction_yard;
        if row.powers_key != bind.powers_key && kind == KIND_BASE {
            let sources = &mut self.abilities.power_sources;
            match (sources.binary_search(&id), bind.powers_key) {
                (Err(pos), key) if key != 0 => sources.insert(pos, id),
                (Ok(pos), 0) => {
                    sources.remove(pos);
                }
                _ => {}
            }
        }
        row.powers_key = bind.powers_key;
        row.organic = bind.organic;
        row.explodes = bind.explodes;
        row.eligible_for_delay_kill = bind.eligible_for_delay_kill;
        row.no_retaliation = bind.no_retaliation;
        row.fearless = bind.fearless;
        row.crusher = bind.crusher;
        row.c4 = bind.c4;
        row.guard_area = bind.guard_area;
        row.stupid_hunt = bind.stupid_hunt;
        row.hold_distance = bind.hold_distance;
        row.fixed_approach = bind.fixed_approach;
        row.attack_friendlies = bind.attack_friendlies;
        self.agents[ui].opportunity_fire = bind.opportunity_fire;
        let cycle = &mut self.agents[ui].distribution;
        if cycle.is_some() != bind.distributed_fire {
            *cycle = bind.distributed_fire.then(Default::default);
        }
        if !bind.opportunity_fire {
            self.agents[ui].scan.clear_opportunity();
        }
        row.berserk_friendly = bind.berserk_friendly;
        row.special_threat_q16 = bind.special_threat_q16;
        row.dont_score = bind.dont_score;
        row.insignificant = bind.insignificant;
        row.radar_invisible = row.detect.radar_invisible;
        row.elite_weapons = bind.elite_weapons;
        row.elite_weapons_applied = false;
        // Perma disguise on spawn.
        if bind.perma_disguise && bind.can_disguise && row.disguise.as_type == 0 {
            let def = g.infantry_disguise[usize::from(bind.house_side.min(4))];
            if def != 0 {
                self.abilities.has_uniforms = true;
                row.disguise.on_spawn(def);
                row.disguise.as_side = Some(self.units[ui].side);
                row.disguise.as_house = house;
            }
        }
        // Apply any already-ranked passive bits (scenario veteran).
        self.apply_veteran_passives(ui);
        // Scenario / country elite: swap ElitePrimary immediately.
        if self.abilities.rows[ui].veteran.is_elite() {
            self.apply_elite_weapons(ui);
        }
        true
    }

    /// Apply stored ElitePrimary/Secondary onto the living agent once.
    /// Returns true when weapons were rewritten. Safe to call repeatedly.
    pub fn apply_elite_weapons_id(&mut self, id: u32) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        self.apply_elite_weapons(ui)
    }

    fn apply_elite_weapons(&mut self, ui: usize) -> bool {
        if ui >= self.abilities.rows.len() || ui >= self.agents.len() {
            return false;
        }
        Self::equip_elite(&mut self.abilities.rows[ui], &mut self.agents[ui])
    }

    fn equip_elite(row: &mut UnitAbility, agent: &mut super::Agent) -> bool {
        if row.elite_weapons_applied {
            return false;
        }
        if let Some(mode) = agent.gunner_mode() {
            let changed = agent.install_gunner(mode, true);
            row.elite_weapons_applied = true;
            return changed;
        }
        let Some(pack) = row.elite_weapons else {
            return false;
        };
        if !agent.equip_weapons(pack.primary, pack.secondary, pack.ballistics) {
            return false;
        }
        row.elite_weapons_applied = true;
        true
    }

    /// Replace power-center list (PowersUnit= buildings). Caller rebuilds each sync.
    pub fn set_power_centers(&mut self, centers: &[PowerCenter]) {
        self.abilities.centers.clear();
        self.abilities.centers.extend_from_slice(centers);
    }

    /// Bind mutation animation (MakeInfantry type + duration ticks).
    pub fn set_mutation_animation(&mut self, infantry_type: u16, duration_ticks: u32) {
        self.abilities
            .mutation
            .bind_animation(infantry_type, duration_ticks);
    }

    /// Read-only pulses since last clear.
    pub fn ability_pulses(&self) -> &[AbilityPulse] {
        &self.abilities.pulses
    }

    /// Clear pulse buffer after observation.
    pub fn clear_ability_pulses(&mut self) {
        self.abilities.pulses.clear();
    }

    /// Drain due mutation jobs (match spawns mutants).
    pub fn drain_mutations(&mut self, out: &mut Vec<MutationJob>) {
        let now = self.tick;
        let projectiles = &self.projectiles;
        self.abilities
            .mutation
            .drain_mutations(now, out, |id| projectiles.has_animation(id));
    }

    /// Drain survivor plans (match spawns crew).
    pub fn drain_survivors(&mut self, out: &mut Vec<SurvivorPlan>) {
        self.abilities.mutation.drain_survivors(out);
    }

    /// Drain delayed child spawns.
    pub fn drain_delayed_spawns(&mut self, out: &mut Vec<DelayedSpawn>) {
        let now = self.tick;
        self.abilities.mutation.drain_delayed(now, out);
    }

    /// Schedule a delayed child spawn (air regen / launch pause).
    pub fn queue_delayed_spawn(&mut self, job: DelayedSpawn) {
        self.abilities.mutation.enqueue_delayed(job);
    }

    /// Current health band for a living unit.
    pub fn ability_health_band(&self, id: u32) -> Option<HealthBand> {
        let ui = self.index_of(id)?;
        if self.units[ui].hp <= 0 {
            return None;
        }
        Some(self.health_band_at(ui))
    }

    /// Whether the unit is currently cloaked.
    pub fn is_cloaked(&self, id: u32) -> bool {
        self.index_of(id)
            .and_then(|ui| self.abilities.rows.get(ui))
            .map(|r| r.cloak.active)
            .unwrap_or(false)
    }

    /// Whether the unit is currently disguised.
    pub fn is_disguised(&self, id: u32) -> bool {
        self.index_of(id)
            .and_then(|ui| self.abilities.rows.get(ui))
            .map(|r| r.disguise.is_disguised())
            .unwrap_or(false)
    }

    /// Whether a PoweredUnit is offline.
    pub fn is_power_offline(&self, id: u32) -> bool {
        self.index_of(id)
            .and_then(|ui| self.abilities.rows.get(ui))
            .map(|r| r.powered.offline)
            .unwrap_or(false)
    }

    /// Scenario TurnOffBuilding / TurnOnBuilding (actions 61 / 62).
    /// Only living buildings; returns false when missing / dead / non-building.
    pub fn set_building_turned_on(&mut self, id: u32, on: bool) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].hp <= 0 || self.units[ui].kind != KIND_BASE {
            return false;
        }
        self.abilities.ensure_len(self.units.len());
        self.abilities.rows[ui].turned_on = on;
        true
    }

    /// Batch TurnPower for tagged buildings. Returns how many buildings accepted.
    pub fn set_buildings_turned_on(&mut self, ids: &[u32], on: bool) -> u32 {
        let mut n = 0u32;
        for &id in ids {
            if self.set_building_turned_on(id, on) {
                n = n.saturating_add(1);
            }
        }
        n
    }

    /// Current poweredTrait.turnedOn (missing / non-building → true).
    pub fn is_building_turned_on(&self, id: u32) -> bool {
        self.index_of(id)
            .and_then(|ui| self.abilities.rows.get(ui))
            .map(|r| r.turned_on)
            .unwrap_or(true)
    }

    /// Whether a building is overpowered (secondary weapon gate).
    pub fn is_overpowered(&self, id: u32) -> bool {
        self.index_of(id)
            .and_then(|ui| self.abilities.rows.get(ui))
            .map(|r| r.overpower.is_overpowered())
            .unwrap_or(false)
    }

    /// Veteran level for a unit.
    pub fn veteran_level(&self, id: u32) -> Option<VeteranLevel> {
        let ui = self.index_of(id)?;
        self.abilities.rows.get(ui).map(|r| r.veteran.level)
    }

    /// Set a placement rank before the first ability bind. This keeps an
    /// overridden country rank from granting passive effects in the first place.
    pub fn place_veterancy(&mut self, id: u32, percent: i32) {
        if let Some(ui) = self.index_of(id) {
            self.abilities.ensure_len(self.units.len());
            self.abilities.rows[ui]
                .veteran
                .place(percent, &self.abilities.globals.veteran);
        }
    }

    /// Add a starting bonus without reducing a unit's existing rank.
    /// Call once for an authored spawn after binding its ability profile.
    pub fn seed_veterancy(&mut self, id: u32, percent: u32) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].hp <= 0 {
            return false;
        }
        let Some(row) = self.abilities.rows.get_mut(ui) else {
            return false;
        };
        row.veteran.seed(percent, &self.abilities.globals.veteran);
        self.apply_veteran_passives(ui);
        if self.abilities.rows[ui].veteran.is_elite() {
            self.apply_elite_weapons(ui);
        }
        true
    }

    /// Rank, earned elite flash origin and organic type flag in a single lookup.
    /// The owner supplies separate infantry and vehicle healing bonuses.
    pub fn rank_display(&self, id: u32) -> Option<(VeteranLevel, Option<u32>, bool)> {
        let row = self.abilities.rows.get(self.index_of(id)?)?;
        Some((row.veteran.level, row.veteran.elite_at, row.organic))
    }

    /// The view may show a soldier under a borrowed identity. A stationary
    /// terrain form is drawn separately, without a selectable unit underneath.
    pub fn body_visible_at(&self, viewer: u8, ui: usize) -> bool {
        let Some(unit) = self.units.get(ui) else {
            return false;
        };
        let Some(row) = self.abilities.rows.get(ui) else {
            return true;
        };
        if row.cloak.active && !self.cloak_detected_by(viewer, ui) {
            return false;
        }
        let mask = &row.disguise;
        !mask.has_terrain()
            || mask.flash_until > self.tick
            || self.friendly_to_viewer(unit.side, self.controlling_house(ui), viewer)
            || self.disguise_detected_at(viewer, ui)
    }

    /// Infantry names stay truthful for allies even when the uniform is visible.
    pub fn disclosed_infantry_type(&self, viewer: u8, ui: usize) -> Option<u16> {
        let mask = self.infantry_disguise_at(ui)?;
        let unit = self.units.get(ui)?;
        if self.friendly_to_viewer(unit.side, self.controlling_house(ui), viewer) {
            return None;
        }
        u16::try_from(mask.as_type).ok()
    }

    /// The owner grants recognition to friends. A borrowed uniform fools only
    /// viewers who themselves accept the represented house as friendly.
    pub(super) fn disguise_fools(&self, viewer: u8, house: Option<u32>, ui: usize) -> bool {
        let Some(row) = self.abilities.rows.get(ui) else {
            return false;
        };
        let mask = &row.disguise;
        mask.active
            && !self.considers_friendly(
                self.units[ui].side,
                self.controlling_house(ui),
                viewer,
                house,
            )
            && !self.disguise_detected_at(viewer, ui)
            && mask
                .as_side
                .is_none_or(|side| self.considers_friendly(viewer, house, side, mask.as_house))
    }

    /// Keep selection, the visible sprite and insignia disclosure independent.
    /// The caller has already culled units outside the viewer's sight.
    pub fn insignia_for(&self, viewer: u8, id: u32) -> Option<(VeteranLevel, Option<u32>)> {
        let ui = self.index_of(id)?;
        let row = self.abilities.rows.get(ui)?;
        if row.veteran.level == VeteranLevel::None || self.units[ui].hp <= 0 {
            return None;
        }
        if row.cloak.active && !self.cloak_detected_by(viewer, ui) {
            return None;
        }
        if self.disguise_fools(viewer, self.viewer_house(viewer), ui) {
            return None;
        }
        Some((row.veteran.level, row.veteran.elite_at))
    }

    pub fn infantry_uniform(&self, id: u32) -> Option<&DisguiseState> {
        if !self.abilities.has_uniforms {
            return None;
        }
        self.infantry_disguise_at(self.index_of(id)?)
    }

    /// Current uniform for an infantryman, indexed alongside the live unit slice.
    pub fn infantry_disguise_at(&self, index: usize) -> Option<&DisguiseState> {
        let mask = &self.abilities.rows.get(index)?.disguise;
        (mask.active && mask.kind == DisguiseKind::Infantry).then_some(mask)
    }

    /// Presentation clock origin for an earned elite rank. Starting ranks have none.
    pub fn elite_promotion_tick(&self, id: u32) -> Option<u32> {
        self.abilities
            .rows
            .get(self.index_of(id)?)?
            .veteran
            .elite_at
    }

    /// Q16 combat multiplier from FIREPOWER veteran ability (1.0 = [`Q16`]).
    pub fn veteran_damage_q16(&self, id: u32) -> i64 {
        self.veteran_mult(id, ability_bits::FIREPOWER).q16()
    }

    /// Q16 armor multiplier from STRONGER.
    pub fn veteran_armor_q16(&self, id: u32) -> i64 {
        self.veteran_mult(id, ability_bits::STRONGER).q16()
    }

    /// Q16 speed multiplier from FASTER.
    pub fn veteran_speed_q16(&self, id: u32) -> i64 {
        self.veteran_mult(id, ability_bits::FASTER).q16()
    }

    /// Q16 ROF multiplier from ROF (lower is faster fire in baseline).
    pub fn veteran_rof_q16(&self, id: u32) -> i64 {
        self.veteran_mult(id, ability_bits::ROF).q16()
    }

    /// Q16 sight multiplier from SIGHT.
    pub fn veteran_sight_q16(&self, id: u32) -> i64 {
        self.veteran_mult(id, ability_bits::SIGHT).q16()
    }

    fn veteran_mult(&self, id: u32, bit: u16) -> VeteranRate {
        let Some(ui) = self.index_of(id) else {
            return VeteranRate::ONE;
        };
        self.veteran_mult_at(ui, bit)
    }

    #[inline]
    pub(super) fn veteran_speed_at(&self, ui: usize) -> VeteranRate {
        self.abilities.rows.get(ui).map_or(VeteranRate::ONE, |row| {
            row.effective_rate(ability_bits::FASTER, &self.abilities.globals.veteran)
        })
    }

    #[inline]
    pub(super) fn veteran_damage_at(&self, ui: usize) -> VeteranRate {
        self.abilities.rows.get(ui).map_or(VeteranRate::ONE, |row| {
            row.effective_rate(ability_bits::FIREPOWER, &self.abilities.globals.veteran)
        })
    }

    #[inline]
    pub(super) fn veteran_armor_at(&self, ui: usize) -> VeteranRate {
        self.abilities.rows.get(ui).map_or(VeteranRate::ONE, |row| {
            row.effective_rate(ability_bits::STRONGER, &self.abilities.globals.veteran)
        })
    }

    #[inline]
    pub(super) fn veteran_mult_at(&self, ui: usize, bit: u16) -> VeteranRate {
        let Some(row) = self.abilities.rows.get(ui) else {
            return VeteranRate::ONE;
        };
        row.veteran.multiplier(bit, &self.abilities.globals.veteran)
    }

    /// Apply an infantry / terrain disguise by type index (spy / script).
    pub fn abilities_disguise_as(&mut self, id: u32, kind: DisguiseKind, type_index: u16) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if ui >= self.abilities.rows.len()
            || self.units[ui].hp <= 0
            || !self.abilities.rows[ui].disguise.can_disguise
            || type_index == 0
        {
            return false;
        }
        match kind {
            DisguiseKind::Infantry => {
                let mask = &mut self.abilities.rows[ui].disguise;
                self.abilities.has_uniforms = true;
                mask.disguise_infantry(type_index);
                mask.acquired_at = self.tick;
            }
            DisguiseKind::Terrain => self.abilities.rows[ui]
                .disguise
                .acquire_terrain(u32::from(type_index), self.tick),
            DisguiseKind::None => return false,
        }
        self.abilities
            .pulses
            .push(AbilityPulse::DisguiseChanged { id, active: true });
        true
    }

    /// Effective radius in cells. Visibility consumers clip it to the map.
    pub fn effective_sight_cells(&self, id: u32, base: u16) -> u16 {
        if self.abilities.globals.veteran.sight == VeteranRate::ONE {
            return base;
        }
        self.veteran_mult(id, ability_bits::SIGHT).apply_u16(base)
    }

    /// Effective weapon ROF delay after veteran ROF and berserk (/2).
    pub fn effective_rof_delay(&self, id: u32, base: u16) -> u16 {
        let delay = self.veteran_mult(id, ability_bits::ROF).apply_u16(base);
        self.status_weapon_delay(id, delay)
    }

    /// Frenzy affects the final weapon delay, including gaps within a volley.
    pub(super) fn status_weapon_delay(&self, id: u32, delay: u16) -> u16 {
        if self.is_berserk(id) {
            delay / 2
        } else {
            delay
        }
    }

    /// Intrinsic `Immune` is independent of timed defenses and `TypeImmune`.
    pub(super) fn damage_immune(&self, ti: usize) -> bool {
        self.abilities
            .rows
            .get(ti)
            .is_some_and(|row| row.damage_immune)
    }

    /// Whether `attacker` may fire at `target` under alliance / berserk / AttackFriendlies.
    pub fn combat_may_target(&self, attacker: usize, target: usize) -> bool {
        if attacker >= self.units.len() || target >= self.units.len() {
            return false;
        }
        if attacker == target {
            return false;
        }
        if self.units[target].side == SIDE_NEUTRAL && !self.hostile_contact(attacker, target) {
            return false;
        }
        let aid = self.units[attacker].id;
        if self.is_berserk(aid) {
            return target < self.abilities.rows.len()
                && !self.abilities.rows[target].berserk_friendly;
        }
        if attacker < self.abilities.rows.len() && self.abilities.rows[attacker].attack_friendlies {
            return true;
        }
        let command = &self.agents[attacker];
        if self.campaign
            && command.explicit_fire == Some(super::ExplicitFire::Shared)
            && !command.retaliate
            && matches!(command.order, super::Order::Attack { target: id } if id == self.units[target].id)
        {
            return self.player_controls_at(attacker) && self.hostile_contact(attacker, target);
        }
        self.hostile_contact(attacker, target)
    }

    /// Note a combat kill for organic XP. Credits each victim at most once until cull.
    /// The damage path does not override the alliance check for experience.
    pub fn abilities_note_kill(&mut self, killer: u32, victim: u32, _special: bool) -> bool {
        if killer == 0 || victim == 0 || killer == victim {
            return false;
        }
        let Some(vi) = self.index_of(victim) else {
            return false;
        };
        let Some(row) = self.abilities.rows.get_mut(vi) else {
            return false;
        };
        if row.dont_score || row.last_kill_credit == self.abilities.kill_epoch {
            return false;
        }
        row.last_kill_credit = self.abilities.kill_epoch;
        self.abilities_award_kill_inner(killer, vi)
    }

    /// Award kill XP to `killer` for destroying `victim`. Returns true on promotion.
    pub fn abilities_award_kill(&mut self, killer: u32, victim: u32) -> bool {
        self.abilities_note_kill(killer, victim, false)
    }

    /// Current replacement cost uses the selected object's own house and
    /// discounts, even when several houses share a tactical side.
    pub fn selection_cost(&self, id: u32) -> Option<u32> {
        let ui = self.index_of(id)?;
        let house = self
            .controlling_house(ui)
            .and_then(|slot| self.abilities.mission_crew.get(&slot))
            .or_else(|| {
                self.abilities
                    .crew_houses
                    .get(usize::from(self.units[ui].side))
            });
        Some(HouseQuotes::value(house, self.abilities.rows.get(ui)?))
    }

    fn abilities_award_kill_inner(&mut self, killer: u32, vi: usize) -> bool {
        let victim_row = &self.abilities.rows[vi];
        let house = self
            .controlling_house(vi)
            .and_then(|slot| self.abilities.mission_crew.get(&slot))
            .or_else(|| {
                self.abilities
                    .crew_houses
                    .get(usize::from(self.units[vi].side))
            });
        let cost_of = |row: &UnitAbility| HouseQuotes::value(house, row);
        let amount = kill_xp(cost_of(victim_row), victim_row.veteran.level);
        if amount == 0 {
            return false;
        }

        // Resolve source ownership and the live recipient at impact. A passenger
        // may have boarded or unloaded while its projectile was in flight.
        enum Recipient {
            Active(usize),
            Rider(usize),
            Occupant(usize),
        }
        let recipient = if let Some(i) = self.index_of(killer) {
            if self.units[i].hp <= 0 || self.declared_ally(i, vi) {
                return false;
            }
            let Some(source) = self.abilities.rows.get(i) else {
                return false;
            };
            if source.veteran.trainable {
                Recipient::Active(i)
            } else if self.agents[i].naval.missile_spawn {
                let Some(owner) = self.index_of(self.agents[i].sortie_home) else {
                    return false;
                };
                Recipient::Active(owner)
            } else if self.is_shelter_unit(i)
                && self.agents[i]
                    .quarters
                    .as_deref()
                    .is_some_and(|q| q.can_fire)
            {
                // The firing queue advances on launch, not on impact.
                let port = self.agents[i]
                    .quarters
                    .as_ref()
                    .map_or(0, |q| q.firing_port);
                let Some(slot) = self.transport.firing_occupant(killer, port) else {
                    return false;
                };
                Recipient::Occupant(slot)
            } else {
                return false;
            }
        } else if let Some((slot, carrier, side)) = self.transport.open_rider(killer) {
            if self.allied(side, self.units[vi].side) {
                return false;
            }
            let Some(host) = self.index_of(carrier) else {
                return false;
            };
            if self.units[host].hp <= 0 {
                return false;
            }
            let Some(source) = self.abilities.rows.get(host) else {
                return false;
            };
            // A trainable transport keeps the award even after reaching the cap.
            if source.veteran.trainable {
                Recipient::Active(host)
            } else {
                Recipient::Rider(slot)
            }
        } else {
            return false;
        };
        let rules = &self.abilities.globals.veteran;
        let (row, agent, occupant) = match recipient {
            Recipient::Active(i) => {
                if self.units[i].hp <= 0 {
                    return false;
                }
                let Some(row) = self.abilities.rows.get_mut(i) else {
                    return false;
                };
                (row, &mut self.agents[i], false)
            }
            Recipient::Rider(slot) | Recipient::Occupant(slot) => {
                let (row, agent) = self.transport.rider_combat_mut(slot);
                (row, agent, matches!(recipient, Recipient::Occupant(_)))
            }
        };
        let cost = cost_of(row);
        let gained = gain_xp(&mut row.veteran, amount, cost, occupant, rules);
        if gained == 0 {
            return false;
        }
        Self::grant_passives(row, &self.abilities.globals);
        if row.veteran.is_elite() {
            Self::equip_elite(row, agent);
            if occupant
                && let Some(i) = self.index_of(killer)
                && let Some(q) = self.agents[i].quarters.as_deref()
            {
                self.bind_firing_port(i, q.firing_port);
            }
        }
        true
    }

    /// Drop kill-credit marks after cull so the next death of a recycled id can score.
    pub(super) fn abilities_clear_kill_awards(&mut self) {
        self.abilities.kill_epoch = self.abilities.kill_epoch.wrapping_add(1);
    }

    pub(super) fn graduate_infantry(&mut self, id: u32) {
        let Some(ui) = self.index_of(id) else { return };
        self.abilities.rows[ui]
            .veteran
            .graduate(&self.abilities.globals.veteran);
        self.apply_veteran_passives(ui);
        if self.abilities.rows[ui].veteran.is_elite() {
            self.apply_elite_weapons(ui);
        }
    }

    /// Script / crate promote by steps.
    pub fn abilities_promote(&mut self, id: u32, steps: u8) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if ui >= self.abilities.rows.len() || self.units[ui].hp <= 0 {
            return false;
        }
        let rules = self.abilities.globals.veteran;
        let gained = promote(&mut self.abilities.rows[ui].veteran, steps, &rules);
        if gained == 0 {
            return false;
        }
        self.apply_veteran_passives(ui);
        if self.abilities.rows[ui].veteran.is_elite() {
            self.apply_elite_weapons(ui);
        }
        true
    }

    /// Force decloak (damage / fire / order).
    pub fn abilities_uncloak(&mut self, id: u32) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if ui >= self.abilities.rows.len() {
            return false;
        }
        if self.abilities.rows[ui].cloak.uncloak() {
            self.abilities
                .pulses
                .push(AbilityPulse::CloakChanged { id, cloaked: false });
            true
        } else {
            false
        }
    }

    /// Damage notification by unit id: decloak + reveal disguise.
    pub fn abilities_on_damage_id(&mut self, id: u32) {
        if let Some(ui) = self.index_of(id) {
            self.abilities_on_damage(ui);
        }
    }

    /// Damage notification by unit index: decloak + reveal disguise.
    pub fn abilities_on_damage(&mut self, ui: usize) {
        if ui >= self.units.len() || ui >= self.abilities.rows.len() {
            return;
        }
        let id = self.units[ui].id;
        if self.abilities.rows[ui].cloak.uncloak() {
            self.abilities
                .pulses
                .push(AbilityPulse::CloakChanged { id, cloaked: false });
        }
        if self.abilities.rows[ui].disguise.reveal() {
            self.abilities
                .pulses
                .push(AbilityPulse::DisguiseChanged { id, active: false });
        }
    }

    /// Bind only crew-capable infantry. Keys here are rules indices plus one,
    /// as in CrewTables, independent of the packed building type keys.
    pub fn set_crew_types(&mut self, types: impl IntoIterator<Item = (u16, i32, u8)>) {
        let rows = &mut self.abilities.crew_types;
        rows.clear();
        for (key, strength, mobility) in types {
            if key == 0 || strength <= 0 {
                continue;
            }
            let i = usize::from(key);
            if rows.len() <= i {
                rows.resize(i + 1, None);
            }
            rows[i] = Some(CrewType { strength, mobility });
        }
    }

    /// Prices for both sides of the experience fraction come from the
    /// victim's house. Update only on a change of country or production costs.
    pub fn set_experience_prices(
        &mut self,
        side: u8,
        prices: impl IntoIterator<Item = (u16, u32)>,
    ) {
        let houses = &mut self.abilities.crew_houses;
        let i = usize::from(side);
        if houses.len() <= i {
            houses.resize_with(i + 1, HouseQuotes::default);
        }
        houses[i].replace_prices(prices);
    }

    pub fn set_mission_experience_prices(
        &mut self,
        slot: u32,
        prices: impl IntoIterator<Item = (u16, u32)>,
    ) {
        self.abilities
            .mission_crew
            .entry(slot)
            .or_default()
            .replace_prices(prices);
    }

    /// Country side of the current owner, including transfers between mission
    /// houses represented by the same tactical side.
    pub fn owner_faction_at(&self, index: usize) -> Option<u8> {
        self.owner_faction(self.units.get(index)?.side, self.agents.get(index)?)
    }

    /// A passenger retains its own house while off the map. Several mission
    /// houses can share a tactical side and still field different weapons.
    pub(super) fn owner_faction(&self, side: u8, agent: &super::Agent) -> Option<u8> {
        self.owner_slot(side, agent.house)
            .and_then(|slot| self.abilities.mission_crew.get(&slot))
            .or_else(|| self.abilities.crew_houses.get(usize::from(side)))
            .map(|house| house.faction)
    }

    /// Works for both a roster unit and the detached row in a cargo slot.
    pub(super) fn recycling_value(&self, side: u8, agent: &super::Agent, type_key: u16) -> u32 {
        self.owner_slot(side, agent.house)
            .and_then(|slot| self.abilities.mission_crew.get(&slot))
            .or_else(|| self.abilities.crew_houses.get(usize::from(side)))
            .and_then(|h| h.quotes.get(usize::from(type_key)).copied().flatten())
            .map_or_else(
                || agent.quarters.as_ref().map_or(0, |q| q.refund),
                |q| q.refund,
            )
    }

    pub(super) fn roster_recycling_value(&self, ui: usize) -> u32 {
        let key = self.abilities.rows.get(ui).map_or(0, |row| row.type_key);
        self.recycling_value(self.units[ui].side, &self.agents[ui], key)
    }

    /// Refresh one house when its country or production discounts change.
    pub fn set_crew_quotes(
        &mut self,
        side: u8,
        faction: u8,
        quotes: impl IntoIterator<Item = (u16, u32, bool)>,
    ) {
        let houses = &mut self.abilities.crew_houses;
        let i = usize::from(side);
        if houses.len() <= i {
            houses.resize_with(i + 1, HouseQuotes::default);
        }
        houses[i].replace(faction, quotes);
    }

    /// Several distinct campaign houses can share one tactical side.
    pub fn set_mission_crew_quotes(
        &mut self,
        slot: u32,
        faction: u8,
        quotes: impl IntoIterator<Item = (u16, u32, bool)>,
    ) {
        self.abilities
            .mission_crew
            .entry(slot)
            .or_default()
            .replace(faction, quotes);
    }

    /// A transport uses its passenger evacuation rules even when empty.
    /// Only a crewed vehicle without seats rolls for a single wounded driver.
    pub(super) fn record_vehicle_crew(&mut self, index: usize, [x, y, _]: [i32; 3], deck: bool) {
        let unit = self.units[index];
        if self.agents[index].lift[0] != 0
            || !self.abilities.rows.get(index).is_some_and(|r| r.crewed)
            || self.skirmish_eliminated(unit.side)
        {
            return;
        }
        let owner = self.controlling_house(index);
        let Some(house) = owner
            .and_then(|slot| self.abilities.mission_crew.get(&slot))
            .or_else(|| self.abilities.crew_houses.get(usize::from(unit.side)))
        else {
            return;
        };
        let crew = self.abilities.globals.crew;
        let kind = crew.crew_type_for_side(house.faction);
        let roll = self.scenario_rng.range(0..=i32::MAX as u32 - 1);
        if u64::from(roll) * 1000 >= u64::from(crew.escape_1000) * i32::MAX as u64 {
            return;
        }
        let cell = ((x + 128).div_euclid(256), (y + 128).div_euclid(256));
        self.ensure_occupancy();
        self.occ_clear_unit_cells(index);
        self.admit_crew(unit.side, owner, kind, cell, CrewSite::Vehicle { deck });
    }

    /// The destruction pass visits the actual foundation in order. A zero
    /// initial budget skips it; exhausting it on a successful exit does not
    /// suppress the remaining ground damage. Sales have their own exit path.
    pub(super) fn record_crew_site(&mut self, index: usize) {
        if self.units[index].kind != super::KIND_BASE {
            return;
        }
        let Some(row) = self.abilities.rows.get(index).filter(|r| r.crewed) else {
            return;
        };
        let unit = self.units[index];
        let owner = self.controlling_house(index);
        let Some(house) = owner
            .and_then(|slot| self.abilities.mission_crew.get(&slot))
            .or_else(|| self.abilities.crew_houses.get(usize::from(unit.side)))
        else {
            return;
        };
        let Some(&Some(quote)) = house.quotes.get(usize::from(row.type_key)) else {
            return;
        };
        let faction = house.faction;
        let captured = row.captured;
        let yard = row.construction_yard;
        let crew = self.abilities.globals.crew;
        let divisor = u32::from(crew.divisor_for_side(faction)) << u32::from(captured);
        let Some(credit) = quote.refund.checked_div(divisor) else {
            return;
        };
        // Defeat cancels evacuation, but damage still visits every cell.
        let mut remaining = if self.skirmish_eliminated(unit.side) {
            0
        } else {
            credit.clamp(1, 5)
        };
        // A planted charge that has not gone off yet makes an escape more
        // likely, as long as its planter lives.
        let charged = self.agents[index]
            .charge_attacker
            .is_some_and(|planter| self.index_of(planter).is_some());
        let bound = if charged { 1 } else { 2 } + if captured { 6 } else { 0 };
        let (w, h) = self.structure_size(unit.id).unwrap_or((1, 1));
        let berth = self.has_refinery_dock(unit.id);
        self.ensure_occupancy();
        self.occ_clear_unit_cells(index);
        for dy in 0..h {
            for dx in 0..w {
                if berth && dx == w - 1 && dy == h / 2 {
                    continue;
                }
                let (x, y) = (unit.x + dx, unit.y + dy);
                if remaining > 0 && self.scenario_rng.range(0..=bound) == 1 {
                    let kind = if self.draws_engineer(yard, captured) {
                        crew.engineer
                    } else if quote.armed && self.scenario_rng.range(0..=99) < 15 {
                        crew.technician
                    } else {
                        crew.crew_type_for_side(faction)
                    };
                    if self.admit_crew(
                        unit.side,
                        owner,
                        kind,
                        (x, y),
                        CrewSite::Building(unit.x, unit.y, w, h),
                    ) {
                        remaining -= 1;
                    }
                }
                if self.terrain_passable(x, y, super::MOBILITY_LAND) {
                    let burn = self.scenario_rng.range(0..=99) < 50;
                    let heading = self.scenario_rng.next_u32() as u8;
                    let [mx, my, _] = self.radial_point([x * 256, y * 256, 0], 128, heading);
                    self.field_resolve_mark((mx + 128) >> 8, (my + 128) >> 8, burn, false, true);
                }
            }
        }
    }

    /// One member of the crew of a building in four is an Engineer, but only a
    /// construction yard of its first owner has them. The draw precedes the
    /// test for the yard.
    fn draws_engineer(&mut self, yard: bool, captured: bool) -> bool {
        !captured && self.scenario_rng.range(0..=99) < 25 && yard
    }

    fn admit_crew(
        &mut self,
        side: u8,
        owner: Option<u32>,
        kind: u16,
        cell: (i32, i32),
        site: CrewSite,
    ) -> bool {
        let Some(&Some(profile)) = self.abilities.crew_types.get(usize::from(kind)) else {
            return false;
        };
        let report = self.allocate_unit_report();
        let Some(c) = self.cell_index(cell.0, cell.1) else {
            return false;
        };
        let deck = matches!(site, CrewSite::Vehicle { deck: true });
        let mark = self.deck_mark(c, deck && self.high_deck_at(c));
        let passable = if deck {
            self.deck_allowed(c, profile.mobility)
        } else {
            self.terrain_passable_at(c, profile.mobility)
        };
        if !passable || (mark != 0 && !self.mark_is_living_infantry(mark)) {
            return false;
        }
        // Centre requests choose an open quadrant in this cell only. No
        // spiral to an adjacent cell, and no health/heading roll on failure.
        let Some(slot) = self.choose_infantry_slot(0, cell, deck, 0, false) else {
            return false;
        };
        let strength = profile.strength as u32;
        let limit = match site {
            CrewSite::Vehicle { .. } => (strength / 2).max(1),
            CrewSite::Building(..) => strength,
        };
        let hp = self.scenario_rng.range(5.min(limit)..=limit) as i32;
        let scatter = match site {
            CrewSite::Building(..) => self.scenario_rng.range(0..=4) as u8,
            CrewSite::Vehicle { .. } => 0,
        };
        self.abilities.crew_arrivals.push_back(CrewArrival {
            after_effect: self
                .projectiles
                .effect_prefix
                .map(|_| self.projectiles.animation_id),
            side,
            owner,
            kind,
            cell,
            site,
            slot,
            report,
            hp,
            mobility: profile.mobility,
            scatter,
        });
        true
    }

    pub fn has_crew_arrivals(&self) -> bool {
        !self.abilities.crew_arrivals.is_empty()
    }

    /// Materialize one accepted survivor at a safe insertion boundary.
    /// A failed placement never substitutes a different foundation or slot.
    pub fn place_next_crew(&mut self, id: u32) -> Option<(u16, u8)> {
        let a = self.abilities.crew_arrivals.pop_front()?;
        let (x, y) = a.cell;
        let unit = super::Unit {
            id,
            side: a.side,
            x,
            y,
            kind: KIND_INFANTRY,
            hp: a.hp,
        };
        let deck = matches!(a.site, CrewSite::Vehicle { deck: true });
        if !self.spawn_foot_at(unit, a.mobility, a.slot, deck, Some(a.report)) {
            return None;
        }
        if let Some(slot) = a.owner {
            self.assign_mission_house(id, slot);
        }
        let ui = self.index_of(id)?;
        if let CrewSite::Building(x, y, w, h) = a.site {
            self.scatter_survivor(ui, a.scatter, (x, y, w, h));
            if let Some(after) = a.after_effect
                && matches!(self.agents[ui].order, super::Order::Move { .. })
            {
                self.queue_crew_stride(id, after);
            }
        }
        // Assign the owner's mission after scattering. Hunt waits for the
        // escape route to finish and engineers use their own capture search.
        if self.computer_controlled(ui)
            && (matches!(a.site, CrewSite::Vehicle { .. })
                || (self.campaign && !self.passive_owner(ui)))
        {
            self.power_set_hunt(id, true);
        }
        Some((a.kind, a.side))
    }

    /// The arriving infantry already has an escape order when its locomotor
    /// is bound. Its first Move visit belongs to the next object pass, even
    /// when that pass is still ahead of us in this simulation step.
    pub fn activate_survivor(&mut self, id: u32, guard_ticks: u32) {
        let Some(i) = self.index_of(id) else { return };
        self.scenario_ground_guard(id, guard_ticks);
        if matches!(self.agents[i].order, super::Order::Move { .. }) {
            self.start_move_maneuver(i, true);
        }
        self.agents[i].scan.start_on_visit(self.tick);
    }

    /// Crew appended after the normal movement pass still own an object
    /// visit before the houses act. Early arrivals already went through
    /// that pass. A failed scatter and a vehicle bailout have no escape order.
    pub fn visit_crew_escapes(&mut self, first: usize) {
        for ui in first..self.units.len() {
            if self.agents[ui].maneuver == super::maneuvers::Maneuver::WalkMove {
                self.ensure_occupancy();
                self.resolve_movers(ui..ui + 1, true);
            }
        }
    }

    /// Plan the crew that leaves a sold unit. The refund pays for its members.
    pub fn queue_sale_crew(&mut self, id: u32, refund: u32, house_side: u8) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if ui >= self.abilities.rows.len() || !self.abilities.rows[ui].crewed {
            return false;
        }
        let u = self.units[ui];
        let divisor = self.abilities.globals.crew.divisor_for_side(house_side);
        let count = survivor_count(refund, divisor, u.kind == KIND_TANK);
        if count == 0 {
            return false;
        }
        let row = &self.abilities.rows[ui];
        let (yard, captured) = (row.construction_yard, row.captured);
        let mut engineer = None;
        for member in 0..count {
            // Everybody draws. A second Engineer draws again until he is none.
            while self.draws_engineer(yard, captured) {
                if engineer.is_none() {
                    engineer = Some(member);
                    break;
                }
            }
        }
        let plan = SurvivorPlan {
            x: u.x,
            y: u.y,
            side: u.side,
            faction: house_side,
            crew_count: count,
            engineer,
            from_building: u.kind == KIND_BASE,
            source: id,
        };
        self.abilities.mutation.enqueue_survivors(plan);
        self.abilities
            .pulses
            .push(AbilityPulse::SurvivorsQueued { source: id, count });
        true
    }

    /// Per-tick ability clocks: cloak, disguise, self-heal, building repair, dock,
    /// powered-unit, overpower prune, delayed drains (pulses only).
    pub fn tick_abilities(&mut self) {
        self.abilities.ensure_len(self.units.len());
        self.tick_powered_units();
        self.tick_overpower();
        self.tick_unit_abilities();
        self.tick_self_heal();
        self.tick_building_repairs();
        self.tick_dock_repair();
        self.tick_ability_queues();
    }

    fn health_band_at(&self, ui: usize) -> HealthBand {
        self.health_band_of(ui, self.units[ui].hp)
    }

    /// Visible condition of a unit with `hp` left.
    pub(super) fn health_band_of(&self, ui: usize, hp: i32) -> HealthBand {
        let max = self.unit_max_hp(ui).max(1);
        let hp = hp.max(0);
        let percent = ((hp as i64) * 100 / i64::from(max)) as u16;
        let g = &self.abilities.globals;
        HealthBand::from_percent(percent, g.condition_yellow_1000, g.condition_red_1000)
    }

    fn apply_veteran_passives(&mut self, ui: usize) {
        if ui >= self.abilities.rows.len() {
            return;
        }
        Self::grant_passives(&mut self.abilities.rows[ui], &self.abilities.globals);
    }

    fn grant_passives(row: &mut UnitAbility, globals: &AbilityGlobals) {
        let fresh = fresh_passive_bits(&row.veteran);
        if fresh == 0 {
            return;
        }
        if fresh & ability_bits::SELF_HEAL != 0 {
            row.self_heal.enabled = true;
        }
        if fresh & ability_bits::CLOAK != 0 && !row.cloak.enabled {
            let delay = globals.cloak_delay_ticks;
            let sub = row.cloak.needs_submerge;
            row.cloak.bind(true, delay, sub);
        }
        if fresh & ability_bits::EXPLODES != 0 {
            row.explodes = true;
        }
        if fresh & ability_bits::RADAR_INVISIBLE != 0 {
            row.radar_invisible = true;
            row.detect.radar_invisible = true;
        }
        if fresh & ability_bits::SENSORS != 0 {
            row.detect.sensors = true;
        }
        if fresh & ability_bits::C4 != 0 {
            row.c4 = true;
        }
        if fresh & ability_bits::GUARD_AREA != 0 {
            row.guard_area = true;
        }
        if fresh & ability_bits::CRUSHER != 0 {
            row.crusher = true;
        }
        mark_granted(&mut row.veteran, fresh);
    }

    pub fn power_source_sides(&self) -> impl Iterator<Item = u8> + '_ {
        self.abilities.power_sources.iter().filter_map(|&id| {
            let unit = self.units.get(self.index_of(id)?)?;
            (unit.kind == KIND_BASE && unit.hp > 0).then_some(unit.side)
        })
    }

    pub(super) fn offline_at(&self, ui: usize) -> bool {
        self.abilities
            .rows
            .get(ui)
            .is_some_and(|row| row.powered.offline)
    }

    fn tick_powered_units(&mut self) {
        let mut online = core::mem::take(&mut self.abilities.next_online);
        online.clear();
        let mut sources = core::mem::take(&mut self.abilities.power_sources);
        sources.retain(|&id| {
            let Some(ui) = self.index_of(id) else {
                return false;
            };
            let unit = self.units[ui];
            let key = self.abilities.rows[ui].powers_key;
            if unit.hp <= 0 || unit.kind != KIND_BASE || key == 0 {
                return false;
            }
            if self.buildup(id).is_none()
                && self.is_building_turned_on(id)
                && !self.is_warped(id)
                && !self.is_drain_victim(id)
                && self.detector_powered(ui, true)
                && !self.grid_drained(unit.side)
            {
                online.push((unit.side, key));
            }
            true
        });
        self.abilities.power_sources = sources;
        // Hosts can also supply a typed list for centers outside the rules binding.
        for center in &self.abilities.centers {
            if center.operational()
                && let Some(i) = self.index_of(center.building)
                && self.units[i].hp > 0
            {
                online.push((self.units[i].side, center.powers_key));
            }
        }
        online.sort_unstable();
        online.dedup();
        if online != self.abilities.online_types {
            // Only the first operational center or the last loss switches a fleet.
            // A preplaced vehicle with no center checks its supply at cell entry.
            let previous = core::mem::replace(&mut self.abilities.online_types, online);
            for ui in (0..self.units.len()).rev() {
                let state = self.abilities.rows[ui].powered;
                if !state.enabled || self.units[ui].hp <= 0 {
                    continue;
                }
                let key = (self.units[ui].side, state.type_key);
                let supplied = self.abilities.online_types.binary_search(&key).is_ok();
                if supplied != previous.binary_search(&key).is_ok() {
                    self.switch_unit_power(ui, !supplied, true);
                }
            }
            self.abilities.next_online = previous;
        } else {
            self.abilities.next_online = online;
        }
    }

    pub(super) fn check_cell_power(&mut self, ui: usize, cell: (i32, i32)) {
        let Some(row) = self.abilities.rows.get(ui) else {
            return;
        };
        let state = row.powered;
        if !state.enabled || state.offline || self.units[ui].hp <= 0 {
            return;
        }
        let key = (self.units[ui].side, state.type_key);
        if self.abilities.online_types.binary_search(&key).is_err()
            && !self.structure_on_cell(cell.0, cell.1)
        {
            self.switch_unit_power(ui, true, false);
        }
    }

    fn switch_unit_power(&mut self, ui: usize, offline: bool, from_center: bool) {
        if !self.abilities.rows[ui].powered.set_offline(offline) {
            return;
        }
        let id = self.units[ui].id;
        if offline {
            // The current stride has already reserved its head. Cancel future
            // destinations without snapping the hull back to its old cell.
            self.cancel_unit_orders(&[id]);
            let agent = &mut self.agents[ui];
            agent.order = Order::Idle;
            agent.maneuver = super::maneuvers::Maneuver::None;
            agent.retaliate = false;
            agent.scan.clear_opportunity();
        }
        self.abilities.pulses.push(AbilityPulse::PowerOffline {
            id,
            offline,
            from_center,
        });
    }

    /// Rank effects apply at award time. Present the final rank once on the
    /// next active visit, including passengers rejoining the roster on unload.
    fn sample_promotion(&mut self, ui: usize) {
        let veteran = &mut self.abilities.rows[ui].veteran;
        let level = veteran.level;
        if level == veteran.announced || self.units[ui].in_parasite_limbo() {
            return;
        }
        let previous = core::mem::replace(&mut veteran.announced, level);
        if level <= previous {
            return;
        }
        let elite = veteran.is_elite();
        if elite {
            veteran.elite_at = Some(self.tick);
        }
        self.abilities.pulses.push(AbilityPulse::Promoted {
            id: self.units[ui].id,
            level,
        });
        self.emit_visual(ui, super::CombatVisualKind::Promoted { elite });
    }

    fn tick_unit_abilities(&mut self) {
        self.abilities.disguise_visits.clear();
        self.abilities.repair_sites.clear();
        let n = self.units.len().min(self.abilities.rows.len());
        for ui in 0..n {
            if self.units[ui].hp <= 0 {
                continue;
            }
            self.sample_promotion(ui);
            let id = self.units[ui].id;
            let u = self.units[ui];
            if u.kind == super::KIND_BASE
                && u.side != super::SIDE_PLAYER
                && !self.agents[ui].computer_repair_disabled
            {
                if u.hp < self.unit_max_hp(ui) {
                    self.abilities
                        .repair_sites
                        .push((id, u.side, self.controlling_house(ui)));
                } else {
                    self.agents[ui].computer_repairing = false;
                }
            }
            let state = &self.abilities.rows[ui].disguise;
            if self.units[ui].kind == KIND_TANK && state.can_disguise && !state.perma {
                self.abilities.disguise_visits.push(id);
            }
            let cloak = self.abilities.rows[ui].cloak;
            if !cloak.enabled {
                continue;
            }
            let may_cloak = if self.tick < self.agents[ui].disabled_until
                || self.units[ui].in_parasite_limbo()
            {
                false
            } else if cloak.needs_submerge {
                self.agents[ui].naval.underwater
            } else {
                !cloak.active && cloak.cooldown <= 1 && self.can_start_cloak(ui)
            };
            if self.abilities.rows[ui].cloak.tick(may_cloak) {
                // A dynamic dive already dispatched the move on completion.
                if !cloak.needs_submerge || !self.agents[ui].naval.dive_enabled() {
                    self.scatter_after_cloak(ui);
                }
                self.abilities
                    .pulses
                    .push(AbilityPulse::CloakChanged { id, cloaked: true });
            }
        }
    }

    fn tick_self_heal(&mut self) {
        if !self.abilities.globals.repair.self_heal_due(self.tick) {
            return;
        }
        for (ui, row) in self
            .abilities
            .rows
            .iter()
            .enumerate()
            .take(self.units.len())
        {
            if !row.self_heal.enabled || self.chrono_source_held(ui) {
                continue;
            }
            let hp = self.units[ui].hp;
            if hp > 0 && hp < self.unit_max_hp(ui) {
                self.units[ui].hp += 1;
            }
        }
    }

    fn tick_dock_repair(&mut self) {
        let n = self.units.len().min(self.abilities.rows.len());
        // One cargo scan for all pads — filter by carrier below (no per-dock full walk).
        let mut pairs = core::mem::take(&mut self.abilities.scratch_pairs);
        pairs.clear();
        self.append_dock_repair_cargo(&mut pairs);
        for ui in 0..n {
            if self.units[ui].hp <= 0 || self.units[ui].kind != KIND_BASE {
                continue;
            }
            if !self.abilities.rows[ui].dock.enabled {
                continue;
            }
            let pad = self.units[ui].id;
            let powered = self.weapon_powered(ui);
            let pad_side = self.units[ui].side;
            self.abilities.scratch_ids.clear();
            for &(carrier, pid) in &pairs {
                if carrier == pad {
                    self.abilities.scratch_ids.push(pid);
                }
            }
            let has = !self.abilities.scratch_ids.is_empty();
            if !self.abilities.rows[ui].dock.tick_ready(has, powered) {
                continue;
            }
            let mut repaired = false;
            let step = i32::from(self.abilities.rows[ui].dock.step.max(1));
            let percent = self.abilities.rows[ui].dock.percent_1000;
            let ids = core::mem::take(&mut self.abilities.scratch_ids);
            for &pid in &ids {
                // Docked units live in limbo cargo (ability row owned there).
                let Some(view) = self.cargo_repair_view(pid) else {
                    continue;
                };
                if view.hp <= 0 {
                    continue;
                }
                // Friendly only.
                if view.side != pad_side {
                    continue;
                }
                let max = view.max_hp;
                if view.hp >= max {
                    // Full → finish pulse + undock is match/transport's job.
                    self.abilities
                        .pulses
                        .push(AbilityPulse::RepairFinished { unit: pid, pad });
                    continue;
                }
                let purchase = view.purchase;
                let human = pad_side == super::SIDE_PLAYER || self.remote_human(pad_side);
                let credits = if human {
                    self.human_credits(pad_side).unwrap_or_default()
                } else {
                    u32::MAX
                };
                let (heal, cost) =
                    repair::dock_repair_step(view.hp, max, purchase, credits, step as u16, percent);
                if heal <= 0 {
                    continue;
                }
                if cost > 0 && human && !self.spend_human(pad_side, cost) {
                    continue;
                }
                if self.heal_hitpoints(pid, heal) {
                    if !repaired {
                        self.abilities
                            .pulses
                            .push(AbilityPulse::RepairStarted { unit: pid, pad });
                    }
                    repaired = true;
                }
            }
            self.abilities.scratch_ids = ids;
            self.abilities.rows[ui].dock.finish_pass(repaired);
        }
        self.abilities.scratch_pairs = pairs;
        self.abilities.scratch_pairs.clear();
        self.abilities.scratch_ids.clear();
    }

    fn tick_ability_queues(&mut self) {
        let now = self.tick;
        // Peek only — match drains via `drain_mutations` / `drain_delayed_spawns`.
        let mut due_m = core::mem::take(&mut self.abilities.scratch_mutations);
        let mut due_d = core::mem::take(&mut self.abilities.scratch_delayed);
        self.abilities
            .mutation
            .collect_due_mutations(now, &mut due_m);
        self.abilities.mutation.collect_due_delayed(now, &mut due_d);
        for job in &due_m {
            self.abilities.pulses.push(AbilityPulse::MutationReady {
                victim: job.victim.id,
                infantry_type: job.infantry_type,
            });
        }
        for job in &due_d {
            self.abilities.pulses.push(AbilityPulse::DelayedSpawnReady {
                parent: job.parent,
                child_type: job.child_type,
            });
        }
        due_m.clear();
        due_d.clear();
        self.abilities.scratch_mutations = due_m;
        self.abilities.scratch_delayed = due_d;
    }

    /// Heal any living unit (including buildings and limbo cargo) up to max HP.
    pub fn heal_hitpoints(&mut self, id: u32, amount: i32) -> bool {
        if amount <= 0 {
            return false;
        }
        if let Some(ui) = self.index_of(id) {
            if self.units[ui].hp <= 0 {
                return false;
            }
            let max = self.unit_max_hp(ui);
            let before = self.units[ui].hp;
            if before >= max {
                return false;
            }
            let next = before.saturating_add(amount).min(max);
            if next == before {
                return false;
            }
            self.parasite_host_damage(id, 0, -amount);
            self.units[ui].hp = next;
            self.agents[ui].estimate.heal(next - before, next);
            if next == max && self.units[ui].kind == KIND_BASE {
                self.set_auto_repair(id, false);
            }
            return true;
        }
        // Docked / hospital / transport riders keep HP on the cargo entry.
        self.heal_carried(id, amount)
    }
}

#[cfg(test)]
mod tests;
