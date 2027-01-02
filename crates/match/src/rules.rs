//! Compact techno rules index over pre-parsed INI sections.

mod abilities;
pub(crate) mod ai_plan;
mod build_rate;
mod construction;
mod factory_lane;
mod general;
mod land;
mod missiles;
mod power_access;
mod resource_economy;
mod teams;
mod weapons;
mod wing;
pub(crate) mod zone;

pub use abilities::{AbilityProfile, CostBonus, Country, CountrySide, ProduceCash, veteran_bit};
pub use build_rate::BuildRate;
pub use construction::Construction;
pub(crate) use factory_lane::FactoryLane;
pub use factory_lane::has_factory_bib;
pub use general::{
    AudioVisualGlobals, CombatGlobals, CrewGlobals, EngineerGlobals, General, HoverGlobals,
    LightningGlobals, MineralGlobals, MutationGlobals, ParadropEntry, ParadropGlobals,
    PrereqCategory, PrismGlobals, RadarGlobals, RadiationGlobals, RepairGlobals, SlaveMinerGlobals,
    ThreatGlobals, VeteranGlobals,
};
pub(crate) use land::LAND_SECTIONS;
pub use land::buildable_terrain;
pub use rera21_sim::battle::RecruitMission;
pub(crate) use resource_economy::ResourceFlags;
pub(crate) use teams::SkirmishTeam;
pub use weapons::{WarheadProfile, WeaponFlags, WeaponIndex, crew_occupy_weapon_name};
pub use wing::{effective_flight_level, is_pad_aircraft};

pub(crate) use weapons::{parse_ballistics, resolve_weapon};

use std::collections::{BTreeMap, BTreeSet};

use rera21_sim::battle::{
    Ballistics, BarracksDoor, CrateRules, InfantryDeploy, LocomotorKind, NavalProfile, Overload,
    PowerupKind, PowerupWeight, Quarters, RadiationRules, SparkProfile, Special, WallMaterial,
    WeaponSpec,
};
use rera21_sim::map::terrain::OverlayLand;

/// Ordered INI sections: section name → `(key, value)` entries.
pub type Sections = BTreeMap<String, Vec<(String, String)>>;

/// Body sequence lengths in simulation frames for a single infantry type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct InfantryDeployTiming {
    pub deploy: u16,
    pub undeploy: u16,
    pub fire: u16,
    /// Die1, Die2, WetDie1 and WetDie2. A missing sequence leaves no body.
    #[serde(default)]
    pub death: [u16; 4],
}

const MAX_TECHNOS: usize = u16::MAX as usize;
pub(super) const MAX_NAME: usize = 256;
const MAX_VALUE: usize = 4_096;
const MAX_BURST_DELAYS: usize = 7;
const DEFAULT_CONDITION_RED: u8 = 25;
const DEFAULT_OCCUPY_RANGE_CELLS: i32 = 5;
const VERSE_SLOTS: usize = 11;

const DEFAULT_QUEUE_CAPACITY: usize = 30;
const MIN_FOUNDATION: i32 = 1;
/// Number of empty cells permitted between foundations when Adjacent is omitted.
pub const DEFAULT_ADJACENT: i32 = 3;
const DEFAULT_ORE_VALUE: u32 = 25;
const DEFAULT_GEM_VALUE: u32 = 50;
/// General.HarvesterTooFarDistance default (rules.ini); beyond this, return waits in queue.
const DEFAULT_HARVESTER_TOO_FAR: u32 = 5;
const MAX_MINER_STORAGE: u32 = 65_535;
/// Hard / medium / easy.
const DEFAULT_HARVESTERS_PER_REFINERY: [u32; 3] = [2, 2, 1];
/// Hard / medium / easy.
const DEFAULT_AI_SLAVE_MINER_NUMBER: [u32; 3] = [4, 3, 2];
/// TODO(compat): temporary three-faction MCV ids when General.BaseUnit is empty.
const DEFAULT_BASE_UNIT_IDS: &[&str] = &["AMCV", "SMCV", "PCV"];

/// One numbered TaskForce demand, resolved against this ruleset's Techno table.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SkirmishMember {
    pub(crate) slot: u32,
    pub(crate) count: u32,
    pub(crate) type_id: String,
    /// Unresolved types stay in the demand list so a team cannot silently shrink.
    pub(crate) index: Option<u16>,
}

/// Authored buildings exist even if they cannot be selected, damaged,
/// occupied or captured. Walls and invisible markers use separate layers.
pub fn map_structure(rules: &crate::mission::Sections, name: &str) -> bool {
    let Some(entries) = rules.get(name).or_else(|| {
        rules
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    }) else {
        return false;
    };
    let field = |key: &str| {
        entries
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map_or("", |(_, v)| v.trim())
    };
    let yes = |key| parse_bool(field(key), false);
    parse_i32_floor(field("Strength")).is_some_and(|hp| hp > 0)
        && !yes("Wall")
        && !yes("InvisibleInGame")
}

/// A crate drawn on the map as an overlay.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CrateOverlay {
    /// The crate floats on water.
    pub water: bool,
    /// Bonus of this crate image in a single player mission.
    pub solo: Option<PowerupKind>,
}

/// What the rules say about the types in `[OverlayTypes]`.
#[derive(Default)]
struct OverlayTypes {
    /// One entry for each map overlay slot. Overlays that are not walls have strength 0.
    walls: Vec<WallMaterial>,
    land: Vec<Option<OverlayLand>>,
    wall_names: BTreeMap<u16, String>,
    /// Wall building index → overlay slot.
    wall_links: BTreeMap<u16, u16>,
    /// Overlay slot → crate.
    crates: BTreeMap<u16, CrateOverlay>,
    rubble: Option<u16>,
}

/// After all INI layers have been resolved, a type keeps the same row for
/// the entire session. The name index stores only row numbers. Editing a
/// type through either access path therefore updates the same object.
#[derive(Default, Debug)]
struct TechnoCatalog {
    rows: Box<[Techno]>,
    keys: Box<[String]>,
    slots: Box<[u16]>,
}

impl TechnoCatalog {
    // The load limit leaves u16::MAX unused as a row number.
    const EMPTY: u16 = u16::MAX;
    const PROBES: usize = 8;

    fn new(by_id: BTreeMap<String, Techno>, keys: Vec<String>) -> Self {
        debug_assert!(keys.len() <= MAX_TECHNOS);
        debug_assert!(by_id.keys().eq(&keys));
        let size = (2 * keys.len()).next_power_of_two();
        let mut slots = vec![Self::EMPTY; size];
        for (i, key) in keys.iter().enumerate() {
            for pos in Self::probes(key, size) {
                if slots[pos] == Self::EMPTY {
                    slots[pos] = i as u16;
                    break;
                }
            }
        }
        Self {
            rows: by_id.into_values().collect(),
            keys: keys.into_boxed_slice(),
            slots: slots.into_boxed_slice(),
        }
    }

    fn probes(name: &str, size: usize) -> impl Iterator<Item = usize> {
        let hash = name.bytes().fold(0x811c9dc5u32, |h, b| {
            (h ^ u32::from(b.to_ascii_lowercase())).wrapping_mul(0x01000193)
        });
        (0..Self::PROBES).map(move |offset| (hash as usize).wrapping_add(offset) & (size - 1))
    }

    fn find(&self, name: &str) -> Option<usize> {
        let name = name.trim();
        if self.slots.is_empty() || name.len() > MAX_NAME {
            return None;
        }
        for pos in Self::probes(name, self.slots.len()) {
            let slot = self.slots[pos];
            if slot == Self::EMPTY {
                return None;
            }
            let i = usize::from(slot);
            if self.keys[i].eq_ignore_ascii_case(name) {
                return Some(i);
            }
        }
        // Bound work even when many authored ids collide. The complete
        // sorted index remains available, including names omitted above.
        self.keys
            .binary_search_by(|key| {
                key.bytes()
                    .cmp(name.bytes().map(|b| b.to_ascii_lowercase()))
            })
            .ok()
    }
}

/// Indexed techno types from Infantry / Vehicle / Aircraft / Building lists.
#[derive(Debug)]
pub struct Rules {
    pub(crate) powered_dim_256: u16,
    catalog: TechnoCatalog,
    /// CombatDamage Overload*= tables (Mastermind).
    pub overload: Overload,
    pub(crate) controlled_animation: Option<String>,
    /// Infantry/vehicle queue slots: General.MaximumQueuedObjects + 1 (default 30).
    pub queue_capacity: usize,
    /// Non-flying VehicleTypes miners with valid Storage (lowercased id).
    miners: BTreeMap<String, MinerDefinition>,
    /// Zero-based map overlay slots. Non-wall overlays carry no blocking HP.
    pub(crate) overlay_walls: Vec<WallMaterial>,
    pub(crate) overlay_land: Vec<Option<OverlayLand>>,
    /// The overlay section can differ from the building that placed it.
    pub(crate) wall_names: BTreeMap<u16, String>,
    pub(crate) crate_overlays: BTreeMap<u16, CrateOverlay>,
    pub(crate) rubble_overlay: Option<u16>,
    /// Sorted building type indices with their ground footprint.
    pub(crate) rubble_types: Vec<(u16, (i32, i32))>,
    pub(crate) crate_unit: Option<u16>,
    pub(crate) crate_candidates: Vec<(u16, bool)>,
    /// Wall building index → ToOverlay slot, resolved once at load.
    wall_links: BTreeMap<u16, u16>,
    /// Riparius.Value credits per ore unit (default 25).
    pub ore_value: u32,
    /// Cruentus.Value credits per gem unit (default 50).
    pub gem_value: u32,
    /// General.HarvesterTooFarDistance: farther than this → queue beside pad, not reserve.
    pub harvester_too_far: u32,
    /// General.BaseUnit comma list; empty → three-faction MCV fallback.
    pub base_units: Vec<String>,
    /// General.HarvestersPerRefinery shared value or hard/medium/easy list (default [2,2,1]).
    pub harvesters_per_refinery: [u32; 3],
    /// General.AISlaveMinerNumber hard/medium/easy (default [4,3,2]).
    pub ai_slave_miner_number: [u32; 3],
    /// Authored triggers and resolved primary teams in AITriggerTypes row order.
    pub(crate) skirmish_teams: Vec<SkirmishTeam>,
    /// An explicit empty AITriggerTypes section disables default teams.
    pub(crate) has_skirmish_teams: bool,
    pub(crate) ai_plan: Option<ai_plan::PlanRules>,
    /// General.BuildupTime minutes → floor(minutes × 900) blocking ticks (default 0).
    pub buildup_ticks: u32,
    /// Production charge cadence when General.BuildSpeed > 0; else None (legacy entry).
    pub build_rate: Option<BuildRate>,
    /// General.PrerequisiteProcAlternate comma vehicle names; empty → no PROC vehicle substitute.
    pub proc_alternate: Vec<String>,
    /// Candidate order follows the INI registries, independent of the lookup index.
    pub(crate) opening_types: Vec<u16>,
    /// Ground weapons-factory exit knobs keyed by Techno.index.
    factory_lanes: BTreeMap<u16, FactoryLane>,
    pub(crate) roof_levels: BTreeMap<u16, u8>,
    refinery_aprons: BTreeSet<u16>,
    barracks: BTreeMap<u16, BarracksDoor>,
    /// Techno.index values with ConsideredAircraft=yes.
    considered_aircraft_ids: BTreeSet<u16>,
    /// Building Techno.index values with BaseNormal=no (default yes).
    non_base_normal: BTreeSet<u16>,
    /// Building Techno.index values with EligibileForAllyBuilding=yes (default no).
    /// INI key keeps the historic misspelling; sparse yes-set because default is no.
    ally_anchors: BTreeSet<u16>,
    /// ResourceDestination / ResourceGatherer keyed by Techno.index.
    resource_flags: BTreeMap<u16, ResourceFlags>,
    /// General.HarvesterUnit ordered names (standard miner candidates).
    pub(crate) harvester_units: Vec<String>,
    /// AI.BuildRefinery ordered names (plannable ore pad candidates).
    pub(crate) build_refinery: Vec<String>,
    /// Miner `Dock=` allow-lists keyed by miner `Techno.index`.
    /// Absent = unrestricted. Present (even empty) = restricted to listed building indices.
    dock_allows: BTreeMap<u16, Vec<u16>>,
    /// Building `Techno.index` → FreeUnit target `Techno.index` (Vehicle, else Infantry).
    free_units: BTreeMap<u16, u16>,
    /// `Techno.index` → Soylent credits (0 / absent → use Cost as purchase value).
    soylents: BTreeMap<u16, u32>,
    /// AircraftTypes entries — excluded from FreeUnit Vehicle resolution.
    aircraft_ids: BTreeSet<u16>,
    /// Once-parsed `[General]` / `[CombatDamage]` globals.
    pub general: General,
    /// Per-type evaluation weights. Unmodified types use the session defaults.
    pub(crate) threat_overrides: Vec<(u16, ThreatGlobals)>,
    pub(crate) land_speeds: rera21_sim::map::terrain::LandSpeeds,
    /// Pre-indexed warhead / weapon-flag tables.
    pub weapons: WeaponIndex,
    pub(crate) death_payloads: BTreeMap<(u16, u8), [Option<rera21_sim::battle::CrashPayload>; 2]>,
    /// Explosion of an attached charge. `None` without an `IvanWarhead` section.
    pub(crate) charge_payload: Option<rera21_sim::battle::CrashPayload>,
    /// Per-techno ability overlays keyed by `Techno.index`.
    abilities: BTreeMap<u16, AbilityProfile>,
    /// Lowercased country id → binding.
    countries: BTreeMap<String, Country>,
    /// Countries list order (lowercased keys).
    country_order: Vec<String>,
    /// Production house / stolen-tech / BuildLimit gates keyed by `Techno.index`.
    prod_gates: BTreeMap<u16, ProdGate>,
    /// Lowercased MissileSpawn id → (pause, tilt, raise) from General family.
    missile_stage: BTreeMap<String, (u16, u16, u16)>,
    /// `[Radiation]` → sim field radiation knobs (milliscale factors).
    pub radiation: RadiationRules,
    /// `Techno.index` → area-fire radiation deploy profile (Deployer + AreaFire + RadLevel).
    rad_deploys: BTreeMap<u16, RadDeploySpec>,
    /// `[CrateRules]` → sim crate generator knobs.
    pub crates: CrateRules,
    /// `[Powerups]` weighted rows (unsupported kinds retained for inspection).
    powerups: Vec<PowerupWeight>,
    pickup_art: Vec<Option<String>>,
    /// `[MultiplayerDialogSettings]` lobby defaults.
    pub mp: MpDialog,
    pub(crate) power_access: power_access::PowerAccess,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            powered_dim_256: 128,
            catalog: TechnoCatalog::default(),
            overload: Overload::default(),
            controlled_animation: None,
            queue_capacity: DEFAULT_QUEUE_CAPACITY,
            miners: BTreeMap::new(),
            overlay_walls: Vec::new(),
            overlay_land: Vec::new(),
            wall_names: BTreeMap::new(),
            crate_overlays: BTreeMap::new(),
            rubble_overlay: None,
            rubble_types: Vec::new(),
            crate_unit: None,
            crate_candidates: Vec::new(),
            wall_links: BTreeMap::new(),
            ore_value: DEFAULT_ORE_VALUE,
            gem_value: DEFAULT_GEM_VALUE,
            harvester_too_far: DEFAULT_HARVESTER_TOO_FAR,
            base_units: default_base_units(),
            harvesters_per_refinery: DEFAULT_HARVESTERS_PER_REFINERY,
            ai_slave_miner_number: DEFAULT_AI_SLAVE_MINER_NUMBER,
            skirmish_teams: Vec::new(),
            has_skirmish_teams: false,
            ai_plan: None,
            buildup_ticks: 0,
            build_rate: None,
            proc_alternate: Vec::new(),
            opening_types: Vec::new(),
            factory_lanes: BTreeMap::new(),
            roof_levels: BTreeMap::new(),
            refinery_aprons: BTreeSet::new(),
            barracks: BTreeMap::new(),
            considered_aircraft_ids: BTreeSet::new(),
            non_base_normal: BTreeSet::new(),
            ally_anchors: BTreeSet::new(),
            resource_flags: BTreeMap::new(),
            harvester_units: Vec::new(),
            build_refinery: Vec::new(),
            dock_allows: BTreeMap::new(),
            free_units: BTreeMap::new(),
            soylents: BTreeMap::new(),
            aircraft_ids: BTreeSet::new(),
            general: General::default(),
            threat_overrides: Vec::new(),
            land_speeds: Default::default(),
            weapons: WeaponIndex::default(),
            death_payloads: BTreeMap::new(),
            charge_payload: None,
            abilities: BTreeMap::new(),
            countries: BTreeMap::new(),
            country_order: Vec::new(),
            prod_gates: BTreeMap::new(),
            missile_stage: BTreeMap::new(),
            radiation: RadiationRules::default(),
            rad_deploys: BTreeMap::new(),
            crates: CrateRules::default(),
            powerups: Vec::new(),
            pickup_art: Vec::new(),
            mp: MpDialog::default(),
            power_access: Default::default(),
        }
    }
}

/// Lobby / skirmish defaults from `[MultiplayerDialogSettings]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MpDialog {
    pub min_money: u32,
    pub money: u32,
    pub max_money: u32,
    pub money_increment: u32,
    pub min_unit_count: u32,
    pub unit_count: u32,
    pub max_unit_count: u32,
    pub crates: bool,
    pub game_speed: u8,
    pub mcv_redeploys: bool,
    pub short_game: bool,
    pub super_weapons: bool,
    /// Global tech-level ceiling for multiplayer production / starting force.
    pub tech_level: i8,
    pub allies_allowed: bool,
    pub ally_change_allowed: bool,
    pub must_ally: bool,
    pub bridge_destruction: bool,
    pub multi_engineer: bool,
    pub tiberium_grows: bool,
}

impl MpDialog {
    /// Read lobby defaults without constructing the full technology catalog.
    pub fn from_sections(sections: &Sections) -> Self {
        parse_mp_dialog(&SectionIndex::build(sections))
    }
}

impl Default for MpDialog {
    fn default() -> Self {
        Self {
            min_money: 5_000,
            money: 10_000,
            max_money: 10_000,
            money_increment: 100,
            min_unit_count: 0,
            unit_count: 0,
            max_unit_count: 10,
            crates: false,
            game_speed: 0,
            mcv_redeploys: true,
            short_game: true,
            super_weapons: true,
            tech_level: 10,
            allies_allowed: false,
            ally_change_allowed: true,
            must_ally: false,
            bridge_destruction: true,
            multi_engineer: false,
            tiberium_grows: true,
        }
    }
}

/// Stolen-tech side bits (matches baseline `SideType` used by RequiresStolen*).
pub const STOLEN_ALLIED: u8 = 1 << 0;
pub const STOLEN_SOVIET: u8 = 1 << 1;
pub const STOLEN_THIRD: u8 = 1 << 2;

/// Research awarded by one successful laboratory infiltration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub(crate) enum StolenTech {
    Allied = STOLEN_ALLIED,
    Soviet = STOLEN_SOVIET,
    Third = STOLEN_THIRD,
}

/// Per-type production admission overlay (house lists, stolen tech, BuildLimit).
#[derive(Clone, Debug, Default)]
pub struct ProdGate {
    pub required_houses: Vec<String>,
    pub forbidden_houses: Vec<String>,
    /// Bitmask of [`STOLEN_ALLIED`] / [`STOLEN_SOVIET`] / [`STOLEN_THIRD`].
    pub requires_stolen: u8,
    /// Missing BuildLimit → [`i32::MAX`] (unlimited). Explicit `0` → never for humans.
    pub build_limit: i32,
}

