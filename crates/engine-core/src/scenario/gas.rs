//! Resolve the animation and particle dictionaries once, before the first tick.
use super::{Ini, Library, smudges};
use rera21_match::battle::{GasEmitter, GasProfile};
use rera21_match::rules::Rules;

pub(super) fn bind(
    lib: &Library,
    rules: &Ini,
    art: &Ini,
    combat: &Rules,
) -> (Vec<GasProfile>, Vec<GasEmitter>) {
    profiles(
        rules,
        art,
        combat,
        lib.profile().animation_section(),
        |name| smudges::animation_ticks(lib, art, name),
    )
}

fn profiles(
    rules: &Ini,
    art: &Ini,
    combat: &Rules,
    animation_section: &str,
    duration: impl Fn(&str) -> u32,
) -> (Vec<GasProfile>, Vec<GasEmitter>) {
    let names: Vec<_> = rules
        .section("Particles")
        .unwrap_or_default()
        .iter()
        .map(|(_, name)| name.trim())
        .filter(|name| {
            rules
                .get(name, "BehavesLike")
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("Gas"))
        })
        .collect();
    let index = |name: &str| {
        let n = names
            .iter()
            .position(|s| s.eq_ignore_ascii_case(name.trim()))?;
        u16::try_from(n).ok()
    };
    let mut profiles = Vec::with_capacity(names.len());
    for &name in &names {
        let get = |key| rules.get(name, key).map(str::trim);
        let number = |key| get(key).and_then(|s| s.parse::<u16>().ok());
        let byte = |key| number(key).and_then(|x| u8::try_from(x).ok()).unwrap_or(0);
        let mut image = [0; 16];
        if let Some(stem) = get("Image").filter(|s| {
            s.len() <= image.len() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        }) {
            image[..stem.len()].copy_from_slice(stem.as_bytes());
        }
        let warhead = get("Warhead").and_then(|w| combat.warhead(w));
        let mut verses = [1000; 11];
        if let Some(wh) = warhead {
            for (dst, &v) in verses.iter_mut().zip(&wh.verses) {
                *dst = v;
            }
        }
        profiles.push(GasProfile {
            image,
            verses,
            start_frame: number("StartFrame").unwrap_or_default(),
            start_state: byte("StartStateAI"),
            end_state: byte("EndStateAI"),
            advance: byte("StateAIAdvance").max(1),
            delete_on_limit: get("DeleteOnStateLimit").is_some_and(|v| {
                v == "1" || v.eq_ignore_ascii_case("yes") || v.eq_ignore_ascii_case("true")
            }),
            lifetime: number("MaxEC").unwrap_or(1),
            damage: number("Damage").unwrap_or_default(),
            period: number("MaxDC").unwrap_or(1),
            poison: warhead.is_some_and(|w| w.poison),
            penetrates_bunker: warhead.is_some_and(|w| w.penetrates_bunker),
            prone_damage_1000: warhead.map(|w| w.prone_damage_1000),
            infantry_death: warhead.map_or(0, |w| w.infantry_death),
            next: get("NextParticle").and_then(index),
        });
    }
    let emitters = (3..=10)
        .filter_map(|code| {
            let animation = crate::art::death_name(rules, animation_section, code)?;
            let profile = index(art.get(animation, "SpawnsParticle")?)?;
            let count = art
                .get(animation, "NumParticles")?
                .trim()
                .parse::<u16>()
                .ok()?;
            let delay = duration(animation) / 2;
            (count != 0).then_some(GasEmitter {
                infantry_death: code,
                profile,
                count,
                delay,
            })
        })
        .collect();
    (profiles, emitters)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn death_animation_binds_its_gas_and_dissipation_by_name() {
        let rules = Ini::parse(
            b"[General]\nInfantryVirus=Swell\n[Particles]\n0=Puff\n1=Fade\n\
            [Puff]\nBehavesLike=Gas\nImage=Cloud\nWarhead=GasWH\nDamage=5\nMaxDC=30\n\
            MaxEC=1000\nNextParticle=Fade\n[Fade]\nBehavesLike=Gas\nMaxEC=50\nMaxDC=60\n",
        )
        .unwrap();
        let art = Ini::parse(b"[Swell]\nSpawnsParticle=Puff\nNumParticles=3\n").unwrap();
        let combat = Rules::new(&std::collections::BTreeMap::from([
            ("Warheads".into(), vec![("0".into(), "GasWH".into())]),
            (
                "GasWH".into(),
                vec![
                    ("Poison".into(), "yes".into()),
                    ("InfDeath".into(), "8".into()),
                ],
            ),
        ]));
        let (particles, emitters) = profiles(&rules, &art, &combat, "General", |_| 36);
        assert_eq!(
            emitters,
            [GasEmitter {
                infantry_death: 8,
                profile: 0,
                count: 3,
                delay: 18
            }]
        );
        assert_eq!(particles[0].next, Some(1));
        assert_eq!(particles[0].infantry_death, 8);
        assert!(particles[0].poison);
        assert_eq!((particles[1].period, particles[1].lifetime), (60, 50));
    }
}
