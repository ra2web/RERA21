//! Resolve map entries and terrain animation flags against one ordered catalogue.
use super::{Ini, Library, Sections, Terrain};
use rera21_assets::shp::Shp;
use rera21_match::battle::{FieldSmudge, GroundEffect, GroundMarks};

fn yes(value: &str) -> bool {
    matches!(value.trim(), "1")
        || ["yes", "true"]
            .iter()
            .any(|s| s.eq_ignore_ascii_case(value.trim()))
}

/// Playback time for a single impact. The first object visit is handled by
/// the simulation. Only the SHP frame directory is needed at scenario load.
pub(super) fn power_art(lib: &Library, art: &Ini, name: &str) -> (u32, u32, u16) {
    let stem = art.get(name, "Image").unwrap_or(name).trim();
    let Ok(bytes) = lib.read(&format!("{}.shp", stem.to_ascii_lowercase())) else {
        return (0, 0, 0);
    };
    let Ok(shp) = Shp::parse(&bytes) else {
        return (0, 0, 0);
    };
    let (duration, step) = sequence_clock(art, name, shp.frame_count());
    (duration / step, step, shp.height as u16)
}

pub(super) fn death_sequence(
    art: &Ini,
    name: &str,
    frames: u32,
    step: u32,
) -> rera21_match::battle::DeathSequence {
    let value = |key| {
        art.get(name, key)
            .and_then(|v| v.trim().parse::<u32>().ok())
    };
    let first = value("Start").unwrap_or(0);
    let relative = |key, default| value(key).map_or(default, |i| i.saturating_sub(first));
    rera21_match::battle::DeathSequence::new(
        frames,
        step,
        relative("LoopStart", 0),
        relative("LoopEnd", frames),
        value("LoopCount").unwrap_or(1),
    )
}

pub(super) fn animation_ticks(lib: &Library, art: &Ini, name: &str) -> u32 {
    animation_clock(lib, art, name).0
}

/// Total playable ticks and the time between frame changes.
pub(super) fn animation_clock(lib: &Library, art: &Ini, name: &str) -> (u32, u32) {
    let image = art.get(name, "Image").unwrap_or(name).trim();
    let file = format!("{}.shp", image.to_ascii_lowercase());
    let Ok(bytes) = lib.read(&file) else {
        return (0, 0);
    };
    let Ok(shp) = Shp::parse(&bytes) else {
        return (0, 0);
    };
    sequence_clock(art, name, shp.frame_count())
}

fn sequence_clock(art: &Ini, name: &str, frame_count: usize) -> (u32, u32) {
    let field = |key: &str| {
        art.get(name, key)
            .and_then(|v| v.trim().parse::<usize>().ok())
    };
    let first = field("Start").unwrap_or(0);
    let end = field("End")
        .filter(|&end| end > first)
        .unwrap_or(frame_count)
        .min(frame_count);
    // Each cel reloads a whole-step timer, matching the desktop impact clip.
    let rate = field("Rate").filter(|&rate| rate > 0).unwrap_or(900);
    let visits = (900 / rate).max(1);
    ((end.saturating_sub(first) * visits) as u32, visits as u32)
}

fn template(rules: &Ini, id: usize, name: &str) -> Option<FieldSmudge> {
    let dim = |key| {
        rules
            .get(name, key)
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(1)
            .max(1)
    };
    Some(FieldSmudge {
        x: 0,
        y: 0,
        kind: u16::try_from(id + 1).ok()?,
        width: dim("Width"),
        height: dim("Height"),
        crater: rules.get(name, "Crater").is_some_and(yes),
        burn: rules.get(name, "Burn").is_some_and(yes),
    })
}

pub(super) fn authored(
    map: &Ini,
    rules: &Ini,
    width: i32,
    height: i32,
) -> Vec<(i32, i32, u16, u8, u8, bool, bool)> {
    let Some(types) = rules.section("SmudgeTypes") else {
        return vec![];
    };
    map.section("Smudge")
        .unwrap_or_default()
        .iter()
        .filter_map(|(_, v)| {
            let mut parts = v.split(',').map(str::trim);
            let name = parts.next()?;
            let x = parts.next()?.parse::<i32>().ok()?;
            let y = parts.next()?.parse::<i32>().ok()?;
            let id = types
                .iter()
                .position(|(_, n)| n.trim().eq_ignore_ascii_case(name))?;
            let t = template(rules, id, name)?;
            (x >= 0
                && y >= 0
                && x <= width - i32::from(t.width)
                && y <= height - i32::from(t.height))
            .then_some((x, y, t.kind, t.width, t.height, t.crater, t.burn))
        })
        .collect()
}