impl Rules {
    /// Build an index from INI-like sections. Malformed or oversized input is skipped or clamped.
    pub fn new(sections: &Sections) -> Self {
        Self::for_session(sections, false, false)
    }

    /// Use the same version-specific defaults during placement and session startup.
    pub fn skirmish(sections: &Sections, base_game: bool) -> Self {
        Self::for_session(sections, false, base_game)
    }

    pub(crate) fn for_session(sections: &Sections, campaign: bool, base_game: bool) -> Self {
        let lookup = SectionIndex::for_profile(sections, base_game);
        let mut mp = parse_mp_dialog(&lookup);
        mp.super_weapons |= campaign;
        let mut general = General::new(&lookup);
        let weapons = WeaponIndex::build(&lookup);
        let mut by_id = BTreeMap::new();

        // kind: 0 infantry, 1 vehicle/aircraft, 2 building
        ingest_types(&lookup, "InfantryTypes", 0, false, &mut by_id);
        ingest_types(&lookup, "VehicleTypes", 1, false, &mut by_id);
        ingest_types(&lookup, "AircraftTypes", 1, true, &mut by_id);
        ingest_types(&lookup, "BuildingTypes", 2, false, &mut by_id);

        // A section alone does not define a building. Resolve named entries
        // only once the full registry (including map additions) is available.
        if lookup.get("BuildingTypes").is_some() {
            let buildings: BTreeMap<_, _> = by_id
                .iter()
                .filter(|(_, t)| t.kind == 2)
                .map(|(key, _)| (key.clone(), ()))
                .collect();
            let registered = |name: &String| map_get_normalized(&buildings, name).is_some();
            for names in &mut general.prereq {
                names.retain(registered);
            }
            for t in by_id.values_mut() {
                t.prerequisites
                    .retain(|name| PrereqCategory::from_token(name).is_some() || registered(name));
            }
        }

        let mut index_keys = Vec::with_capacity(by_id.len());
        let mut rubble_types = Vec::new();
        let mut threat_overrides = Vec::new();
        for (i, (key, techno)) in by_id.iter_mut().enumerate() {
            let idx = i.min(usize::from(u16::MAX)) as u16;
            techno.index = idx;
            if let Some(weights) = general::type_threat(&lookup, key, general.threat) {
                threat_overrides.push((idx, weights));
            }
            if techno.kind == 2 && lookup.value(key, "LeaveRubble").and_then(ini_flag) == Some(true)
            {
                rubble_types.push((idx, techno.foundation.unwrap_or((1, 1))));
            }
            techno.quarters.building_reports = base_game && techno.quarters.capacity != 0;
            if techno.quarters.building_reports
                && let Some(primary) = techno.primary.as_ref()
            {
                let (spec, _, gun, _) = weapons::gunner_mode_tuple(primary, None);
                techno.quarters.weapon = Some(spec);
                techno.quarters.ballistics = gun;
            }
            index_keys.push(key.clone());
        }
        for host in by_id.values_mut() {
            missiles::bind_aircraft_type(&lookup, &index_keys, host);
        }
        let factory_tables = factory_lane::build_tables(&lookup, &by_id);
        let ally_anchors = collect_ally_anchors(&lookup, &by_id);
        let resource_tables = resource_economy::build_tables(&lookup, &mut by_id);
        let ability_tables = abilities::build_tables(&lookup, &by_id);
        let mut opening_types = Vec::new();
        if !campaign {
            let mut seen = vec![false; index_keys.len()];
            for (list, kind) in [("VehicleTypes", 1), ("InfantryTypes", 0)] {
                for (_, id) in lookup.get(list).unwrap_or_default() {
                    let Some(unit) = map_get_normalized(&by_id, id.trim()) else {
                        continue;
                    };
                    if unit.kind == kind
                        && !std::mem::replace(&mut seen[usize::from(unit.index)], true)
                        && ability_tables
                            .by_index
                            .get(&unit.index)
                            .is_none_or(|a| a.allowed_to_start)
                        && !(kind == 1 && general.base_units.iter().any(|b| eq_key(b, &unit.id)))
                    {
                        opening_types.push(unit.index);
                    }
                }
            }
        }
        let mut death_payloads = BTreeMap::new();
        for unit in by_id.values() {
            let ability = ability_tables.by_index.get(&unit.index);
            let armed = unit.kind == 1 && unit.naval.crashable
                || ability.is_some_and(|p| {
                    p.explodes || (p.elite | p.veteran) & abilities::veteran_bit::EXPLODES != 0
                });
            let modes = ability
                .filter(|p| p.gunner)
                .map_or(0, |p| p.gunner_modes.len());
            for mode in 0..modes.max(1) {
                let numbered = (modes > 0).then_some(mode + 1);
                let key = |elite| match (numbered, elite) {
                    (Some(i), true) => format!("EliteWeapon{i}"),
                    (Some(i), false) => format!("Weapon{i}"),
                    (None, true) => String::from("ElitePrimary"),
                    (None, false) => String::from("Primary"),
                };
                let current = [false, true].map(|elite| lookup.value(&unit.id, &key(elite)));
                if !armed
                    && !current
                        .iter()
                        .flatten()
                        .any(|name| weapons.flags(name).is_some_and(|flags| flags.suicide))
                {
                    continue;
                }
                let payload = weapons::death_payloads(&lookup, &weapons, unit, current);
                death_payloads.insert((unit.index, mode as u8), payload);
            }
        }
        let charge_payload = weapons::charge_payload(&lookup, &weapons, &general.combat);
        let dock_allows = parse_dock_allows(&lookup, &by_id);
        let aircraft_ids = collect_aircraft_ids(&lookup, &by_id);
        let (free_units, soylents) = parse_free_units_and_soylents(&lookup, &by_id, &aircraft_ids);
        let prod_gates = parse_prod_gates(&lookup, &by_id);
        let missile_stage = parse_missile_stage_table(&lookup, &by_id);
        // Prefer General.HarvesterUnit when present; resource table already parsed the same key.
        let harvester_units = if general.harvester_units.is_empty() {
            resource_tables.harvester_units
        } else {
            general.harvester_units.clone()
        };
        let (powerups, pickup_art) = parse_powerups(&lookup);
        let radiation = general.radiation.to_rules();
        let rad_deploys = collect_rad_deploys(&lookup, &by_id);
        let vehicle = |id: &str| {
            map_get_normalized(&by_id, id.trim())
                .filter(|t| t.kind == 1)
                .map(|t| t.index)
        };
        let crate_unit = lookup
            .value("CrateRules", "UnitCrateType")
            .and_then(vehicle);
        let mut seen = BTreeSet::new();
        let crate_candidates = lookup
            .get("VehicleTypes")
            .unwrap_or_default()
            .iter()
            .filter_map(|(_, name)| {
                let index = vehicle(name)?;
                if !seen.insert(index) || !is_explicit_yes(lookup.value(name.trim(), "CrateGoodie"))
                {
                    return None;
                }
                let base = general.base_units.iter().any(|id| eq_key(id, name.trim()));
                Some((index, base))
            })
            .collect();
        let overlays = parse_overlays(&lookup, &by_id);
        Self {
            skirmish_teams: teams::load(&lookup, &by_id),
            has_skirmish_teams: lookup.get("AITriggerTypes").is_some(),
            ai_plan: ai_plan::PlanRules::read(&lookup, &by_id, &general),
            power_access: power_access::PowerAccess::read(
                &lookup,
                &by_id,
                mp.super_weapons,
                base_game,
            ),
            catalog: TechnoCatalog::new(by_id, index_keys),
            powered_dim_256: (lookup
                .value("AudioVisual", "DeactivateDimPowered")
                .and_then(parse_number)
                .unwrap_or(0.5)
                .clamp(0.0, 1.0)
                * 256.0)
                .round() as u16,
            overload: parse_overload(&lookup),
            controlled_animation: lookup
                .value("CombatDamage", "ControlledAnimationType")
                .map(str::trim)
                .filter(|s| !s.is_empty() && !eq_key(s, "<none>"))
                .map(str::to_owned),
            queue_capacity: general.queue_capacity,
            miners: parse_miner_profiles(&lookup, general.chrono_harv_too_far),
            overlay_walls: overlays.walls,
            overlay_land: overlays.land,
            wall_names: overlays.wall_names,
            crate_overlays: overlays.crates,
            rubble_overlay: overlays.rubble,
            rubble_types,
            crate_unit,
            crate_candidates,
            wall_links: overlays.wall_links,
            ore_value: parse_ore_gem_value(
                lookup.value("Riparius", "Value").unwrap_or(""),
                DEFAULT_ORE_VALUE,
            ),
            gem_value: parse_ore_gem_value(
                lookup.value("Cruentus", "Value").unwrap_or(""),
                DEFAULT_GEM_VALUE,
            ),
            harvester_too_far: general.harvester_too_far,
            base_units: general.base_units.clone(),
            harvesters_per_refinery: general.harvesters_per_refinery,
            ai_slave_miner_number: general.ai_slave_miner_number,
            buildup_ticks: general.buildup_ticks,
            build_rate: BuildRate::new(&lookup),
            proc_alternate: general.proc_alternate.clone(),
            opening_types,
            factory_lanes: factory_tables.lanes,
            roof_levels: factory_tables.roof_levels,
            refinery_aprons: factory_tables.refinery_aprons,
            barracks: factory_tables.barracks,
            considered_aircraft_ids: factory_tables.considered_aircraft,
            non_base_normal: factory_tables.non_base_normal,
            ally_anchors,
            resource_flags: resource_tables.flags,
            harvester_units,
            build_refinery: resource_tables.build_refinery,
            dock_allows,
            free_units,
            soylents,
            aircraft_ids,
            general,
            land_speeds: land::read(&lookup),
            charge_payload,
            weapons,
            death_payloads,
            threat_overrides,
            abilities: ability_tables.by_index,
            countries: ability_tables.countries,
            country_order: ability_tables.country_order,
            prod_gates,
            missile_stage,
            radiation,
            rad_deploys,
            crates: parse_crate_rules(&lookup),
            powerups,
            pickup_art,
            mp,
        }
    }

    pub(crate) fn wall_material(&self, techno: &Techno) -> Option<WallMaterial> {
        if !techno.wall {
            return None;
        }
        let slot = self.wall_links.get(&techno.index)?;
        let mut wall = *self.overlay_walls.get(usize::from(*slot))?;
        wall.range = (techno.guard_range_256 / 256).min(i32::from(u16::MAX)) as u16;
        Some(wall)
    }

    /// Case-insensitive techno lookup by type id.
    pub fn get(&self, id: &str) -> Option<&Techno> {
        self.catalog.rows.get(self.catalog.find(id)?)
    }

    /// Resolve body timing against the final catalog before spawning any units.
    pub fn bind_infantry_deploy_timing(
        &mut self,
        timings: &BTreeMap<String, InfantryDeployTiming>,
    ) {
        for (id, timing) in timings {
            let Some(i) = self.catalog.find(id) else {
                continue;
            };
            let techno = &mut self.catalog.rows[i];
            if let Some(deploy) = techno.infantry_deploy.as_mut() {
                deploy.deploy_frames = timing.deploy;
                deploy.pack_frames = timing.undeploy;
                deploy.fire_frames = timing.fire;
            }
            if let Some(ability) = self.abilities.get_mut(&techno.index)
                && ability.area_deploy.is_some()
            {
                ability.area_pack_frames = timing.undeploy;
            }
        }
    }

    /// Techno at stable `Techno.index` (Rules build order by lowercased id).
    pub fn get_by_index(&self, index: u16) -> Option<&Techno> {
        self.catalog.rows.get(usize::from(index))
    }

    pub(crate) fn key_by_index(&self, index: u16) -> Option<&str> {
        self.catalog
            .keys
            .get(usize::from(index))
            .map(String::as_str)
    }

    /// Session TechLevel write for an existing indexed techno (action 106).
    /// Unknown ids are ignored and never invented. Returns true only when the
    /// stored level actually changes.
    pub fn set_object_tech_level(&mut self, id: &str, level: i32) -> bool {
        let Some(i) = self.catalog.find(id) else {
            return false;
        };
        let techno = &mut self.catalog.rows[i];
        if techno.tech_level == level {
            return false;
        }
        techno.tech_level = level;
        true
    }

    /// True when `type_id` matches General.PrerequisiteProcAlternate (vehicle substitute for PROC).
    pub fn is_proc_alternate(&self, type_id: &str) -> bool {
        self.proc_alternate.iter().any(|name| eq_key(name, type_id))
    }

    /// Case-insensitive miner profile for a non-flying harvest vehicle with valid Storage.
    pub fn miner_profile(&self, id: &str) -> Option<MinerProfile> {
        self.miner_definition(id)
            .map(|definition| definition.profile)
    }

    pub(crate) fn miner_definition(&self, id: &str) -> Option<MinerDefinition> {
        map_get_normalized(&self.miners, id).copied()
    }

    /// Stable iteration over indexed technos (sorted by lowercased id).
    pub fn iter(&self) -> impl Iterator<Item = &Techno> {
        self.catalog.rows.iter()
    }

    pub(crate) fn refinery_apron(&self, index: u16) -> bool {
        self.refinery_aprons.contains(&index)
    }

    /// Exits tried before the general search. Empty for an untagged producer.
    pub(crate) fn barracks_door(&self, index: u16) -> BarracksDoor {
        self.barracks.get(&index).copied().unwrap_or_default()
    }

    /// Ground weapons-factory exit lane for `Techno.index`, if any.
    pub(crate) fn factory_lane(&self, index: u16) -> Option<FactoryLane> {
        self.factory_lanes.get(&index).copied()
    }

    pub(crate) fn aircraft_type(&self, index: u16) -> bool {
        self.aircraft_ids.contains(&index)
    }

    /// True when the techno at `index` has ConsideredAircraft=yes.
    pub(crate) fn considered_aircraft(&self, index: u16) -> bool {
        self.considered_aircraft_ids.contains(&index)
    }

    /// Whether a building at `Techno.index` may anchor placement (`BaseNormal`, default yes).
    /// Non-buildings and unknown indices never anchor.
    pub fn base_normal(&self, index: u16) -> bool {
        let Some(techno) = self.get_by_index(index) else {
            return false;
        };
        if techno.kind != 2 {
            return false;
        }
        !self.non_base_normal.contains(&index)
    }

    /// Whether a building may be an ally placement anchor (`EligibileForAllyBuilding`, default no).
    /// An independent source of reach when shared building and diplomacy permit it.
    /// Non-buildings and unknown indices are never eligible.
    pub fn allows_ally_placement(&self, index: u16) -> bool {
        let Some(techno) = self.get_by_index(index) else {
            return false;
        };
        if techno.kind != 2 {
            return false;
        }
        self.ally_anchors.contains(&index)
    }

    /// ResourceDestination / ResourceGatherer flags for `Techno.index`.
    pub(crate) fn resource_flags(&self, index: u16) -> ResourceFlags {
        self.resource_flags.get(&index).copied().unwrap_or_default()
    }

    /// Country-aware Owner match for combatant `faction` (0/1/2).
    pub(crate) fn faction_owns(&self, faction: u8, techno: &Techno) -> bool {
        faction_owns_with_countries(faction, techno, Some(&self.countries))
    }

    /// An empty Owner list sets no country bits. A ruleset without a country
    /// registry can still describe products shared by anonymous factions.
    pub(crate) fn country_owns(&self, techno: &Techno, country: Option<&str>) -> bool {
        if techno.owner.is_empty() {
            return self.countries.is_empty();
        }
        country.is_some_and(|id| techno.owner.iter().any(|name| eq_key(name, id)))
    }

    /// Production house / stolen / BuildLimit gate for `Techno.index`.
    pub fn prod_gate(&self, index: u16) -> Option<&ProdGate> {
        self.prod_gates.get(&index)
    }

    /// Match options and RequiredHouses / ForbiddenHouses for an optional country id.
    /// Missing country → only ForbiddenHouses can refuse (RequiredHouses skipped).
    pub fn available_to_country(&self, techno: &Techno, country_id: Option<&str>) -> bool {
        if techno.kind == 2 && !self.power_access.buildable(techno.index) {
            return false;
        }
        let Some(gate) = self.prod_gates.get(&techno.index) else {
            return true;
        };
        available_to_country_gate(gate, country_id)
    }

    /// Stolen-tech prerequisite mask check (`stolen` uses [`STOLEN_*`] bits).
    pub fn meets_stolen_tech(&self, techno: &Techno, stolen: u8) -> bool {
        let need = self
            .prod_gates
            .get(&techno.index)
            .map(|g| g.requires_stolen)
            .unwrap_or(0);
        need & !stolen == 0
    }

    /// The per-type owned count excludes untracked objects. This does
    /// not remove their physical footprint, power or factory services.
    pub(crate) fn tracks_ownership(&self, techno: &Techno) -> bool {
        !techno.insignificant && !self.abilities(techno.index).is_some_and(|p| p.dont_score)
    }

    /// BuildLimit for `techno` (`i32::MAX` = unlimited when unset).
    pub fn build_limit_of(&self, techno: &Techno) -> i32 {
        self.prod_gates
            .get(&techno.index)
            .map(|g| g.build_limit)
            .unwrap_or(i32::MAX)
    }

    /// Pause / tilt / raise frames for a MissileSpawn type name (General family).
    /// Cruise (`CMisl`) maps tilt frames into `raise` (baseline raise task). Missing → `None`.
    pub fn missile_staging_for(&self, spawn_id: &str) -> Option<(u16, u16, u16)> {
        let key = normalize_key(spawn_id);
        self.missile_stage.get(&key).copied()
    }

    /// Miner `Dock=` allow-list as building [`Techno::index`] values.
    ///
    /// `None` = unrestricted (missing or empty Dock). `Some` = restricted to those
    /// indices; an empty slice means a non-empty Dock whose names were all unknown.
    pub fn dock_allow_list(&self, miner_type_id: &str) -> Option<&[u16]> {
        let techno = self.get(miner_type_id)?;
        self.dock_allows.get(&techno.index).map(Vec::as_slice)
    }

    /// FreeUnit target for a building type: Vehicle first, else Infantry.
    /// Missing / empty / aircraft / building / unknown → `None` (no grant, no refund).
    pub fn free_unit_of(&self, building_type_id: &str) -> Option<&Techno> {
        let building = self.get(building_type_id)?;
        let &target = self.free_units.get(&building.index)?;
        let techno = self.get_by_index(target)?;
        if self.aircraft_ids.contains(&techno.index) {
            return None;
        }
        Some(techno)
    }

    /// Soylent when set and non-zero; otherwise the techno Cost (purchase value).
    pub fn soylent_or_cost(&self, techno: &Techno) -> u32 {
        self.soylent(techno).unwrap_or(techno.cost)
    }

    /// An explicit nonzero return value, including one equal to the cost.
    pub(crate) fn soylent(&self, techno: &Techno) -> Option<u32> {
        self.soylents.get(&techno.index).copied()
    }

    /// Ability / facility overlay for `Techno.index`, when any sim-facing field is set.
    pub fn abilities(&self, index: u16) -> Option<&AbilityProfile> {
        self.abilities.get(&index)
    }

    /// The unit list takes priority, even for a non-human actor.
    pub(crate) fn dead_bodies(&self, index: u16) -> &[String] {
        match self.abilities(index) {
            Some(a) if a.not_human || !a.dead_bodies.is_empty() => &a.dead_bodies,
            _ => &self.general.dead_bodies,
        }
    }

