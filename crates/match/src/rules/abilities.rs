//! Per-techno ability / facility overlays and country (faction) bindings.
//! Side tables keyed by [`Techno::index`]; countries keyed by lowercased id.
//! Bit layouts use the VeteranAbility ordinals.
//! IFV / Gunner weapon tables and ElitePrimary/Secondary resolve once here —
//! battle bind must not re-scan INI or weapon names per tick.

use std::collections::BTreeMap;

use rera21_sim::battle::{Ballistics, WeaponSpec};

use super::weapons::{gunner_mode_tuple, numbered_mount};
use super::{
    MAX_NAME, SectionIndex, Techno, Weapon, clamp_name, eq_key, normalize_key, parse_bool,
    parse_i32_floor, parse_list, parse_number, parse_u16_clamped, resolve_weapon,
};

const MAX_COUNTRIES: usize = 256;
const MAX_AMMO: u16 = 65_535;
const MAX_BURST_DELAYS: usize = 7;

/// VeteranAbility bit positions (FASTER=0 … CRUSHER=15).
pub mod veteran_bit {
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

/// Side ids aligned with reference `SideType`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum CountrySide {
    Gdi = 0,
    Nod = 1,
    Civilian = 2,
    Mutant = 3,
    Third = 4,
}

/// One `[Countries]` entry after field extraction.
#[derive(Clone, Debug)]
pub struct Country {
    pub id: String,
    /// `ParentCountry` of a country that a map defines, or the country itself.
    /// The Owner lists of objects name this one.
    pub parent: String,
    /// Stable index within the Countries list order.
    pub index: u16,
    pub side: CountrySide,
    pub multiplay: bool,
    pub multiplay_passive: bool,
    /// IncomeMult as Q16 (1.0 = 1<<16); missing → 1.0.
    pub income_q16: i64,
    pub cost_mult: CostBonus,
    pub veteran_infantry: Vec<String>,
    pub veteran_units: Vec<String>,
    pub veteran_aircraft: Vec<String>,
}

/// Oil / cash-well schedule on a building type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProduceCash {
    pub startup: u32,
    pub amount: u32,
    /// Periodic delay; 0 means no periodic grant.
    pub delay: u32,
}

/// FactoryPlant cost multipliers as millipercent (1000 = 1.0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CostBonus {
    pub infantry_1000: u16,
    pub units_1000: u16,
    pub aircraft_1000: u16,
    pub buildings_1000: u16,
    pub defences_1000: u16,
}

impl Default for CostBonus {
    fn default() -> Self {
        Self {
            infantry_1000: 1000,
            units_1000: 1000,
            aircraft_1000: 1000,
            buildings_1000: 1000,
            defences_1000: 1000,
        }
    }
}

/// One IFV / Gunner special-weapon mode (WeaponN / EliteWeaponN), resolved once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GunnerWeaponMode {
    pub turret_model: u16,
    pub guided: bool,
    pub omni: bool,
    pub primary: WeaponSpec,
    pub secondary: WeaponSpec,
    pub primary_ballistics: Ballistics,
    pub secondary_ballistics: Ballistics,
}

