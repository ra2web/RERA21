//! Once-parsed `[General]` / `[CombatDamage]` globals used by production, heal,
//! capture, cloak, and bunker overlays. Flat `Rules` fields stay for existing
//! callers; new consumers should prefer [`General`].

use rera21_sim::battle::{
    Battle, ChronoRules, ElevationModel, MissionResponses, RadiationRules, VeteranRate,
    VeteranRules,
};

use super::{
    SectionIndex, clamp_name, ini_flag, parse_bool, parse_i32_floor, parse_list,
    parse_millipercent, parse_nonneg_minutes_ticks_900, parse_number, parse_u16_clamped,
};

const DEFAULT_QUEUE_OBJECTS: i64 = 29; // MaximumQueuedObjects; capacity = +1 → 30
const DEFAULT_HARVESTER_TOO_FAR: u32 = 5;
pub(super) const MAX_HARVESTER_TOO_FAR: u32 = 2_048;
pub(super) const DEFAULT_CHRONO_HARV_TOO_FAR: u32 = 50;
pub(super) const MAX_CHRONO_HARV_TOO_FAR: u32 = 2_048;
const DEFAULT_HARVESTERS_PER_REFINERY: [u32; 3] = [2, 2, 1];
const DEFAULT_AI_SLAVE_MINER_NUMBER: [u32; 3] = [4, 3, 2];
const DEFAULT_BASE_UNIT_IDS: &[&str] = &["AMCV", "SMCV", "PCV"];
const DEFAULT_OCCUPY_RANGE_CELLS: i32 = 5;
/// Deterministic MakeInfantry stand-in when art frame counts are unavailable.
const DEFAULT_MUTATION_DURATION_TICKS: u32 = 15;
/// Classic TiberiumGrowthTrait pulse when Riparius.Growth / GrowthRate unset.
const DEFAULT_MINERAL_PULSE_TICKS: u32 = 300;

/// Prerequisite category ids matching reference `PrereqCategory` order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum PrereqCategory {
    Power = 0,
    Factory = 1,
    Barracks = 2,
    Radar = 3,
    Tech = 4,
    Proc = 5,
}

impl PrereqCategory {
    pub const ALL: [PrereqCategory; 6] = [
        PrereqCategory::Power,
        PrereqCategory::Factory,
        PrereqCategory::Barracks,
        PrereqCategory::Radar,
        PrereqCategory::Tech,
        PrereqCategory::Proc,
    ];

    pub(crate) fn from_token(token: &str) -> Option<Self> {
        super::ai_plan::GROUPS
            .iter()
            .position(|(name, _, _)| name.eq_ignore_ascii_case(token))
            .map(|i| Self::ALL[i])
    }

    fn key(self) -> &'static str {
        super::ai_plan::GROUPS[self as usize].2
    }
}

/// Global repair / house self-heal cadence from `[General]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RepairGlobals {
    pub self_heal_infantry_frames: u32,
    pub self_heal_infantry_amount: i32,
    pub self_heal_unit_frames: u32,
    pub self_heal_unit_amount: i32,
    /// RepairPercent as millipercent (1000 = 100%).
    pub repair_percent_1000: u16,
    /// Hit points restored for each paid repair step.
    pub repair_step: u16,
    /// RepairRate drives building repair and the global self-healing pulse.
    pub repair_ticks: u32,
    /// URepairRate minutes → ticks via ×900 floor; missing → 0.
    pub u_repair_ticks: u32,
    /// IRepairRate minutes → ticks; missing → 0.
    pub i_repair_ticks: u32,
    pub i_repair_step: u16,
}

impl Default for RepairGlobals {
    fn default() -> Self {
        Self {
            self_heal_infantry_frames: 1000,
            self_heal_infantry_amount: 1,
            self_heal_unit_frames: 1000,
            self_heal_unit_amount: 1,
            repair_percent_1000: 250,
            repair_step: 5,
            // The rules default is .016 minutes at 900 ticks per minute.
            repair_ticks: 16 * 900 / 1000,
            u_repair_ticks: 0,
            i_repair_ticks: 0,
            i_repair_step: 0,
        }
    }
}

/// Veteran combat multipliers and initial deployment options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VeteranGlobals {
    pub effects: VeteranRules,
    pub initial_veteran: bool,
}

/// CombatDamage overlays that bind at rules load (not per-weapon).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CombatGlobals {
    pub player_return_fire: bool,
    pub player_scatter: bool,
    pub mission_responses: MissionResponses,
    pub c4_delay_ticks: u32,
    pub c4_warhead: String,
    pub occupy_weapon_range_cells: i32,
    /// Millipercent; default 1000.
    pub occupy_damage_1000: u16,
    /// Millipercent divisor input; default 1000 (1.0).
    pub occupy_rof_1000: u16,
    pub open_topped_damage_1000: u16,
    pub open_topped_range_bonus_cells: i32,
    pub open_topped_warp_distance_cells: i32,
    pub bunker_damage_1000: u16,
    pub bunker_rof_1000: u16,
    pub bunker_range_bonus_cells: i32,
    pub elevation: ElevationModel,
    pub iron_curtain_frames: u32,
    pub bridge_strength: u16,
    pub force_shield_frames: u32,
    pub drain_money_frame_delay: u32,
    pub drain_money_amount: u32,
    pub mind_control_attack_line_frames: u16,
    pub ivan_damage: i32,
    pub ivan_timed_delay: u32,
    pub ivan_warhead: String,
    pub death_weapon: String,
    pub crush_warhead: String,
    pub psychic_reveal_radius: u16,
}

impl CombatGlobals {
    /// A numeric Scatter key in a non-mission section uses a different parser.
    pub fn is_mission_section(section: &str) -> bool {
        super::ai_plan::RECRUIT_MISSIONS
            .iter()
            .any(|(name, _)| section.eq_ignore_ascii_case(name))
    }
}

impl Default for CombatGlobals {
    fn default() -> Self {
        Self {
            player_return_fire: false,
            player_scatter: false,
            mission_responses: Default::default(),
            c4_delay_ticks: 0,
            c4_warhead: String::new(),
            occupy_weapon_range_cells: DEFAULT_OCCUPY_RANGE_CELLS,
            occupy_damage_1000: 1000,
            occupy_rof_1000: 1000,
            open_topped_damage_1000: 1000,
            open_topped_range_bonus_cells: 0,
            open_topped_warp_distance_cells: Battle::DEFAULT_OPEN_TOPPED_WARP_DISTANCE,
            bunker_damage_1000: 1000,
            bunker_rof_1000: 1000,
            bunker_range_bonus_cells: 0,
            elevation: ElevationModel::default(),
            iron_curtain_frames: 0,
            bridge_strength: 1000,
            force_shield_frames: 0,
            drain_money_frame_delay:
                rera21_sim::battle::CombatDamage::DEFAULT_DRAIN_MONEY_FRAME_DELAY,
            drain_money_amount: 0,
            mind_control_attack_line_frames: 20,
            ivan_damage: 0,
            ivan_timed_delay: 0,
            ivan_warhead: String::new(),
            death_weapon: String::new(),
            crush_warhead: String::new(),
            psychic_reveal_radius: 0,
        }
    }
}

/// Engineer capture knobs from `[General]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineerGlobals {
    /// Capture HP threshold as millipercent of max; default 250 (25%).
    pub capture_level_1000: u16,
    pub capture_delay: u16,
    /// Damage fraction as millipercent; default 437.
    pub damage_1000: u16,
    pub always_capture_tech: bool,
    pub tech_secure_time: u16,
}

impl Default for EngineerGlobals {
    fn default() -> Self {
        Self {
            capture_level_1000: 250,
            capture_delay: 12,
            damage_1000: 437,
            always_capture_tech: true,
            tech_secure_time: 4,
        }
    }
}

/// Slave-miner scan radii / kick delay from `[General]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlaveMinerGlobals {
    pub short_scan: u16,
    pub slave_scan: u16,
    pub long_scan: u16,
    pub scan_correction: u16,
    pub kick_frame_delay: u32,
}

impl Default for SlaveMinerGlobals {
    fn default() -> Self {
        Self {
            short_scan: 5,
            slave_scan: 16,
            long_scan: 80,
            scan_correction: 3,
            kick_frame_delay: i32::MAX as u32,
        }
    }
}

/// One paradrop infantry × count pair (Inf/Num zip; count ≤ 0 dropped).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParadropEntry {
    pub infantry: String,
    pub count: u32,
}

/// Allied / Soviet / Yuri / Amer paradrop tables + plane / radius.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParadropGlobals {
    pub ally: Vec<ParadropEntry>,
    pub amer: Vec<ParadropEntry>,
    pub sov: Vec<ParadropEntry>,
    pub yuri: Vec<ParadropEntry>,
    /// Default `PDPLANE` when unset (RA2 executable fallback).
    pub plane: String,
    /// Plane distance to the drop target, in 1/256 cells.
    pub radius_leptons: u32,
    /// Terminal descent speed in leptons per simulation tick.
    pub fall_speed: u32,
}

impl Default for ParadropGlobals {
    fn default() -> Self {
        Self {
            ally: Vec::new(),
            amer: Vec::new(),
            sov: Vec::new(),
            yuri: Vec::new(),
            plane: "PDPLANE".to_string(),
            radius_leptons: 1024,
            fall_speed: 3,
        }
    }
}

impl ParadropGlobals {
    /// Squad for combatant faction 0=Ally, 1=Sov, 2=Yuri (Amer kept separate).
    pub fn squad_for_faction(&self, faction: u8) -> &[ParadropEntry] {
        match faction {
            1 => &self.sov,
            2 => &self.yuri,
            _ => &self.ally,
        }
    }
}

/// Prism tower support chain from `[General]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrismGlobals {
    pub type_id: String,
    pub fire_up: u16,
    pub animated_fire: bool,
    pub support_height: u16,
    pub support_max: u16,
    pub support_delay: Option<u16>,
    pub support_duration: Option<u16>,
    /// Support damage multiplier as millipercent; default 1000.
    pub support_modifier_1000: u16,
}

impl Default for PrismGlobals {
    fn default() -> Self {
        Self {
            type_id: String::new(),
            fire_up: 0,
            animated_fire: false,
            support_height: 0,
            support_max: 0,
            support_delay: None,
            support_duration: None,
            support_modifier_1000: 1000,
        }
    }
}