    /// Case-insensitive country lookup by id.
    pub fn country(&self, id: &str) -> Option<&Country> {
        map_get_normalized(&self.countries, id)
    }

    /// Stable iteration over indexed countries (Countries list order).
    pub fn countries(&self) -> impl Iterator<Item = &Country> {
        self.country_order
            .iter()
            .filter_map(|key| self.countries.get(key))
    }

    /// Case-insensitive warhead profile from the pre-built weapon index.
    pub fn warhead(&self, name: &str) -> Option<&WarheadProfile> {
        self.weapons.warhead(name)
    }

    /// Case-insensitive weapon flags from the pre-built weapon index.
    pub fn weapon_flags(&self, name: &str) -> Option<&WeaponFlags> {
        self.weapons.flags(name)
    }

    /// Action 42 / WeaponTypes ordinal → `(damage, warhead)`.
    /// Missing ordinal or warhead → `None` (baseline skips the detonation).
    pub fn weapon_by_ordinal(&self, ordinal: i32) -> Option<(i32, &WarheadProfile)> {
        self.weapons.by_ordinal(ordinal)
    }

    /// MakeInfantry mutation delay ticks (General.MutationDuration or stand-in).
    pub fn mutation_duration(&self) -> u32 {
        self.general.mutation.duration_ticks
    }

    /// Preferred mutant infantry type id (`AnimToInfantry[0]` / `BRUTE`).
    pub fn mutation_infantry(&self) -> &str {
        self.general.mutation.brute.as_str()
    }

    /// ICBM crate type / anim name from `[Powerups]` (e.g. `CHEMISLE`).
    pub fn icbm_type(&self) -> &str {
        self.pickup_animation(PowerupKind::Icbm).unwrap_or_default()
    }

    pub(crate) fn pickup_animation(&self, kind: PowerupKind) -> Option<&str> {
        self.pickup_art.get(kind as usize)?.as_deref()
    }

    /// AudioVisual AllyReveal — seed for intel-share party links.
    pub fn intel_share(&self) -> bool {
        self.general.audio_visual.ally_reveal
    }

    /// Weighted `[Powerups]` rows for the field crate generator.
    pub fn powerups(&self) -> &[PowerupWeight] {
        &self.powerups
    }

    /// Mineral growth pulse interval (Riparius.Growth / GrowthRate / 300).
    pub fn mineral_growth_interval(&self) -> u32 {
        self.general.mineral.pulse_ticks.max(1)
    }

    /// Ambient change rate / step milliscale for field lighting.
    pub fn ambient_change(&self) -> (u16, u16) {
        (
            self.general.audio_visual.ambient_change_rate_1000,
            self.general.audio_visual.ambient_change_step_1000,
        )
    }

    /// Area-fire radiation deploy profile for a techno (`None` when not a rad deployer).
    pub fn rad_deploy(&self, techno: &Techno) -> Option<RadDeploySpec> {
        self.rad_deploys.get(&techno.index).copied()
    }

    /// Area-fire radiation deploy profile by type id (`None` when missing / not a deployer).
    pub fn rad_deploy_of(&self, type_id: &str) -> Option<RadDeploySpec> {
        let techno = self.get(type_id)?;
        self.rad_deploy(techno)
    }

    #[cfg(test)]
    fn rad_hit_slots_of(&self, type_id: &str) -> [Option<RadHitSpec>; 2] {
        let Some(unit) = self.get(type_id) else {
            return [None, None];
        };
        [
            unit.primary.as_ref().and_then(|w| w.radiation),
            unit.secondary.as_ref().and_then(|w| w.radiation),
        ]
    }

    /// AllowedToStartInMultiplayer for a techno (missing ability row → true).
    pub fn allowed_to_start(&self, techno: &Techno) -> bool {
        self.abilities
            .get(&techno.index)
            .map(|a| a.allowed_to_start)
            .unwrap_or(true)
    }

    /// Effective flight level: per-type override else General.FlightLevel.
    pub fn flight_level_of(&self, techno: &Techno) -> u16 {
        let per = self
            .abilities
            .get(&techno.index)
            .map(|a| a.flight_level)
            .unwrap_or(0);
        effective_flight_level(per, self.general.flight_level)
    }

    /// True when the type is listed in General.PadAircraft.
    pub fn is_pad_aircraft(&self, type_id: &str) -> bool {
        is_pad_aircraft(&self.general.pad_aircraft, type_id)
    }

    /// Crew occupy-fire weapon name for garrison swap (`elite` = Elite rank).
    pub fn crew_occupy_weapon(&self, techno: &Techno, elite: bool) -> Option<String> {
        let ab = self.abilities.get(&techno.index)?;
        crew_occupy_weapon_name(
            &ab.occupy_weapon,
            &ab.elite_occupy_weapon,
            &ab.primary_weapon,
            &ab.elite_primary,
            elite,
        )
    }
}

/// Per-type harvester capacity / chrono recall knobs (parsed once from rules).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MinerProfile {
    pub storage: u32,
    pub teleporter: bool,
    pub max_recall: u32,
}

/// Animation rates belong to the chassis and are independent of cargo pacing.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MinerDefinition {
    pub profile: MinerProfile,
    pub walk_rate: u32,
    pub idle_rate: u32,
}

/// One techno type after field extraction and weapon/warhead resolution.
#[derive(Debug, Clone)]
pub struct Techno {
    pub id: String,
    /// Construction control from the active theater's body sheet, if bound.
    pub construction: Option<Construction>,
    /// Unit delays following the inline entries shared by both weapons.
    pub burst_tail: Box<[u8]>,
    /// Stable index within one `Rules` instance (lowercased id order); set in `Rules::new`.
    pub index: u16,
    pub kind: u8,
    pub strength: i32,
    pub speed: u16,
    pub sight: u16,
    /// Share this building's sight when it opens, independent of treaties.
    pub reveal_to_all: bool,
    pub cost: u32,
    pub power: i32,
    pub image: String,
    pub owner: Vec<String>,
    pub prerequisites: Vec<String>,
    pub armor: String,
    pub primary: Option<Weapon>,
    pub secondary: Option<Weapon>,
    pub harvester: bool,
    pub refinery: bool,
    pub factory: String,
    /// 0 land, 1 water, 2 fly, 3 amphibious.
    pub mobility: u8,
    pub tech_level: i32,
    pub build_cat: String,
    pub deploys_into: String,
    /// Clockwise octant the deploying vehicle must face before conversion.
    pub deploy_facing: u8,
    pub undeploys_into: String,
    /// Transport capacity (Passengers). Default 0; stored as a byte.
    pub passengers: u8,
    /// Passenger footprint (Size). Default 1; positive byte.
    pub size: u8,
    /// Max passenger Size accepted (SizeLimit). Default 1; positive byte.
    pub size_limit: u8,
    /// Open-topped cargo fire (OpenTopped). Default false.
    pub open_topped: bool,
    /// DeployFire weapon swap for infantry and landing deployers.
    pub brace: bool,
    pub infantry_deploy: Option<InfantryDeploy>,
    /// Mind-control / engineer / capture flags for battle specials.
    pub special: Special,
    /// Gattling spin profile when IsGattling parses to a valid 2..=8 stage ladder.
    pub spin: Option<SpinRules>,
    /// Shelter / occupier profile from CanBeOccupied / Occupier / CombatDamage.
    pub quarters: Quarters,
    /// Land / naval weapon-routing flags for sim `configure_naval`.
    pub naval: NavalProfile,
    pub body_rates: Option<rera21_sim::battle::BodyRates>,
    /// Carrier wing deck when a Spawner launches Spawned (non-missile) aircraft.
    pub wing: Option<WingRules>,
    /// Motion scale from Locomotor: Ship/Vehicle/Chrono=65, other known=100, missing/unknown=0.
    pub movement_scale: u8,
    /// Handles sharing a scale still have different facing and terrain rules.
    pub locomotor: Option<LocomotorKind>,
    /// Trains and teleporting vehicles do not scatter when wounded.
    pub fixed_route: bool,
    pub speed_class: Option<rera21_sim::map::terrain::SpeedClass>,
    pub jumpjet: Option<rera21_sim::battle::JumpjetProfile>,
    /// Movement controls for a temporary lift on an otherwise grounded machine.
    pub lift_motion: [u32; 7],
    /// Per-tick acceleration in thousandths, absent for constant-speed vehicles.
    pub drive_acceleration: Option<u16>,
    /// Hidden objects do not consume a marquee. Some visible objects do,
    /// even though they cannot join the selection.
    pub marquee: Option<bool>,
    /// Explicit group-selection policy; a weapon alone does not enroll a unit.
    pub selectable_combatant: bool,
    /// What automatic target searches read from the type.
    pub search: rera21_sim::battle::SearchTraits,
    pub threat_posed: Option<i32>,
    /// Computer houses defend this vehicle like a building (`ToProtect`).
    pub to_protect: bool,
    /// Player sell refused when true (Unsellable=yes).
    pub unsellable: bool,
    /// C4=yes infantry: floor(CombatDamage.C4Delay minutes × 900) ticks; else None.
    pub c4_delay: Option<u32>,
    /// Revisit a close infantry attack more frequently on approach.
    pub close_range: bool,
    /// Buildings only: CanC4 (default yes) unless Wall / InvisibleInGame / Immune.
    pub can_c4: bool,
    /// Auto-acquire radius in 1/256 cells. Zero uses the weapon profile.
    pub guard_range_256: i32,
    /// Extra weapon reach against an airborne target, in 1/256 cells.
    pub air_range_bonus_256: i32,
    /// True when CanPassiveAquire/Acquire is explicitly no — skip automatic new targets.
    pub no_passive: bool,
    /// Building footprint from rules `Foundation=WxH`. Units ignore.
    pub foundation: Option<(i32, i32)>,
    /// Water-bound structure: explicit `WaterBound` wins; else building && `Naval=yes`.
    pub water_bound: bool,
    /// Maximum clear gap in cells. Zero requires contact, negative disables placement.
    pub adjacent: i32,
    /// Insignificant=yes (stored for later win/loss; combat formulas unchanged).
    pub insignificant: bool,
    /// TickTank=yes.
    pub tick_tank: bool,
    /// Returnable explicit value, else General.ReturnStructures (default false).
    pub returnable: bool,
    /// Requires an engineer to take control. Sight is configured independently.
    pub needs_engineer: bool,
    /// Wall=yes.
    pub wall: bool,
    /// CanBeOccupied=yes (default false).
    pub can_be_occupied: bool,
    /// ConstructionYard=yes (default false).
    pub construction_yard: bool,
    /// Turret=yes building or non-aircraft vehicle: `Some(step32)` with step32 = round(ROT×45) in 1/32°.
    /// `Some(0)` means instant turn; `None` means no turret bind.
    pub turret: Option<u16>,
    /// The turret of this vehicle turns all the time and never aims (TurretSpins).
    pub turret_spins: bool,
    /// Subscribe to mount motion only if an effect was authored.
    pub turret_rotate_sound: bool,
    pub pips_draw_for_all: bool,
    /// Hull turn for infantry / non-aircraft vehicles: `Some(round(ROT×45))` in 1/32°.
    /// Missing / zero ROT → `Some(0)` (snap). Buildings and AircraftTypes → `None`.
    pub body_turn: Option<u16>,
}

/// Once-parsed area-fire radiation deploy weapon (no type-name hardcoding).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RadDeploySpec {
    /// Weapon `RadLevel` epicenter strength.
    pub level: u16,
    /// Outer edge of the last irradiated cell in 1/256 cells.
    pub radius_256: u16,
    /// Weapon `FireOnce` — single pulse then idle while still deployed.
    pub fire_once: bool,
    /// Techno `UndeployDelay` ticks; `0` = stay until toggle / leave.
    pub undeploy_delay: u16,
}

/// Weapon impact radiation at the detonation cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RadHitSpec {
    /// Weapon `RadLevel` epicenter strength.
    pub level: u16,
    /// Outer edge of the last irradiated cell in 1/256 cells.
    pub radius_256: u16,
}

/// Carrier hangar: which gun slots spawn craft, and reload / regen timers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WingRules {
    /// Designators call in an off-map team. Ordinary hangars keep this empty.
    pub strike: Option<StrikeTeam>,
    /// Bit0 = primary, bit1 = secondary (after weapon_pair promotion).
    pub slots: u8,
    pub aircraft: String,
    /// NoSpawnAlt selects the empty hull while no craft are on board.
    pub alternate: bool,
    /// Host hangar berths from SpawnsNumber.
    pub count: u16,
    /// Bombs per craft from Ammo (default 1).
    pub ammo: u16,
    pub reload: u16,
    pub regen: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrikeTeam {
    pub elite_count: u16,
    pub elite_aircraft: String,
    pub elite_recharge: u16,
}

/// Gattling stage ladder: threshold plus ground/air weapon pair per stage.
#[derive(Debug, Clone)]
pub struct SpinRules {
    pub stages: Vec<(u32, Weapon, Weapon)>,
    pub elite: Vec<(u32, Weapon, Weapon)>,
    pub up: u16,
    pub down: u16,
}

/// Resolved weapon with warhead verses as integer millipercent (1000 = 100%).
/// `targets` carries the simulation weapon mask. Zero disables the weapon.
#[derive(Debug, Clone)]
pub struct Weapon {
    pub radiation: Option<RadHitSpec>,
    /// Maximum radial scatter at nominal range, in 1/256 cells.
    pub flak_scatter_256: u32,
    pub damage: i32,
    pub range_256: i32,
    pub rof: u16,
    pub warhead: String,
    pub verses: Vec<i32>,
    pub targets: u8,
    pub ballistics: Ballistics,
    /// Projectile ROT nonzero (not ballistics style) — missile-style aim gate.
    pub guided: bool,
    /// Weapon OmniFire — skip facing gate when firing.
    pub omni: bool,
}

struct IndexedSection<'a> {
    entries: &'a [(String, String)],
    weapons_cleared: bool,
}

fn clear_weapons(entries: &[(String, String)]) -> bool {
    entries
        .iter()
        .rev()
        .find_map(|(key, value)| {
            eq_key(key, "ClearAllWeapons")
                .then(|| ini_flag(value))
                .flatten()
        })
        .unwrap_or(false)
}

// The named slots and the first two numbered slots address the same
// weapons. Occupant, death and later numbered weapons have separate slots.
fn standard_weapon_slot(key: &str) -> bool {
    [
        "Primary",
        "Secondary",
        "ElitePrimary",
        "EliteSecondary",
        "Weapon1",
        "Weapon2",
        "EliteWeapon1",
        "EliteWeapon2",
    ]
    .iter()
    .any(|name| eq_key(key, name))
}

/// A later rules layer inherits the resolved slots. Turning off the flag
/// permits new weapons but cannot resurrect a weapon cleared earlier.
pub fn discard_cleared_weapons(entries: &mut Vec<(String, String)>) {
    if clear_weapons(entries) {
        entries.retain(|(key, _)| !standard_weapon_slot(key));
    }
}

pub(super) struct SectionIndex<'a> {
    base_game: bool,
    /// lowercased section name → entries
    map: BTreeMap<String, IndexedSection<'a>>,
    /// One-based local ids in the same order as the presentation rows.
    impact_ids: BTreeMap<String, u32>,
    /// Combat payloads also include warheads with no impact artwork.
    payload_ids: BTreeMap<String, u32>,
    muzzle_ids: BTreeMap<String, u32>,
    occupant_ids: BTreeMap<String, u32>,
    /// One-based optical weapon ids, stable across normal/elite slot binding.
    laser_ids: BTreeMap<String, u32>,
    fire_ids: BTreeMap<String, u32>,
}

impl<'a> SectionIndex<'a> {
    fn build(sections: &'a Sections) -> Self {
        Self::for_profile(sections, false)
    }

    fn for_profile(sections: &'a Sections, base_game: bool) -> Self {
        let mut map = BTreeMap::new();
        for (name, entries) in sections {
            if name.len() > MAX_NAME {
                continue;
            }
            map.insert(
                normalize_key(name),
                IndexedSection {
                    entries,
                    weapons_cleared: clear_weapons(entries),
                },
            );
        }
        let impact_ids = map
            .iter()
            .filter(|(_, section)| {
                let entries = section.entries;
                entries.iter().any(|(key, _)| {
                    eq_key(key, "AnimList")
                        || eq_key(key, "Bright")
                        || eq_key(key, "MaxDebris")
                        || eq_key(key, "MinDebris")
                })
            })
            .enumerate()
            .map(|(i, (name, _))| (name.clone(), (i + 1) as u32))
            .collect();
        let fire_ids = map
            .iter()
            .filter(|(_, section)| {
                let entries = section.entries;
                entries
                    .iter()
                    .rev()
                    .find(|(key, _)| eq_key(key, "UseFireParticles"))
                    .is_some_and(|(_, raw)| parse_bool(raw, false))
            })
            .enumerate()
            .map(|(i, (name, _))| (name.clone(), (i + 1) as u32))
            .collect();
        let laser_ids = map
            .iter()
            .filter(|(_, section)| {
                let entries = section.entries;
                ["IsLaser", "DiskLaser"].iter().any(|key| {
                    entries
                        .iter()
                        .rev()
                        .find(|(k, _)| eq_key(k, key))
                        .is_some_and(|(_, raw)| parse_bool(raw, false))
                })
            })
            .enumerate()
            .map(|(i, (name, _))| (name.clone(), (i + 1) as u32))
            .collect();
        let muzzle_ids: BTreeMap<_, _> = map
            .iter()
            .filter(|(_, section)| {
                let entries = section.entries;
                entries
                    .iter()
                    .rev()
                    .find(|(k, _)| eq_key(k, "Anim"))
                    .is_some_and(|(_, value)| !value.trim().is_empty())
            })
            .enumerate()
            .map(|(i, (name, _))| (name.clone(), (i + 1) as u32))
            .collect();
        let occupant_ids = map
            .iter()
            .filter(|(_, section)| {
                let entries = section.entries;
                entries
                    .iter()
                    .rev()
                    .find(|(k, _)| eq_key(k, "OccupantAnim"))
                    .is_some_and(|(_, value)| !value.trim().is_empty())
            })
            .enumerate()
            .map(|(i, (name, _))| (name.clone(), (muzzle_ids.len() + i + 1) as u32))
            .collect();
        let mut payload_ids = BTreeMap::new();
        for section in map.values() {
            for (key, value) in section.entries {
                if eq_key(key, "Warhead")
                    && !value.trim().is_empty()
                    && !eq_key(value.trim(), "none")
                {
                    payload_ids.insert(normalize_key(value), 0);
                }
            }
        }
        for (i, id) in payload_ids.values_mut().enumerate() {
            *id = i as u32 + 1;
        }
        Self {
            base_game,
            map,
            impact_ids,
            payload_ids,
            laser_ids,
            fire_ids,
            muzzle_ids,
            occupant_ids,
        }
    }