/// Sim-facing ability / facility flags for one techno type.
#[derive(Clone, Debug)]
pub struct AbilityProfile {
    pub veteran: u16,
    /// Elite abilities are a superset of veteran (bits OR'd at parse).
    pub elite: u16,
    pub self_healing: bool,
    pub cloakable: bool,
    pub cloaking_speed: u16,
    pub trainable: bool,
    pub can_disguise: bool,
    pub disguise_when_still: bool,
    pub perma_disguise: bool,
    pub detect_disguise: bool,
    pub detect_disguise_range: u16,
    pub sensors: bool,
    pub sensor_array: bool,
    pub sensors_sight: u16,
    pub bomb_sight: u16,
    /// AllowedToStartInMultiplayer; missing → true (baseline ObjectRules default).
    pub allowed_to_start: bool,
    /// OccupyWeapon name (infantry Occupier); empty when unset.
    pub occupy_weapon: String,
    /// EliteOccupyWeapon name for veteran/elite garrison fire swap.
    pub elite_occupy_weapon: String,
    pub(crate) elite_occupant: Option<Box<(WeaponSpec, Ballistics)>>,
    /// Primary weapon section name (crew-swap fallback).
    pub primary_weapon: String,
    /// Active area weapons use their own slot. Radiation has a persistent deploy state.
    pub area_deploy: Option<u8>,
    /// Optional infantry stance duration in simulation ticks, independent of reload.
    pub area_undeploy_delay: Option<u32>,
    pub area_pack_frames: u16,
    /// Secondary weapon section name (FireInTransport rider flags).
    pub secondary_weapon: String,
    pub radar_invisible: bool,
    pub organic: bool,
    pub fearless: bool,
    pub crusher: bool,
    pub omni_crusher: bool,
    pub passenger_ports: Box<[[i16; 3]]>,
    pub crush_walls: bool,
    pub wall_zone: rera21_sim::map::terrain::WallPass,
    pub tilts_when_crushing: bool,
    pub crushable: bool,
    pub deployed_crushable: bool,
    pub omni_crush_resistant: bool,
    pub bombable: bool,
    pub parasiteable: bool,
    pub suppression_threshold: i32,
    pub reselect_if_limboed: bool,
    pub ivan: bool,
    pub agent: bool,
    pub infiltrate: bool,
    pub civilian: bool,
    pub fraidycat: bool,
    /// Ground infantry can assume the crouched movement and firing actions.
    pub crawls: bool,
    pub not_human: bool,
    pub dead_bodies: Vec<String>,
    pub crewed: bool,
    pub explodes: bool,
    pub eligible_for_delay_kill: bool,
    pub immune: bool,
    pub immune_to_radiation: bool,
    pub immune_to_poison: bool,
    pub type_immune: bool,
    pub warpable: bool,
    pub default_to_guard_area: bool,
    pub stupid_hunt: bool,
    pub can_approach_target: bool,
    pub can_recalc_approach_target: bool,
    pub attack_friendlies: bool,
    /// BerserkFriendly: immune to berserk auto / fire targeting.
    pub berserk_friendly: bool,
    pub special_threat_q16: i32,
    /// DontScore: kill awards no organic XP.
    pub dont_score: bool,
    pub can_retaliate: bool,
    pub prevent_attack_move: bool,
    pub opportunity_fire: bool,
    pub distributed_fire: bool,
    pub ammo: u16,
    pub initial_ammo: u16,
    pub manual_reload: bool,
    /// ReloadRate minutes → floor(minutes × 900); 0 when unset.
    pub reload_ticks: u32,
    pub build_limit: i32,
    pub produce_cash: Option<ProduceCash>,
    pub infantry_gain_self_heal: u32,
    pub units_gain_self_heal: u32,
    pub hospital: bool,
    pub helipad: bool,
    pub radar: bool,
    pub spy_sat: bool,
    pub gap_generator: bool,
    pub gap_radius_cells: u16,
    pub psychic_detection_radius: u16,
    pub cloak_field_radius: Option<u16>,
    /// An explicit opt-out overrides the default for armed defenses.
    pub radial_indicator: bool,
    pub concentric_indicator: bool,
    pub cloning: bool,
    pub grinding: bool,
    pub ore_purifier: bool,
    pub bunker: bool,
    pub bunkerable: bool,
    pub simple_guard: bool,
    pub unit_repair: bool,
    pub impassable_rows: Option<u16>,
    pub unit_reload: bool,
    pub unit_sell: bool,
    pub factory_plant: bool,
    pub cost_bonus: CostBonus,
    pub powered_unit: bool,
    pub overpowerable: bool,
    pub powers_unit: String,
    pub drainable: bool,
    pub is_base_defense: bool,
    pub gate: bool,
    /// Gate travel in either direction, from DeployTime.
    pub gate_travel_ticks: u32,
    /// GateCloseDelay minutes → ticks; 0 when unset.
    pub gate_close_ticks: u32,
    pub death_weapon: String,
    pub elite_primary: String,
    pub elite_secondary: String,
    /// Resolved ElitePrimary combat payload (None when unset / none).
    pub elite_primary_weapon: Option<Weapon>,
    /// Resolved EliteSecondary combat payload.
    pub elite_secondary_weapon: Option<Weapon>,
    /// Gunner=yes IFV host.
    pub gunner: bool,
    /// Passenger IFVMode index (0 = empty-hold / default turret).
    pub ifv_mode: u8,
    /// OpenTransportWeapon: -1 both, 0 primary, 1 secondary.
    pub open_transport_weapon: i8,
    /// WeaponCount for IFV special-weapon table (0 when not a gunner table).
    pub weapon_count: u16,
    /// Rook IFV modes Weapon1..N (empty when !gunner or gattling).
    pub gunner_modes: Vec<GunnerWeaponMode>,
    /// Elite IFV modes EliteWeaponN falling back to WeaponN.
    pub gunner_elite_modes: Vec<GunnerWeaponMode>,
    pub storage: u32,
    pub teleporter: bool,
    pub cloaking_stages_override: u16,
    pub flight_level: u16,
    pub airport_bound: bool,
    pub landable: bool,
    pub crashable: bool,
    pub fighter: bool,
    pub fly_by: bool,
    pub balloon_hover: bool,
    pub hover_attack: bool,
    pub under_water: bool,
    pub number_of_docks: u8,
    pub docking_offsets: Vec<Option<rera21_sim::battle::AirfieldSlot>>,
    pub aircraft_turn_step32: u16,
    pub aircraft_reload_ticks: u32,
    pub aircraft_attack_rate_ticks: u32,
    pub aircraft_slowdown_distance: u32,
    pub flight_attitude: rera21_sim::battle::FlightAttitude,
    pub weapons_factory: bool,
    pub weeder: bool,
    pub infantry_absorb: bool,
    pub unit_absorb: bool,
    pub extra_power: i32,
    pub enslaves: String,
    pub slaves_number: u8,
    pub slave_regen_rate: u16,
    pub slave_reload_rate: u16,
    pub harvest_rate: u16,
}

impl AbilityProfile {
    /// Pre-resolved `configure_gunner` table for the given elite rank.
    pub fn gunner_table(&self, elite: bool) -> &[GunnerWeaponMode] {
        if elite && !self.gunner_elite_modes.is_empty() {
            &self.gunner_elite_modes
        } else {
            &self.gunner_modes
        }
    }

    /// Compact gunner mode tuples for [`rera21_sim::battle::Battle::configure_gunner`].
    pub fn gunner_mode_rows(
        &self,
        elite: bool,
        out: &mut Vec<(WeaponSpec, WeaponSpec, Ballistics, Ballistics)>,
    ) {
        out.clear();
        for mode in self.gunner_table(elite) {
            out.push((
                mode.primary,
                mode.secondary,
                mode.primary_ballistics,
                mode.secondary_ballistics,
            ));
        }
    }

    /// FireInTransport for primary / secondary (defaults true when flags missing).
    pub fn fire_in_transport(&self, weapons: &super::WeaponIndex) -> (bool, bool) {
        super::weapons::fire_in_transport_pair(
            weapons,
            &self.primary_weapon,
            &self.secondary_weapon,
        )
    }

    /// ElitePrimary/Secondary combat pack for promotion; `None` when no elite override
    /// and no rook primary to fall back to.
    pub fn elite_weapon_pack(
        &self,
        rook_primary: Option<&Weapon>,
        rook_secondary: Option<&Weapon>,
    ) -> Option<(WeaponSpec, Option<WeaponSpec>, Ballistics, Ballistics)> {
        // Gunner IFVs swap via WeaponN tables, not ElitePrimary.
        if self.gunner && !self.gunner_modes.is_empty() {
            return None;
        }
        if self.elite_primary_weapon.is_none() && self.elite_secondary_weapon.is_none() {
            return None;
        }
        super::weapons::elite_weapon_pair(
            self.elite_primary_weapon.as_ref(),
            self.elite_secondary_weapon.as_ref(),
            rook_primary,
            rook_secondary,
        )
    }
}