/// Hover locomotor parameters. Ratios use Q16 and durations use Q32 ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoverGlobals {
    pub gravity: u32,
    pub height_q16: i64,
    pub dampen_q16: i64,
    pub bob_ticks_q32: u64,
    pub boost_q16: i64,
    pub acceleration_ticks_q32: u64,
    pub brake_ticks_q32: u64,
}

impl Default for HoverGlobals {
    fn default() -> Self {
        Self {
            gravity: 6,
            height_q16: 0,
            dampen_q16: 0,
            bob_ticks_q32: 0,
            boost_q16: 0,
            acceleration_ticks_q32: 0,
            brake_ticks_q32: 0,
        }
    }
}

/// Survivor / crew ejection names and divisors.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct CrewGlobals {
    pub allied_crew: String,
    pub soviet_crew: String,
    pub third_crew: String,
    pub allied_survivor_divisor: u16,
    pub soviet_survivor_divisor: u16,
    pub third_survivor_divisor: u16,
    /// Probability per destroyed crewed vehicle, in thousandths.
    pub crew_escape: u16,
    /// SurvivorRate as millipercent; missing → 0.
    pub survivor_rate_1000: u16,
}

pub use rera21_sim::battle::ThreatGlobals;

/// Lightning storm superweapon globals.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct LightningGlobals {
    pub deferment: u16,
    pub damage: i32,
    pub duration: u16,
    pub warhead: String,
    pub hit_delay: u16,
    pub scatter_delay: u16,
    pub cell_spread: u16,
    pub separation: u16,
}

/// Radar event animation / flash knobs (INI arrays kept compact).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct RadarGlobals {
    pub suppression_distances: Vec<u16>,
    pub visibility_durations: Vec<u16>,
    pub durations: Vec<u16>,
    pub flash_frame_time: u16,
    pub combat_flash_time: u16,
    pub event_min_radius_q16: i64,
    pub event_speed_q16: i64,
    pub event_rotation_speed_q16: i64,
    pub event_color_speed_q16: i64,
}

/// AudioVisual ambient / intel-share knobs used by field lighting and vision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioVisualGlobals {
    pub pose_dir: u8,
    /// In-game delay after a skirmish has been decided, in logic steps.
    pub savour_ticks: u32,
    /// Nominal idle period in Q16 simulation ticks, before randomization.
    pub idle_period_q16: u32,
    /// AllyReveal — seed for [`rera21_sim::world::vision::IntelShare`] party links.
    pub ally_reveal: bool,
    /// AmbientChangeRate as milliscale (1000 = 1.0).
    pub ambient_change_rate_1000: u16,
    /// AmbientChangeStep as milliscale (1000 = 1.0).
    pub ambient_change_step_1000: u16,
}

impl Default for AudioVisualGlobals {
    fn default() -> Self {
        Self {
            pose_dir: 0,
            savour_ticks: 27,
            idle_period_q16: 135 << 16,
            ally_reveal: true,
            ambient_change_rate_1000: 100,
            ambient_change_step_1000: 10,
        }
    }
}

/// Conventional miner search limits, resource growth gates and pulse interval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MineralGlobals {
    /// Exclusive cell radii for continuing a cut and starting a new search.
    pub short_scan: u16,
    pub long_scan: u16,
    /// General.TiberiumGrows default (map/mission may override).
    pub tiberium_grows: bool,
    /// General.TiberiumSpreads default.
    pub tiberium_spreads: bool,
    /// General.GrowthRate minutes → ticks (×900); 0 when unset.
    pub growth_rate_ticks: u32,
    /// Riparius.Growth frames when set; else [`DEFAULT_MINERAL_PULSE_TICKS`].
    pub pulse_ticks: u32,
}

impl Default for MineralGlobals {
    fn default() -> Self {
        Self {
            short_scan: 6,
            long_scan: 32,
            tiberium_grows: true,
            tiberium_spreads: true,
            growth_rate_ticks: 0,
            pulse_ticks: DEFAULT_MINERAL_PULSE_TICKS,
        }
    }
}

/// `[Radiation]` globals: delays, caps, and milliscale factors (1000 = 1.0).
///
/// Classic `RadLevelFactor=0.2` stores as `level_factor_1000 = 200` so deploy /
/// site damage keep fractional hits without float math on the hot path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RadiationGlobals {
    pub color: [u8; 3],
    pub duration_multiple: u16,
    pub application_delay: u16,
    pub level_max: u16,
    pub level_delay: u16,
    pub light_delay: u16,
    /// Milliscale; 1000 = 1.0.
    pub level_factor_1000: u16,
    pub light_factor_1000: u16,
    pub tint_factor_1000: u16,
    /// `[Radiation] RadSiteWarhead` name used when densified cells apply damage.
    /// Empty → binder falls back to classic `RadSite` lookup.
    pub site_warhead: String,
}

impl Default for RadiationGlobals {
    fn default() -> Self {
        Self {
            color: DEFAULT_RAD_COLOR,
            duration_multiple: 1,
            application_delay: 15,
            level_max: 500,
            level_delay: 15,
            light_delay: 15,
            level_factor_1000: 1000,
            light_factor_1000: 1000,
            tint_factor_1000: 1000,
            site_warhead: String::new(),
        }
    }
}

/// Classic `[Radiation] RadColor` when the key is missing / unparsable.
/// Shared by ground radiation tint and non-temporal `IsRadBeam` tracers.
pub(super) const DEFAULT_RAD_COLOR: [u8; 3] = [0, 255, 0];

/// Strict `R,G,B` → RGB; wrong arity / non-u8 → `default`. No heap.
pub(super) fn parse_rgb_triplet(raw: &str, default: [u8; 3]) -> [u8; 3] {
    let mut parts = raw.split(',').map(|s| s.trim().parse::<u8>().ok());
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(Some(r)), Some(Some(g)), Some(Some(b)), None) => [r, g, b],
        _ => default,
    }
}

/// `[Radiation] RadColor` with classic green default. Beam + ground share this entry.
pub(super) fn parse_rad_color(raw: &str) -> [u8; 3] {
    parse_rgb_triplet(raw, DEFAULT_RAD_COLOR)
}

impl RadiationGlobals {
    /// Convert to sim [`RadiationRules`] (same milliscale factor fields).
    pub fn to_rules(&self) -> RadiationRules {
        RadiationRules {
            duration_multiple: self.duration_multiple.max(1),
            application_delay: self.application_delay,
            level_max: self.level_max,
            level_delay: self.level_delay,
            light_delay: self.light_delay,
            level_factor: self.level_factor_1000,
            light_factor: self.light_factor_1000,
            tint_factor: self.tint_factor_1000,
        }
    }
}

/// Genetic mutation MakeInfantry binding from `[General]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MutationGlobals {
    /// AnimToInfantry ordered type names.
    pub anim_to_infantry: Vec<String>,
    /// AnimToInfantry[0] or `BRUTE` when the list is empty.
    pub brute: String,
    pub mutate_explosion: bool,
    /// Duration ticks for delayed mutant birth (art stand-in when unset).
    pub duration_ticks: u32,
}

impl Default for MutationGlobals {
    fn default() -> Self {
        Self {
            anim_to_infantry: Vec::new(),
            brute: "BRUTE".to_string(),
            mutate_explosion: false,
            duration_ticks: DEFAULT_MUTATION_DURATION_TICKS,
        }
    }
}

/// Multiplayer difficulty vectors are hardest first. Keep missing rows distinct
/// from authored zeros, including a deliberately disabled team category.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SkirmishAiRules {
    pub team_delays: [Option<u32>; 3],
    pub hate_delays: [Option<u32>; 3],
    pub fill_earliest: [Option<i32>; 3],
    pub total_cap: [Option<u32>; 3],
    pub min_defense: [Option<u32>; 3],
    pub max_defense: [Option<u32>; 3],
    pub use_min_defense: Option<bool>,
    pub success_delta: Option<i32>,
    pub failure_delta: Option<i32>,
    pub track_coefficient: Option<i32>,
    pub nearest_enemy: Option<bool>,
    pub credit_cutoff: Option<u32>,
    pub credit_reserve: Option<u32>,
    /// Threat of each occupant of a garrisoned building.
    pub threat_per_occupant: Option<i32>,
    pub defense_response: Option<i32>,
    pub defense_delay: Option<u32>,
    pub iq_max: Option<u8>,
    pub iq_harvester: Option<u8>,
    /// Lowest house IQ that produces without a trigger.
    pub iq_production: Option<u8>,
    /// Minimum house IQ for ground vehicles to take area duty after combat.
    pub iq_guard_area: Option<u8>,
    pub iq_super_weapons: Option<u8>,
    /// Lowest house IQ that repairs and sells its buildings.
    pub iq_repair_sell: Option<u8>,
    /// Minimum and maximum wait between starting two repairs in one house.
    pub repair_delay: [[u32; 2]; 3],
}