    pub(super) fn get(&self, name: &str) -> Option<&'a [(String, String)]> {
        map_get_normalized(&self.map, name).map(|row| row.entries)
    }

    pub(super) fn value(&self, section: &str, key: &str) -> Option<&'a str> {
        let row = map_get_normalized(&self.map, section)?;
        if row.weapons_cleared && standard_weapon_slot(key) {
            return None;
        }
        let entries = row.entries;
        // Last matching key wins.
        entries
            .iter()
            .rev()
            .find(|(k, _)| eq_key(k, key))
            .map(|(_, v)| v.as_str())
    }

    /// The expansion gives psychic damage an independent immunity flag.
    fn psychic_immunities(&self, section: &str, structure: bool) -> (bool, bool) {
        let control = parse_bool(
            self.value(section, "ImmuneToPsionics").unwrap_or(""),
            structure,
        );
        let damage = if self.base_game {
            control
        } else {
            parse_bool(
                self.value(section, "ImmuneToPsionicWeapons").unwrap_or(""),
                false,
            )
        };
        (control, damage)
    }

    /// Single numbered weapons also occur on vehicles without an IFV or
    /// staged-weapon controller. Named slots retain priority when present.
    fn primary_name(&self, section: &str, elite: bool) -> &'a str {
        let slot = if elite { "ElitePrimary" } else { "Primary" };
        if let Some(raw) = self.value(section, slot) {
            return raw.trim();
        }
        if self
            .value(section, "WeaponCount")
            .and_then(parse_u16_clamped)
            != Some(1)
            || parse_bool(self.value(section, "Gunner").unwrap_or(""), false)
            || parse_bool(self.value(section, "IsGattling").unwrap_or(""), false)
        {
            return "";
        }
        self.value(section, if elite { "EliteWeapon1" } else { "Weapon1" })
            .unwrap_or("")
            .trim()
    }
}

fn ingest_types(
    lookup: &SectionIndex<'_>,
    list_name: &str,
    kind: u8,
    from_aircraft: bool,
    out: &mut BTreeMap<String, Techno>,
) {
    let Some(list) = lookup.get(list_name) else {
        return;
    };
    let mut seen = BTreeMap::<String, ()>::new();
    for (_idx, type_name) in list {
        if out.len() >= MAX_TECHNOS {
            break;
        }
        let trimmed = type_name.trim();
        if trimmed.is_empty() || trimmed.len() > MAX_NAME {
            continue;
        }
        let id = clamp_name(trimmed);
        if id.is_empty() {
            continue;
        }
        let key = normalize_key(&id);
        if seen.insert(key.clone(), ()).is_some() {
            continue;
        }
        let techno = parse_techno(lookup, id, kind, from_aircraft);
        out.insert(key, techno);
    }
}

/// Body timing belongs to an action, not to the weapon name. A secondary
/// weapon without a dedicated strip uses the corresponding primary action.
fn bind_infantry_action(
    lookup: &SectionIndex<'_>,
    section: &str,
    secondary: bool,
    weapon: &mut Weapon,
) {
    let release = |main, alternate, frames| {
        let own_strip = secondary
            && lookup
                .value(section, frames)
                .and_then(parse_u16_clamped)
                .is_some_and(|n| n > 0);
        lookup
            .value(section, if own_strip { alternate } else { main })
            .and_then(|raw| raw.trim().parse::<i16>().ok())
            .unwrap_or(0)
    };
    weapon.ballistics.infantry_discharge = [
        release("FireUp", "SecondaryFire", "SecondaryFireFrames"),
        release("FireProne", "SecondaryProne", "SecondaryProneFrames"),
    ];
    weapon.ballistics.contact_fire_up = lookup
        .value(section, "FireUp")
        .and_then(parse_u16_clamped)
        .unwrap_or(0);
}

fn parse_techno(lookup: &SectionIndex<'_>, id: String, kind: u8, from_aircraft: bool) -> Techno {
    let section = id.as_str();
    let strength = parse_i32_floor(lookup.value(section, "Strength").unwrap_or("")).unwrap_or(0);
    let speed = parse_u16_clamped(lookup.value(section, "Speed").unwrap_or("")).unwrap_or(0);
    let needs_engineer = parse_bool(lookup.value(section, "NeedsEngineer").unwrap_or(""), false);
    let sight_raw = parse_number(lookup.value(section, "Sight").unwrap_or(""))
        .map(|n| n.trunc() as i64)
        .unwrap_or(1);
    let sight = sight_raw.clamp(0, i64::from(u16::MAX)) as u16;
    let reveal_to_all = parse_bool(lookup.value(section, "RevealToAll").unwrap_or(""), false);
    let cost = parse_u32_clamped(lookup.value(section, "Cost").unwrap_or("")).unwrap_or(0);
    let power = parse_i32_floor(lookup.value(section, "Power").unwrap_or("")).unwrap_or(0);
    let image_raw = lookup.value(section, "Image").unwrap_or("").trim();
    let image = if image_raw.is_empty() {
        id.clone()
    } else {
        clamp_name(image_raw)
    };
    let owner = parse_list(lookup.value(section, "Owner").unwrap_or(""));
    let prerequisites = parse_list(lookup.value(section, "Prerequisite").unwrap_or(""));
    let armor = clamp_name(lookup.value(section, "Armor").unwrap_or("").trim());
    let burst_delays = parse_burst_delays(lookup, section);
    let mut primary = resolve_weapon(
        lookup,
        lookup.primary_name(section, false),
        &burst_delays,
        Some(section),
    );
    let mut secondary = resolve_weapon(
        lookup,
        lookup.value(section, "Secondary").unwrap_or(""),
        &burst_delays,
        Some(section),
    );
    // The area-fire pulse owns exactly the deploy slot. A regular weapon
    // may have the same radius and strength without being a deploy weapon.
    if parse_rad_deploy(lookup, section, kind).is_some() {
        let index = deploy_fire_weapon(lookup, section);
        if let Some(w) = (if index == 0 {
            &mut primary
        } else {
            &mut secondary
        })
        .as_mut()
        {
            w.radiation = None;
        }
    }
    let mut spin = parse_spin(lookup, section, &burst_delays);
    if let Some((_, first, second)) = spin.as_ref().and_then(|r| r.stages.first()) {
        primary = Some(first.clone());
        secondary = Some(second.clone());
    }
    for (slot, weapon) in [&mut primary, &mut secondary].into_iter().enumerate() {
        if let Some(weapon) = weapon {
            weapon.ballistics.mount = weapons::mount(lookup, section, slot != 0, kind == 2);
            if kind == rera21_sim::battle::KIND_INFANTRY {
                bind_infantry_action(lookup, section, slot != 0, weapon);
            }
        }
    }
    // A spin stage replaces both live weapon slots. Keep the building's
    // sockets and tracking requirements when the rate of fire changes.
    if let (Some(spin), Some(ground), Some(air)) = (&mut spin, &primary, &secondary) {
        for (elite, stages) in [(false, &mut spin.stages), (true, &mut spin.elite)] {
            let mut sockets = [ground.ballistics.mount, air.ballistics.mount];
            if elite {
                for (i, socket) in sockets.iter_mut().enumerate() {
                    if let Some(flh) = weapons::elite_flh(lookup, section, i != 0, kind == 2) {
                        socket.flh = flh;
                    }
                }
            }
            for (_, first, second) in stages {
                first.ballistics.mount = sockets[0];
                second.ballistics.mount = sockets[1];
            }
        }
    }
    // Wing slots follow pre-strip weapon_pair occupancy (carriers are not Spawned).
    let wing = wing::parse_wing(lookup, section, primary.is_some(), secondary.is_some());
    // Spawned=yes non-missile craft: Primary only (no collision Secondary).
    if wing::strip_spawned_secondary(lookup, section) {
        secondary = None;
    }
    let ore_collector = parse_bool(lookup.value(section, "Harvester").unwrap_or(""), false);
    let harvester = ore_collector
        || parse_bool(
            lookup.value(section, "ResourceGatherer").unwrap_or(""),
            false,
        );
    let refinery = parse_bool(lookup.value(section, "Refinery").unwrap_or(""), false);
    let factory = clamp_name(lookup.value(section, "Factory").unwrap_or("").trim());
    let mobility = parse_mobility(lookup, section, from_aircraft);
    let speed_class = lookup
        .value(section, "SpeedType")
        .and_then(land::speed_class);
    let tech_level = parse_i32_floor(lookup.value(section, "TechLevel").unwrap_or("")).unwrap_or(0);
    let build_cat = clamp_name(lookup.value(section, "BuildCat").unwrap_or("").trim());
    let deploy_facing = lookup
        .value(section, "DeployFacing")
        .and_then(parse_i32_floor)
        .unwrap_or(4)
        .rem_euclid(8) as u8;
    let deploys_into = clamp_name(lookup.value(section, "DeploysInto").unwrap_or("").trim());
    let undeploys_into = clamp_name(lookup.value(section, "UndeploysInto").unwrap_or("").trim());
    let passengers = parse_u8_range(
        lookup.value(section, "Passengers").unwrap_or(""),
        0,
        0,
        u8::MAX,
    );
    let size = parse_u8_range(lookup.value(section, "Size").unwrap_or(""), 1, 1, u8::MAX);
    let size_limit = parse_u8_range(
        lookup.value(section, "SizeLimit").unwrap_or(""),
        1,
        1,
        u8::MAX,
    );
    let open_topped = parse_bool(lookup.value(section, "OpenTopped").unwrap_or(""), false);
    let brace = parse_brace(
        lookup,
        section,
        kind,
        primary.is_some(),
        secondary.is_some(),
    );
    let infantry_deploy =
        (brace && kind == rera21_sim::battle::KIND_INFANTRY).then(|| InfantryDeploy {
            weapon: deploy_fire_weapon(lookup, section),
            undeploy_delay: lookup
                .value(section, "UndeployDelay")
                .and_then(parse_i32_floor)
                .unwrap_or(-1),
            immune_to_radiation: parse_bool(
                lookup.value(section, "ImmuneToRadiation").unwrap_or(""),
                false,
            ),
            deploy_frames: 0,
            pack_frames: 0,
            fire_frames: 0,
        });
    let special = parse_special(lookup, section, kind);
    let mut quarters = parse_quarters(lookup, section, kind, &burst_delays);
    if kind == 2 && !undeploys_into.is_empty() {
        quarters.undeploys_to_vehicle = lookup.get("VehicleTypes").is_some_and(|types| {
            types
                .iter()
                .any(|(_, name)| eq_key(name.trim(), &undeploys_into))
        });
    }
    let body_rates = if kind == rera21_sim::battle::KIND_TANK {
        let walk = lookup
            .value(section, "WalkRate")
            .and_then(parse_u32_clamped);
        let idle = lookup
            .value(section, "IdleRate")
            .and_then(parse_u32_clamped);
        (walk.is_some() || idle.is_some()).then(|| rera21_sim::battle::BodyRates {
            walk: walk.unwrap_or(1).max(1),
            idle: idle.unwrap_or(0),
        })
    } else {
        None
    };
    let mut naval = parse_naval(lookup, section, &primary, &secondary);
    naval.crashable = parse_bool(
        lookup.value(section, "Crashable").unwrap_or(""),
        from_aircraft,
    );
    let motor = lookup.value(section, "Locomotor").unwrap_or("").trim();
    let (movement_scale, motor_kind) = parse_locomotor(motor);
    let fixed_route = kind == rera21_sim::battle::KIND_TANK
        && (motor_kind == Some(LocomotorKind::Chrono)
            || lookup
                .value(section, "IsTrain")
                .and_then(ini_flag)
                .unwrap_or(false));
    let locomotor = travel_locomotor(
        motor_kind,
        harvester && kind == 1 && is_explicit_yes(lookup.value(section, "Teleporter")),
    );
    let speed_class = speed_class.or_else(|| {
        if kind != 1 || from_aircraft {
            return None;
        }
        drive_gear(
            mobility,
            locomotor,
            parse_bool(lookup.value(section, "Crusher").unwrap_or(""), false),
        )
    });
    let throttle = || {
        let rate = |key, default| {
            let factor = lookup
                .value(section, key)
                .and_then(parse_number)
                .unwrap_or(default);
            (factor.clamp(0.0, 1.0) * 1_000_000.0).round() as u32
        };
        rera21_sim::battle::ShipRules::new(
            lookup
                .value(section, "Accelerates")
                .is_none_or(|s| parse_bool(s, true)),
            rate("AccelerationFactor", 0.03),
            rate("DeaccelerationFactor", 0.002),
            lookup
                .value(section, "SlowdownDistance")
                .and_then(parse_u32_clamped)
                .unwrap_or(500),
        )
    };
    naval.wake_period = match locomotor {
        Some(LocomotorKind::Drive) if eq_key(motor, "Ship") || eq_key(motor, SHIP_CLSID) => {
            if mobility == rera21_sim::battle::MOBILITY_WATER {
                naval.ship = Some(throttle());
            }
            if naval.underwater || naval.cloaking_speed > 0 {
                0
            } else {
                8
            }
        }
        // Ground and water drives use the same per-type acceleration keys.
        // A constant-speed ground type can use the fixed track clock.
        Some(LocomotorKind::Drive)
            if kind == 1 && mobility == rera21_sim::battle::MOBILITY_LAND =>
        {
            if harvester
                || lookup
                    .value(section, "Accelerates")
                    .is_none_or(|s| parse_bool(s, true))
            {
                naval.ship = Some(throttle().with_wall_braking(lookup.base_game));
            }
            if harvester { 0 } else { 10 }
        }
        Some(LocomotorKind::Drive | LocomotorKind::Hover) => 10,
        _ => 0,
    };
    let jumpjet = (locomotor == Some(LocomotorKind::Jumpjet)
        || (locomotor.is_none()
            && parse_bool(lookup.value(section, "JumpJet").unwrap_or(""), false)))
    .then(|| jumpjet_profile(lookup, section, kind));
    let drive_acceleration = (locomotor == Some(LocomotorKind::Drive)
        && parse_bool(lookup.value(section, "Accelerates").unwrap_or(""), false))
    .then(|| {
        let factor = lookup
            .value(section, "AccelerationFactor")
            .and_then(parse_number)
            .unwrap_or(0.03);
        (factor * 1000.0).round().clamp(0.0, u16::MAX as f64) as u16
    });
    let selectable_combatant = is_explicit_yes(lookup.value(section, "IsSelectableCombatant"));
    let marquee = (!is_explicit_yes(lookup.value(section, "InvisibleInGame")))
        .then(|| parse_bool(lookup.value(section, "Selectable").unwrap_or(""), true));
    let threat_posed = lookup
        .value(section, "ThreatPosed")
        .and_then(parse_i32_floor);
    let to_protect = is_explicit_yes(lookup.value(section, "ToProtect"));
    let unsellable = is_explicit_yes(lookup.value(section, "Unsellable"));
    let c4_delay = parse_c4_delay(lookup, section, kind);
    let close_range = kind == 0 && is_explicit_yes(lookup.value(section, "CloseRange"));
    let can_c4 = kind == 2 && !quarters.resists_demolition && demolition_site(lookup, section);
    let guard_range_256 = parse_guard_range(lookup.value(section, "GuardRange").unwrap_or(""));
    let air_range_bonus_256 = lookup
        .value(section, "AirRangeBonus")
        .and_then(parse_number)
        .filter(|&value| value != -1.0)
        .map_or(0, |value| clamp_i32((value * 256.0).trunc() as i64));
    let no_passive = parse_no_passive(lookup, section);
    let foundation = parse_foundation(lookup.value(section, "Foundation").unwrap_or(""), kind);
    let water_bound = parse_water_bound(lookup, section, kind, &naval);
    let adjacent = lookup
        .value(section, "Adjacent")
        .and_then(parse_i32_floor)
        .unwrap_or(DEFAULT_ADJACENT);
    let insignificant = parse_bool(lookup.value(section, "Insignificant").unwrap_or(""), false);
    let tick_tank = parse_bool(lookup.value(section, "TickTank").unwrap_or(""), false);
    let returnable = parse_returnable(lookup, section);
    let wall = parse_bool(lookup.value(section, "Wall").unwrap_or(""), false);
    // A folded vehicle on a single cell counts as one, not as a building.
    let folded_vehicle = !undeploys_into.is_empty() && foundation == Some((1, 1));
    // Guard redirects a harvest vehicle to its field mission. The base game
    // requires a weapon to issue this command, the expansion also admits an
    // unarmed collector. ResourceGatherer alone includes other economies.
    let unarmed = primary.is_none() && secondary.is_none();
    let guard_action = if !ore_collector || kind != 1 || from_aircraft {
        rera21_sim::battle::GuardAction::Watch
    } else if lookup.base_game && unarmed {
        rera21_sim::battle::GuardAction::Ignore
    } else {
        rera21_sim::battle::GuardAction::Harvest
    };
    let search = rera21_sim::battle::SearchTraits {
        vhp_scan: match lookup.value(section, "VHPScan").map(str::trim) {
            Some(v) if v.eq_ignore_ascii_case("strong") => rera21_sim::battle::VhpScan::Strong,
            Some(v) if v.eq_ignore_ascii_case("normal") => rera21_sim::battle::VhpScan::Normal,
            _ => rera21_sim::battle::VhpScan::None,
        },
        aircraft: from_aircraft,
        barred: is_explicit_no(lookup.value(section, "LegalTarget"))
            || (kind == 2
                && (wall || marquee.is_none() || is_explicit_yes(lookup.value(section, "Immune")))),
        insignificant,
        unarmed,
        guard_action,
        harmless: kind == 2
            && !folded_vehicle
            && (threat_posed.unwrap_or(0) == 0 || (primary.is_none() && secondary.is_none())),
        sight: Some(sight),
    };
    let can_be_occupied = parse_bool(lookup.value(section, "CanBeOccupied").unwrap_or(""), false);
    let construction_yard = parse_bool(
        lookup.value(section, "ConstructionYard").unwrap_or(""),
        false,
    );
    let turret = parse_turret_step32(lookup, section, kind, from_aircraft);
    let turret_spins = turret.is_some()
        && kind == 1
        && parse_bool(lookup.value(section, "TurretSpins").unwrap_or(""), false);
    let pips_draw_for_all =
        parse_bool(lookup.value(section, "PipsDrawForAll").unwrap_or(""), false);
    let turret_rotate_sound = turret.is_some()
        && lookup
            .value(section, "TurretRotateSound")
            .is_some_and(|value| {
                !value.trim().is_empty() && !value.trim().eq_ignore_ascii_case("none")
            });
    let body_turn = if let Some(jet) = jumpjet {
        Some(jet.turn_rate.saturating_mul(45))
    } else if kind == rera21_sim::battle::KIND_BASE
        && turret.is_none()
        && (primary
            .iter()
            .chain(&secondary)
            .any(|w| w.ballistics.fire_profile != 0)
            || ["ElitePrimary", "EliteSecondary"].iter().any(|key| {
                lookup
                    .value(section, key)
                    .is_some_and(|name| map_get_normalized(&lookup.fire_ids, name.trim()).is_some())
            }))
    {
        // A fixed building can turn its logical muzzle without a turret
        // sprite or a pre-fire facing gate. Only streams sample this arc.
        Some(rot_to_step32(
            lookup
                .value(section, "ROT")
                .and_then(parse_number)
                .unwrap_or(0.0),
        ))
    } else {
        parse_body_turn_step32(lookup, section, kind, from_aircraft)
    };

    let lift_motion = if kind == rera21_sim::battle::KIND_TANK {
        let jet = jumpjet_profile(lookup, section, kind);
        let crash = lookup
            .value(section, "JumpjetCrash")
            .and_then(parse_u32_clamped)
            .or_else(|| {
                lookup
                    .value("JumpjetControls", "Crash")
                    .and_then(parse_u32_clamped)
            })
            .unwrap_or(5);
        let deviation = if parse_bool(
            lookup.value(section, "JumpjetNoWobbles").unwrap_or(""),
            false,
        ) {
            0
        } else {
            lookup
                .value(section, "JumpjetDeviation")
                .and_then(parse_u32_clamped)
                .or_else(|| {
                    lookup
                        .value("JumpjetControls", "WobbleDeviation")
                        .and_then(parse_u32_clamped)
                })
                .unwrap_or(40)
        };
        let frequency = lookup
            .value(section, "JumpjetWobbles")
            .and_then(parse_millipercent)
            .or_else(|| {
                lookup
                    .value("JumpjetControls", "WobblesPerSecond")
                    .and_then(parse_millipercent)
            })
            .unwrap_or(150)
            .max(0) as u32;
        [
            jet.height,
            jet.climb,
            u32::from(jet.speed),
            u32::from(jet.acceleration),
            crash,
            deviation,
            frequency,
        ]
    } else {
        [0; 7]
    };
    Techno {
        lift_motion,
        construction: Construction::from_section(lookup, section, kind),
        burst_tail: split_list(lookup.value(section, "BurstDelay").unwrap_or(""))
            .skip(MAX_BURST_DELAYS)
            .take(usize::from(u8::MAX) - 1 - MAX_BURST_DELAYS)
            .map(|part| parse_u8_range(part, 0, 0, u8::MAX))
            .collect(),
        id,
        index: 0,
        kind,
        strength,
        speed,
        sight,
        reveal_to_all,
        cost,
        power,
        image,
        owner,
        prerequisites,
        armor,
        primary,
        secondary,
        harvester,
        refinery,
        factory,
        mobility,
        tech_level,
        build_cat,
        deploys_into,
        deploy_facing,
        undeploys_into,
        passengers,
        size,
        size_limit,
        open_topped,
        brace,
        infantry_deploy,
        special,
        spin,
        quarters,
        naval,
        body_rates,
        wing,
        movement_scale,
        locomotor,
        fixed_route,
        speed_class,
        jumpjet,
        drive_acceleration,
        marquee,
        selectable_combatant,
        search,
        threat_posed,
        to_protect,
        unsellable,
        c4_delay,
        close_range,
        can_c4,
        guard_range_256,
        air_range_bonus_256,
        no_passive,
        foundation,
        water_bound,
        adjacent,
        insignificant,
        tick_tank,
        returnable,
        needs_engineer,
        wall,
        can_be_occupied,
        construction_yard,
        turret,
        turret_spins,
        turret_rotate_sound,
        pips_draw_for_all,
        body_turn,
    }
}