impl Default for AbilityProfile {
    fn default() -> Self {
        Self {
            veteran: 0,
            elite: 0,
            self_healing: false,
            cloakable: false,
            cloaking_speed: 0,
            trainable: false,
            can_disguise: false,
            disguise_when_still: false,
            perma_disguise: false,
            detect_disguise: false,
            detect_disguise_range: 0,
            sensors: false,
            sensor_array: false,
            sensors_sight: 0,
            bomb_sight: 0,
            allowed_to_start: true,
            occupy_weapon: String::new(),
            elite_occupy_weapon: String::new(),
            elite_occupant: None,
            primary_weapon: String::new(),
            area_deploy: None,
            area_undeploy_delay: None,
            area_pack_frames: 0,
            secondary_weapon: String::new(),
            radar_invisible: false,
            organic: false,
            fearless: false,
            crusher: false,
            omni_crusher: false,
            passenger_ports: Box::default(),
            crush_walls: false,
            wall_zone: Default::default(),
            tilts_when_crushing: true,
            crushable: false,
            deployed_crushable: true,
            omni_crush_resistant: false,
            bombable: false,
            parasiteable: false,
            suppression_threshold: 0,
            reselect_if_limboed: false,
            ivan: false,
            agent: false,
            infiltrate: false,
            civilian: false,
            fraidycat: false,
            crawls: true,
            not_human: false,
            dead_bodies: Vec::new(),
            crewed: false,
            explodes: false,
            eligible_for_delay_kill: false,
            immune: false,
            immune_to_radiation: false,
            immune_to_poison: false,
            type_immune: false,
            warpable: true,
            default_to_guard_area: false,
            stupid_hunt: false,
            can_approach_target: true,
            can_recalc_approach_target: true,
            attack_friendlies: false,
            berserk_friendly: false,
            special_threat_q16: 0,
            dont_score: false,
            can_retaliate: true,
            prevent_attack_move: false,
            opportunity_fire: false,
            distributed_fire: false,
            ammo: 0,
            initial_ammo: 0,
            manual_reload: false,
            reload_ticks: 0,
            build_limit: 0,
            produce_cash: None,
            infantry_gain_self_heal: 0,
            units_gain_self_heal: 0,
            hospital: false,
            helipad: false,
            radar: false,
            spy_sat: false,
            gap_generator: false,
            gap_radius_cells: 0,
            psychic_detection_radius: 0,
            cloak_field_radius: None,
            radial_indicator: false,
            concentric_indicator: false,
            cloning: false,
            grinding: false,
            ore_purifier: false,
            bunker: false,
            bunkerable: false,
            simple_guard: true,
            unit_repair: false,
            impassable_rows: None,
            unit_reload: false,
            unit_sell: false,
            factory_plant: false,
            cost_bonus: CostBonus::default(),
            powered_unit: false,
            overpowerable: false,
            powers_unit: String::new(),
            drainable: false,
            is_base_defense: false,
            gate: false,
            gate_travel_ticks: 0,
            gate_close_ticks: 0,
            death_weapon: String::new(),
            elite_primary: String::new(),
            elite_secondary: String::new(),
            elite_primary_weapon: None,
            elite_secondary_weapon: None,
            gunner: false,
            ifv_mode: 0,
            open_transport_weapon: -1,
            weapon_count: 0,
            gunner_modes: Vec::new(),
            gunner_elite_modes: Vec::new(),
            storage: 0,
            teleporter: false,
            cloaking_stages_override: 0,
            flight_level: 0,
            airport_bound: false,
            landable: false,
            crashable: false,
            fighter: false,
            fly_by: false,
            balloon_hover: false,
            hover_attack: false,
            under_water: false,
            number_of_docks: 0,
            docking_offsets: Vec::new(),
            aircraft_turn_step32: 0,
            aircraft_reload_ticks: 0,
            aircraft_attack_rate_ticks: 14,
            aircraft_slowdown_distance: 500,
            flight_attitude: Default::default(),
            weapons_factory: false,
            weeder: false,
            infantry_absorb: false,
            unit_absorb: false,
            extra_power: 0,
            enslaves: String::new(),
            slaves_number: 0,
            slave_regen_rate: 0,
            slave_reload_rate: 0,
            harvest_rate: 0,
        }
    }
}

/// Sparse ability tables + country catalog filled once with [`super::Rules`].
#[derive(Debug, Default)]
pub struct AbilityTables {
    pub by_index: BTreeMap<u16, AbilityProfile>,
    pub countries: BTreeMap<String, Country>,
    /// Countries list order (lowercased keys).
    pub country_order: Vec<String>,
}

/// Scan indexed technos + Countries list.
pub(super) fn build_tables(
    lookup: &SectionIndex<'_>,
    by_id: &BTreeMap<String, Techno>,
) -> AbilityTables {
    let mut by_index = BTreeMap::new();
    for techno in by_id.values() {
        by_index.insert(techno.index, parse_abilities(lookup, techno));
    }
    let (countries, country_order) = parse_countries(lookup);
    AbilityTables {
        by_index,
        countries,
        country_order,
    }
}

fn flight_attitude(lookup: &SectionIndex<'_>, section: &str) -> rera21_sim::battle::FlightAttitude {
    let mut attitude = rera21_sim::battle::FlightAttitude::default();
    let angle = |key: &str, fallback| {
        lookup
            .value(section, key)
            .and_then(parse_number)
            .filter(|&v| v != -1.0)
            .map_or(fallback, |v| ((v % 360.0) * 1000.0).round() as i32)
    };
    attitude.pitch_mdeg = angle("PitchAngle", attitude.pitch_mdeg);
    attitude.roll_mdeg = angle("RollAngle", attitude.roll_mdeg);
    if let Some(ratio) = lookup
        .value(section, "PitchSpeed")
        .and_then(super::parse_millipercent)
    {
        attitude.speed_milli = ratio;
    }
    attitude
}

