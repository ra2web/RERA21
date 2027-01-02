//! Built-in RTS data. Local archive requirements are separate from CDN policy.
use super::{Catalog, GameModule, Profile};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Economy {
    Classic,
    StockResources,
}

/// Per-profile opening defaults: map overlay, seats, budget, local pause.
///
/// Platform `gameOpts` still carries `mapId` + `seed` at the match boundary;
/// these knobs freeze classic-rts policy once a profile is selected so the
/// session does not branch on profile id strings in the hot path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpeningDefaults {
    /// Default skirmish credits when the host omits a budget.
    pub default_credits: u32,
    /// Inclusive credit cap (match StartRequest / opening plan).
    pub max_credits: u32,
    /// Default escort / mobile count (`0..=max_unit_count`).
    pub default_unit_count: u32,
    pub max_unit_count: u32,
    /// Human + computer seats (desktop lobby rows).
    pub max_seats: u8,
    /// Multiplayer country rows available for random country draws.
    pub country_count: u8,
    /// Multiplayer color slots (normally 8).
    pub color_count: u8,
    /// Whether map INI sections may overlay base rules after load.
    pub map_rules_overlay: bool,
    /// Local / test pause + single-step. Online sessions keep this false.
    pub allow_pause: bool,
}

impl Default for OpeningDefaults {
    fn default() -> Self {
        Self {
            default_credits: 10_000,
            max_credits: u32::MAX,
            default_unit_count: 10,
            max_unit_count: u32::MAX,
            max_seats: crate::seats::CLASSIC_MAX_SEATS as u8,
            country_count: 10,
            color_count: crate::seats::CLASSIC_COLORS as u8,
            map_rules_overlay: true,
            allow_pause: true,
        }
    }
}

impl OpeningDefaults {
    /// Validate a platform / lobby map id (1..=128 UTF-8, no controls / trim).
    pub fn validate_map_id(self, map_id: &str) -> bool {
        !map_id.is_empty()
            && map_id.len() <= 128
            && map_id.trim() == map_id
            && !map_id.contains(char::is_control)
    }

    /// Credits within `[0, max_credits]`.
    pub fn validate_credits(self, credits: u32) -> bool {
        credits <= self.max_credits
    }

    /// Unit count within `[0, max_unit_count]`.
    pub fn validate_unit_count(self, unit_count: u32) -> bool {
        unit_count <= self.max_unit_count
    }

    /// Seat country index: `0..country_count` or the random sentinel `country_count`.
    pub fn validate_country(self, country: u8) -> bool {
        country <= self.country_count
    }

    /// Seat color: `0..color_count` or the random sentinel `color_count`.
    pub fn validate_color(self, color: u8) -> bool {
        color <= self.color_count
    }

    /// Clamp credits into policy range.
    pub fn clamp_credits(self, credits: u32) -> u32 {
        credits.min(self.max_credits)
    }