/// Vehicles and buildings: Turret=yes → round(ROT×45) as 1/32° step (default ROT 0 → step 0).
fn parse_turret_step32(
    lookup: &SectionIndex<'_>,
    section: &str,
    kind: u8,
    from_aircraft: bool,
) -> Option<u16> {
    if !matches!(kind, 1 | 2) || from_aircraft {
        return None;
    }
    if !parse_bool(lookup.value(section, "Turret").unwrap_or(""), false) {
        return None;
    }
    let rot = parse_number(lookup.value(section, "ROT").unwrap_or("")).unwrap_or(0.0);
    Some(rot_to_step32(rot))
}

/// Infantry / VehicleTypes hull ROT → `Some(round(ROT×45))`; buildings / aircraft → `None`.
/// Independent of Turret=; zero / missing ROT stays `Some(0)` (snap).
fn parse_body_turn_step32(
    lookup: &SectionIndex<'_>,
    section: &str,
    kind: u8,
    from_aircraft: bool,
) -> Option<u16> {
    if from_aircraft || kind >= 2 {
        return None;
    }
    let rot = parse_number(lookup.value(section, "ROT").unwrap_or("")).unwrap_or(0.0);
    Some(rot_to_step32(rot))
}

/// Effective round of ROT×45 into 1/32° units; non-finite / negative → 0.
fn rot_to_step32(rot: f64) -> u16 {
    if !rot.is_finite() {
        return 0;
    }
    let stepped = (rot * 45.0).round();
    if !stepped.is_finite() || stepped <= 0.0 {
        0
    } else if stepped >= f64::from(u16::MAX) {
        u16::MAX
    } else {
        stepped as u16
    }
}

/// Returnable explicit yes/no wins; otherwise General.ReturnStructures (default false).
fn parse_returnable(lookup: &SectionIndex<'_>, section: &str) -> bool {
    let raw = lookup.value(section, "Returnable");
    if is_explicit_yes(raw) {
        return true;
    }
    if is_explicit_no(raw) {
        return false;
    }
    parse_bool(
        lookup.value("General", "ReturnStructures").unwrap_or(""),
        false,
    )
}

/// LandTargeting / NavalTargeting and surface flags. Missing keys → default (0 / false).
/// `promoted` is set when only secondary resolves (lone-secondary elevation).
/// Naval + Underwater → dynamic dive (baseline SubmergibleTrait); starts surfaced.
fn cloak_delay_ticks(lookup: &SectionIndex<'_>) -> u16 {
    let minutes = lookup
        .value("General", "CloakDelay")
        .and_then(parse_number)
        .unwrap_or_default();
    (minutes * 900.0).clamp(0.0, f64::from(u16::MAX)) as u16
}

fn parse_naval(
    lookup: &SectionIndex<'_>,
    section: &str,
    primary: &Option<Weapon>,
    secondary: &Option<Weapon>,
) -> NavalProfile {
    let speed_type = lookup.value(section, "SpeedType").unwrap_or("").trim();
    let underwater_type = parse_bool(lookup.value(section, "Underwater").unwrap_or(""), false);
    let naval = parse_bool(lookup.value(section, "Naval").unwrap_or(""), false);
    // Non-exhaustive: mutate Default outside sim (no struct literal).
    let mut profile = NavalProfile::default();
    profile.land = parse_u8_range(
        lookup.value(section, "LandTargeting").unwrap_or(""),
        0,
        0,
        2,
    );
    profile.sea = parse_u8_range(
        lookup.value(section, "NavalTargeting").unwrap_or(""),
        0,
        0,
        7,
    );
    profile.underwater_type = underwater_type;
    // Static submerged only when Underwater without naval dive clocks.
    profile.underwater = underwater_type && !naval;
    profile.organic = parse_bool(lookup.value(section, "Organic").unwrap_or(""), false);
    profile.unnatural = parse_bool(lookup.value(section, "Unnatural").unwrap_or(""), false);
    profile.naval = naval;
    if naval && !underwater_type && !profile.organic {
        let weight = |section: &str, key: &str, default| {
            lookup
                .value(section, key)
                .and_then(parse_number)
                .filter(|n| n.is_finite())
                .unwrap_or(default)
        };
        profile.sinks_on_water =
            weight(section, "Weight", 1.0) >= weight("General", "ShipSinkingWeight", 3.0);
    }
    profile.floats = eq_key(speed_type, "Float");
    profile.spawned = parse_bool(lookup.value(section, "Spawned").unwrap_or(""), false);
    profile.promoted = primary.is_none() && secondary.is_some();
    // Baseline: every naval Underwater vehicle gets SubmergibleTrait(cloakingSpeed, stages).
    if naval && underwater_type {
        let speed = match parse_number(lookup.value(section, "CloakingSpeed").unwrap_or("")) {
            Some(n) if n.is_finite() && n > 0.0 => {
                let v = n.trunc() as i64;
                v.clamp(1, 255) as u8
            }
            // TechnoRules default CloakingSpeed=7 when the key is absent.
            _ => 7,
        };
        let stages = match parse_number(lookup.value("General", "CloakingStages").unwrap_or("")) {
            Some(n) if n.is_finite() && n >= 0.0 => {
                let v = n.trunc() as i64;
                v.clamp(0, 255) as u8
            }
            _ => 9,
        };
        let cloak_delay = cloak_delay_ticks(lookup);
        profile.cloaking_speed = speed;
        profile.cloaking_stages = stages;
        profile.cloak_delay = cloak_delay;
        // The delay is a re-cloak lock after exposure. A new hull starts
        // fading on its first eligible step.
        profile.underwater = false;
        profile.dive_cd = 0;
    }
    profile
}

/// Building service and shelter flags, plus infantry occupier weapons.
fn parse_quarters(
    lookup: &SectionIndex<'_>,
    section: &str,
    kind: u8,
    burst_delays: &[u8; MAX_BURST_DELAYS],
) -> Quarters {
    let mut quarters = Quarters::default();

    // Buildings: CanBeOccupied + MaxNumberOccupants in 1..=255.
    if kind == 2 {
        quarters.resists_demolition =
            !parse_bool(lookup.value(section, "CanC4").unwrap_or(""), true);
        quarters.hospital = parse_bool(lookup.value(section, "Hospital").unwrap_or(""), false);
        if quarters.hospital {
            // A hospital waits one Repair mission interval before polling
            // treatment progress on successive steps.
            quarters.course_ticks = lookup
                .value("Repair", "Rate")
                .and_then(mission_rate_ticks)
                .unwrap_or(1)
                .max(1);
        }
        if parse_bool(lookup.value(section, "Armory").unwrap_or(""), false) {
            // A negative initial magazine permits one admission before the
            // decrement clamps it to zero. Training does not reload like a weapon.
            let ammo = lookup
                .value(section, "Ammo")
                .and_then(parse_i32_floor)
                .unwrap_or(-1);
            let capacity = u32::try_from(ammo).unwrap_or(1);
            let minutes = lookup
                .value("General", "IRepairRate")
                .and_then(parse_number)
                .unwrap_or(0.016);
            // Each Repair mission visit advances infantry service by one.
            // Mission rate uses single-precision minutes, the progress test
            // rounds upward since it compares before converting to an integer.
            let visits = (minutes * f64::from(60 * rera21_sim::battle::TICKS_PER_SECOND))
                .ceil()
                .max(1.) as u32;
            let interval = lookup
                .value("Repair", "Rate")
                .and_then(mission_rate_ticks)
                .unwrap_or(1)
                .max(1);
            quarters.armory = Some(capacity);
            quarters.course_ticks = visits.saturating_mul(interval);
        }
        // Engineer repair is enabled for buildings unless explicitly disabled.
        // ClickRepairable only governs the player's paid repair tool.
        quarters.repairable = parse_bool(lookup.value(section, "Repairable").unwrap_or(""), true);
        quarters.click_repairable =
            parse_bool(lookup.value(section, "ClickRepairable").unwrap_or(""), true);
        if parse_bool(
            lookup.value(section, "IsAnimDelayedFire").unwrap_or(""),
            false,
        ) {
            quarters.delayed_fire = lookup
                .value(section, "DelayedFireDelay")
                .and_then(parse_u16_clamped)
                .unwrap_or_default();
        }
        quarters.bridge_repair_hut = parse_bool(
            lookup.value(section, "BridgeRepairHut").unwrap_or(""),
            false,
        );
        let can_be_occupied =
            parse_bool(lookup.value(section, "CanBeOccupied").unwrap_or(""), false);
        if can_be_occupied {
            let max = parse_number(lookup.value(section, "MaxNumberOccupants").unwrap_or(""))
                .map(|n| n.trunc() as i64)
                .unwrap_or(0);
            if (1..=i64::from(u8::MAX)).contains(&max) {
                quarters.capacity = max as u8;
                quarters.occupy_rof_1000 = lookup
                    .value("CombatDamage", "OccupyROFMultiplier")
                    .and_then(parse_millipercent)
                    .filter(|&v| v > 0)
                    .unwrap_or(1000) as u32;
                // Missing CanOccupyFire → RA2-compatible allow fire.
                quarters.can_fire = match lookup.value(section, "CanOccupyFire") {
                    None => true,
                    Some(raw) if raw.trim().is_empty() => true,
                    Some(raw) => parse_bool(raw, true),
                };
                quarters.red_percent = parse_condition_red(lookup);
            }
        }
    }

    // Infantry only: Occupier + OccupyWeapon (else Primary) with CombatDamage multipliers.
    if kind == 0 && parse_bool(lookup.value(section, "Occupier").unwrap_or(""), false) {
        quarters.occupier = true;
        if let Some((weapon, ballistics)) =
            parse_occupy_weapon(lookup, section, burst_delays, false)
        {
            quarters.weapon = Some(weapon);
            quarters.ballistics = ballistics;
        }
    }

    quarters
}

fn parse_condition_red(lookup: &SectionIndex<'_>) -> u8 {
    let raw = lookup
        .value("AudioVisual", "ConditionRed")
        .unwrap_or("")
        .trim();
    if raw.is_empty() {
        return DEFAULT_CONDITION_RED;
    }
    let stripped = raw.strip_suffix('%').unwrap_or(raw).trim();
    match parse_number(stripped) {
        None => DEFAULT_CONDITION_RED,
        Some(n) => n.trunc().clamp(0.0, 100.0) as u8,
    }
}

fn parse_occupy_weapon(
    lookup: &SectionIndex<'_>,
    section: &str,
    burst_delays: &[u8; MAX_BURST_DELAYS],
    elite: bool,
) -> Option<(WeaponSpec, Ballistics)> {
    let field = |name| lookup.value(section, name).unwrap_or("");
    let name = crew_occupy_weapon_name(
        field("OccupyWeapon"),
        field("EliteOccupyWeapon"),
        field("Primary"),
        field("ElitePrimary"),
        elite,
    )?;
    let mut weapon = resolve_weapon(lookup, &name, burst_delays, Some(section))?;
    weapon.ballistics.muzzle_id = map_get_normalized(&lookup.occupant_ids, &name)
        .copied()
        .unwrap_or_default();

    let range_cells = parse_number(
        lookup
            .value("CombatDamage", "OccupyWeaponRange")
            .unwrap_or(""),
    )
    .map(|n| n.trunc() as i64)
    .unwrap_or(i64::from(DEFAULT_OCCUPY_RANGE_CELLS))
    .clamp(0, i64::from(i32::MAX) / 256);
    let range_256 = clamp_i32(range_cells * 256);

    let dmg_mult = parse_number(
        lookup
            .value("CombatDamage", "OccupyDamageMultiplier")
            .unwrap_or(""),
    )
    .unwrap_or(1.0);
    let damage = clamp_i32(((weapon.damage as f64) * dmg_mult).trunc() as i64);

    // Reload jitter and the live seat count precede the occupancy multiplier.
    let rof = weapon.rof;

    let mut verses = [1000; VERSE_SLOTS];
    for (i, &v) in weapon.verses.iter().take(VERSE_SLOTS).enumerate() {
        verses[i] = v;
    }

    Some((
        WeaponSpec {
            targets: weapon.targets,
            range_256,
            damage,
            rof,
            verses,
        },
        weapon.ballistics,
    ))
}

/// IsGattling ladder from WeaponCount / WeaponStages / Weapon1..16 / Stage1..8 / RateUp|Down.
/// Requires 2..=8 stages with strictly increasing thresholds and both weapons per pair.
/// Bad or incomplete configs return None so Primary/Secondary stay as ordinary weapons.
fn parse_spin(
    lookup: &SectionIndex<'_>,
    section: &str,
    burst_delays: &[u8; MAX_BURST_DELAYS],
) -> Option<SpinRules> {
    if !parse_bool(lookup.value(section, "IsGattling").unwrap_or(""), false) {
        return None;
    }
    let weapon_count = parse_number(lookup.value(section, "WeaponCount").unwrap_or(""))
        .map(|n| n.trunc() as i64)
        .unwrap_or(0)
        .clamp(0, i64::from(u8::MAX)) as usize;
    let stage_cap = parse_number(lookup.value(section, "WeaponStages").unwrap_or(""))
        .map(|n| n.trunc() as i64)
        .unwrap_or(1)
        .clamp(0, i64::from(u8::MAX)) as usize;
    let n = (weapon_count / 2).min(stage_cap);
    if n < 2 {
        return None;
    }

    let mut stages = Vec::with_capacity(n);
    let mut prev: Option<u32> = None;
    for i in 0..n {
        let stage_key = format!("Stage{}", i + 1);
        let threshold = parse_u32_clamped(lookup.value(section, &stage_key).unwrap_or(""))?;
        if let Some(p) = prev
            && threshold <= p
        {
            return None;
        }
        prev = Some(threshold);

        let primary_key = format!("Weapon{}", i * 2 + 1);
        let secondary_key = format!("Weapon{}", i * 2 + 2);
        let primary = resolve_weapon(
            lookup,
            lookup.value(section, &primary_key).unwrap_or(""),
            burst_delays,
            Some(section),
        )?;
        let secondary = resolve_weapon(
            lookup,
            lookup.value(section, &secondary_key).unwrap_or(""),
            burst_delays,
            Some(section),
        )?;
        stages.push((threshold, primary, secondary));
    }

    let up = parse_u16_clamped(lookup.value(section, "RateUp").unwrap_or("")).unwrap_or(0);
    let down = parse_u16_clamped(lookup.value(section, "RateDown").unwrap_or("")).unwrap_or(0);
    let mut elite = Vec::with_capacity(n);
    for (i, (limit, ground, air)) in stages.iter().enumerate() {
        let key = format!("EliteStage{}", i + 1);
        let threshold = lookup
            .value(section, &key)
            .and_then(parse_u32_clamped)
            .unwrap_or(*limit);
        let promoted = |index, original: &Weapon| {
            let name = format!("EliteWeapon{index}");
            lookup
                .value(section, &name)
                .and_then(|id| resolve_weapon(lookup, id, burst_delays, Some(section)))
                .unwrap_or_else(|| original.clone())
        };
        elite.push((
            threshold,
            promoted(2 * i + 1, ground),
            promoted(2 * i + 2, air),
        ));
    }
    Some(SpinRules {
        stages,
        elite,
        up,
        down,
    })
}

/// The four numbered unit settings override individual entries of the
/// optional extended list. The list's remaining tail is bound separately.
fn parse_burst_delays(lookup: &SectionIndex<'_>, section: &str) -> [u8; MAX_BURST_DELAYS] {
    let mut out = [0u8; MAX_BURST_DELAYS];
    let raw = lookup.value(section, "BurstDelay").unwrap_or("");
    for (i, part) in split_list(raw).take(MAX_BURST_DELAYS).enumerate() {
        out[i] = parse_u8_range(part, 0, 0, u8::MAX);
    }
    let numbered = ["BurstDelay0", "BurstDelay1", "BurstDelay2", "BurstDelay3"];
    for (gap, key) in out.iter_mut().zip(numbered) {
        if let Some(value) = lookup.value(section, key).and_then(parse_i32_floor) {
            // -1 requests a random gap. A literal zero requests the next
            // firing opportunity, which occurs on the following tick.
            *gap = if value < 0 {
                0
            } else {
                value.clamp(1, i32::from(u8::MAX)) as u8
            };
        }
    }
    out
}

fn deploy_fire_weapon(lookup: &SectionIndex<'_>, section: &str) -> u8 {
    u8::from(
        lookup
            .value(section, "DeployFireWeapon")
            .and_then(parse_i32_floor)
            != Some(0),
    )
}

/// Weapon-switching stances exclude area deployment and mind control.
fn parse_brace(
    lookup: &SectionIndex<'_>,
    section: &str,
    kind: u8,
    has_primary: bool,
    has_secondary: bool,
) -> bool {
    if !has_primary || !has_secondary {
        return false;
    }
    let flag = |key| parse_bool(lookup.value(section, key).unwrap_or(""), false);
    let infantry = kind == 0 && flag("Deployer");
    let landing = kind == 1
        && flag("DeployToLand")
        && flag("IsSimpleDeployer")
        && (flag("JumpJet")
            || parse_locomotor(lookup.value(section, "Locomotor").unwrap_or("")).1
                == Some(LocomotorKind::Jumpjet));
    if !infantry && !landing {
        return false;
    }
    if !parse_bool(lookup.value(section, "DeployFire").unwrap_or(""), false) {
        return false;
    }
    let slot = if infantry && deploy_fire_weapon(lookup, section) == 0 {
        "Primary"
    } else {
        "Secondary"
    };
    if weapon_has_area_fire(lookup, lookup.value(section, slot).unwrap_or(""))
        || (infantry
            && lookup.value(section, "DeployFireWeapon").is_none()
            && weapon_has_area_fire(lookup, lookup.value(section, "Primary").unwrap_or("")))
    {
        return false;
    }
    if weapon_has_mind_control(lookup, lookup.value(section, "Primary").unwrap_or(""))
        || weapon_has_mind_control(lookup, lookup.value(section, "Secondary").unwrap_or(""))
    {
        return false;
    }
    true
}