impl SkirmishAiRules {
    fn read(lookup: &SectionIndex<'_>) -> Self {
        fn rows<T>(raw: Option<&str>, parse: impl Fn(&str) -> Option<T>) -> [Option<T>; 3] {
            let mut parts = raw.unwrap_or_default().split(',');
            std::array::from_fn(|_| parts.next().and_then(&parse))
        }
        let general = |key| lookup.value("General", key);
        let counts = |key| rows(general(key), super::parse_u32_clamped);
        let iq = |key| {
            lookup
                .value("IQ", key)
                .and_then(parse_u16_clamped)
                .map(|value| value.min(u16::from(u8::MAX)) as u8)
        };
        Self {
            team_delays: counts("TeamDelays"),
            hate_delays: counts("AIHateDelays"),
            fill_earliest: rows(general("FillEarliestTeamProbability"), |raw| {
                let raw = raw.trim();
                parse_i32_floor(raw.strip_suffix('%').unwrap_or(raw)).map(|n| n.clamp(0, 100))
            }),
            total_cap: counts("TotalAITeamCap"),
            min_defense: counts("MinimumAIDefensiveTeams"),
            max_defense: counts("MaximumAIDefensiveTeams"),
            use_min_defense: general("UseMinDefenseRule").map(|v| parse_bool(v, true)),
            success_delta: general("AITriggerSuccessWeightDelta").and_then(parse_i32_floor),
            failure_delta: general("AITriggerFailureWeightDelta").and_then(parse_i32_floor),
            track_coefficient: general("AITriggerTrackRecordCoefficient").and_then(parse_i32_floor),
            nearest_enemy: general("AINearestEnemy").map(|v| parse_bool(v, false)),
            credit_cutoff: general("AIAlternateProductionCreditCutoff")
                .and_then(super::parse_u32_clamped),
            credit_reserve: lookup
                .value("AI", "CreditReserve")
                .and_then(super::parse_u32_clamped),
            threat_per_occupant: general("ThreatPerOccupant").and_then(parse_i32_floor),
            defense_response: lookup
                .value("AI", "ComputerBaseDefenseResponse")
                .and_then(parse_i32_floor),
            defense_delay: general("BaseDefenseDelay")
                .and_then(parse_number)
                .filter(|&minutes| minutes >= 0.0)
                .map(super::construction::minute_ticks),
            iq_max: iq("MaxIQLevels"),
            iq_harvester: iq("Harvester"),
            iq_production: iq("Production"),
            iq_guard_area: iq("GuardArea"),
            iq_super_weapons: iq("SuperWeapons"),
            iq_repair_sell: iq("RepairSell"),
            // The strongest computer gets the most favorable handicap.
            repair_delay: ["Easy", "Normal", "Difficult"].map(|section| {
                let minutes = lookup
                    .value(section, "RepairDelay")
                    .and_then(parse_number)
                    .unwrap_or(0.0);
                [(minutes * 225.0) as u32, (minutes * 1800.0) as u32]
            }),
        }
    }
}

/// Cumulative action thresholds for the four controller-house conditions.
#[derive(Clone, Debug, Default)]
pub(crate) struct CapturePolicy {
    minimum: u32,
    wounded_q16: i64,
    thresholds: [[i32; 6]; 4],
    counts: [u8; 4],
}

impl CapturePolicy {
    fn read(ini: &SectionIndex<'_>) -> Self {
        let mut policy = Self {
            minimum: ini
                .value("General", "AICaptureLowMoneyMark")
                .and_then(parse_i32_floor)
                .unwrap_or(0)
                .max(0) as u32,
            wounded_q16: parse_q16(
                ini.value("General", "AICaptureWoundedMark").unwrap_or(""),
                0,
            )
            .clamp(0, i64::from(i32::MAX)),
            ..Self::default()
        };
        for (row, key) in [
            "AICaptureLowMoney",
            "AICaptureLowPower",
            "AICaptureWounded",
            "AICaptureNormal",
        ]
        .iter()
        .enumerate()
        {
            let Some(value) = ini.value("General", key) else {
                continue;
            };
            let mut sum = 0i32;
            for (i, weight) in value.split(',').take(6).enumerate() {
                let Ok(weight) = weight.trim().parse::<i32>() else {
                    break;
                };
                sum = sum.wrapping_add(weight);
                policy.thresholds[row][i] = sum;
                policy.counts[row] += 1;
            }
        }
        policy
    }

    pub(crate) fn decide(
        &self,
        funds: u32,
        powered: bool,
        hp: i32,
        strength: i32,
        roll: u8,
        team: u8,
    ) -> Option<u8> {
        let row = if funds < self.minimum {
            0
        } else if !powered {
            1
        } else if i64::from(hp) * 65536 < i64::from(strength) * self.wounded_q16 {
            2
        } else {
            3
        };
        let bucket = self.thresholds[row][..usize::from(self.counts[row])]
            .iter()
            .position(|&end| i32::from(roll) <= end)?;
        Some(if team == 0 { bucket as u8 + 1 } else { team })
    }
}

/// Once-parsed global rules binding for match / sim consumers.
#[derive(Clone, Debug)]
pub struct General {
    pub skirmish_ai: SkirmishAiRules,
    pub queue_capacity: usize,
    pub cheer_cooldown: u32,
    pub buildup_ticks: u32,
    pub harvester_too_far: u32,
    pub chrono_harv_too_far: u32,
    pub chrono: ChronoRules,
    pub base_units: Vec<String>,
    /// Ordered terrain ids. Duplicate entries deliberately weight the random draw.
    pub mirage_disguises: Vec<String>,
    /// Default infantry identities for the three country groups.
    pub infantry_disguises: [String; 3],
    pub bridge_explosions: Vec<String>,
    pub dead_bodies: Vec<String>,
    pub infantry_blink_ticks: u16,
    pub attack_cursor_on_disguise: bool,
    pub harvesters_per_refinery: [u32; 3],
    pub ai_slave_miner_number: [u32; 3],
    pub proc_alternate: Vec<String>,
    pub harvester_units: Vec<String>,
    pub return_structures: bool,
    pub units_unsellable: bool,
    /// RefundPercent in thousandths. An omitted rate defaults to half cost.
    pub refund_percent_1000: u16,
    pub flight_level: u16,
    pub missile_safety_altitude: i32,
    /// Height per ten percent increase to normal sight. Zero disables the bonus.
    pub leptons_per_sight_increase: u32,
    /// Permanent observation radius in cells around an aircraft firing a weapon.
    pub attacking_aircraft_sight_range: u16,
    /// Simulation ticks, converted once from fractional rule minutes.
    pub cloak_delay: u16,
    pub cloaking_stages: u16,
    /// Preserve fractional cell radii for movement, in 1/256 cell units.
    pub close_enough_256: u32,
    /// Team staging distance in whole cells, independent of base construction.
    pub(crate) safe_distance: u32,
    /// Team movement tolerances in 1/256 cell units.
    pub(crate) guard_mode_stray_256: u32,
    pub(crate) stray_256: u32,
    pub(crate) relaxed_stray_256: u32,
    pub reveal_trigger_radius: u16,
    pub psychic_reveal_radius: u16,
    pub tree_strength: i32,
    pub camera_range: u16,
    pub normal_targeting_delay: u16,
    pub guard_area_targeting_delay: u16,
    /// Guard.AARate before the per-visit jitter. A sub-tick rate is Some(0).
    pub guard_aa_ticks: Option<u32>,
    pub guard_ground_ticks: u32,
    pub area_guard_ticks: u32,
    pub sticky_ticks: u32,
    /// Guard deployment delay in simulation frames, ordered hard, medium, easy.
    pub ai_auto_deploy_frames: [u32; 3],
    pub move_ticks: u32,
    /// Simulation steps between attempts to deliver a waiting product.
    pub placement_delay: u32,
    /// Base mission intervals before per-visit jitter.
    pub repair_visit_ticks: u32,
    pub harvest_ticks: u32,
    pub enter_ticks: u32,
    pub capture_ticks: u32,
    pub unload_ticks: u32,
    /// Ticks per loading animation stage after a successful cut.
    pub harvester_load_rate: u32,
    /// Whole stages required to transfer a resource type at a refinery.
    pub harvester_dump_ticks: u32,
    /// Mission rate before the random delay applied on each Hunt visit.
    pub hunt_ticks: u32,
    /// Path retry interval and the time allowed before routing around moving traffic.
    pub path_delay: u32,
    pub blockage_path_delay: u32,
    /// Multiplier on the approach distance before a moving target forces a new goal.
    pub approach_reset_multiplier: u32,
    /// Mission interval for an infantry attack before the visit jitter.
    pub attack_ticks: u32,
    pub sabotage_ticks: u32,
    pub pad_aircraft: Vec<String>,
    pub engineer_type: String,
    pub technician_type: String,
    /// PurifierBonus as millipercent; default 250 (0.25).
    pub purifier_bonus_1000: u16,
    /// Hard / medium / easy virtual purifier counts.
    pub ai_virtual_purifiers: [u32; 3],
    /// General.MultiplayerAICM hard / medium / easy opening percent.
    /// Missing key → `[0, 0, 0]` (no fixed subsidy); short lists zero-fill.
    pub multiplayer_aicm: [u32; 3],
    pub prereq: [Vec<String>; 6],
    /// An explicitly empty category must not inherit another list.
    pub(crate) prereq_defined: [bool; 6],
    pub repair: RepairGlobals,
    pub veteran: VeteranGlobals,
    pub combat: CombatGlobals,
    pub engineer: EngineerGlobals,
    pub slave_miner: SlaveMinerGlobals,
    pub paradrop: ParadropGlobals,
    pub prism: PrismGlobals,
    pub hover: HoverGlobals,
    pub crew: CrewGlobals,
    pub threat: ThreatGlobals,
    pub(crate) capture_policy: CapturePolicy,
    pub lightning: LightningGlobals,
    pub radar: RadarGlobals,
    pub audio_visual: AudioVisualGlobals,
    pub mineral: MineralGlobals,
    pub mutation: MutationGlobals,
    pub radiation: RadiationGlobals,
}