fn parse_abilities(lookup: &SectionIndex<'_>, techno: &Techno) -> AbilityProfile {
    let section = techno.id.as_str();
    let kind = techno.kind;
    let veteran = parse_ability_bits(lookup.value(section, "VeteranAbilities").unwrap_or(""));
    let elite_extra = parse_ability_bits(lookup.value(section, "EliteAbilities").unwrap_or(""));
    let elite = veteran | elite_extra;

    let trainable_default = kind != 2;
    let bombable_default = true;
    let parasiteable_default = kind != 2;
    let bunkerable_default = kind == 1;

    let burst_delays = super::parse_burst_delays(lookup, section);
    let elite_primary_name = clamp_name(lookup.primary_name(section, true));
    let elite_secondary_name =
        clamp_name(lookup.value(section, "EliteSecondary").unwrap_or("").trim());
    let mut elite_primary_weapon =
        resolve_weapon(lookup, &elite_primary_name, &burst_delays, Some(section));
    let mut elite_secondary_weapon =
        resolve_weapon(lookup, &elite_secondary_name, &burst_delays, Some(section));
    for (secondary, elite, regular) in [
        (false, &mut elite_primary_weapon, &techno.primary),
        (true, &mut elite_secondary_weapon, &techno.secondary),
    ] {
        let flh = super::weapons::elite_flh(lookup, section, secondary, kind == 2);
        if elite.is_none() && flh.is_some() {
            elite.clone_from(regular);
        }
        if let Some(weapon) = elite {
            let mount = &mut weapon.ballistics.mount;
            *mount = regular.as_ref().map_or_else(
                || super::weapons::mount(lookup, section, secondary, kind == 2),
                |w| w.ballistics.mount,
            );
            if let Some(offset) = flh {
                mount.flh = offset;
            }
            if kind == rera21_sim::battle::KIND_INFANTRY {
                super::bind_infantry_action(lookup, section, secondary, weapon);
            }
        }
    }

    let gunner = parse_bool(lookup.value(section, "Gunner").unwrap_or(""), false);
    let is_gattling = parse_bool(lookup.value(section, "IsGattling").unwrap_or(""), false);
    let weapon_count = parse_number(lookup.value(section, "WeaponCount").unwrap_or(""))
        .map(|n| n.trunc() as i64)
        .unwrap_or(0)
        .clamp(0, i64::from(u8::MAX) + 1) as u16;
    let (gunner_modes, gunner_elite_modes) = if gunner && !is_gattling && weapon_count > 0 {
        parse_gunner_modes(lookup, section, &burst_delays, weapon_count)
    } else {
        (Vec::new(), Vec::new())
    };

    let mut profile = AbilityProfile {
        veteran,
        elite,
        self_healing: parse_bool(lookup.value(section, "SelfHealing").unwrap_or(""), false),
        cloakable: parse_bool(lookup.value(section, "Cloakable").unwrap_or(""), false),
        cloaking_speed: parse_u16_clamped(lookup.value(section, "CloakingSpeed").unwrap_or(""))
            .unwrap_or(0),
        trainable: parse_bool(
            lookup.value(section, "Trainable").unwrap_or(""),
            trainable_default,
        ),
        can_disguise: parse_bool(lookup.value(section, "CanDisguise").unwrap_or(""), false),
        disguise_when_still: parse_bool(
            lookup.value(section, "DisguiseWhenStill").unwrap_or(""),
            false,
        ),
        perma_disguise: parse_bool(lookup.value(section, "PermaDisguise").unwrap_or(""), false),
        detect_disguise: parse_bool(lookup.value(section, "DetectDisguise").unwrap_or(""), false),
        detect_disguise_range: parse_u16_clamped(
            lookup.value(section, "DetectDisguiseRange").unwrap_or(""),
        )
        .unwrap_or(0),
        sensors: parse_bool(lookup.value(section, "Sensors").unwrap_or(""), false),
        sensor_array: parse_bool(lookup.value(section, "SensorArray").unwrap_or(""), false),
        sensors_sight: parse_u16_clamped(lookup.value(section, "SensorsSight").unwrap_or(""))
            .unwrap_or(0),
        bomb_sight: parse_u16_clamped(lookup.value(section, "BombSight").unwrap_or(""))
            .unwrap_or(0),
        allowed_to_start: parse_bool(
            lookup
                .value(section, "AllowedToStartInMultiplayer")
                .unwrap_or("yes"),
            true,
        ),
        occupy_weapon: clamp_name(lookup.value(section, "OccupyWeapon").unwrap_or("").trim()),
        elite_occupy_weapon: clamp_name(
            lookup
                .value(section, "EliteOccupyWeapon")
                .unwrap_or("")
                .trim(),
        ),
        primary_weapon: clamp_name(lookup.value(section, "Primary").unwrap_or("").trim()),
        area_deploy: if parse_bool(lookup.value(section, "Deployer").unwrap_or(""), false)
            && parse_bool(lookup.value(section, "DeployFire").unwrap_or(""), false)
        {
            let requested = lookup
                .value(section, "DeployFireWeapon")
                .and_then(parse_i32_floor);
            ["Primary", "Secondary"]
                .iter()
                .enumerate()
                .find_map(|(slot, key)| {
                    let weapon = lookup.value(section, key)?.trim();
                    (requested.is_none_or(|n| n == slot as i32)
                        && super::weapon_has_area_fire(lookup, weapon)
                        && super::parse_rad_hit(lookup, weapon).is_none())
                    .then_some(slot as u8)
                })
        } else {
            None
        },
        area_undeploy_delay: lookup
            .value(section, "UndeployDelay")
            .and_then(parse_i32_floor)
            .and_then(|n| u32::try_from(n).ok()),
        area_pack_frames: 0,
        secondary_weapon: clamp_name(lookup.value(section, "Secondary").unwrap_or("").trim()),
        radar_invisible: parse_bool(lookup.value(section, "RadarInvisible").unwrap_or(""), false),
        organic: kind == 0 || parse_bool(lookup.value(section, "Organic").unwrap_or(""), false),
        fearless: parse_bool(lookup.value(section, "Fearless").unwrap_or(""), false),
        crusher: parse_bool(lookup.value(section, "Crusher").unwrap_or(""), false),
        omni_crusher: parse_bool(lookup.value(section, "OmniCrusher").unwrap_or(""), false),
        elite_occupant: if techno.quarters.occupier {
            super::parse_occupy_weapon(lookup, section, &burst_delays, true).map(Box::new)
        } else {
            None
        },
        passenger_ports: if techno.quarters.capacity != 0 {
            (0..techno.quarters.capacity)
                .map(|i| {
                    lookup
                        .value(section, &format!("MuzzleFlash{i}"))
                        .and_then(|value| {
                            let (x, y) = value.split_once(',')?;
                            Some([x.trim().parse().ok()?, y.trim().parse().ok()?, 0])
                        })
                        .unwrap_or_default()
                })
                .collect()
        } else if techno.open_topped {
            (0..techno.passengers)
                .map(|i| {
                    lookup
                        .value(section, &format!("AlternateFLH{i}"))
                        .and_then(super::weapons::parse_mount_flh)
                        .unwrap_or_default()
                })
                .collect()
        } else {
            Box::default()
        },
        tilts_when_crushing: parse_bool(
            lookup.value(section, "TiltsWhenCrushes").unwrap_or(""),
            true,
        ),
        wall_zone: super::zone::plane(super::zone::capabilities(
            lookup.value(section, "MovementZone").unwrap_or("Normal"),
        ))
        .crush_walls,
        crush_walls: lookup
            .value(section, "MovementZone")
            .is_some_and(|name| name.trim().eq_ignore_ascii_case("CrusherAll")),
        crushable: parse_bool(lookup.value(section, "Crushable").unwrap_or(""), kind == 0),
        deployed_crushable: parse_bool(
            lookup.value(section, "DeployedCrushable").unwrap_or(""),
            true,
        ),
        omni_crush_resistant: parse_bool(
            lookup.value(section, "OmniCrushResistant").unwrap_or(""),
            false,
        ),
        bombable: parse_bool(
            lookup.value(section, "Bombable").unwrap_or(""),
            bombable_default,
        ),
        suppression_threshold: lookup
            .value(section, "SuppressionThreshold")
            .and_then(parse_i32_floor)
            .unwrap_or_default(),
        parasiteable: parse_bool(
            lookup.value(section, "Parasiteable").unwrap_or(""),
            parasiteable_default,
        ),
        reselect_if_limboed: parse_bool(
            lookup.value(section, "ReselectIfLimboed").unwrap_or(""),
            false,
        ),
        ivan: parse_bool(lookup.value(section, "Ivan").unwrap_or(""), false),
        agent: parse_bool(lookup.value(section, "Agent").unwrap_or(""), false),
        infiltrate: parse_bool(lookup.value(section, "Infiltrate").unwrap_or(""), false),
        civilian: parse_bool(lookup.value(section, "Civilian").unwrap_or(""), false),
        fraidycat: parse_bool(lookup.value(section, "Fraidycat").unwrap_or(""), false),
        crawls: parse_bool(lookup.value(section, "Crawls").unwrap_or(""), true),
        not_human: parse_bool(lookup.value(section, "NotHuman").unwrap_or(""), false),
        dead_bodies: super::body_animations(lookup.value(section, "DeadBodies")),
        crewed: parse_bool(lookup.value(section, "Crewed").unwrap_or(""), false),
        explodes: parse_bool(lookup.value(section, "Explodes").unwrap_or(""), false),
        eligible_for_delay_kill: parse_bool(
            lookup.value(section, "EligibleForDelayKill").unwrap_or(""),
            false,
        ),
        immune: parse_bool(lookup.value(section, "Immune").unwrap_or(""), false),
        immune_to_radiation: parse_bool(
            lookup.value(section, "ImmuneToRadiation").unwrap_or(""),
            false,
        ),
        immune_to_poison: parse_bool(lookup.value(section, "ImmuneToPoison").unwrap_or(""), false),
        type_immune: parse_bool(lookup.value(section, "TypeImmune").unwrap_or(""), false),
        warpable: parse_bool(lookup.value(section, "Warpable").unwrap_or("yes"), true),
        default_to_guard_area: parse_bool(
            lookup.value(section, "DefaultToGuardArea").unwrap_or(""),
            false,
        ),
        stupid_hunt: parse_bool(lookup.value(section, "StupidHunt").unwrap_or(""), false),
        can_approach_target: parse_bool(
            lookup.value(section, "CanApproachTarget").unwrap_or(""),
            true,
        ),
        can_recalc_approach_target: parse_bool(
            lookup
                .value(section, "CanRecalcApproachTarget")
                .unwrap_or(""),
            true,
        ),
        attack_friendlies: parse_bool(
            lookup.value(section, "AttackFriendlies").unwrap_or(""),
            false,
        ),
        special_threat_q16: lookup
            .value(section, "SpecialThreatValue")
            .and_then(parse_number)
            .filter(|v| v.is_finite())
            .map_or(0, |v| (v * 65536.0) as i32),
        berserk_friendly: parse_bool(
            lookup.value(section, "BerserkFriendly").unwrap_or(""),
            false,
        ),
        dont_score: parse_bool(lookup.value(section, "DontScore").unwrap_or(""), false),
        can_retaliate: parse_bool(lookup.value(section, "CanRetaliate").unwrap_or("yes"), true),
        prevent_attack_move: parse_bool(
            lookup.value(section, "PreventAttackMove").unwrap_or(""),
            false,
        ),
        opportunity_fire: parse_bool(
            lookup.value(section, "OpportunityFire").unwrap_or(""),
            false,
        ),
        distributed_fire: parse_bool(
            lookup.value(section, "DistributedFire").unwrap_or(""),
            false,
        ),
        ammo: 0,
        initial_ammo: 0,
        manual_reload: parse_bool(lookup.value(section, "ManualReload").unwrap_or(""), false),
        reload_ticks: super::parse_nonneg_minutes_ticks_900(
            lookup.value(section, "ReloadRate").unwrap_or(""),
        )
        .unwrap_or(0),
        build_limit: parse_build_limit(lookup.value(section, "BuildLimit").unwrap_or("")),
        produce_cash: parse_produce_cash(lookup, section),
        infantry_gain_self_heal: trunc_u32(
            lookup.value(section, "InfantryGainSelfHeal").unwrap_or(""),
            u32::MAX,
        ),
        units_gain_self_heal: trunc_u32(
            lookup.value(section, "UnitsGainSelfHeal").unwrap_or(""),
            u32::MAX,
        ),
        hospital: parse_bool(lookup.value(section, "Hospital").unwrap_or(""), false),
        helipad: parse_bool(lookup.value(section, "Helipad").unwrap_or(""), false),
        radar: parse_bool(lookup.value(section, "Radar").unwrap_or(""), false),
        spy_sat: parse_bool(lookup.value(section, "SpySat").unwrap_or(""), false),
        gap_generator: parse_bool(lookup.value(section, "GapGenerator").unwrap_or(""), false),
        gap_radius_cells: parse_u16_clamped(
            lookup.value(section, "GapRadiusInCells").unwrap_or(""),
        )
        .unwrap_or(0),
        cloak_field_radius: (parse_bool(
            lookup.value(section, "CloakGenerator").unwrap_or(""),
            false,
        ) || parse_bool(
            lookup.value(section, "SensorArray").unwrap_or(""),
            false,
        ))
        .then(|| {
            parse_u16_clamped(lookup.value(section, "CloakRadiusInCells").unwrap_or(""))
                .unwrap_or(0)
        }),
        radial_indicator: parse_bool(
            lookup.value(section, "HasRadialIndicator").unwrap_or(""),
            false,
        ),
        concentric_indicator: parse_bool(
            lookup
                .value(section, "ConcentricRadialIndicator")
                .unwrap_or(""),
            false,
        ),
        psychic_detection_radius: parse_u16_clamped(
            lookup
                .value(section, "PsychicDetectionRadius")
                .unwrap_or(""),
        )
        .unwrap_or(0),
        cloning: parse_bool(lookup.value(section, "Cloning").unwrap_or(""), false),
        grinding: parse_bool(lookup.value(section, "Grinding").unwrap_or(""), false),
        ore_purifier: parse_bool(lookup.value(section, "OrePurifier").unwrap_or(""), false),
        bunker: parse_bool(lookup.value(section, "Bunker").unwrap_or(""), false),
        bunkerable: parse_bool(
            lookup.value(section, "Bunkerable").unwrap_or(""),
            bunkerable_default,
        ),
        simple_guard: parse_bool(
            lookup.value(section, "HasStupidGuardMode").unwrap_or(""),
            true,
        ),
        unit_repair: parse_bool(lookup.value(section, "UnitRepair").unwrap_or(""), false),
        impassable_rows: lookup
            .value(section, "NumberImpassableRows")
            .and_then(parse_i32_floor)
            .and_then(|v| u16::try_from(v).ok()),
        unit_reload: parse_bool(lookup.value(section, "UnitReload").unwrap_or(""), false),
        unit_sell: parse_bool(lookup.value(section, "UnitSell").unwrap_or(""), false),
        factory_plant: parse_bool(lookup.value(section, "FactoryPlant").unwrap_or(""), false),
        cost_bonus: parse_cost_bonus(lookup, section),
        powered_unit: parse_bool(lookup.value(section, "PoweredUnit").unwrap_or(""), false),
        overpowerable: parse_bool(lookup.value(section, "Overpowerable").unwrap_or(""), false),
        powers_unit: clamp_name(lookup.value(section, "PowersUnit").unwrap_or("").trim()),
        drainable: parse_bool(lookup.value(section, "Drainable").unwrap_or(""), false),
        is_base_defense: parse_bool(lookup.value(section, "IsBaseDefense").unwrap_or(""), false),
        gate: parse_bool(lookup.value(section, "Gate").unwrap_or(""), false),
        gate_travel_ticks: super::parse_nonneg_minutes_ticks_900(
            lookup.value(section, "DeployTime").unwrap_or(""),
        )
        .unwrap_or(0),
        gate_close_ticks: super::parse_nonneg_minutes_ticks_900(
            lookup.value(section, "GateCloseDelay").unwrap_or(""),
        )
        .unwrap_or(0),
        death_weapon: clamp_name(lookup.value(section, "DeathWeapon").unwrap_or("").trim()),
        elite_primary: elite_primary_name,
        elite_secondary: elite_secondary_name,
        elite_primary_weapon,
        elite_secondary_weapon,
        gunner,
        ifv_mode: parse_ifv_mode(lookup.value(section, "IFVMode").unwrap_or("")),
        open_transport_weapon: parse_open_transport_weapon(
            lookup.value(section, "OpenTransportWeapon").unwrap_or(""),
        ),
        weapon_count: if gunner && !is_gattling {
            weapon_count
        } else {
            0
        },
        gunner_modes,
        gunner_elite_modes,
        storage: trunc_u32(
            lookup.value(section, "Storage").unwrap_or(""),
            MAX_AMMO as u32,
        ),
        teleporter: parse_bool(lookup.value(section, "Teleporter").unwrap_or(""), false),
        cloaking_stages_override: parse_u16_clamped(
            lookup.value(section, "CloakingStages").unwrap_or(""),
        )
        .unwrap_or(0),
        flight_level: parse_u16_clamped(lookup.value(section, "FlightLevel").unwrap_or(""))
            .unwrap_or(0),
        airport_bound: parse_bool(lookup.value(section, "AirportBound").unwrap_or(""), false),
        landable: parse_bool(lookup.value(section, "Landable").unwrap_or(""), false),
        crashable: parse_bool(lookup.value(section, "Crashable").unwrap_or(""), false),
        fighter: parse_bool(lookup.value(section, "Fighter").unwrap_or(""), false),
        fly_by: parse_bool(lookup.value(section, "FlyBy").unwrap_or(""), false),
        balloon_hover: parse_bool(lookup.value(section, "BalloonHover").unwrap_or(""), false),
        hover_attack: parse_bool(lookup.value(section, "HoverAttack").unwrap_or(""), false),
        under_water: parse_bool(lookup.value(section, "Underwater").unwrap_or(""), false),
        number_of_docks: parse_docks(lookup, section),
        docking_offsets: Vec::new(),
        // ROT is measured in 256ths of a revolution per simulation step.
        aircraft_turn_step32: parse_u16_clamped(lookup.value(section, "ROT").unwrap_or(""))
            .unwrap_or(0)
            .min(127)
            * 45,
        flight_attitude: flight_attitude(lookup, section),
        aircraft_attack_rate_ticks: lookup
            .value("Attack", "Rate")
            .and_then(super::mission_rate_ticks)
            .unwrap_or(14),
        aircraft_slowdown_distance: super::parse_u32_clamped(
            lookup.value(section, "SlowdownDistance").unwrap_or(""),
        )
        .unwrap_or(500),
        aircraft_reload_ticks: super::parse_nonneg_minutes_ticks_900(
            lookup
                .value(section, "ReloadRate")
                .or_else(|| lookup.value("General", "ReloadRate"))
                .unwrap_or(""),
        )
        .unwrap_or(0),
        weapons_factory: parse_bool(lookup.value(section, "WeaponsFactory").unwrap_or(""), false),
        weeder: parse_bool(lookup.value(section, "Weeder").unwrap_or(""), false),
        infantry_absorb: parse_bool(lookup.value(section, "InfantryAbsorb").unwrap_or(""), false),
        unit_absorb: parse_bool(lookup.value(section, "UnitAbsorb").unwrap_or(""), false),
        extra_power: parse_i32_floor(lookup.value(section, "ExtraPower").unwrap_or(""))
            .unwrap_or(0),
        enslaves: clamp_name(lookup.value(section, "Enslaves").unwrap_or("").trim()),
        slaves_number: parse_u16_clamped(lookup.value(section, "SlavesNumber").unwrap_or(""))
            .unwrap_or(0)
            .min(u16::from(u8::MAX)) as u8,
        slave_reload_rate: parse_u16_clamped(
            lookup.value(section, "SlaveReloadRate").unwrap_or(""),
        )
        .unwrap_or(0),
        slave_regen_rate: parse_u16_clamped(lookup.value(section, "SlaveRegenRate").unwrap_or(""))
            .unwrap_or(0),
        harvest_rate: parse_u16_clamped(lookup.value(section, "HarvestRate").unwrap_or(""))
            .unwrap_or(0),
    };

    let ammo = parse_ammo(lookup.value(section, "Ammo").unwrap_or(""));
    profile.ammo = ammo;
    if profile.helipad || profile.unit_repair {
        profile.docking_offsets = (0..profile.number_of_docks.max(1))
            .map(|slot| {
                let raw = lookup.value(section, &format!("DockingOffset{slot}"))?;
                let mut parts = raw.split(',').map(str::trim);
                Some(rera21_sim::battle::AirfieldSlot {
                    x: parts.next()?.parse().ok()?,
                    y: parts.next()?.parse().ok()?,
                    z: parts.next().unwrap_or("0").parse().ok()?,
                })
            })
            .collect();
    }
    // Missing InitialAmmo inherits Ammo (reference ObjectRules behaviour).
    profile.initial_ammo = if lookup.value(section, "InitialAmmo").is_none() {
        ammo
    } else {
        parse_ammo(lookup.value(section, "InitialAmmo").unwrap_or(""))
    };

    // Tank bunker buildings force a dock slot when unset.
    if profile.bunker && profile.number_of_docks == 0 {
        profile.number_of_docks = 1;
    }
    // UnitRepair without docks still opens one pad.
    if profile.unit_repair && profile.number_of_docks == 0 {
        profile.number_of_docks = 1;
    }
    profile
}