fn weapon_has_area_fire(lookup: &SectionIndex<'_>, raw: &str) -> bool {
    let name = raw.trim();
    if name.is_empty() || eq_key(name, "none") {
        return false;
    }
    let weapon = clamp_name(name);
    parse_bool(lookup.value(&weapon, "AreaFire").unwrap_or(""), false)
}

fn weapon_has_mind_control(lookup: &SectionIndex<'_>, raw: &str) -> bool {
    let name = raw.trim();
    if name.is_empty() || eq_key(name, "none") {
        return false;
    }
    let weapon = clamp_name(name);
    let warhead = clamp_name(lookup.value(&weapon, "Warhead").unwrap_or("").trim());
    if warhead.is_empty() {
        return false;
    }
    parse_bool(lookup.value(&warhead, "MindControl").unwrap_or(""), false)
}

/// Mind-control capacity only when Primary warhead has MindControl=yes.
fn parse_special(lookup: &SectionIndex<'_>, section: &str, kind: u8) -> Special {
    let (immune, immune_psionic_weapons) =
        lookup.psychic_immunities(section, kind == rera21_sim::battle::KIND_BASE);
    let mut special = Special {
        immune,
        immune_psionic_weapons,
        powered: parse_bool(lookup.value(section, "Powered").unwrap_or(""), false),
        engineer: parse_bool(lookup.value(section, "Engineer").unwrap_or(""), false),
        capturable: parse_bool(lookup.value(section, "Capturable").unwrap_or(""), false),
        ..Default::default()
    };

    let primary = lookup.primary_name(section, false);
    if primary.is_empty() || eq_key(primary, "none") {
        return special;
    }
    let weapon = clamp_name(primary);
    let warhead = clamp_name(lookup.value(&weapon, "Warhead").unwrap_or("").trim());
    if warhead.is_empty() || !parse_bool(lookup.value(&warhead, "MindControl").unwrap_or(""), false)
    {
        return special;
    }
    // Classic controllers have one replaceable link regardless of weapon damage.
    // Capacity belongs to the controller at creation, including after promotion.
    if lookup.base_game {
        special.capacity = 1;
        return special;
    }
    let damage = parse_i32_floor(lookup.value(&weapon, "Damage").unwrap_or("")).unwrap_or(0);
    special.capacity = damage.max(0) as u32;
    special.infinite = parse_bool(
        lookup.value(&weapon, "InfiniteMindControl").unwrap_or(""),
        false,
    );
    special
}

/// Overload columns are independent lists of signed decimal integers.
fn parse_overload(lookup: &SectionIndex<'_>) -> Overload {
    let column = |key| {
        split_list(lookup.value("CombatDamage", key).unwrap_or_default())
            .map(|token| token.parse::<i32>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    let table = Overload::from_columns(
        &column("OverloadCount"),
        &column("OverloadDamage"),
        &column("OverloadFrames"),
    );
    match parse_overload_sparks(lookup) {
        Some(profile) => table.with_sparks(profile),
        None => table,
    }
}

fn parse_overload_sparks(lookup: &SectionIndex<'_>) -> Option<SparkProfile> {
    let system = lookup.value("CombatDamage", "DefaultSparkSystem")?.trim();
    if !eq_key(lookup.value(system, "BehavesLike")?.trim(), "Spark") {
        return None;
    }
    let kind = lookup.value(system, "HoldsWhat")?.trim();
    let colors: Vec<_> = lookup
        .value(kind, "ColorList")?
        .split('(')
        .skip(1)
        .filter_map(|token| token.split_once(')'))
        .map(|(rgb, _)| general::parse_rgb_triplet(rgb, [0; 3]))
        .collect();
    let rate = |value: &str| {
        let raw = value.trim();
        let factor = if raw.ends_with('%') {
            10_000.
        } else {
            1_000_000.
        };
        Some((parse_number(raw.trim_end_matches('%'))? * factor).round() as u32)
    };
    let number = |section, key| lookup.value(section, key).and_then(parse_u16_clamped);
    let cap = number(system, "ParticleCap")?;
    let life = number(kind, "MaxEC")?;
    if cap == 0 || life == 0 || colors.len() < 2 {
        return None;
    }
    Some(SparkProfile {
        cap,
        life,
        duration: number(system, "SparkSpawnFrames").unwrap_or(1),
        probability: lookup
            .value(system, "SpawnSparkPercentage")
            .and_then(rate)
            .unwrap_or(1_000_000),
        gravity: number("AudioVisual", "Gravity").unwrap_or(6),
        spread: ["XVelocity", "YVelocity", "ZVelocityRange"]
            .map(|key| number(kind, key).unwrap_or_default()),
        lift: lookup
            .value(kind, "MinZVelocity")
            .and_then(parse_i32_floor)
            .unwrap_or_default(),
        speed: lookup
            .value(kind, "ColorSpeed")
            .and_then(rate)
            .unwrap_or_default(),
        colors,
        light: number(system, "LightSize").unwrap_or_default().min(63) as u8,
        damaging: lookup
            .value(kind, "Damage")
            .and_then(parse_i32_floor)
            .is_some_and(|n| n != 0),
    })
}

/// `[CrateRules]` → sim [`CrateRules`].
fn parse_crate_rules(lookup: &SectionIndex<'_>) -> CrateRules {
    let mut c = CrateRules::default();
    c.solo_credits = lookup
        .value("CrateRules", "SoloCrateMoney")
        .and_then(parse_i32_floor)
        .unwrap_or_default()
        .max(0);
    c.maximum = parse_u16_clamped(lookup.value("CrateRules", "CrateMaximum").unwrap_or(""))
        .unwrap_or(u16::from(c.maximum))
        .min(255) as u8;
    c.minimum = parse_u16_clamped(lookup.value("CrateRules", "CrateMinimum").unwrap_or(""))
        .unwrap_or(u16::from(c.minimum))
        .min(255) as u8;
    if c.minimum > c.maximum {
        c.minimum = c.maximum;
    }
    c.radius = match parse_number(lookup.value("CrateRules", "CrateRadius").unwrap_or("")) {
        Some(n) if n.is_finite() && n >= 0.0 => {
            let v = n.trunc() as i64;
            v.clamp(0, 255) as u8
        }
        _ => c.radius,
    };
    c.regen = parse_u16_clamped(lookup.value("CrateRules", "CrateRegen").unwrap_or(""))
        .unwrap_or(u16::from(c.regen))
        .min(255) as u8;
    c.free_mcv = parse_bool(lookup.value("CrateRules", "FreeMCV").unwrap_or("yes"), true);
    c
}

/// `[Powerups]` rows and pickup animation names. Format: `shares,anim,water[,data]`.
fn parse_powerups(lookup: &SectionIndex<'_>) -> (Vec<PowerupWeight>, Vec<Option<String>>) {
    let mut out = Vec::new();
    let mut art = Vec::new();
    let Some(entries) = lookup.get("Powerups") else {
        return (out, art);
    };
    for (key, raw) in entries {
        let Some(kind) = powerup_kind_from_name(key) else {
            continue;
        };
        let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
        if parts.is_empty() {
            continue;
        }
        let shares = match parse_number(parts[0]) {
            Some(n) if n.is_finite() && n >= 0.0 => {
                let v = n.trunc() as i64;
                v.clamp(0, i64::from(u16::MAX)) as u16
            }
            _ => 0,
        };
        let anim = parts.get(1).copied().unwrap_or("");
        let water_ok = parts.get(2).map(|w| parse_bool(w, false)).unwrap_or(false);
        let data = parts
            .get(3)
            .map(|d| parse_powerup_data(kind, d))
            .unwrap_or(0);
        let name = clamp_name(anim);
        let slot = kind as usize;
        if slot >= art.len() {
            art.resize(slot + 1, None);
        }
        art[slot] = (!name.is_empty() && !eq_key(&name, "<none>")).then_some(name);
        out.push(PowerupWeight {
            kind,
            shares,
            water_ok,
            data,
        });
    }
    (out, art)
}

fn powerup_kind_from_name(name: &str) -> Option<PowerupKind> {
    if eq_key(name, "Armor") {
        Some(PowerupKind::Armor)
    } else if eq_key(name, "Firepower") {
        Some(PowerupKind::Firepower)
    } else if eq_key(name, "HealBase") {
        Some(PowerupKind::HealBase)
    } else if eq_key(name, "Money") {
        Some(PowerupKind::Money)
    } else if eq_key(name, "Reveal") {
        Some(PowerupKind::Reveal)
    } else if eq_key(name, "Speed") {
        Some(PowerupKind::Speed)
    } else if eq_key(name, "Veteran") {
        Some(PowerupKind::Veteran)
    } else if eq_key(name, "Unit") {
        Some(PowerupKind::Unit)
    } else if eq_key(name, "Invulnerability") {
        Some(PowerupKind::Invulnerability)
    } else if eq_key(name, "IonStorm") {
        Some(PowerupKind::IonStorm)
    } else if eq_key(name, "Gas") {
        Some(PowerupKind::Gas)
    } else if eq_key(name, "Tiberium") {
        Some(PowerupKind::Tiberium)
    } else if eq_key(name, "Pod") {
        Some(PowerupKind::Pod)
    } else if eq_key(name, "Cloak") {
        Some(PowerupKind::Cloak)
    } else if eq_key(name, "Darkness") {
        Some(PowerupKind::Darkness)
    } else if eq_key(name, "Explosion") {
        Some(PowerupKind::Explosion)
    } else if eq_key(name, "ICBM") {
        Some(PowerupKind::Icbm)
    } else if eq_key(name, "Napalm") {
        Some(PowerupKind::Napalm)
    } else if eq_key(name, "Squad") {
        Some(PowerupKind::Squad)
    } else {
        None
    }
}

fn parse_powerup_data(kind: PowerupKind, raw: &str) -> i32 {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return 0;
    }
    match parse_number(trimmed) {
        Some(n) if n.is_finite() => {
            // The prize determines the unit, regardless of decimal spelling.
            if matches!(
                kind,
                PowerupKind::Armor | PowerupKind::Firepower | PowerupKind::Speed
            ) {
                let milli = (n * 1000.0).trunc() as i64;
                milli.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
            } else {
                let v = n.trunc() as i64;
                v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
            }
        }
        _ => 0,
    }
}

/// `[MultiplayerDialogSettings]` lobby defaults.
fn parse_mp_dialog(lookup: &SectionIndex<'_>) -> MpDialog {
    let mut m = MpDialog::default();
    let section = "MultiplayerDialogSettings";
    m.min_money = trunc_u32(lookup.value(section, "MinMoney").unwrap_or(""), m.min_money);
    m.money = trunc_u32(lookup.value(section, "Money").unwrap_or(""), m.money);
    m.max_money = trunc_u32(lookup.value(section, "MaxMoney").unwrap_or(""), m.max_money);
    m.money_increment = trunc_u32(
        lookup.value(section, "MoneyIncrement").unwrap_or(""),
        m.money_increment,
    );
    m.min_unit_count = trunc_u32(
        lookup.value(section, "MinUnitCount").unwrap_or(""),
        m.min_unit_count,
    );
    m.unit_count = trunc_u32(
        lookup.value(section, "UnitCount").unwrap_or(""),
        m.unit_count,
    );
    m.max_unit_count = trunc_u32(
        lookup.value(section, "MaxUnitCount").unwrap_or(""),
        m.max_unit_count,
    );
    m.crates = parse_bool(lookup.value(section, "Crates").unwrap_or(""), m.crates);
    m.game_speed = parse_u16_clamped(lookup.value(section, "GameSpeed").unwrap_or(""))
        .unwrap_or(u16::from(m.game_speed))
        .min(255) as u8;
    m.mcv_redeploys = parse_bool(lookup.value(section, "MCVRedeploys").unwrap_or("yes"), true);
    m.short_game = parse_bool(lookup.value(section, "ShortGame").unwrap_or("yes"), true);
    m.super_weapons = parse_bool(
        lookup.value(section, "SuperWeapons").unwrap_or(""),
        m.super_weapons,
    );
    m.tech_level = parse_i32_floor(lookup.value(section, "TechLevel").unwrap_or(""))
        .unwrap_or(i32::from(m.tech_level))
        .clamp(0, 10) as i8;
    m.allies_allowed = parse_bool(lookup.value(section, "AlliesAllowed").unwrap_or(""), false);
    m.ally_change_allowed = parse_bool(
        lookup.value(section, "AllyChangeAllowed").unwrap_or("yes"),
        true,
    );
    m.must_ally = parse_bool(lookup.value(section, "MustAlly").unwrap_or(""), false);
    m.bridge_destruction = parse_bool(
        lookup
            .value("SpecialFlags", "DestroyableBridges")
            .or_else(|| lookup.value(section, "BridgeDestruction"))
            .or_else(|| lookup.value("CombatDamage", "DestroyableBridges"))
            .unwrap_or("yes"),
        true,
    );
    m.multi_engineer = parse_bool(lookup.value(section, "MultiEngineer").unwrap_or(""), false);
    m.tiberium_grows = parse_bool(
        lookup.value(section, "TiberiumGrows").unwrap_or("yes"),
        true,
    );
    m
}

fn trunc_u32(raw: &str, default: u32) -> u32 {
    match parse_number(raw) {
        Some(n) if n.is_finite() && n >= 0.0 => {
            let v = n.trunc() as i64;
            v.clamp(0, i64::from(u32::MAX)) as u32
        }
        _ => default,
    }
}

/// Collect Deployer+DeployFire area-fire + RadLevel profiles (no unit-id hardcoding).
fn collect_rad_deploys(
    lookup: &SectionIndex<'_>,
    by_id: &BTreeMap<String, Techno>,
) -> BTreeMap<u16, RadDeploySpec> {
    let mut out = BTreeMap::new();
    for techno in by_id.values() {
        if let Some(spec) = parse_rad_deploy(lookup, techno.id.as_str(), techno.kind) {
            out.insert(techno.index, spec);
        }
    }
    out
}

/// Infantry/vehicle Deployer+DeployFire whose deploy-fire weapon is AreaFire with RadLevel
/// and a warhead CellSpread > 0. Default deploy weapon slot is Secondary (`DeployFireWeapon`).
fn parse_rad_deploy(lookup: &SectionIndex<'_>, section: &str, kind: u8) -> Option<RadDeploySpec> {
    // Infantry and land vehicles may rad-deploy; buildings / aircraft skip.
    if kind > 1 {
        return None;
    }
    if !parse_bool(lookup.value(section, "Deployer").unwrap_or(""), false) {
        return None;
    }
    if !parse_bool(lookup.value(section, "DeployFire").unwrap_or(""), false) {
        return None;
    }
    let slot = deploy_fire_weapon(lookup, section);
    let weapon_raw = if slot == 0 {
        lookup.value(section, "Primary").unwrap_or("")
    } else {
        lookup.value(section, "Secondary").unwrap_or("")
    };
    let weapon = clamp_name(weapon_raw.trim());
    if weapon.is_empty() || eq_key(&weapon, "none") {
        return None;
    }
    if !parse_bool(lookup.value(&weapon, "AreaFire").unwrap_or(""), false) {
        return None;
    }
    let RadHitSpec { level, radius_256 } = parse_rad_hit(lookup, &weapon)?;
    let fire_once = parse_bool(lookup.value(&weapon, "FireOnce").unwrap_or(""), false);
    let undeploy_delay =
        parse_u16_clamped(lookup.value(section, "UndeployDelay").unwrap_or("")).unwrap_or(0);
    Some(RadDeploySpec {
        level,
        radius_256,
        fire_once,
        undeploy_delay,
    })
}

/// A positive weapon level creates a site, including for a single-cell warhead.
fn parse_rad_hit(lookup: &SectionIndex<'_>, weapon_raw: &str) -> Option<RadHitSpec> {
    let weapon = clamp_name(weapon_raw.trim());
    if weapon.is_empty() || eq_key(&weapon, "none") {
        return None;
    }
    let level = match parse_number(lookup.value(&weapon, "RadLevel").unwrap_or("")) {
        Some(n) if n.is_finite() && n > 0.0 => {
            let v = n.trunc() as i64;
            if v <= 0 {
                return None;
            }
            v.min(i64::from(u16::MAX)) as u16
        }
        _ => return None,
    };
    let warhead = clamp_name(lookup.value(&weapon, "Warhead").unwrap_or("").trim());
    if warhead.is_empty() {
        return None;
    }
    let spread = weapons::cell_spread_256(lookup, &warhead);
    let radius_256 = rera21_sim::combat::rad_site_radius_256(spread);
    Some(RadHitSpec { level, radius_256 })
}

/// AircraftTypes ids present in `by_id` after ingest (FreeUnit must not treat these as Vehicle).
fn collect_aircraft_ids(
    lookup: &SectionIndex<'_>,
    by_id: &BTreeMap<String, Techno>,
) -> BTreeSet<u16> {
    let mut out = BTreeSet::new();
    let Some(list) = lookup.get("AircraftTypes") else {
        return out;
    };
    for (_idx, type_name) in list {
        let id = clamp_name(type_name.trim());
        if id.is_empty() {
            continue;
        }
        if let Some(techno) = map_get_normalized(by_id, &id) {
            out.insert(techno.index);
        }
    }
    out
}

/// Resolve building FreeUnit targets and per-techno Soylent once at rules load.
///
/// FreeUnit: prefer Vehicle (non-aircraft kind 1), else Infantry (kind 0). Missing /
/// empty / building / aircraft / unknown → omitted (no grant path).
fn parse_free_units_and_soylents(
    lookup: &SectionIndex<'_>,
    by_id: &BTreeMap<String, Techno>,
    aircraft_ids: &BTreeSet<u16>,
) -> (BTreeMap<u16, u16>, BTreeMap<u16, u32>) {
    let mut free_units = BTreeMap::new();
    let mut soylents = BTreeMap::new();
    for techno in by_id.values() {
        let section = techno.id.as_str();
        if let Some(v) = parse_u32_clamped(lookup.value(section, "Soylent").unwrap_or(""))
            && v > 0
        {
            soylents.insert(techno.index, v);
        }
        if techno.kind != 2 {
            continue;
        }
        let raw = clamp_name(lookup.value(section, "FreeUnit").unwrap_or("").trim());
        if raw.is_empty() {
            continue;
        }
        let Some(target) = map_get_normalized(by_id, &raw) else {
            continue;
        };
        let ok = match target.kind {
            0 => true,
            1 => !aircraft_ids.contains(&target.index),
            _ => false,
        };
        if ok {
            free_units.insert(techno.index, target.index);
        }
    }
    (free_units, soylents)
}

/// Riparius/Cruentus `Value`: trim, strict decimal integer in 1..=65535, else `default`.
fn parse_ore_gem_value(raw: &str, default: u32) -> u32 {
    parse_strict_u32_1_to_65535(raw).unwrap_or(default)
}

/// Map IDs index the ordered, case-insensitively deduplicated type list.
/// Numeric keys in the INI are labels and can start at one or have gaps.
fn parse_overlays(lookup: &SectionIndex<'_>, by_id: &BTreeMap<String, Techno>) -> OverlayTypes {
    let Some(types) = lookup.get("OverlayTypes") else {
        return OverlayTypes::default();
    };
    let mut seen = BTreeSet::new();
    let mut walls = Vec::with_capacity(types.len());
    let mut land = Vec::with_capacity(types.len());
    let mut wall_names = BTreeMap::new();
    let mut crates = BTreeMap::new();
    let mut rubble = None;
    let mut slots = BTreeMap::new();
    for (key, raw) in types {
        let name = raw.trim();
        if key.trim().parse::<i32>().is_err()
            || name.is_empty()
            || !seen.insert(name.to_ascii_lowercase())
        {
            continue;
        }
        let hp = if is_explicit_yes(lookup.value(name, "Wall")) {
            lookup
                .value(name, "Strength")
                .and_then(parse_u16_clamped)
                .unwrap_or(100)
                .max(1)
        } else {
            0
        };
        let Ok(overlay) = u16::try_from(walls.len()) else {
            break;
        };
        if lookup.value(name, "IsRubble").and_then(ini_flag) == Some(true) {
            rubble = Some(overlay);
        }
        if is_explicit_yes(lookup.value(name, "Crate")) {
            let water = lookup
                .value(name, "Land")
                .is_some_and(|v| eq_key(v, "Water"));
            // Wood and silver can share an image. The later matching entry wins.
            let mut solo = None;
            for (image, key) in [
                ("CrateImg", "SilverCrate"),
                ("WoodCrateImg", "WoodCrate"),
                ("WaterCrateImg", "WaterCrate"),
            ] {
                if lookup
                    .value("CrateRules", image)
                    .is_some_and(|v| eq_key(v.trim(), name))
                {
                    solo = lookup
                        .value("CrateRules", key)
                        .and_then(powerup_kind_from_name);
                }
            }
            crates.insert(overlay, CrateOverlay { water, solo });
        }
        if hp != 0 {
            slots.insert(name.to_ascii_lowercase(), overlay);
            wall_names.insert(overlay, name.to_owned());
        }
        // Land supplies a travel speed. Only an explicit override
        // replaces the tile for routing and construction as well.
        let surface = lookup
            .value(name, "Land")
            .filter(|_| hp == 0)
            .and_then(|value| {
                let kind = LAND_SECTIONS
                    .iter()
                    .find_map(|(section, kind)| eq_key(value.trim(), section).then_some(*kind))?;
                Some(
                    if is_explicit_yes(lookup.value(name, "NoUseTileLandType")) {
                        OverlayLand::Replace(kind)
                    } else {
                        OverlayLand::Travel(kind)
                    },
                )
            });
        land.push(surface);
        walls.push(WallMaterial {
            overlay,
            strength: hp,
            crushable: hp != 0 && is_explicit_yes(lookup.value(name, "Crushable")),
            wood: lookup
                .value(name, "Armor")
                .is_some_and(|a| a.trim().eq_ignore_ascii_case("wood")),
            sellable: false,
            damage_levels: lookup
                .value(name, "DamageLevels")
                .and_then(parse_u16_clamped)
                .unwrap_or(0)
                .min(16) as u8,
            range: 0,
        });
    }
    let mut wall_links = BTreeMap::new();
    let mut bound = BTreeSet::new();
    for (_, building) in lookup.get("BuildingTypes").unwrap_or_default() {
        let Some(t) = map_get_normalized(by_id, building).filter(|t| t.kind == 2 && t.wall) else {
            continue;
        };
        let Some(target) = lookup.value(&t.id, "ToOverlay") else {
            continue;
        };
        if let Some(&id) = map_get_normalized(&slots, target) {
            wall_links.insert(t.index, id);
            // Sale checks the first building that declares the overlay.
            if bound.insert(id) {
                walls[usize::from(id)].sellable = !t.unsellable;
            }
        }
    }
    OverlayTypes {
        walls,
        land,
        wall_names,
        wall_links,
        crates,
        rubble,
    }
}

/// VehicleTypes-only miners: Harvester=yes or id CMIN/HARV, non-flying, Storage 1..=65535.
fn parse_miner_profiles(
    lookup: &SectionIndex<'_>,
    max_recall: u32,
) -> BTreeMap<String, MinerDefinition> {
    let mut miners = BTreeMap::new();
    let Some(list) = lookup.get("VehicleTypes") else {
        return miners;
    };
    let mut seen = BTreeMap::<String, ()>::new();
    for (_idx, type_name) in list {
        let trimmed = type_name.trim();
        if trimmed.is_empty() || trimmed.len() > MAX_NAME {
            continue;
        }
        let id = clamp_name(trimmed);
        if id.is_empty() {
            continue;
        }
        let key = normalize_key(&id);
        if seen.insert(key.clone(), ()).is_some() {
            continue;
        }
        let section = id.as_str();
        let named = eq_key(section, "CMIN") || eq_key(section, "HARV");
        let harvester = parse_bool(lookup.value(section, "Harvester").unwrap_or(""), false);
        if !harvester && !named {
            continue;
        }
        // Aircraft list is separate; still reject MovementZone=Fly vehicles.
        if parse_mobility(lookup, section, false) == 2 {
            continue;
        }
        let Some(storage) =
            parse_strict_u32_1_to_65535(lookup.value(section, "Storage").unwrap_or(""))
        else {
            continue;
        };
        let teleporter = parse_bool(lookup.value(section, "Teleporter").unwrap_or(""), false);
        miners.insert(
            key,
            MinerDefinition {
                profile: MinerProfile {
                    storage,
                    teleporter,
                    max_recall,
                },
                walk_rate: lookup
                    .value(section, "WalkRate")
                    .and_then(parse_u32_clamped)
                    .unwrap_or(1)
                    .max(1),
                idle_rate: lookup
                    .value(section, "IdleRate")
                    .and_then(parse_u32_clamped)
                    .unwrap_or(0),
            },
        );
    }
    miners
}

/// Strict decimal digits only, value in 1..=65535 (Storage / ore / gem Value).
fn parse_strict_u32_1_to_65535(raw: &str) -> Option<u32> {
    let value = raw.trim();
    if value.is_empty() || value.len() > MAX_VALUE {
        return None;
    }
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let v: u32 = value.parse().ok()?;
    if (1..=MAX_MINER_STORAGE).contains(&v) {
        Some(v)
    } else {
        None
    }
}

fn default_base_units() -> Vec<String> {
    // TODO(compat): temporary three-faction MCV ids until General.BaseUnit is always present.
    DEFAULT_BASE_UNIT_IDS
        .iter()
        .map(|id| (*id).to_string())
        .collect()
}

const SHIP_CLSID: &str = "{2BEA74E1-7CCA-11d3-BE14-00104B62A16C}";

/// Map placement may need the movement controller before the full type is bound.
pub fn hover_locomotor(value: &str) -> bool {
    parse_locomotor(value).1 == Some(LocomotorKind::Hover)
}

/// Resolve the movement class and its scale together at rules import.
fn parse_locomotor(raw: &str) -> (u8, Option<LocomotorKind>) {
    use LocomotorKind::*;
    let value = raw.trim();
    // Full CLSID strings from standard locomotor assets (match rules layer only).
    const VEHICLE: &str = "{4A582741-9839-11d1-B709-00A024DDAFD1}";
    const CHRONO: &str = "{4A582747-9839-11d1-B709-00A024DDAFD1}";
    const AIRCRAFT: &str = "{4A582746-9839-11d1-B709-00A024DDAFD1}";
    const HOVER: &str = "{4A582742-9839-11d1-B709-00A024DDAFD1}";
    const INFANTRY: &str = "{4A582744-9839-11d1-B709-00A024DDAFD1}";
    const JUMPJET: &str = "{92612C46-F71F-11d1-AC9F-006008055BB5}";
    const MISSILE: &str = "{B7B49766-E576-11d3-9BD9-00104B972FE8}";
    for (name, clsid, scale, kind) in [
        ("Vehicle", VEHICLE, 65, Drive),
        ("Ship", SHIP_CLSID, 65, Drive),
        ("Chrono", CHRONO, 65, Chrono),
        ("Infantry", INFANTRY, 100, Foot),
        ("Hover", HOVER, 100, Hover),
        ("Jumpjet", JUMPJET, 100, Jumpjet),
        ("Aircraft", AIRCRAFT, 100, Winged),
        ("Missile", MISSILE, 100, Missile),
    ] {
        if eq_key(value, name) || eq_key(value, clsid) {
            return (scale, Some(kind));
        }
    }
    if eq_key(value, "Statue") {
        return (100, None);
    }
    (0, None)
}

fn jumpjet_profile(
    lookup: &SectionIndex<'_>,
    section: &str,
    kind: u8,
) -> rera21_sim::battle::JumpjetProfile {
    let read = |field, default_field, fallback| {
        lookup
            .value(section, field)
            .and_then(parse_u32_clamped)
            .or_else(|| {
                lookup
                    .value("JumpjetControls", default_field)
                    .and_then(parse_u32_clamped)
            })
            .unwrap_or(fallback)
    };
    let flag = |field| parse_bool(lookup.value(section, field).unwrap_or(""), false);
    // Only the exact per-type key overrides the flight controller. A
    // similarly spelled JumpJetTurnRate occurs in unit data but leaves
    // the controller's rate unchanged. Body and approach must agree.
    let turn_rate = lookup
        .get(section)
        .and_then(|entries| {
            entries
                .iter()
                .rev()
                .find(|(key, _)| key == "JumpjetTurnRate")
                .and_then(|(_, value)| parse_u16_clamped(value))
        })
        .or_else(|| {
            lookup
                .value("JumpjetControls", "TurnRate")
                .and_then(parse_u16_clamped)
        })
        .unwrap_or(4);
    rera21_sim::battle::JumpjetProfile {
        // Cruise requires two terrain levels of clearance. The takeoff and
        // landing steps themselves may still pass through lower heights.
        height: read("JumpjetHeight", "CruiseHeight", 500)
            .max(rera21_sim::battle::AIR_TARGET_HEIGHT),
        climb: read("JumpjetClimb", "Climb", 5).max(1),
        crash: flag("Crashable").then(|| read("JumpjetCrash", "Crash", 5)),
        speed: read("JumpjetSpeed", "Speed", 14).min(u32::from(u16::MAX)) as u16,
        turn_rate,
        // The horizontal ramp follows the shared controls. JumpJetAccel
        // is not the lepton increment of a horizontal movement step.
        acceleration: lookup
            .value("JumpjetControls", "Acceleration")
            .and_then(parse_u16_clamped)
            .filter(|&value| value != 0)
            .unwrap_or(2),
        guard_ticks: lookup
            .value("Guard", "Rate")
            .and_then(mission_rate_ticks)
            .unwrap_or(14),
        ground_fire_up: if kind == rera21_sim::battle::KIND_INFANTRY {
            lookup
                .value(section, "FireUp")
                .and_then(parse_u16_clamped)
                .unwrap_or(0)
        } else {
            0
        },
        fire_frames: lookup
            .value(section, "FireFlyFrames")
            .and_then(parse_u16_clamped)
            .unwrap_or(0),
        hover_frames: lookup
            .value(section, "HoverFrames")
            .and_then(parse_u16_clamped)
            .unwrap_or(0),
        balloon_hover: flag("BalloonHover"),
        deploy_to_land: flag("DeployToLand"),
        deploy_frames: lookup
            .value(section, "DeployFrames")
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0),
        deploy_frame_ticks: lookup
            .value(section, "DeployFrameTicks")
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0),
        walk_rate: lookup
            .value(section, "WalkRate")
            .and_then(parse_u32_clamped)
            .unwrap_or(1)
            .max(1),
        idle_rate: lookup
            .value(section, "IdleRate")
            .and_then(parse_u32_clamped)
            .unwrap_or(0),
        hover_attack: flag("HoverAttack"),
        turn_to_fire: kind == rera21_sim::battle::KIND_INFANTRY && flag("JumpJetTurn"),
    }
}