impl Default for General {
    fn default() -> Self {
        Self {
            skirmish_ai: SkirmishAiRules::default(),
            queue_capacity: 30,
            cheer_cooldown: 300,
            buildup_ticks: 0,
            harvester_too_far: DEFAULT_HARVESTER_TOO_FAR,
            chrono_harv_too_far: DEFAULT_CHRONO_HARV_TOO_FAR,
            chrono: ChronoRules::default(),
            base_units: default_base_units(),
            mirage_disguises: Vec::new(),
            infantry_disguises: Default::default(),
            bridge_explosions: Vec::new(),
            dead_bodies: Vec::new(),
            infantry_blink_ticks: 0,
            attack_cursor_on_disguise: false,
            harvesters_per_refinery: DEFAULT_HARVESTERS_PER_REFINERY,
            ai_slave_miner_number: DEFAULT_AI_SLAVE_MINER_NUMBER,
            proc_alternate: Vec::new(),
            harvester_units: Vec::new(),
            return_structures: false,
            units_unsellable: false,
            refund_percent_1000: 500,
            flight_level: 0,
            missile_safety_altitude: rera21_sim::battle::Battle::DEFAULT_MISSILE_SAFETY_ALTITUDE,
            leptons_per_sight_increase: 0,
            attacking_aircraft_sight_range: 5,
            cloak_delay: 0,
            cloaking_stages: 9,
            close_enough_256: 576,
            safe_distance: 0,
            guard_mode_stray_256: 2 * 256,
            stray_256: 2 * 256,
            relaxed_stray_256: 3 * 256,
            reveal_trigger_radius: Self::DEFAULT_TRIGGER_RADIUS,
            psychic_reveal_radius: 0,
            tree_strength: 0,
            camera_range: 9,
            normal_targeting_delay: 0,
            guard_area_targeting_delay: 0,
            guard_aa_ticks: None,
            guard_ground_ticks: 14,
            area_guard_ticks: 14,
            sticky_ticks: 14,
            ai_auto_deploy_frames: [15, 25, 100],
            move_ticks: 14,
            placement_delay: 45,
            repair_visit_ticks: 0,
            harvest_ticks: 14,
            enter_ticks: 14,
            capture_ticks: 14,
            unload_ticks: 14,
            harvester_load_rate: 2,
            harvester_dump_ticks: 15,
            hunt_ticks: 14,
            path_delay: 14,
            blockage_path_delay: 60,
            approach_reset_multiplier: 1,
            attack_ticks: 14,
            sabotage_ticks: 14,
            pad_aircraft: Vec::new(),
            engineer_type: String::new(),
            technician_type: String::new(),
            purifier_bonus_1000: 250,
            ai_virtual_purifiers: [4, 2, 0],
            multiplayer_aicm: [0, 0, 0],
            prereq: Default::default(),
            prereq_defined: [false; 6],
            repair: RepairGlobals::default(),
            veteran: VeteranGlobals::default(),
            combat: CombatGlobals::default(),
            engineer: EngineerGlobals::default(),
            slave_miner: SlaveMinerGlobals::default(),
            paradrop: ParadropGlobals::default(),
            prism: PrismGlobals::default(),
            hover: HoverGlobals::default(),
            crew: CrewGlobals::default(),
            threat: ThreatGlobals::default(),
            capture_policy: CapturePolicy::default(),
            lightning: LightningGlobals::default(),
            radar: RadarGlobals::default(),
            audio_visual: AudioVisualGlobals::default(),
            mineral: MineralGlobals::default(),
            mutation: MutationGlobals::default(),
            radiation: RadiationGlobals::default(),
        }
    }
}

impl General {
    pub(crate) const DEFAULT_TRIGGER_RADIUS: u16 = 5;

    pub(crate) fn trigger_radius(raw: &str) -> Option<u16> {
        parse_u16_clamped(raw).map(|value| value.min(10))
    }

    /// Parse `[General]` + `[CombatDamage]` once from the section index.
    pub(super) fn new(lookup: &SectionIndex<'_>) -> Self {
        let mut g = Self::default();
        g.skirmish_ai = SkirmishAiRules::read(lookup);
        g.queue_capacity = parse_queue_capacity(lookup);
        // An explicit zero inherits Rate. A nonzero sub-tick value still
        // overrides it. Jitter is applied by the mission, after truncation.
        g.guard_ground_ticks = lookup
            .value("Guard", "Rate")
            .and_then(super::mission_rate_ticks)
            .unwrap_or(14);
        g.area_guard_ticks = lookup
            .value("Area Guard", "Rate")
            .and_then(super::mission_rate_ticks)
            .unwrap_or(g.guard_ground_ticks);
        g.sticky_ticks = lookup
            .value("Sticky", "Rate")
            .and_then(super::mission_rate_ticks)
            .unwrap_or(g.guard_ground_ticks);
        if let Some(rows) = lookup.value("General", "AIAutoDeployFrameDelay") {
            for (delay, raw) in g.ai_auto_deploy_frames.iter_mut().zip(rows.split(',')) {
                if let Some(frames) = super::parse_u32_clamped(raw) {
                    *delay = frames;
                }
            }
        }
        g.move_ticks = lookup
            .value("Move", "Rate")
            .and_then(super::mission_rate_ticks)
            .unwrap_or(g.move_ticks);
        g.placement_delay = lookup
            .value("General", "PlacementDelay")
            .and_then(super::mission_rate_ticks)
            .unwrap_or(g.placement_delay);
        g.repair_visit_ticks = lookup
            .value("Repair", "Rate")
            .and_then(super::mission_rate_ticks)
            .unwrap_or(g.repair_visit_ticks);
        g.harvest_ticks = lookup
            .value("Harvest", "Rate")
            .and_then(super::mission_rate_ticks)
            .unwrap_or(g.harvest_ticks);
        g.enter_ticks = lookup
            .value("Enter", "Rate")
            .and_then(super::mission_rate_ticks)
            .unwrap_or(g.enter_ticks);
        g.capture_ticks = lookup
            .value("Capture", "Rate")
            .and_then(super::mission_rate_ticks)
            .unwrap_or(g.capture_ticks);
        g.unload_ticks = lookup
            .value("Unload", "Rate")
            .and_then(super::mission_rate_ticks)
            .unwrap_or(g.unload_ticks);
        g.harvester_load_rate = lookup
            .value("General", "HarvesterLoadRate")
            .and_then(|s| s.trim().split('.').next()?.parse::<u32>().ok())
            .unwrap_or(g.harvester_load_rate);
        // The integer stage must reach the full double-precision threshold.
        g.harvester_dump_ticks = lookup
            .value("General", "HarvesterDumpRate")
            .and_then(parse_number)
            .map(|minutes| (minutes * 900.0).ceil() as u32)
            .unwrap_or(g.harvester_dump_ticks);
        if let Some(steps) = lookup.value("AI", "PathDelay").and_then(minute_steps) {
            g.path_delay = steps as u32;
        }
        if let Some(ticks) = lookup
            .value("AI", "BlockagePathDelay")
            .and_then(super::parse_u32_clamped)
        {
            g.blockage_path_delay = ticks;
        }
        g.hunt_ticks = lookup
            .value("Hunt", "Rate")
            .and_then(super::mission_rate_ticks)
            .unwrap_or(g.hunt_ticks);
        // This rule uses the integer reader, even when the value has a fractional suffix.
        if let Some(multiplier) = lookup
            .value("General", "ApproachTargetResetMultiplier")
            .and_then(|s| s.trim().split('.').next()?.parse::<u32>().ok())
        {
            g.approach_reset_multiplier = multiplier;
        }
        g.sabotage_ticks = lookup
            .value("Sabotage", "Rate")
            .and_then(super::mission_rate_ticks)
            .unwrap_or(g.sabotage_ticks);
        g.attack_ticks = lookup
            .value("Attack", "Rate")
            .and_then(super::mission_rate_ticks)
            .unwrap_or(g.attack_ticks);
        g.guard_aa_ticks = Some(
            lookup
                .value("Guard", "AARate")
                .filter(|s| s.trim().parse::<f32>().is_ok_and(|rate| rate > 0.0))
                .and_then(super::mission_rate_ticks)
                .or_else(|| {
                    lookup
                        .value("Guard", "Rate")
                        .and_then(super::mission_rate_ticks)
                })
                .unwrap_or(14),
        );
        if let Some(ticks) = lookup
            .value("General", "MaximumCheerRate")
            .and_then(super::parse_u32_clamped)
        {
            g.cheer_cooldown = ticks;
        }
        g.buildup_ticks =
            parse_nonneg_minutes_ticks_900(lookup.value("General", "BuildupTime").unwrap_or(""))
                .unwrap_or(0);
        g.harvester_too_far = parse_harvester_too_far(lookup);
        g.chrono_harv_too_far = parse_chrono_harv_too_far(lookup);
        g.chrono.trigger = parse_bool(
            lookup.value("General", "ChronoTrigger").unwrap_or(""),
            g.chrono.trigger,
        );
        g.chrono.distance_factor = lookup
            .value("General", "ChronoDistanceFactor")
            .and_then(super::parse_u32_clamped)
            .unwrap_or(g.chrono.distance_factor);
        g.chrono.range_min = lookup
            .value("General", "ChronoRangeMinimum")
            .and_then(super::parse_u32_clamped)
            .unwrap_or(g.chrono.range_min);
        g.chrono.min_delay = lookup
            .value("General", "ChronoMinimumDelay")
            .and_then(parse_u16_clamped)
            .unwrap_or(g.chrono.min_delay);
        g.base_units = parse_base_units(lookup);
        let animations = super::animation_section(lookup.base_game);
        g.dead_bodies = super::body_animations(lookup.value(animations, "DeadBodies"));
        g.bridge_explosions = super::general_animations(
            "BridgeExplosions",
            lookup.value(animations, "BridgeExplosions").unwrap_or(""),
        )
        .map(clamp_name)
        .filter(|name| !name.is_empty())
        .collect();
        g.mirage_disguises = parse_list(
            lookup
                .value("General", "DefaultMirageDisguises")
                .unwrap_or(""),
        );
        g.infantry_disguises = ["AlliedDisguise", "SovietDisguise", "ThirdDisguise"]
            .map(|key| lookup.value("General", key).unwrap_or("").trim().to_owned());
        g.infantry_blink_ticks = lookup
            .value("General", "InfantryBlinkDisguiseTime")
            .and_then(parse_u16_clamped)
            .unwrap_or_default();
        g.attack_cursor_on_disguise = parse_bool(
            lookup
                .value("General", "AttackCursorOnDisguise")
                .unwrap_or(""),
            false,
        );
        // A single HarvestersPerRefinery value sets one shared quota.
        // Explicit lists (including sparse ones) keep their positional meaning.
        let quota = lookup.value("General", "HarvestersPerRefinery");
        let rows = parse_difficulty_triple(quota, DEFAULT_HARVESTERS_PER_REFINERY);
        g.harvesters_per_refinery = if quota.is_some_and(|s| !s.contains(',')) {
            [rows[0]; 3]
        } else {
            rows
        };
        g.ai_slave_miner_number = parse_difficulty_triple(
            lookup.value("General", "AISlaveMinerNumber"),
            DEFAULT_AI_SLAVE_MINER_NUMBER,
        );
        g.proc_alternate = parse_list(
            lookup
                .value("General", "PrerequisiteProcAlternate")
                .unwrap_or(""),
        );
        g.harvester_units = parse_list(lookup.value("General", "HarvesterUnit").unwrap_or(""));
        g.return_structures = parse_bool(
            lookup.value("General", "ReturnStructures").unwrap_or(""),
            false,
        );
        g.units_unsellable = parse_bool(
            lookup.value("General", "UnitsUnsellable").unwrap_or(""),
            false,
        );
        g.refund_percent_1000 = parse_millipercent_u16(
            lookup.value("General", "RefundPercent").unwrap_or(""),
            g.refund_percent_1000,
            1000,
        );
        g.attacking_aircraft_sight_range = lookup
            .value("General", "AttackingAircraftSightRange")
            .and_then(parse_u16_clamped)
            .unwrap_or(g.attacking_aircraft_sight_range);
        g.leptons_per_sight_increase = lookup
            .value("General", "LeptonsPerSightIncrease")
            .and_then(super::parse_u32_clamped)
            .unwrap_or(0);
        g.flight_level =
            parse_u16_clamped(lookup.value("General", "FlightLevel").unwrap_or("")).unwrap_or(0);
        g.missile_safety_altitude = lookup
            .value("General", "MissileSafetyAltitude")
            .and_then(parse_i32_floor)
            .unwrap_or(g.missile_safety_altitude);
        g.cloak_delay = super::cloak_delay_ticks(lookup);
        g.cloaking_stages =
            parse_u16_clamped(lookup.value("General", "CloakingStages").unwrap_or("9"))
                .unwrap_or(9)
                .max(1);
        let radius_256 = |key, default| {
            lookup
                .value("General", key)
                .and_then(parse_number)
                .map(|cells| (cells * 256.0).clamp(0.0, u32::MAX as f64) as u32)
                .unwrap_or(default)
        };
        g.close_enough_256 = radius_256("CloseEnough", g.close_enough_256);
        g.guard_mode_stray_256 = radius_256("GuardModeStray", g.guard_mode_stray_256);
        g.stray_256 = radius_256("Stray", g.stray_256);
        g.relaxed_stray_256 = radius_256("RelaxedStray", g.relaxed_stray_256);
        g.safe_distance = lookup
            .value("General", "AISafeDistance")
            .and_then(super::parse_u32_clamped)
            .unwrap_or(g.safe_distance);
        g.reveal_trigger_radius = lookup
            .value("General", "RevealTriggerRadius")
            .and_then(Self::trigger_radius)
            .unwrap_or(Self::DEFAULT_TRIGGER_RADIUS);
        g.camera_range =
            parse_u16_clamped(lookup.value("General", "CameraRange").unwrap_or("9")).unwrap_or(9);
        g.normal_targeting_delay = parse_u16_clamped(
            lookup
                .value("General", "NormalTargetingDelay")
                .unwrap_or(""),
        )
        .unwrap_or(0);
        g.guard_area_targeting_delay = parse_u16_clamped(
            lookup
                .value("General", "GuardAreaTargetingDelay")
                .unwrap_or(""),
        )
        .unwrap_or(0);
        g.tree_strength =
            parse_i32_floor(lookup.value("General", "TreeStrength").unwrap_or("")).unwrap_or(0);
        g.pad_aircraft = parse_list(lookup.value("General", "PadAircraft").unwrap_or(""));
        g.engineer_type = clamp_name(lookup.value("General", "Engineer").unwrap_or("").trim());
        g.technician_type = clamp_name(lookup.value("General", "Technician").unwrap_or("").trim());
        g.purifier_bonus_1000 = parse_millipercent_u16(
            lookup.value("General", "PurifierBonus").unwrap_or(""),
            250,
            u16::MAX,
        );
        g.ai_virtual_purifiers =
            parse_difficulty_triple(lookup.value("General", "AIVirtualPurifiers"), [4, 2, 0]);
        // Unset MultiplayerAICM → all zeros.
        g.multiplayer_aicm =
            parse_difficulty_triple(lookup.value("General", "MultiplayerAICM"), [0, 0, 0]);
        for (i, cat) in PrereqCategory::ALL.iter().enumerate() {
            if let Some(value) = lookup.value("General", cat.key()) {
                g.prereq_defined[i] = true;
                g.prereq[i] = parse_list(value);
            }
        }
        g.repair = parse_repair(lookup);
        g.veteran = parse_veteran(lookup);
        g.combat = parse_combat(lookup);
        g.engineer = parse_engineer(lookup);
        g.slave_miner = parse_slave_miner(lookup);
        g.paradrop = parse_paradrop(lookup);
        g.prism = parse_prism(lookup);
        g.hover = parse_hover(lookup);
        g.crew = parse_crew(lookup);
        g.threat = parse_threat(lookup);
        g.capture_policy = CapturePolicy::read(lookup);
        g.lightning = parse_lightning(lookup);
        g.radar = parse_radar(lookup);
        g.audio_visual = parse_audio_visual(lookup);
        g.mineral = parse_mineral(lookup);
        g.mutation = parse_mutation(lookup);
        g.radiation = parse_radiation(lookup);
        // Psychic reveal: CombatDamage wins when set; else General; else reveal radius.
        if g.combat.psychic_reveal_radius == 0 {
            let from_general =
                parse_u16_clamped(lookup.value("General", "PsychicRevealRadius").unwrap_or(""))
                    .unwrap_or(0);
            g.psychic_reveal_radius = if from_general > 0 {
                from_general
            } else {
                g.reveal_trigger_radius
            };
            g.combat.psychic_reveal_radius = g.psychic_reveal_radius;
        } else {
            g.psychic_reveal_radius = g.combat.psychic_reveal_radius;
        }
        g
    }