fn parse_gunner_modes(
    lookup: &SectionIndex<'_>,
    section: &str,
    burst_delays: &[u8; MAX_BURST_DELAYS],
    weapon_count: u16,
) -> (Vec<GunnerWeaponMode>, Vec<GunnerWeaponMode>) {
    let n = usize::from(weapon_count);
    let mut rook = Vec::with_capacity(n);
    let mut elite = Vec::with_capacity(n);
    for i in 1..=n {
        let key = format!("Weapon{i}");
        let elite_key = format!("EliteWeapon{i}");
        let raw = lookup.value(section, &key).unwrap_or("");
        let elite_raw = lookup.value(section, &elite_key).unwrap_or("");
        let primary = resolve_weapon(lookup, raw, burst_delays, Some(section));
        let elite_primary = resolve_weapon(lookup, elite_raw, burst_delays, Some(section))
            .or_else(|| primary.clone());
        let Some(primary) = primary else {
            // Missing WeaponN → pad with empty so IFVMode indices stay aligned.
            let empty = empty_gunner_mode();
            rook.push(empty.clone());
            elite.push(empty);
            continue;
        };
        rook.push(mode_from_primary(&primary));
        elite.push(mode_from_primary(
            elite_primary.as_ref().unwrap_or(&primary),
        ));
        for (modes, promoted) in [(&mut rook, false), (&mut elite, true)] {
            modes[i - 1].primary_ballistics.mount = numbered_mount(lookup, section, i, promoted);
        }
    }
    // The named pairs use zero-based weapon slots, independent of
    // WeaponN numbering. Alternate and promoted armaments share mounts.
    let count = parse_u16_clamped(lookup.value(section, "TurretCount").unwrap_or("")).unwrap_or(0);
    if count > 0 {
        for (key, value) in lookup.get(section).unwrap_or_default() {
            let key = key.trim();
            let suffix = "TurretWeapon";
            let Some((prefix, field)) =
                key.split_at_checked(key.len().saturating_sub(suffix.len()))
            else {
                continue;
            };
            if !field.eq_ignore_ascii_case(suffix) {
                continue;
            }
            let Some(slot) = value.trim().parse::<usize>().ok().filter(|&slot| slot < n) else {
                continue;
            };
            let index = lookup
                .value(section, &format!("{prefix}TurretIndex"))
                .and_then(|v| v.trim().parse::<u16>().ok())
                .filter(|&index| index < count)
                .unwrap_or(0);
            rook[slot].turret_model = index;
            elite[slot].turret_model = index;
        }
    }
    (rook, elite)
}