pub(super) fn configure(
    lib: &Library,
    rules: &Ini,
    art: &Sections,
    bindings: &crate::art::LossArt,
    land: &Terrain,
    width: i32,
    height: i32,
) -> GroundMarks {
    let types = rules
        .section("SmudgeTypes")
        .unwrap_or_default()
        .iter()
        .enumerate()
        .filter_map(|(i, (_, name))| template(rules, i, name.trim()))
        .filter(|t| t.crater || t.burn)
        .collect::<Vec<_>>();
    if types.is_empty() {
        return GroundMarks::default();
    }
    let mut cells = vec![false; width as usize * height as usize];
    for t in &land.map.tiles {
        if t.rx >= 0
            && t.ry >= 0
            && t.rx < width
            && t.ry < height
            && land.accepts_impact_mark(t.rx, t.ry)
        {
            cells[(t.ry * width + t.rx) as usize] = true;
        }
    }
    let mut marks = GroundMarks::new(width as usize, cells, types);
    for (name, fields) in art {
        let mut e = GroundEffect::default();
        let mut image = name.as_str();
        let mut rate = 900u32;
        let mut start = 0usize;
        for (k, v) in fields {
            if k.eq_ignore_ascii_case("Image") {
                image = v.trim();
            } else if k.eq_ignore_ascii_case("Rate") {
                rate = v.trim().parse().ok().filter(|r| *r > 0).unwrap_or(900);
            } else if k.eq_ignore_ascii_case("Start") {
                start = v.trim().parse().unwrap_or(0);
            } else if k.eq_ignore_ascii_case("Crater") {
                e.crater = yes(v)
            } else if k.eq_ignore_ascii_case("Scorch") {
                e.scorch = yes(v)
            } else if k.eq_ignore_ascii_case("ForceBigCraters") {
                e.big = yes(v)
            }
        }
        if !e.crater && !e.scorch {
            continue;
        }
        // Read the middle frame header once. Canvas and opening flash
        // dimensions are not the explosion's footprint.
        let file = format!("{}.shp", image.to_ascii_lowercase());
        if let Ok(bytes) = lib.read(&file)
            && let Ok(shp) = Shp::parse(&bytes)
        {
            let middle = shp.frame_count() / 2;
            e.delay = (middle.saturating_sub(start) as u32 * 900).div_ceil(rate);
            if let Some((_, _, w, h)) = shp.frame_bounds(middle) {
                e.wide = w > 60 && h > 50;
            }
        }
        marks.animation(name, e);
    }
    for code in 3..=10 {
        if let Some(name) = crate::art::death_name(rules, lib.profile().animation_section(), code) {
            marks.infantry(code, name.trim());
        }
    }
    for list in ["VehicleTypes", "AircraftTypes", "BuildingTypes"] {
        for (_, id) in rules.section(list).unwrap_or_default() {
            let id = id.trim();
            let valid = |s: &str| {
                !s.is_empty()
                    && !s.eq_ignore_ascii_case("none")
                    && !s.eq_ignore_ascii_case("<none>")
            };
            if rules.get(id, "Explodes").is_some_and(yes)
                && rules
                    .get(id, "DeathWeapon")
                    .is_some_and(|s| valid(s.trim()))
            {
                continue;
            }
            if let Some(names) = rules.get(id, "Explosion") {
                let choices = names
                    .split(',')
                    .map(str::trim)
                    .filter(|s| valid(s))
                    .map(|s| if bindings.bound(s) { s } else { "" });
                marks.vehicle(id, choices);
            }
        }
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impact_lifetime_counts_only_playable_frames_and_whole_timer_reloads() {
        let art = Ini::parse(
            b"[Puff]\nNormalized=yes\n[Flash]\nImage=Flame\nStart=2\nEnd=7\nRate=400\n\
              [Short]\nStart=4\nEnd=100\nRate=225\n[Empty]\nStart=12\n\
              [Unset]\nEnd=0\nRate=0\n[Fast]\nRate=1800\n",
        )
        .unwrap();
        assert_eq!(sequence_clock(&art, "Puff", 12), (12, 1));
        assert_eq!(sequence_clock(&art, "Flash", 12), (10, 2));
        assert_eq!(sequence_clock(&art, "Short", 6), (8, 4));
        assert_eq!(sequence_clock(&art, "Empty", 12), (0, 1));
        assert_eq!(sequence_clock(&art, "Unset", 7), (7, 1));
        assert_eq!(sequence_clock(&art, "Fast", 4), (4, 1));
        assert_eq!(sequence_clock(&art, "NoSection", 14), (14, 1));
    }

    #[test]
    fn authored_types_keep_their_id_and_dimensions_without_name_guessing() {
        let rules=Ini::parse(b"[SmudgeTypes]\n1=CR1\n2=Custom\n3=Ash\n[Custom]\nWidth=2\nHeight=2\nCrater=yes\n[Ash]\nBurn=yes\n").unwrap();
        let map = Ini::parse(b"[Smudge]\n1=custom,4,4,0\n2=Ash,1,2\n3=Custom,9,9\n4=Unknown,1,1\n")
            .unwrap();
        assert_eq!(
            authored(&map, &rules, 10, 10),
            vec![(4, 4, 2, 2, 2, true, false), (1, 2, 3, 1, 1, false, true)]
        );
    }
}

#[cfg(test)]
mod death_clock_tests {
    use super::*;

    #[test]
    fn repeats_the_authored_interval_then_plays_the_remaining_frames_once() {
        let ini = Ini::parse(
            b"[Charge]\nLoopEnd=3\nLoopCount=5\n[Slow]\nStart=2\nLoopStart=3\nLoopEnd=5\nLoopCount=2\n",
        ).unwrap();
        let charge = death_sequence(&ini, "Charge", 15, 1);
        assert_eq!(charge.duration(), 27);
        let played: Vec<_> = (0..27).map(|t| charge.image_age(t)).collect();
        assert_eq!(&played[..15], &[0, 1, 2].repeat(5));
        assert!(played[15..].iter().copied().eq(3..15));
        assert_eq!(charge.image_age(27), 15);
        let slow = death_sequence(&ini, "Slow", 4, 2);
        assert_eq!(slow.duration(), 12);
        assert!(
            (0..12)
                .map(|t| slow.image_age(t) / 2)
                .eq([0, 0, 1, 1, 2, 2, 1, 1, 2, 2, 3, 3])
        );
    }
}