    /// Clamp unit count into policy range.
    pub fn clamp_unit_count(self, unit_count: u32) -> u32 {
        unit_count.min(self.max_unit_count)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassicRts {
    pub rules: &'static str,
    pub art: &'static str,
    pub ai: &'static str,
    pub map_extensions: &'static [&'static str],
    /// Map theater name and the associated tile definitions.
    pub theaters: &'static [(&'static str, &'static str)],
    pub required_local_archives: &'static [&'static str],
    /// Promote these only when already present, highest priority first.
    pub prefer_local_archives: &'static [&'static str],
    pub economy: Economy,
    /// YR-style garrison admission (construction ready + center playable).
    /// Independent of [`Economy`]; RA2 keeps the looser CanBeOccupiedBy path.
    pub strict_garrison: bool,
    /// Armed vehicles can request service only from their own house.
    pub owner_only_depots: bool,
    /// A pad aircraft expends its ammunition on an individual release rather
    /// than on the entire configured weapon burst.
    pub aircraft_single_round: bool,
    /// Classify a pair as defensive only if both team definitions are defensive.
    pub require_both_defense_teams: bool,
    /// Campaign event 59 also observes units flying through a marked cell.
    pub extended_cell_entry: bool,
    /// Mission triggers can create a building at a waypoint (action 125).
    pub scripted_construction: bool,
    /// Mission triggers can transfer a house's mobile units to a waypoint.
    pub scripted_teleport: bool,
    /// Mission triggers can highlight buildings belonging to one house (action 131).
    pub scripted_building_flash: bool,
    /// Keep units engaged in facility entry, siphoning, bunkering or a lift out of teams.
    pub exclude_engaged_recruits: bool,
    /// Campaign houses can choose the next product on every simulation step.
    pub continuous_production: bool,
    /// Rules section that binds the canopy animation for a paradrop passenger.
    pub parachute_section: &'static str,
    /// Section that supplies the ordered building damage animation list.
    pub damage_fire_section: &'static str,
    /// The animation changes section between games. Its chance stays in AudioVisual.
    pub ore_twinkle_section: &'static str,
    /// Opening / lobby policy for this classic-rts profile.
    pub opening: OpeningDefaults,
}

impl GameModule for ClassicRts {
    fn key(&self) -> &'static str {
        "classic-rts"
    }
}

impl ClassicRts {
    pub fn supports_extension(&self, extension: &str) -> bool {
        self.map_extensions
            .iter()
            .any(|x| x.eq_ignore_ascii_case(extension))
    }

    pub fn theater_ini(&self, theater: &str) -> Option<&'static str> {
        self.theaters
            .iter()
            .find_map(|&(key, path)| key.eq_ignore_ascii_case(theater).then_some(path))
    }
}

const RA2_OPENING: OpeningDefaults = OpeningDefaults {
    default_credits: 10_000,
    max_credits: u32::MAX,
    default_unit_count: 10,
    max_unit_count: u32::MAX,
    max_seats: crate::seats::CLASSIC_MAX_SEATS as u8,
    country_count: 9,
    color_count: crate::seats::CLASSIC_COLORS as u8,
    map_rules_overlay: true,
    allow_pause: true,
};

const YURI_OPENING: OpeningDefaults = OpeningDefaults {
    default_credits: 10_000,
    max_credits: u32::MAX,
    default_unit_count: 10,
    max_unit_count: u32::MAX,
    max_seats: crate::seats::CLASSIC_MAX_SEATS as u8,
    // America..Yuri inclusive → 10 countries; random sentinel = 10.
    country_count: 10,
    color_count: crate::seats::CLASSIC_COLORS as u8,
    map_rules_overlay: true,
    allow_pause: true,
};

pub const RA2: Profile<ClassicRts> = Profile {
    id: "ra2",
    name: "Red Alert 2",
    revision: 1,
    module: ClassicRts {
        rules: "rules.ini",
        art: "art.ini",
        ai: "ai.ini",
        map_extensions: &["mpr", "map"],
        theaters: &[
            ("temperate", "temperat.ini"),
            ("snow", "snow.ini"),
            ("urban", "urban.ini"),
        ],
        required_local_archives: &["language.mix", "ra2.mix", "multi.mix"],
        prefer_local_archives: &[],
        economy: Economy::Classic,
        strict_garrison: false,
        owner_only_depots: false,
        aircraft_single_round: true,
        require_both_defense_teams: true,
        extended_cell_entry: false,
        scripted_construction: false,
        scripted_teleport: false,
        scripted_building_flash: false,
        exclude_engaged_recruits: false,
        continuous_production: true,
        parachute_section: "AudioVisual",
        damage_fire_section: "AudioVisual",
        ore_twinkle_section: "AudioVisual",
        opening: RA2_OPENING,
    },
};