fn mode_from_primary(primary: &Weapon) -> GunnerWeaponMode {
    let (p, s, pb, sb) = gunner_mode_tuple(primary, None);
    GunnerWeaponMode {
        turret_model: 0,
        guided: primary.guided,
        omni: primary.omni,
        primary: p,
        secondary: s,
        primary_ballistics: pb,
        secondary_ballistics: sb,
    }
}

fn empty_gunner_mode() -> GunnerWeaponMode {
    GunnerWeaponMode {
        turret_model: 0,
        guided: false,
        omni: false,
        primary: weapon_to_spec_empty(),
        secondary: weapon_to_spec_empty(),
        primary_ballistics: Ballistics::default(),
        secondary_ballistics: Ballistics::default(),
    }
}

fn weapon_to_spec_empty() -> WeaponSpec {
    WeaponSpec {
        targets: 0,
        range_256: 0,
        damage: 0,
        rof: 0,
        verses: [1000; 11],
    }
}

fn parse_ifv_mode(raw: &str) -> u8 {
    match parse_number(raw) {
        Some(n) if n.is_finite() => n.trunc().clamp(0.0, 255.0) as u8,
        _ => 0,
    }
}

fn parse_open_transport_weapon(raw: &str) -> i8 {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return -1;
    }
    match parse_number(trimmed) {
        Some(n) if n.is_finite() => {
            let v = n.trunc() as i64;
            if v < -1 {
                -1
            } else if v > 1 {
                1
            } else {
                v as i8
            }
        }
        _ => -1,
    }
}