    /// Ordered prerequisite names for a category (empty when unset).
    pub fn prereq_list(&self, category: PrereqCategory) -> &[String] {
        &self.prereq[category as usize]
    }
}

fn default_base_units() -> Vec<String> {
    DEFAULT_BASE_UNIT_IDS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

fn parse_queue_capacity(lookup: &SectionIndex<'_>) -> usize {
    match parse_number(
        lookup
            .value("General", "MaximumQueuedObjects")
            .unwrap_or(""),
    ) {
        None => (DEFAULT_QUEUE_OBJECTS as u64).saturating_add(1) as usize,
        Some(n) => {
            let v = n.trunc() as i64;
            if v < 0 {
                (DEFAULT_QUEUE_OBJECTS as u64).saturating_add(1) as usize
            } else {
                usize::try_from(v).unwrap_or(usize::MAX).saturating_add(1)
            }
        }
    }
}

fn parse_harvester_too_far(lookup: &SectionIndex<'_>) -> u32 {
    match parse_number(
        lookup
            .value("General", "HarvesterTooFarDistance")
            .unwrap_or(""),
    ) {
        None => DEFAULT_HARVESTER_TOO_FAR,
        Some(n) => {
            let v = n.trunc() as i64;
            if v < 0 {
                DEFAULT_HARVESTER_TOO_FAR
            } else if v > i64::from(MAX_HARVESTER_TOO_FAR) {
                MAX_HARVESTER_TOO_FAR
            } else {
                v as u32
            }
        }
    }
}

fn parse_chrono_harv_too_far(lookup: &SectionIndex<'_>) -> u32 {
    match parse_number(
        lookup
            .value("General", "ChronoHarvTooFarDistance")
            .unwrap_or(""),
    ) {
        None => DEFAULT_CHRONO_HARV_TOO_FAR,
        Some(n) => {
            let v = n.trunc() as i64;
            if v < 0 {
                DEFAULT_CHRONO_HARV_TOO_FAR
            } else if v > i64::from(MAX_CHRONO_HARV_TOO_FAR) {
                MAX_CHRONO_HARV_TOO_FAR
            } else {
                v as u32
            }
        }
    }
}

fn parse_base_units(lookup: &SectionIndex<'_>) -> Vec<String> {
    let list = parse_list(lookup.value("General", "BaseUnit").unwrap_or(""));
    if list.is_empty() {
        default_base_units()
    } else {
        list
    }
}

pub(super) fn parse_difficulty_triple(raw: Option<&str>, defaults: [u32; 3]) -> [u32; 3] {
    let Some(raw) = raw else {
        return defaults;
    };
    let mut out = [0u32; 3];
    for (slot, part) in out.iter_mut().zip(raw.split(',')) {
        *slot = match parse_number(part.trim()) {
            Some(n) if n.is_finite() && n >= 0.0 => {
                let v = n.trunc() as i64;
                if v > i64::from(u32::MAX) {
                    u32::MAX
                } else {
                    v as u32
                }
            }
            _ => 0,
        };
    }
    // Key present with a short list → remaining slots stay 0 (not defaults).
    out
}

fn parse_repair(lookup: &SectionIndex<'_>) -> RepairGlobals {
    let mut r = RepairGlobals::default();
    r.self_heal_infantry_frames = trunc_u32_clamped(
        lookup
            .value("General", "SelfHealInfantryFrames")
            .unwrap_or(""),
        1000,
        1_000_000,
    );
    r.self_heal_infantry_amount = trunc_i32_clamped(
        lookup
            .value("General", "SelfHealInfantryAmount")
            .unwrap_or(""),
        1,
        10_000,
    );
    r.self_heal_unit_frames = trunc_u32_clamped(
        lookup.value("General", "SelfHealUnitFrames").unwrap_or(""),
        1000,
        1_000_000,
    );
    r.self_heal_unit_amount = trunc_i32_clamped(
        lookup.value("General", "SelfHealUnitAmount").unwrap_or(""),
        1,
        10_000,
    );
    r.repair_percent_1000 = parse_millipercent_u16(
        lookup.value("General", "RepairPercent").unwrap_or(""),
        r.repair_percent_1000,
        1000,
    );
    if let Some(step) = lookup
        .value("General", "RepairStep")
        .and_then(parse_u16_clamped)
    {
        r.repair_step = step;
    }
    if let Some(ticks) = lookup
        .value("General", "RepairRate")
        .and_then(super::mission_rate_ticks)
    {
        r.repair_ticks = ticks;
    }
    r.u_repair_ticks =
        parse_nonneg_minutes_ticks_900(lookup.value("General", "URepairRate").unwrap_or(""))
            .unwrap_or(0);
    // Infantry progress is compared to the fractional threshold on each visit.
    r.i_repair_ticks = lookup
        .value("General", "IRepairRate")
        .and_then(parse_number)
        .map_or(0, |minutes| (minutes * 900.).ceil() as u32);
    r.i_repair_step =
        parse_u16_clamped(lookup.value("General", "IRepairStep").unwrap_or("")).unwrap_or(0);
    r
}

fn parse_veteran(lookup: &SectionIndex<'_>) -> VeteranGlobals {
    let mut v = VeteranGlobals::default();
    let rate = |key: &str, default: VeteranRate| {
        parse_number(lookup.value("General", key).unwrap_or(""))
            .map(|n| VeteranRate::from_parts((n * VeteranRate::SCALE as f64).round() as i64))
            .unwrap_or(default)
    };
    let effects = &mut v.effects;
    effects.ratio = rate("VeteranRatio", effects.ratio);
    effects.combat = rate("VeteranCombat", effects.combat);
    effects.speed = rate("VeteranSpeed", effects.speed);
    effects.sight = rate("VeteranSight", effects.sight);
    if effects.sight.parts() == 0 {
        effects.sight = VeteranRate::ONE;
    }
    effects.armor = rate("VeteranArmor", effects.armor);
    effects.rof = rate("VeteranROF", effects.rof);
    effects.cap = parse_u16_clamped(lookup.value("General", "VeteranCap").unwrap_or("2"))
        .unwrap_or(2)
        .min(u16::from(u8::MAX)) as u8;
    v.initial_veteran = lookup
        .value("SpecialFlags", "InitialVeteran")
        .is_some_and(|value| parse_bool(value, false));
    v
}

fn parse_elevation(lookup: &SectionIndex<'_>) -> ElevationModel {
    let increment = lookup
        .value("ElevationModel", "ElevationIncrement")
        .and_then(parse_i32_floor)
        .unwrap_or_default()
        .max(0) as u32;
    let per_step = lookup
        .value("ElevationModel", "ElevationIncrementBonus")
        .and_then(parse_number)
        .unwrap_or(1.0);
    let cap = lookup
        .value("ElevationModel", "ElevationBonusCap")
        .and_then(parse_number)
        .unwrap_or_default();
    ElevationModel::from_increments(increment, |steps| {
        (f64::from(steps) * per_step).min(cap).max(0.0) as u32
    })
}

fn parse_combat(lookup: &SectionIndex<'_>) -> CombatGlobals {
    let iron_curtain_frames = trunc_u32_clamped(
        lookup
            .value("CombatDamage", "IronCurtainDuration")
            .unwrap_or(""),
        0,
        1_000_000,
    );
    let force = trunc_u32_clamped(
        lookup
            .value("CombatDamage", "ForceShieldDuration")
            .unwrap_or(""),
        0,
        1_000_000,
    );
    CombatGlobals {
        player_return_fire: lookup
            .value("CombatDamage", "PlayerReturnFire")
            .and_then(ini_flag)
            .unwrap_or(false),
        player_scatter: lookup
            .value("CombatDamage", "PlayerScatter")
            .and_then(ini_flag)
            .unwrap_or(false),
        mission_responses: super::ai_plan::RECRUIT_MISSIONS.into_iter().fold(
            MissionResponses::default(),
            |responses, (name, mission)| {
                let permitted = |key| lookup.value(name, key).and_then(ini_flag).unwrap_or(true);
                responses.with(mission, permitted("Scatter"), permitted("Retaliate"))
            },
        ),
        c4_delay_ticks: parse_nonneg_minutes_ticks_900(
            lookup.value("CombatDamage", "C4Delay").unwrap_or(""),
        )
        .unwrap_or(0),
        c4_warhead: clamp_name(
            lookup
                .value("CombatDamage", "C4Warhead")
                .unwrap_or("")
                .trim(),
        ),
        occupy_weapon_range_cells: parse_i32_floor(
            lookup
                .value("CombatDamage", "OccupyWeaponRange")
                .unwrap_or(""),
        )
        .unwrap_or(DEFAULT_OCCUPY_RANGE_CELLS)
        .max(0),
        occupy_damage_1000: parse_millipercent_u16(
            lookup
                .value("CombatDamage", "OccupyDamageMultiplier")
                .unwrap_or(""),
            1000,
            u16::MAX,
        ),
        occupy_rof_1000: parse_millipercent_u16(
            lookup
                .value("CombatDamage", "OccupyROFMultiplier")
                .unwrap_or(""),
            1000,
            u16::MAX,
        )
        .max(1),
        open_topped_damage_1000: parse_millipercent_u16(
            lookup
                .value("CombatDamage", "OpenToppedDamageMultiplier")
                .unwrap_or(""),
            1000,
            u16::MAX,
        ),
        open_topped_range_bonus_cells: parse_i32_floor(
            lookup
                .value("CombatDamage", "OpenToppedRangeBonus")
                .unwrap_or(""),
        )
        .unwrap_or(0)
        .max(0),
        open_topped_warp_distance_cells: lookup
            .value("CombatDamage", "OpenToppedWarpDistance")
            .and_then(super::parse_ini_i32)
            .unwrap_or(Battle::DEFAULT_OPEN_TOPPED_WARP_DISTANCE)
            .max(0),
        bunker_damage_1000: parse_millipercent_u16(
            lookup
                .value("CombatDamage", "BunkerDamageMultiplier")
                .unwrap_or(""),
            1000,
            u16::MAX,
        ),
        bunker_rof_1000: parse_millipercent_u16(
            lookup
                .value("CombatDamage", "BunkerROFMultiplier")
                .unwrap_or(""),
            1000,
            u16::MAX,
        )
        .max(1),
        elevation: parse_elevation(lookup),
        bunker_range_bonus_cells: parse_i32_floor(
            lookup
                .value("CombatDamage", "BunkerWeaponRangeBonus")
                .unwrap_or(""),
        )
        .unwrap_or(0)
        .max(0),
        bridge_strength: parse_i32_floor(
            lookup.value("CombatDamage", "BridgeStrength").unwrap_or(""),
        )
        .unwrap_or(1000)
        .clamp(1, i32::from(u16::MAX)) as u16,
        iron_curtain_frames,
        force_shield_frames: if force > 0 {
            force
        } else {
            iron_curtain_frames
        },
        drain_money_frame_delay: trunc_u32_clamped(
            lookup
                .value("CombatDamage", "DrainMoneyFrameDelay")
                .unwrap_or(""),
            rera21_sim::battle::CombatDamage::DEFAULT_DRAIN_MONEY_FRAME_DELAY,
            1_000_000,
        ),
        drain_money_amount: trunc_u32_clamped(
            lookup
                .value("CombatDamage", "DrainMoneyAmount")
                .unwrap_or(""),
            0,
            1_000_000_000,
        ),
        mind_control_attack_line_frames: parse_u16_clamped(
            lookup
                .value("CombatDamage", "MindControlAttackLineFrames")
                .unwrap_or("20"),
        )
        .unwrap_or(20),
        ivan_damage: parse_i32_floor(lookup.value("CombatDamage", "IvanDamage").unwrap_or(""))
            .unwrap_or(100),
        ivan_timed_delay: trunc_u32_clamped(
            lookup.value("CombatDamage", "IvanTimedDelay").unwrap_or(""),
            450,
            1_000_000,
        ),
        ivan_warhead: clamp_name(
            lookup
                .value("CombatDamage", "IvanWarhead")
                .unwrap_or("")
                .trim(),
        ),
        death_weapon: clamp_name(
            lookup
                .value("CombatDamage", "DeathWeapon")
                .unwrap_or("")
                .trim(),
        ),
        crush_warhead: clamp_name(
            lookup
                .value("CombatDamage", "CrushWarhead")
                .unwrap_or("")
                .trim(),
        ),
        psychic_reveal_radius: parse_u16_clamped(
            lookup
                .value("CombatDamage", "PsychicRevealRadius")
                .unwrap_or(""),
        )
        .unwrap_or(0),
    }
}

fn parse_engineer(lookup: &SectionIndex<'_>) -> EngineerGlobals {
    EngineerGlobals {
        capture_level_1000: parse_millipercent_u16(
            lookup
                .value("General", "EngineerCaptureLevel")
                .unwrap_or(""),
            250,
            1000,
        ),
        capture_delay: parse_u16_clamped(
            lookup
                .value("General", "EngineerCaptureDelay")
                .unwrap_or("12"),
        )
        .unwrap_or(12),
        damage_1000: parse_millipercent_u16(
            lookup.value("General", "EngineerDamage").unwrap_or(""),
            437,
            1000,
        ),
        always_capture_tech: parse_bool(
            lookup
                .value("General", "EngineerAlwaysCaptureTech")
                .unwrap_or("yes"),
            true,
        ),
        tech_secure_time: parse_u16_clamped(
            lookup
                .value("General", "EngineerTechSecureTime")
                .unwrap_or("4"),
        )
        .unwrap_or(4),
    }
}

fn parse_slave_miner(lookup: &SectionIndex<'_>) -> SlaveMinerGlobals {
    let defaults = SlaveMinerGlobals::default();
    // Distances are stored in world units and queried in whole cells.
    // An omitted key or a -1 distance keeps the initialized value.
    let cells = |key, fallback| {
        lookup
            .value("General", key)
            .and_then(parse_number)
            .filter(|v| *v >= 0.0)
            .map(|v| ((v * 256.0).round() / 256.0) as u16)
            .unwrap_or(fallback)
    };
    SlaveMinerGlobals {
        short_scan: cells("SlaveMinerShortScan", defaults.short_scan),
        slave_scan: cells("SlaveMinerSlaveScan", defaults.slave_scan),
        long_scan: cells("SlaveMinerLongScan", defaults.long_scan),
        scan_correction: cells("SlaveMinerScanCorrection", defaults.scan_correction),
        kick_frame_delay: lookup
            .value("General", "SlaveMinerKickFrameDelay")
            .and_then(parse_i32_floor)
            .map(|v| v.max(0) as u32)
            .unwrap_or(defaults.kick_frame_delay),
    }
}

fn parse_paradrop(lookup: &SectionIndex<'_>) -> ParadropGlobals {
    let defaults = ParadropGlobals::default();
    let plane = clamp_name(
        lookup
            .value("General", "ParadropPlane")
            .unwrap_or("")
            .trim(),
    );
    ParadropGlobals {
        ally: parse_paradrop_squad(
            lookup.value("General", "AllyParaDropInf").unwrap_or(""),
            lookup.value("General", "AllyParaDropNum").unwrap_or(""),
        ),
        amer: parse_paradrop_squad(
            lookup.value("General", "AmerParaDropInf").unwrap_or(""),
            lookup.value("General", "AmerParaDropNum").unwrap_or(""),
        ),
        sov: parse_paradrop_squad(
            lookup.value("General", "SovParaDropInf").unwrap_or(""),
            lookup.value("General", "SovParaDropNum").unwrap_or(""),
        ),
        yuri: parse_paradrop_squad(
            lookup.value("General", "YuriParaDropInf").unwrap_or(""),
            lookup.value("General", "YuriParaDropNum").unwrap_or(""),
        ),
        plane: if plane.is_empty() {
            defaults.plane
        } else {
            plane
        },
        radius_leptons: lookup
            .value("General", "ParadropRadius")
            .and_then(super::parse_u32_clamped)
            .unwrap_or(defaults.radius_leptons),
        fall_speed: lookup
            .value("General", "ParachuteMaxFallRate")
            .and_then(parse_i32_floor)
            .filter(|rate| *rate < 0)
            .map_or(defaults.fall_speed, i32::unsigned_abs),
    }
}

fn parse_paradrop_squad(inf_raw: &str, num_raw: &str) -> Vec<ParadropEntry> {
    // Preserve paired indexes, including empty rows. Never shift a later
    // passenger count onto an earlier type after a malformed entry.
    inf_raw
        .split(',')
        .zip(num_raw.split(','))
        .filter_map(|(inf, n)| {
            let infantry = clamp_name(inf.trim());
            let count = super::parse_u32_clamped(n.trim())?;
            (!infantry.is_empty() && count > 0).then_some(ParadropEntry { infantry, count })
        })
        .collect()
}

fn parse_prism(lookup: &SectionIndex<'_>) -> PrismGlobals {
    let type_id = clamp_name(lookup.value("General", "PrismType").unwrap_or("").trim());
    let animated_fire = parse_bool(
        lookup.value(&type_id, "IsAnimDelayedFire").unwrap_or(""),
        false,
    );
    let fire_up = lookup
        .value(&type_id, "FireUp")
        .and_then(parse_u16_clamped)
        .filter(|ticks| *ticks != 0)
        .unwrap_or_else(|| {
            if animated_fire {
                lookup
                    .value(&type_id, "DelayedFireDelay")
                    .and_then(parse_u16_clamped)
                    .unwrap_or(0)
            } else {
                0
            }
        });
    PrismGlobals {
        type_id,
        fire_up,
        animated_fire,
        support_height: parse_u16_clamped(
            lookup.value("General", "PrismSupportHeight").unwrap_or(""),
        )
        .unwrap_or(0),
        support_max: parse_u16_clamped(lookup.value("General", "PrismSupportMax").unwrap_or(""))
            .unwrap_or(0),
        support_delay: lookup
            .value("General", "PrismSupportDelay")
            .and_then(parse_u16_clamped),
        support_duration: lookup
            .value("General", "PrismSupportDuration")
            .and_then(parse_u16_clamped),
        support_modifier_1000: parse_millipercent_u16(
            lookup
                .value("General", "PrismSupportModifier")
                .unwrap_or(""),
            1000,
            u16::MAX,
        ),
    }
}

/// Read the scalar in single precision before applying unit conversions.
fn single_precision_value(raw: &str) -> Option<f64> {
    let raw = raw.trim();
    if raw.len() > super::MAX_VALUE {
        return None;
    }
    let (number, scale) = raw
        .strip_suffix('%')
        .map_or((raw, 1.0), |n| (n.trim(), 0.01));
    let number = number.parse::<f32>().ok().filter(|n| n.is_finite())?;
    Some(f64::from(number) * scale)
}

fn minute_steps(raw: &str) -> Option<f64> {
    let minutes = single_precision_value(raw).filter(|n| *n >= 0.0)?;
    let per_minute = f64::from(rera21_sim::time::BASE_TICKS_PER_SECOND * 60);
    Some(minutes * per_minute)
}

/// The integral part sets the wrap point, but the full duration sets the phase.
fn hover_duration_ticks(raw: &str) -> u64 {
    (minute_steps(raw).unwrap_or_default() * (1_u64 << 32) as f64) as u64
}

fn parse_hover(lookup: &SectionIndex<'_>) -> HoverGlobals {
    HoverGlobals {
        gravity: trunc_u32_clamped(
            lookup.value("AudioVisual", "Gravity").unwrap_or(""),
            6,
            u32::from(u16::MAX),
        ),
        height_q16: parse_q16(lookup.value("General", "HoverHeight").unwrap_or(""), 0),
        dampen_q16: parse_q16(lookup.value("General", "HoverDampen").unwrap_or(""), 0),
        bob_ticks_q32: hover_duration_ticks(lookup.value("General", "HoverBob").unwrap_or("")),
        boost_q16: parse_q16(lookup.value("General", "HoverBoost").unwrap_or(""), 0),
        acceleration_ticks_q32: hover_duration_ticks(
            lookup.value("General", "HoverAcceleration").unwrap_or(""),
        ),
        brake_ticks_q32: hover_duration_ticks(lookup.value("General", "HoverBrake").unwrap_or("")),
    }
}

fn parse_crew(lookup: &SectionIndex<'_>) -> CrewGlobals {
    CrewGlobals {
        allied_crew: clamp_name(lookup.value("General", "AlliedCrew").unwrap_or("").trim()),
        soviet_crew: clamp_name(lookup.value("General", "SovietCrew").unwrap_or("").trim()),
        third_crew: clamp_name(lookup.value("General", "ThirdCrew").unwrap_or("").trim()),
        allied_survivor_divisor: parse_u16_clamped(
            lookup
                .value("General", "AlliedSurvivorDivisor")
                .unwrap_or(""),
        )
        .unwrap_or(0),
        soviet_survivor_divisor: parse_u16_clamped(
            lookup
                .value("General", "SovietSurvivorDivisor")
                .unwrap_or(""),
        )
        .unwrap_or(0),
        third_survivor_divisor: parse_u16_clamped(
            lookup
                .value("General", "ThirdSurvivorDivisor")
                .unwrap_or(""),
        )
        .unwrap_or(0),
        crew_escape: parse_millipercent_u16(
            lookup.value("General", "CrewEscape").unwrap_or(""),
            0,
            1000,
        ),
        survivor_rate_1000: parse_millipercent_u16(
            lookup.value("General", "SurvivorRate").unwrap_or(""),
            0,
            1000,
        ),
    }
}

/// Read only the attacker's five weights. The enemy-house bonus is global.
pub(super) fn type_threat(
    lookup: &SectionIndex<'_>,
    section: &str,
    defaults: ThreatGlobals,
) -> Option<ThreatGlobals> {
    let mut weights = defaults;
    for (key, raw) in lookup.get(section)? {
        let field = if key.eq_ignore_ascii_case("MyEffectivenessCoefficient") {
            &mut weights.my_effectiveness_q16
        } else if key.eq_ignore_ascii_case("TargetEffectivenessCoefficient") {
            &mut weights.target_effectiveness_q16
        } else if key.eq_ignore_ascii_case("TargetSpecialThreatCoefficient") {
            &mut weights.target_special_threat_q16
        } else if key.eq_ignore_ascii_case("TargetStrengthCoefficient") {
            &mut weights.target_strength_q16
        } else if key.eq_ignore_ascii_case("TargetDistanceCoefficient") {
            &mut weights.target_distance_q16
        } else {
            continue;
        };
        *field = parse_q16(raw, *field);
    }
    (weights != defaults).then_some(weights)
}

fn parse_threat(lookup: &SectionIndex<'_>) -> ThreatGlobals {
    ThreatGlobals {
        my_effectiveness_q16: parse_q16(
            lookup
                .value("General", "MyEffectivenessCoefficientDefault")
                .unwrap_or(""),
            0,
        ),
        target_effectiveness_q16: parse_q16(
            lookup
                .value("General", "TargetEffectivenessCoefficientDefault")
                .unwrap_or(""),
            0,
        ),
        target_special_threat_q16: parse_q16(
            lookup
                .value("General", "TargetSpecialThreatCoefficientDefault")
                .unwrap_or(""),
            0,
        ),
        target_strength_q16: parse_q16(
            lookup
                .value("General", "TargetStrengthCoefficientDefault")
                .unwrap_or(""),
            0,
        ),
        target_distance_q16: parse_q16(
            lookup
                .value("General", "TargetDistanceCoefficientDefault")
                .unwrap_or(""),
            0,
        ),
        enemy_house_bonus_q16: parse_q16(
            lookup
                .value("General", "EnemyHouseThreatBonus")
                .unwrap_or(""),
            0,
        ),
    }
}

fn parse_lightning(lookup: &SectionIndex<'_>) -> LightningGlobals {
    LightningGlobals {
        deferment: parse_u16_clamped(lookup.value("General", "LightningDeferment").unwrap_or(""))
            .unwrap_or(0),
        damage: parse_i32_floor(lookup.value("General", "LightningDamage").unwrap_or(""))
            .unwrap_or(0),
        duration: parse_u16_clamped(
            lookup
                .value("General", "LightningStormDuration")
                .unwrap_or(""),
        )
        .unwrap_or(0),
        warhead: clamp_name(
            lookup
                .value("General", "LightningWarhead")
                .unwrap_or("")
                .trim(),
        ),
        hit_delay: parse_u16_clamped(lookup.value("General", "LightningHitDelay").unwrap_or(""))
            .unwrap_or(0),
        scatter_delay: parse_u16_clamped(
            lookup
                .value("General", "LightningScatterDelay")
                .unwrap_or(""),
        )
        .unwrap_or(0),
        cell_spread: parse_u16_clamped(
            lookup.value("General", "LightningCellSpread").unwrap_or(""),
        )
        .unwrap_or(0),
        separation: parse_u16_clamped(lookup.value("General", "LightningSeparation").unwrap_or(""))
            .unwrap_or(0),
    }
}

fn parse_radar(lookup: &SectionIndex<'_>) -> RadarGlobals {
    RadarGlobals {
        suppression_distances: parse_u16_list(
            lookup
                .value("General", "RadarEventSuppressionDistances")
                .unwrap_or(""),
        ),
        visibility_durations: parse_u16_list(
            lookup
                .value("General", "RadarEventVisibilityDurations")
                .unwrap_or(""),
        ),
        durations: parse_u16_list(lookup.value("General", "RadarEventDurations").unwrap_or("")),
        flash_frame_time: parse_u16_clamped(
            lookup.value("General", "FlashFrameTime").unwrap_or(""),
        )
        .unwrap_or(0),
        combat_flash_time: parse_u16_clamped(
            lookup
                .value("General", "RadarCombatFlashTime")
                .unwrap_or(""),
        )
        .unwrap_or(0),
        event_min_radius_q16: parse_q16(
            lookup.value("General", "RadarEventMinRadius").unwrap_or(""),
            0,
        ),
        event_speed_q16: parse_q16(lookup.value("General", "RadarEventSpeed").unwrap_or(""), 0),
        event_rotation_speed_q16: parse_q16(
            lookup
                .value("General", "RadarEventRotationSpeed")
                .unwrap_or(""),
            0,
        ),
        event_color_speed_q16: parse_q16(
            lookup
                .value("General", "RadarEventColorSpeed")
                .unwrap_or(""),
            0,
        ),
    }
}

fn parse_audio_visual(lookup: &SectionIndex<'_>) -> AudioVisualGlobals {
    let mut av = AudioVisualGlobals::default();
    if let Some(minutes) = lookup
        .value("AudioVisual", "SavourDelay")
        .and_then(parse_number)
        .filter(|v| *v >= 0.0)
    {
        av.savour_ticks = (minutes * 900.0) as u32;
    }
    if let Some(minutes) = lookup
        .value("AudioVisual", "IdleActionFrequency")
        .and_then(parse_number)
        .filter(|v| *v >= 0.0)
    {
        av.idle_period_q16 = (minutes * 900.0 * 65_536.0).round() as u32;
    }
    av.pose_dir = lookup
        .value("AudioVisual", "PoseDir")
        .and_then(|v| v.trim().parse::<i32>().ok())
        .unwrap_or_default() as u8;
    av.ally_reveal = parse_bool(
        lookup.value("AudioVisual", "AllyReveal").unwrap_or(""),
        av.ally_reveal,
    );
    let rate = parse_milli_scale(
        lookup
            .value("AudioVisual", "AmbientChangeRate")
            .or_else(|| lookup.value("General", "AmbientChangeRate"))
            .unwrap_or(""),
        100,
    );
    let step = parse_milli_scale(
        lookup
            .value("AudioVisual", "AmbientChangeStep")
            .or_else(|| lookup.value("General", "AmbientChangeStep"))
            .unwrap_or(""),
        10,
    );
    av.ambient_change_rate_1000 = rate.max(1);
    av.ambient_change_step_1000 = step.max(1);
    av
}

impl MineralGlobals {
    const CLASSIC_SCAN: (&str, [&str; 2]) = ("AI", ["TiberiumNearScan", "TiberiumFarScan"]);
    const EXPANSION_SCAN: (&str, [&str; 2]) =
        ("General", ["TiberiumShortScan", "TiberiumLongScan"]);

    /// A map reload can leave a previously loaded distance unchanged.
    pub fn inherits_scan(key: &str, raw: &str) -> bool {
        [Self::CLASSIC_SCAN, Self::EXPANSION_SCAN]
            .iter()
            .any(|(_, keys)| keys.iter().any(|k| k.eq_ignore_ascii_case(key)))
            && scan_cells(raw).is_none()
    }
}

fn scan_cells(raw: &str) -> Option<u16> {
    if raw.trim().is_empty() {
        return None;
    }
    // A supplied but nonnumeric distance disables the outer rings.
    let cells = single_precision_value(raw).unwrap_or(0.0);
    // Only whole cells reach the ring search. Conversion through 1/256
    // cell units and back truncates to the same integer. -1 inherits.
    (cells != -1.0).then_some(cells as u16)
}

fn parse_mineral(lookup: &SectionIndex<'_>) -> MineralGlobals {
    let mut m = MineralGlobals::default();
    let (section, [near, far]) = if lookup.base_game {
        MineralGlobals::CLASSIC_SCAN
    } else {
        MineralGlobals::EXPANSION_SCAN
    };
    let scan = |key| lookup.value(section, key).and_then(scan_cells);
    m.short_scan = scan(near).unwrap_or(m.short_scan);
    m.long_scan = scan(far).unwrap_or(m.long_scan);
    m.tiberium_grows = parse_bool(
        lookup.value("General", "TiberiumGrows").unwrap_or("yes"),
        true,
    );
    m.tiberium_spreads = parse_bool(
        lookup.value("General", "TiberiumSpreads").unwrap_or("yes"),
        true,
    );
    m.growth_rate_ticks =
        parse_nonneg_minutes_ticks_900(lookup.value("General", "GrowthRate").unwrap_or(""))
            .unwrap_or(0);
    // Riparius.Growth is the classic per-type pulse; fall back to GrowthRate ticks, then 300.
    let riparius = trunc_u32_clamped(
        lookup.value("Riparius", "Growth").unwrap_or(""),
        0,
        1_000_000,
    );
    m.pulse_ticks = if riparius > 0 {
        riparius
    } else if m.growth_rate_ticks > 0 {
        m.growth_rate_ticks
    } else {
        DEFAULT_MINERAL_PULSE_TICKS
    };
    m
}

/// `[Radiation]` → milliscale factors (0.2 → 200) and delay / cap knobs.
pub(super) fn parse_radiation(lookup: &SectionIndex<'_>) -> RadiationGlobals {
    let mut r = RadiationGlobals::default();
    r.color = parse_rad_color(lookup.value("Radiation", "RadColor").unwrap_or(""));
    r.duration_multiple = parse_u16_clamped(
        lookup
            .value("Radiation", "RadDurationMultiple")
            .unwrap_or(""),
    )
    .unwrap_or(r.duration_multiple)
    .max(1);
    r.application_delay = parse_u16_clamped(
        lookup
            .value("Radiation", "RadApplicationDelay")
            .unwrap_or(""),
    )
    .unwrap_or(r.application_delay);
    r.level_max = parse_u16_clamped(lookup.value("Radiation", "RadLevelMax").unwrap_or(""))
        .unwrap_or(r.level_max);
    r.level_delay = parse_u16_clamped(lookup.value("Radiation", "RadLevelDelay").unwrap_or(""))
        .unwrap_or(r.level_delay);
    r.light_delay = parse_u16_clamped(lookup.value("Radiation", "RadLightDelay").unwrap_or(""))
        .unwrap_or(r.light_delay);
    r.level_factor_1000 = parse_factor_1000(
        lookup.value("Radiation", "RadLevelFactor").unwrap_or(""),
        r.level_factor_1000,
    );
    r.light_factor_1000 = parse_factor_1000(
        lookup.value("Radiation", "RadLightFactor").unwrap_or(""),
        r.light_factor_1000,
    );
    r.tint_factor_1000 = parse_factor_1000(
        lookup.value("Radiation", "RadTintFactor").unwrap_or(""),
        r.tint_factor_1000,
    );
    r.site_warhead = clamp_name(
        lookup
            .value("Radiation", "RadSiteWarhead")
            .unwrap_or("")
            .trim(),
    );
    r
}

/// Float factor → milliscale u16 (1.0 → 1000, 0.2 → 200). Empty → `default`.
fn parse_factor_1000(raw: &str, default: u16) -> u16 {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return default;
    }
    match parse_number(trimmed) {
        Some(n) if n.is_finite() && n > 0.0 => {
            let v = (n * 1000.0).trunc() as i64;
            v.clamp(1, i64::from(u16::MAX)) as u16
        }
        Some(n) if n.is_finite() && n <= 0.0 => 0,
        _ => default,
    }
}