/// Mobility: 0 land, 1 water, 2 fly, 3 amphibious.
/// Flight wins, followed by amphibious and hover movement. A vessel that
/// can use beaches still belongs to the water layer.
fn travel_locomotor(kind: Option<LocomotorKind>, recall: bool) -> Option<LocomotorKind> {
    // Teleporting harvesters still drive between ordinary destinations.
    if recall && kind == Some(LocomotorKind::Chrono) {
        Some(LocomotorKind::Drive)
    } else {
        kind
    }
}

fn drive_gear(
    mobility: u8,
    motor: Option<LocomotorKind>,
    crusher: bool,
) -> Option<rera21_sim::map::terrain::SpeedClass> {
    use rera21_sim::map::terrain::SpeedClass;
    if mobility == rera21_sim::battle::MOBILITY_LAND
        && matches!(motor, Some(LocomotorKind::Drive) | None)
    {
        Some(if crusher {
            SpeedClass::Track
        } else {
            SpeedClass::Wheel
        })
    } else {
        None
    }
}

/// Re-reading a vehicle definition preserves its initial speed class unless
/// the new layer supplies SpeedType. Only ground vehicles infer running gear.
pub fn inherited_drive_speed(entries: &[(String, String)]) -> Option<&'static str> {
    use rera21_sim::map::terrain::SpeedClass;
    let get = |key: &str| {
        entries
            .iter()
            .rev()
            .find(|(k, _)| eq_key(k, key))
            .map_or("", |(_, value)| value.trim())
    };
    let flag = |key| parse_bool(get(key), false);
    let mobility = mobility_for(get("MovementZone"), get("SpeedType"), flag("Naval"), false);
    let recall =
        (flag("Harvester") || flag("ResourceGatherer")) && is_explicit_yes(Some(get("Teleporter")));
    let motor = travel_locomotor(parse_locomotor(get("Locomotor")).1, recall);
    match drive_gear(mobility, motor, flag("Crusher"))? {
        SpeedClass::Track => Some("Track"),
        SpeedClass::Wheel => Some("Wheel"),
        _ => None,
    }
}

fn parse_mobility(lookup: &SectionIndex<'_>, section: &str, from_aircraft: bool) -> u8 {
    let zone = lookup.value(section, "MovementZone").unwrap_or("").trim();
    let speed_type = lookup.value(section, "SpeedType").unwrap_or("").trim();
    let naval = parse_bool(lookup.value(section, "Naval").unwrap_or(""), false);

    mobility_for(zone, speed_type, naval, from_aircraft)
}

fn mobility_for(zone: &str, speed_type: &str, naval: bool, from_aircraft: bool) -> u8 {
    if from_aircraft || eq_key(zone, "Fly") {
        return 2;
    }
    if amphibious_zone(zone)
        || eq_key(speed_type, "Amphibious")
        || eq_key(speed_type, "Hover")
        || eq_key(zone, "Hover")
    {
        return 3;
    }
    if eq_key(zone, "Water")
        || eq_key(speed_type, "Float")
        || eq_key(speed_type, "FloatBeach")
        || naval
    {
        return 1;
    }
    0
}

fn amphibious_zone(zone: &str) -> bool {
    let lower = zone.to_ascii_lowercase();
    lower == "amphibious" || lower.starts_with("amphibious")
}

fn anim_stems(raw: &str) -> impl Iterator<Item = [u8; 16]> + '_ {
    split_list(raw).filter_map(safe_shp_basename).map(|name| {
        let mut out = [0u8; 16];
        out[..name.len()].copy_from_slice(name.as_bytes());
        out
    })
}

/// An occupied firing position uses a single animation name. A list of
/// directions belongs to the field weapon and cannot name a shelter flash.
pub fn occupant_anim(raw: &str) -> Option<&str> {
    safe_shp_basename(raw).filter(|name| !eq_key(name, "none") && !eq_key(name, "null"))
}

/// First safe SHP basename, zero-padded.
pub(super) fn parse_anim_list_first(raw: &str) -> [u8; 16] {
    anim_stems(raw).next().unwrap_or_default()
}

fn safe_shp_basename(raw: &str) -> Option<&str> {
    let name = raw.trim();
    let len = name.len();
    if !(1..=16).contains(&len) {
        return None;
    }
    if !name
        .bytes()
        .all(|b| matches!(b, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
    {
        return None;
    }
    Some(name)
}

pub(super) fn parse_verses(raw: &str) -> Vec<i32> {
    let mut out = Vec::new();
    for part in split_list(raw) {
        if let Some(v) = parse_millipercent(part) {
            out.push(v);
        }
    }
    out
}

fn body_animations(raw: Option<&str>) -> Vec<String> {
    general_animations("DeadBodies", raw.unwrap_or(""))
        .map(clamp_name)
        .filter(|s| !s.is_empty())
        .collect()
}

pub(super) fn parse_list(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in split_list(raw) {
        let item = clamp_name(part);
        if !item.is_empty() {
            out.push(item);
        }
    }
    out
}

/// Resolve each techno's `Dock=` into an ordered compact building-index list.
/// Missing/empty Dock → omit (unrestricted). Non-empty with all unknown names → empty Vec (still restricted).
fn parse_dock_allows(
    lookup: &SectionIndex<'_>,
    by_id: &BTreeMap<String, Techno>,
) -> BTreeMap<u16, Vec<u16>> {
    let mut out = BTreeMap::new();
    for techno in by_id.values() {
        let Some(raw) = lookup.value(techno.id.as_str(), "Dock") else {
            continue;
        };
        let names = parse_list(raw);
        if names.is_empty() {
            continue;
        }
        let mut indices = Vec::with_capacity(names.len());
        for name in names {
            let Some(target) = map_get_normalized(by_id, &name) else {
                continue;
            };
            if !indices.contains(&target.index) {
                indices.push(target.index);
            }
        }
        out.insert(techno.index, indices);
    }
    out
}

/// Global animation identifiers moved sections in the expansion. Other
/// settings, including lightning damage and sounds, keep their own sections.
pub const fn animation_section(base_game: bool) -> &'static str {
    if base_game { "AudioVisual" } else { "General" }
}

/// These animation vectors use a 128-byte INI field including the terminator.
/// Decode the field *before* splitting. A partial last identifier retains its
/// random slot, including when there is no corresponding art. Per-object
/// animation lists and the underlying INI reader keep their own semantics.
pub fn general_animations<'a>(field: &str, raw: &'a str) -> impl Iterator<Item = &'a str> + Clone {
    const PAYLOAD: usize = 128 - 1;
    let mut end = raw.len();
    if end > PAYLOAD
        && [
            "MetallicDebris",
            "BridgeExplosions",
            "DeadBodies",
            "WeatherConClouds",
            "WeatherConBolts",
            "DamageFireTypes",
        ]
        .iter()
        .any(|name| field.eq_ignore_ascii_case(name))
    {
        end = PAYLOAD;
        while !raw.is_char_boundary(end) {
            end -= 1;
        }
    }
    split_list(&raw[..end])
}

/// A scenario indexes the distinct effects registered in declaration order.
/// Return source row numbers as well, so clients can cache an ordinal lookup
/// without retaining a second copy of the identifiers.
pub fn effect_rows<'a>(
    rows: impl Iterator<Item = &'a (String, String)>,
) -> impl Iterator<Item = (usize, &'a str)> {
    let mut seen = std::collections::HashSet::new();
    rows.enumerate().filter_map(move |(index, (_, value))| {
        let name = value.trim();
        (!name.is_empty()
            && !name.eq_ignore_ascii_case("none")
            && !name.eq_ignore_ascii_case("<none>")
            && seen.insert(name.to_ascii_uppercase()))
        .then_some((index, name))
    })
}

fn split_list(raw: &str) -> impl Iterator<Item = &str> + Clone {
    let trimmed = raw.trim().trim_end_matches(',');
    trimmed.split(',').filter_map(|part| {
        let p = part.trim();
        if p.is_empty() { None } else { Some(p) }
    })
}