fn parse_ability_bits(raw: &str) -> u16 {
    let mut bits = 0u16;
    for part in raw.split(',') {
        let name = part.trim();
        if name.is_empty() {
            continue;
        }
        bits |= match_ability_name(name);
    }
    bits
}

fn match_ability_name(name: &str) -> u16 {
    if eq_key(name, "FASTER") {
        veteran_bit::FASTER
    } else if eq_key(name, "STRONGER") {
        veteran_bit::STRONGER
    } else if eq_key(name, "FIREPOWER") {
        veteran_bit::FIREPOWER
    } else if eq_key(name, "SCATTER") {
        veteran_bit::SCATTER
    } else if eq_key(name, "ROF") {
        veteran_bit::ROF
    } else if eq_key(name, "SIGHT") {
        veteran_bit::SIGHT
    } else if eq_key(name, "SELF_HEAL") {
        veteran_bit::SELF_HEAL
    } else if eq_key(name, "CLOAK") {
        veteran_bit::CLOAK
    } else if eq_key(name, "EXPLODES") {
        veteran_bit::EXPLODES
    } else if eq_key(name, "RADAR_INVISIBLE") {
        veteran_bit::RADAR_INVISIBLE
    } else if eq_key(name, "SENSORS") {
        veteran_bit::SENSORS
    } else if eq_key(name, "FEARLESS") {
        veteran_bit::FEARLESS
    } else if eq_key(name, "C4") {
        veteran_bit::C4
    } else if eq_key(name, "GUARD_AREA") {
        veteran_bit::GUARD_AREA
    } else if eq_key(name, "CRUSHER") {
        veteran_bit::CRUSHER
    } else {
        0
    }
}