fn parse_mutation(lookup: &SectionIndex<'_>) -> MutationGlobals {
    let anim = parse_list(lookup.value("General", "AnimToInfantry").unwrap_or(""));
    let brute = anim
        .first()
        .cloned()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "BRUTE".to_string());
    let duration = trunc_u32_clamped(
        lookup.value("General", "MutationDuration").unwrap_or(""),
        DEFAULT_MUTATION_DURATION_TICKS,
        1_000_000,
    )
    .max(1);
    MutationGlobals {
        anim_to_infantry: anim,
        brute,
        mutate_explosion: parse_bool(
            lookup.value("General", "MutateExplosion").unwrap_or(""),
            false,
        ),
        duration_ticks: duration,
    }
}

/// Float / percent → milliscale u16 (1.0 → 1000). Empty → `default`.
fn parse_milli_scale(raw: &str, default: u16) -> u16 {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return default;
    }
    match parse_number(trimmed) {
        Some(n) if n.is_finite() && n >= 0.0 => {
            let v = (n * 1000.0).trunc() as i64;
            v.clamp(0, i64::from(u16::MAX)) as u16
        }
        _ => default,
    }
}

fn parse_u16_list(raw: &str) -> Vec<u16> {
    let mut out = Vec::new();
    for part in raw.split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(v) = parse_u16_clamped(trimmed) {
            out.push(v);
        }
    }
    out
}

