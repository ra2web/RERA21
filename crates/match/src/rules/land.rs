use super::{SectionIndex, parse_millipercent};
use rera21_sim::map::terrain::{LandKind, LandSpeeds, SpeedClass};

pub(crate) const LAND_SECTIONS: [(&str, LandKind); 11] = [
    ("Clear", LandKind::Clear),
    ("Road", LandKind::Road),
    ("Rock", LandKind::Rock),
    ("Beach", LandKind::Beach),
    ("Rough", LandKind::Rough),
    ("Railroad", LandKind::Railroad),
    ("Weeds", LandKind::Weeds),
    ("Water", LandKind::Water),
    ("Wall", LandKind::Wall),
    ("Tiberium", LandKind::Tiberium),
    ("Cliff", LandKind::Cliff),
];

/// Translate terrain bytes through the same land table as movement.
pub fn buildable_terrain(mut enabled: impl FnMut(&str) -> bool) -> [bool; 256] {
    let mut buildable = [false; LAND_SECTIONS.len()];
    for (section, land) in LAND_SECTIONS {
        buildable[land as usize] = enabled(section);
    }
    core::array::from_fn(|byte| buildable[LandKind::from_terrain_byte(byte as u8) as usize])
}

const CLASSES: [(&str, SpeedClass); 8] = [
    ("Foot", SpeedClass::Foot),
    ("Track", SpeedClass::Track),
    ("Wheel", SpeedClass::Wheel),
    ("Hover", SpeedClass::Hover),
    ("Float", SpeedClass::Float),
    ("FloatBeach", SpeedClass::FloatBeach),
    ("Amphibious", SpeedClass::Amphibious),
    ("Winged", SpeedClass::Winged),
];

pub(super) fn speed_class(value: &str) -> Option<SpeedClass> {
    let value = value.trim();
    CLASSES
        .iter()
        .find_map(|(name, class)| name.eq_ignore_ascii_case(value).then_some(*class))
}

pub(super) fn read(lookup: &SectionIndex<'_>) -> LandSpeeds {
    let mut speeds = LandSpeeds::default();
    let rate = |section, key| {
        lookup
            .value(section, key)
            .and_then(parse_millipercent)
            .and_then(|v| u16::try_from(v).ok())
    };
    for (key, factor) in [
        ("TrackedUphill", &mut speeds.tracked_uphill),
        ("TrackedDownhill", &mut speeds.tracked_downhill),
        ("WheeledUphill", &mut speeds.wheeled_uphill),
        ("WheeledDownhill", &mut speeds.wheeled_downhill),
    ] {
        if let Some(value) = rate("General", key) {
            *factor = value;
        }
    }
    for (section, land) in LAND_SECTIONS {
        for (key, class) in CLASSES {
            if let Some(value) = rate(section, key) {
                speeds.set(land, class, value);
            }
        }
    }
    speeds
}