fn parse_produce_cash(lookup: &SectionIndex<'_>, section: &str) -> Option<ProduceCash> {
    let startup = trunc_u32(
        lookup.value(section, "ProduceCashStartup").unwrap_or(""),
        u32::MAX,
    );
    let amount = trunc_u32(
        lookup.value(section, "ProduceCashAmount").unwrap_or(""),
        u32::MAX,
    );
    let delay = trunc_u32(
        lookup.value(section, "ProduceCashDelay").unwrap_or(""),
        u32::MAX,
    );
    if startup == 0 && amount == 0 {
        return None;
    }
    Some(ProduceCash {
        startup,
        amount,
        delay,
    })
}

fn parse_cost_bonus(lookup: &SectionIndex<'_>, section: &str) -> CostBonus {
    CostBonus {
        infantry_1000: mult_1000(lookup.value(section, "InfantryCostBonus").unwrap_or("")),
        units_1000: mult_1000(lookup.value(section, "UnitsCostBonus").unwrap_or("")),
        aircraft_1000: mult_1000(lookup.value(section, "AircraftCostBonus").unwrap_or("")),
        buildings_1000: mult_1000(lookup.value(section, "BuildingsCostBonus").unwrap_or("")),
        defences_1000: mult_1000(
            lookup
                .value(section, "DefensesCostBonus")
                .or_else(|| lookup.value(section, "DefencesCostBonus"))
                .unwrap_or(""),
        ),
    }
}

fn mult_1000(raw: &str) -> u16 {
    match parse_number(raw) {
        Some(n) if n.is_finite() && n >= 0.0 => {
            let v = (n * 1000.0).round() as i64;
            v.clamp(0, i64::from(u16::MAX)) as u16
        }
        _ => 1000,
    }
}

fn parse_ammo(raw: &str) -> u16 {
    match parse_number(raw) {
        Some(n) if n.is_finite() => {
            let v = n.trunc() as i64;
            if v < 0 {
                0
            } else if v > i64::from(MAX_AMMO) {
                MAX_AMMO
            } else {
                v as u16
            }
        }
        _ => 0,
    }
}

fn parse_build_limit(raw: &str) -> i32 {
    match parse_number(raw) {
        Some(n) if n.is_finite() => {
            let v = n.trunc() as i64;
            v.clamp(0, i64::from(i32::MAX)) as i32
        }
        _ => 0,
    }
}

fn parse_docks(lookup: &SectionIndex<'_>, section: &str) -> u8 {
    match parse_number(lookup.value(section, "NumberOfDocks").unwrap_or("")) {
        Some(n) if n.is_finite() => {
            let v = n.trunc() as i64;
            v.clamp(0, i64::from(u8::MAX)) as u8
        }
        _ => 0,
    }
}

fn trunc_u32(raw: &str, max: u32) -> u32 {
    match parse_number(raw) {
        Some(n) if n.is_finite() => {
            let v = n.trunc() as i64;
            if v < 0 {
                0
            } else if v > i64::from(max) {
                max
            } else {
                v as u32
            }
        }
        _ => 0,
    }
}

fn parse_countries(lookup: &SectionIndex<'_>) -> (BTreeMap<String, Country>, Vec<String>) {
    let mut countries = BTreeMap::new();
    let mut order = Vec::new();
    let Some(list) = lookup.get("Countries") else {
        return (countries, order);
    };
    for (i, (_idx, name)) in list.iter().enumerate() {
        if countries.len() >= MAX_COUNTRIES {
            break;
        }
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.len() > MAX_NAME {
            continue;
        }
        let id = clamp_name(trimmed);
        if id.is_empty() {
            continue;
        }
        let key = normalize_key(&id);
        if countries.contains_key(&key) {
            continue;
        }
        let Some(country) = parse_country(lookup, id, i.min(usize::from(u16::MAX)) as u16) else {
            continue;
        };
        order.push(key.clone());
        countries.insert(key, country);
    }
    (countries, order)
}

fn parse_country(lookup: &SectionIndex<'_>, id: String, index: u16) -> Option<Country> {
    let section = id.as_str();
    // Missing Side → skip (do not invent countries).
    let side_raw = lookup.value(section, "Side").unwrap_or("").trim();
    if side_raw.is_empty() {
        return None;
    }
    let side = parse_side(side_raw)?;
    let income_q16 = match parse_number(lookup.value(section, "IncomeMult").unwrap_or("")) {
        Some(n) if n.is_finite() => {
            let scaled = n * 65536.0;
            if scaled.is_finite() {
                scaled.trunc() as i64
            } else {
                1 << 16
            }
        }
        _ => 1 << 16,
    };
    // Resolve borrowed section fields before moving `id`.
    let parent = match lookup.value(section, "ParentCountry").map(str::trim) {
        Some(name) if !name.is_empty() => clamp_name(name),
        _ => id.clone(),
    };
    let multiplay = parse_bool(lookup.value(section, "Multiplay").unwrap_or(""), false);
    let multiplay_passive = parse_bool(
        lookup.value(section, "MultiplayPassive").unwrap_or(""),
        false,
    );
    let veteran_infantry = parse_list(lookup.value(section, "VeteranInfantry").unwrap_or(""));
    let veteran_units = parse_list(lookup.value(section, "VeteranUnits").unwrap_or(""));
    let veteran_aircraft = parse_list(lookup.value(section, "VeteranAircraft").unwrap_or(""));
    let rate = |field| mult_1000(lookup.value(section, field).unwrap_or(""));
    let cost_mult = CostBonus {
        infantry_1000: rate("CostInfantryMult"),
        units_1000: rate("CostUnitsMult"),
        aircraft_1000: rate("CostAircraftMult"),
        buildings_1000: rate("CostBuildingsMult"),
        defences_1000: rate("CostDefensesMult"),
    };
    Some(Country {
        cost_mult,
        id,
        parent,
        index,
        side,
        multiplay,
        multiplay_passive,
        income_q16,
        veteran_infantry,
        veteran_units,
        veteran_aircraft,
    })
}

fn parse_side(raw: &str) -> Option<CountrySide> {
    if eq_key(raw, "GDI") {
        Some(CountrySide::Gdi)
    } else if eq_key(raw, "Nod") {
        Some(CountrySide::Nod)
    } else if eq_key(raw, "Civilian") {
        Some(CountrySide::Civilian)
    } else if eq_key(raw, "Mutant") {
        Some(CountrySide::Mutant)
    } else if eq_key(raw, "ThirdSide") {
        Some(CountrySide::Third)
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