fn parse_q16(raw: &str, default: i64) -> i64 {
    match parse_number(raw) {
        Some(n) if n.is_finite() => {
            let scaled = n * 65536.0;
            if !scaled.is_finite() {
                default
            } else {
                scaled.trunc() as i64
            }
        }
        _ => default,
    }
}

fn parse_millipercent_u16(raw: &str, default: u16, max: u16) -> u16 {
    match parse_millipercent(raw) {
        Some(v) if v >= 0 => v.min(i32::from(max)) as u16,
        Some(_) => 0,
        None => default,
    }
}

fn trunc_u32_clamped(raw: &str, default: u32, max: u32) -> u32 {
    match parse_number(raw) {
        None => default,
        Some(n) if !n.is_finite() => default,
        Some(n) => {
            let v = n.trunc() as i64;
            if v < 0 {
                default
            } else if v > i64::from(max) {
                max
            } else {
                v as u32
            }
        }
    }
}

fn trunc_i32_clamped(raw: &str, default: i32, max: i32) -> i32 {
    match parse_number(raw) {
        None => default,
        Some(n) if !n.is_finite() => default,
        Some(n) => {
            let v = n.trunc() as i64;
            v.clamp(0, i64::from(max)) as i32
        }
    }
}

#[cfg(test)]
mod tests;