pub const YURI: Profile<ClassicRts> = Profile {
    id: "yuri",
    name: "Yuri's Revenge",
    revision: 1,
    module: ClassicRts {
        rules: "rulesmd.ini",
        art: "artmd.ini",
        ai: "aimd.ini",
        map_extensions: &["mpr", "map", "yrm"],
        theaters: &[
            ("temperate", "temperatmd.ini"),
            ("snow", "snowmd.ini"),
            ("urban", "urbanmd.ini"),
            ("newurban", "urbannmd.ini"),
            ("desert", "desertmd.ini"),
            ("lunar", "lunarmd.ini"),
        ],
        required_local_archives: &["langmd.mix", "ra2md.mix", "multimd.mix"],
        prefer_local_archives: &["expandmd01.mix", "localmd.mix", "loadmd.mix"],
        economy: Economy::StockResources,
        strict_garrison: true,
        owner_only_depots: true,
        aircraft_single_round: false,
        require_both_defense_teams: false,
        extended_cell_entry: true,
        scripted_construction: true,
        scripted_teleport: true,
        scripted_building_flash: true,
        exclude_engaged_recruits: true,
        continuous_production: false,
        parachute_section: "General",
        damage_fire_section: "General",
        ore_twinkle_section: "General",
        opening: YURI_OPENING,
    },
};

/// Story discs reuse film names for unrelated scenes in the two games.
/// Language packs and add-ons can still supply shared media.
pub const MOVIE_PACKS: &[&str] = &["movies01.mix", "movies02.mix", "movmd03.mix"];

/// Expansion archives have an MD suffix, optionally followed by a disc number.
pub fn is_md_pack(name: &str) -> bool {
    name.to_ascii_lowercase()
        .strip_suffix(".mix")
        .is_some_and(|stem| {
            stem.trim_end_matches(|c: char| c.is_ascii_digit())
                .ends_with("md")
        })
}

pub fn builtins() -> Catalog<'static, ClassicRts> {
    Catalog::new(&[RA2, YURI]).expect("built-in profile definitions must be valid")
}

#[cfg(test)]
mod tests {
    use super::{Economy, OpeningDefaults, builtins};

    #[test]
    fn strict_garrison_is_profile_flag_not_economy() {
        let games = builtins();
        let ra2 = games.resolve("ra2").unwrap();
        let yuri = games.resolve("yuri").unwrap();
        assert!(!ra2.module.strict_garrison);
        assert!(yuri.module.strict_garrison);
        // Profiles keep independent economy choices; do not infer from economy.
        assert_eq!(ra2.module.economy, Economy::Classic);
        assert_eq!(yuri.module.economy, Economy::StockResources);
    }

    #[test]
    fn opening_defaults_cover_map_seats_budget_pause() {
        let games = builtins();
        let ra2 = games.resolve("ra2").unwrap();
        let yuri = games.resolve("yuri").unwrap();

        assert!(ra2.module.opening.map_rules_overlay);
        assert!(yuri.module.opening.map_rules_overlay);
        assert!(ra2.module.opening.allow_pause);
        assert_eq!(ra2.module.opening.max_seats, 8);
        assert_eq!(ra2.module.opening.default_credits, 10_000);
        assert!(ra2.module.opening.validate_map_id("synthetic"));
        assert!(!ra2.module.opening.validate_map_id(""));
        assert!(!ra2.module.opening.validate_map_id(" bad"));
        assert!(ra2.module.opening.validate_credits(10_000));
        assert!(ra2.module.opening.validate_credits(100_001));
        assert_eq!(ra2.module.opening.clamp_unit_count(512), 512);
        let custom = OpeningDefaults {
            max_unit_count: 10,
            ..ra2.module.opening
        };
        assert_eq!(custom.clamp_unit_count(99), 10);

        assert_eq!(yuri.module.opening.country_count, 10);
        assert_eq!(ra2.module.opening.country_count, 9);

        let d = OpeningDefaults::default();
        assert!(d.validate_country(d.country_count));
        assert!(d.validate_color(d.color_count));
    }
}
