//! Movement regions for individual orders and mixed task forces.
use rera21_sim::map::terrain::{IslandKey, SpeedClass, WallPass};

pub(crate) const LAND: u8 = 1;
const CRUSH: u8 = 1 << 1;
const BREAK: u8 = 1 << 2;
const TUNNEL: u8 = 1 << 3;
const WALK: u8 = 1 << 4;
const SEA: u8 = 1 << 5;
const BEACH: u8 = 1 << 6;

const CRUSHER: u8 = LAND | CRUSH;
pub(crate) const DESTROYER: u8 = CRUSHER | BREAK;
pub(crate) const AMPHIBIOUS: u8 = LAND | SEA | BEACH;
pub(crate) const FLY: u8 = DESTROYER | TUNNEL | WALK | SEA | BEACH;

pub(crate) fn capabilities(name: &str) -> u8 {
    const CLASSES: &[(&str, u8)] = &[
        ("Normal", LAND),
        ("Crusher", CRUSHER),
        ("Destroyer", DESTROYER),
        ("CrusherAll", DESTROYER),
        ("Amphibious", AMPHIBIOUS),
        ("AmphibiousCrusher", AMPHIBIOUS | CRUSHER),
        ("AmphibiousDestroyer", AMPHIBIOUS | DESTROYER | WALK),
        ("Subterannean", DESTROYER | TUNNEL),
        ("Infantry", LAND | WALK),
        ("InfantryDestroyer", DESTROYER | WALK),
        ("Fly", FLY),
        ("Water", SEA),
        ("WaterBeach", SEA | BEACH),
    ];
    CLASSES
        .iter()
        .find(|(key, _)| name.trim().eq_ignore_ascii_case(key))
        .map_or(0, |&(_, bits)| bits)
}

pub(crate) fn plane(bits: u8) -> IslandKey<WallPass> {
    let infantry = bits & WALK != 0 && bits != FLY;
    let speed = match bits {
        FLY => SpeedClass::Winged,
        SEA => SpeedClass::Float,
        _ if bits & SEA != 0 && bits & LAND == 0 => SpeedClass::FloatBeach,
        _ if bits & SEA != 0 => SpeedClass::Amphibious,
        _ if infantry => SpeedClass::Foot,
        _ if bits & CRUSH != 0 => SpeedClass::Track,
        _ => SpeedClass::Wheel,
    };
    let crush_walls = if bits & BREAK != 0 {
        WallPass::All
    } else if bits & CRUSH != 0 {
        WallPass::Crushable
    } else {
        WallPass::Blocked
    };
    IslandKey {
        speed,
        infantry,
        crush_walls,
    }
}