/// House identity and team scheduling must resolve the same country. Unknown
/// or absent values use type zero when a country catalog is available.
pub(crate) fn house_country<'a>(
    field: Option<&'a str>,
    countries: &'a [(String, String)],
) -> &'a str {
    let value = field.unwrap_or_default().trim();
    if countries.is_empty() {
        return value;
    }
    if !value.is_empty()
        && countries
            .iter()
            .any(|(_, v)| v.trim().eq_ignore_ascii_case(value))
    {
        return value;
    }
    countries[0].1.trim()
}

/// Classic boolean fields read the first character. An unrecognized value
/// keeps the previous layer, or the field default on the first read.
pub fn ini_flag(value: &str) -> Option<bool> {
    match value.trim_start().as_bytes().first()?.to_ascii_uppercase() {
        b'1' | b'T' | b'Y' => Some(true),
        b'0' | b'F' | b'N' => Some(false),
        _ => None,
    }
}

pub(super) fn parse_bool(raw: &str, default: bool) -> bool {
    let value = raw.trim();
    if value.is_empty() {
        return default;
    }
    let lower = value.to_ascii_lowercase();
    if matches!(lower.as_str(), "yes" | "1" | "true" | "on") {
        return true;
    }
    if matches!(lower.as_str(), "no" | "0" | "false" | "off") {
        return false;
    }
    default
}

/// Buildings with `EligibileForAllyBuilding=yes` (misspelled INI key; default no).
fn collect_ally_anchors(
    lookup: &SectionIndex<'_>,
    by_id: &BTreeMap<String, Techno>,
) -> BTreeSet<u16> {
    let mut set = BTreeSet::new();
    for techno in by_id.values() {
        if techno.kind != 2 {
            continue;
        }
        if parse_bool(
            lookup
                .value(techno.id.as_str(), "EligibileForAllyBuilding")
                .unwrap_or(""),
            false,
        ) {
            set.insert(techno.index);
        }
    }
    set
}

/// True only when the value is an explicit affirmative (case-insensitive).
fn is_explicit_yes(raw: Option<&str>) -> bool {
    let Some(value) = raw else {
        return false;
    };
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "yes" | "1" | "true" | "on"
    )
}

/// True only when the value is an explicit negative (case-insensitive).
fn is_explicit_no(raw: Option<&str>) -> bool {
    let Some(value) = raw else {
        return false;
    };
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "no" | "0" | "false" | "off"
    )
}

/// Infantry with C4=yes → Some(floor(CombatDamage.C4Delay × 900)); missing delay → 0.
fn parse_c4_delay(lookup: &SectionIndex<'_>, section: &str, kind: u8) -> Option<u32> {
    if kind != 0 || !is_explicit_yes(lookup.value(section, "C4")) {
        return None;
    }
    let raw = lookup.value("CombatDamage", "C4Delay").unwrap_or("");
    Some(parse_nonneg_minutes_ticks_900(raw).unwrap_or(0))
}

/// An immune bridge hut routes sabotage to its span. Explicit CanC4 still wins.
fn demolition_site(lookup: &SectionIndex<'_>, section: &str) -> bool {
    !is_explicit_yes(lookup.value(section, "Wall"))
        && !is_explicit_yes(lookup.value(section, "InvisibleInGame"))
        && (!is_explicit_yes(lookup.value(section, "Immune"))
            || is_explicit_yes(lookup.value(section, "BridgeRepairHut")))
}

/// Buildings only: `Foundation=WxH` within map dimension bounds. Units / malformed → None.
fn parse_foundation(raw: &str, kind: u8) -> Option<(i32, i32)> {
    if kind != 2 {
        return None;
    }
    parse_foundation_size(raw)
}

/// Read rectangular cell dimensions consistently for rules, art and map objects.
pub fn parse_foundation_size(raw: &str) -> Option<(i32, i32)> {
    let text = raw.trim();
    if text.len() > MAX_VALUE {
        return None;
    }
    let (left, right) = text.split_once(['x', 'X'])?;
    let w: i32 = left.trim().parse().ok()?;
    let h: i32 = right.trim().parse().ok()?;
    if !(MIN_FOUNDATION..=crate::battle::MAX_MAP_AXIS).contains(&w)
        || !(MIN_FOUNDATION..=crate::battle::MAX_MAP_AXIS).contains(&h)
    {
        return None;
    }
    Some((w, h))
}

/// Explicit `WaterBound` yes/no wins; otherwise building && naval.naval.
fn parse_water_bound(
    lookup: &SectionIndex<'_>,
    section: &str,
    kind: u8,
    naval: &NavalProfile,
) -> bool {
    let raw = lookup.value(section, "WaterBound");
    if is_explicit_yes(raw) {
        return true;
    }
    if is_explicit_no(raw) {
        return false;
    }
    kind == 2 && naval.naval
}

/// Does any cell of a rectangular provider fall in the ring just outside
/// the proposed foundation? Occupancy is a separate placement check.
///
/// An empty gap of zero allows edge and corner contact. Use wide endpoints
/// so even the largest configured reach cannot wrap around the map.
pub fn within_build_reach(
    (x, y, w, h): (i32, i32, i32, i32),
    (px, py, pw, ph): (i32, i32, i32, i32),
    adjacent: i32,
) -> bool {
    if adjacent < 0 {
        return false;
    }
    let radius = i64::from(adjacent) + 1;
    let extent = |start, len: i32| (i64::from(start), i64::from(start) + i64::from(len.max(1)));
    let (left, right) = extent(x, w);
    let (top, bottom) = extent(y, h);
    let (a, b) = extent(px, pw);
    let (c, d) = extent(py, ph);
    a < right + radius
        && b > left - radius
        && c < bottom + radius
        && d > top - radius
        && (a < left || b > right || c < top || d > bottom)
}

/// Convert once, retaining partial cells through area and weapon calculations.
fn parse_guard_range(raw: &str) -> i32 {
    parse_number(raw)
        .filter(|n| n.is_finite() && *n > 0.0)
        .map_or(0, |n| (n * 256.0) as i32)
}

fn parse_no_passive(lookup: &SectionIndex<'_>, section: &str) -> bool {
    let raw = lookup
        .value(section, "CanPassiveAquire")
        .or_else(|| lookup.value(section, "CanPassiveAcquire"));
    is_explicit_no(raw)
}

/// Mission rates are loaded as single-precision minutes, then widened for
/// the multiplication. For example .030 minutes falls just short of 27 ticks.
pub(super) fn mission_rate_ticks(raw: &str) -> Option<u32> {
    let value = raw.trim();
    if value.is_empty() || value.len() > MAX_VALUE {
        return None;
    }
    let minutes = if let Some(percent) = value.strip_suffix('%') {
        f64::from(percent.trim().parse::<f32>().ok()?) * 0.01
    } else {
        f64::from(value.parse::<f32>().ok()?)
    };
    (minutes.is_finite() && minutes >= 0.0).then_some((minutes * 900.0) as u32)
}

/// Non-negative decimal minutes → floor(minutes × 900) ticks without f64.
/// Accepts `.03` / `0.03`; saturates on overflow; illegal / empty → None.
pub(super) fn parse_nonneg_minutes_ticks_900(raw: &str) -> Option<u32> {
    let value = raw.trim();
    if value.is_empty() || value.len() > MAX_VALUE {
        return None;
    }
    if value.starts_with('-') || value.starts_with('+') {
        return None;
    }

    let (whole_str, frac_str) = match value.split_once('.') {
        Some((whole, frac)) => (whole, frac),
        None => (value, ""),
    };
    if whole_str.is_empty() && frac_str.is_empty() {
        return None;
    }
    if !whole_str.is_empty() && !whole_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if !frac_str.is_empty() && !frac_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    // u32::MAX / 900 ≈ 4_772_183; longer wholes saturate.
    const MAX_WHOLE_DIGITS: usize = 7;
    if whole_str.len() > MAX_WHOLE_DIGITS {
        return Some(u32::MAX);
    }

    let whole: u64 = if whole_str.is_empty() {
        0
    } else {
        whole_str.parse().ok()?
    };
    let whole_ticks = match whole.checked_mul(900) {
        Some(v) => v,
        None => return Some(u32::MAX),
    };

    let frac_ticks = if frac_str.is_empty() {
        0u64
    } else {
        // Excess fractional digits: keep leading precision, ignore the tail.
        let head = if frac_str.len() > 18 {
            &frac_str[..18]
        } else {
            frac_str
        };
        let frac: u64 = head.parse().ok()?;
        let scale = 10u128.pow(head.len() as u32);
        ((u128::from(frac) * 900) / scale) as u64
    };

    let total = whole_ticks.saturating_add(frac_ticks);
    if total >= u64::from(u32::MAX) {
        Some(u32::MAX)
    } else {
        Some(total as u32)
    }
}

pub(super) fn parse_number(raw: &str) -> Option<f64> {
    let value = raw.trim();
    if value.is_empty() || value.len() > MAX_VALUE {
        return None;
    }
    if let Some(rest) = value.strip_suffix('%') {
        let n: f64 = rest.trim().parse().ok()?;
        if !n.is_finite() {
            return None;
        }
        Some(n / 100.0)
    } else {
        let n: f64 = value.parse().ok()?;
        if !n.is_finite() {
            return None;
        }
        Some(n)
    }
}

/// Verses / fixed ratios as integer millipercent (100% → 1000).
pub(super) fn parse_millipercent(raw: &str) -> Option<i32> {
    let value = raw.trim();
    if value.is_empty() || value.len() > MAX_VALUE {
        return None;
    }
    let milli = if let Some(rest) = value.strip_suffix('%') {
        let n: f64 = rest.trim().parse().ok()?;
        if !n.is_finite() {
            return None;
        }
        (n * 10.0).round() as i64
    } else {
        let n: f64 = value.parse().ok()?;
        if !n.is_finite() {
            return None;
        }
        (n * 1000.0).round() as i64
    };
    Some(clamp_i32(milli))
}

/// Read an integer prefix without scaling percentages or interpreting exponents.
/// Hexadecimal keys use a leading dollar sign or a trailing H.
pub(super) fn parse_ini_i32(raw: &str) -> Option<i32> {
    let value = raw.trim_ascii();
    if value.is_empty() || value.len() > MAX_VALUE {
        return None;
    }
    let hex = value
        .strip_prefix('$')
        .or_else(|| value.strip_suffix(['h', 'H']));
    let mut digits = hex.unwrap_or(value).trim_ascii_start();
    let negative = digits.starts_with('-');
    digits = digits.strip_prefix(['-', '+']).unwrap_or(digits);
    let radix = if hex.is_some() {
        digits = digits
            .strip_prefix("0x")
            .or_else(|| digits.strip_prefix("0X"))
            .unwrap_or(digits);
        if !digits.as_bytes().first().is_some_and(u8::is_ascii_hexdigit) {
            return None;
        }
        16
    } else {
        10
    };
    let mut result = 0i32;
    for byte in digits.bytes() {
        let Some(n) = char::from(byte).to_digit(radix) else {
            break;
        };
        result = result.wrapping_mul(radix as i32).wrapping_add(n as i32);
    }
    Some(if negative {
        result.wrapping_neg()
    } else {
        result
    })
}

pub(super) fn parse_i32_floor(raw: &str) -> Option<i32> {
    let n = parse_number(raw)?;
    Some(clamp_i32(n.floor() as i64))
}

pub(super) fn parse_u16_clamped(raw: &str) -> Option<u16> {
    let n = parse_number(raw)?;
    let v = n.trunc() as i64;
    Some(v.clamp(0, i64::from(u16::MAX)) as u16)
}

fn parse_u32_clamped(raw: &str) -> Option<u32> {
    let n = parse_number(raw)?;
    let v = n.trunc() as i64;
    if v <= 0 {
        Some(0)
    } else if v >= i64::from(u32::MAX) {
        Some(u32::MAX)
    } else {
        Some(v as u32)
    }
}

/// Truncate then clamp into `[min, max]`; empty / non-finite → `default`.
fn parse_u8_range(raw: &str, default: u8, min: u8, max: u8) -> u8 {
    match parse_number(raw) {
        None => default,
        Some(n) => {
            let v = n.trunc() as i64;
            v.clamp(i64::from(min), i64::from(max)) as u8
        }
    }
}

fn clamp_i32(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

pub(super) fn clamp_name(raw: &str) -> String {
    let mut s = String::new();
    for (i, ch) in raw.chars().enumerate() {
        if i >= MAX_NAME {
            break;
        }
        if ch.is_control() {
            continue;
        }
        s.push(ch);
    }
    s
}

pub(super) fn normalize_key(name: &str) -> String {
    name.trim().to_ascii_lowercase()
}

/// `BTreeMap` get with `normalize_key` semantics without allocating on common ASCII ids.
///
/// Trimmed ASCII names of length `<= MAX_NAME` use a borrowed or stack-lowercased key.
/// Non-ASCII and overlong inputs keep the allocating `normalize_key` slow path.
fn map_get_normalized<'a, V>(map: &'a BTreeMap<String, V>, name: &str) -> Option<&'a V> {
    let trimmed = name.trim();
    if trimmed.len() <= MAX_NAME && trimmed.is_ascii() {
        if trimmed.bytes().all(|b| !b.is_ascii_uppercase()) {
            return map.get::<str>(trimmed);
        }
        let mut buf = [0u8; MAX_NAME];
        let len = trimmed.len();
        buf[..len].copy_from_slice(trimmed.as_bytes());
        let lower = &mut buf[..len];
        lower.make_ascii_lowercase();
        if let Ok(key) = std::str::from_utf8(lower) {
            return map.get::<str>(key);
        }
    }
    map.get::<str>(&normalize_key(name))
}

pub(super) fn eq_key(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Fallback house-name lists when `Countries` is empty.
/// Combatant faction: 0 Allies/GDI, 1 Soviet/Nod, 2 Yuri/Third.
pub(crate) fn faction_houses(faction: u8) -> &'static [&'static str] {
    match faction {
        1 => &[
            "Soviets",
            "Russians",
            "Confederation",
            "Africans",
            "Arabs",
            "Latin",
        ],
        2 => &["YuriCountry", "Yuri"],
        _ => &[
            "Allies",
            "Americans",
            "Alliance",
            "British",
            "French",
            "Germans",
            "Korean",
            "Greeks",
        ],
    }
}

/// Map combatant faction index → [`CountrySide`] (Civilian/Mutant never match).
pub(crate) fn faction_side(faction: u8) -> Option<CountrySide> {
    match faction {
        0 => Some(CountrySide::Gdi),
        1 => Some(CountrySide::Nod),
        2 => Some(CountrySide::Third),
        _ => None,
    }
}

fn available_to_country_gate(gate: &ProdGate, country_id: Option<&str>) -> bool {
    if let Some(name) = country_id {
        if !gate.required_houses.is_empty() && !gate.required_houses.iter().any(|h| eq_key(h, name))
        {
            return false;
        }
        if gate.forbidden_houses.iter().any(|h| eq_key(h, name)) {
            return false;
        }
    } else if !gate.forbidden_houses.is_empty() {
        // No bound country: RequiredHouses cannot match; ForbiddenHouses alone cannot refuse.
    }
    true
}

fn parse_prod_gates(
    lookup: &SectionIndex<'_>,
    by_id: &BTreeMap<String, Techno>,
) -> BTreeMap<u16, ProdGate> {
    let mut out = BTreeMap::new();
    for techno in by_id.values() {
        let section = techno.id.as_str();
        let required_houses = parse_list(lookup.value(section, "RequiredHouses").unwrap_or(""));
        let forbidden_houses = parse_list(lookup.value(section, "ForbiddenHouses").unwrap_or(""));
        let mut requires_stolen = 0u8;
        if parse_bool(
            lookup
                .value(section, "RequiresStolenAlliedTech")
                .unwrap_or(""),
            false,
        ) {
            requires_stolen |= STOLEN_ALLIED;
        }
        if parse_bool(
            lookup
                .value(section, "RequiresStolenSovietTech")
                .unwrap_or(""),
            false,
        ) {
            requires_stolen |= STOLEN_SOVIET;
        }
        if parse_bool(
            lookup
                .value(section, "RequiresStolenThirdTech")
                .unwrap_or(""),
            false,
        ) {
            requires_stolen |= STOLEN_THIRD;
        }
        let build_limit = parse_prod_build_limit(lookup.value(section, "BuildLimit").unwrap_or(""));
        if required_houses.is_empty()
            && forbidden_houses.is_empty()
            && requires_stolen == 0
            && build_limit == i32::MAX
        {
            continue;
        }
        out.insert(
            techno.index,
            ProdGate {
                required_houses,
                forbidden_houses,
                requires_stolen,
                build_limit,
            },
        );
    }
    out
}

/// Missing / non-finite → unlimited (`i32::MAX`). Explicit 0 stays 0 (never for humans).
fn parse_prod_build_limit(raw: &str) -> i32 {
    let value = raw.trim();
    if value.is_empty() {
        return i32::MAX;
    }
    match parse_number(value) {
        Some(n) if n.is_finite() => {
            let v = n.trunc() as i64;
            v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        }
        _ => i32::MAX,
    }
}

fn parse_missile_stage_table(
    lookup: &SectionIndex<'_>,
    by_id: &BTreeMap<String, Techno>,
) -> BTreeMap<String, (u16, u16, u16)> {
    let mut out = BTreeMap::new();
    let families = [
        (
            "V3RocketType",
            "V3RocketPauseFrames",
            "V3RocketTiltFrames",
            false,
        ),
        ("DMislType", "DMislPauseFrames", "DMislTiltFrames", false),
        ("CMislType", "CMislPauseFrames", "CMislTiltFrames", true),
    ];
    for techno in by_id.values() {
        if !parse_bool(
            lookup
                .value(techno.id.as_str(), "MissileSpawn")
                .unwrap_or(""),
            false,
        ) {
            continue;
        }
        for &(type_key, pause_key, tilt_key, cruise) in &families {
            let typ = lookup.value("General", type_key).unwrap_or("").trim();
            if typ.is_empty() || !eq_key(typ, &techno.id) {
                continue;
            }
            let pause =
                parse_u16_clamped(lookup.value("General", pause_key).unwrap_or("")).unwrap_or(0);
            let tilt =
                parse_u16_clamped(lookup.value("General", tilt_key).unwrap_or("")).unwrap_or(0);
            let (tilt, raise) = if cruise {
                // Baseline cruise raise task uses tiltFrames as vertical raise duration.
                (0, tilt)
            } else {
                (tilt, 0)
            };
            out.insert(normalize_key(&techno.id), (pause, tilt, raise));
            break;
        }
    }
    out
}

/// Country-aware ownership: Owner id matching a `Countries` entry whose Side
/// equals the combatant faction wins; otherwise falls back to [`faction_houses`].
pub(crate) fn faction_owns_with_countries(
    faction: u8,
    techno: &Techno,
    countries: Option<&BTreeMap<String, Country>>,
) -> bool {
    if techno.owner.is_empty() {
        return countries.is_none_or(BTreeMap::is_empty);
    }
    if let (Some(side), Some(map)) = (faction_side(faction), countries)
        && !map.is_empty()
    {
        let mut matched_country = false;
        for owner in &techno.owner {
            if let Some(country) = map_get_normalized(map, owner) {
                matched_country = true;
                if country.side == side {
                    return true;
                }
            }
        }
        // All Owner tokens resolved to countries of other sides → refuse.
        if matched_country
            && techno
                .owner
                .iter()
                .all(|o| map_get_normalized(map, o).is_some())
        {
            return false;
        }
    }
    let houses = faction_houses(faction);
    techno
        .owner
        .iter()
        .any(|o| houses.iter().any(|h| eq_key(o, h)))
}

#[cfg(test)]
mod tests;
