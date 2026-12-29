use super::*;
use crate::rules::Rules;
use rera21_sim::battle::Battle;
use std::collections::BTreeMap;

fn storm(general: &[(&str, &str)]) -> WeatherGlobals {
    let entries: Vec<_> = general
        .iter()
        .map(|&(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
    WeatherGlobals::read(&entries)
}

#[test]
fn strike_is_consumed_once_before_object_visits_and_dispatches_sound_with_the_bolt() {
    use rera21_sim::battle::CombatVisualKind;
    let g = WeatherGlobals {
        cloud_ticks: vec![6],
        strike_ticks: vec![2],
        bolt_count: 1,
        bolt_ticks: vec![4],
        sound_count: 1,
        explosion_ticks: 6,
        ..Default::default()
    };
    let rules = Rules::new(&BTreeMap::new());
    let mut battle = Battle::new(4, 4, vec![], vec![false; 16]);
    battle.set_campaign(true);
    let mut clouds = Clouds::default();
    clouds.spawn(0, 2, 2, &g, &mut battle);
    for step in 1..=6 {
        battle.tick_with_environment(|b| clouds.discharge(b, &rules, &g, 0));
        let phases: Vec<_> = battle
            .combat_visuals()
            .iter()
            .filter_map(|event| {
                if let CombatVisualKind::Power(phase) = event.kind {
                    Some(phase)
                } else {
                    None
                }
            })
            .collect();
        if step == 4 {
            let [
                PowerPhase::StormBolt {
                    variant: Some(0),
                    sound: Some(0),
                    animation: bolt,
                },
                PowerPhase::StormImpact { animation: hit },
            ] = phases[..]
            else {
                panic!("unexpected strike events {phases:?}");
            };
            assert!(bolt > 0 && hit > bolt);
            assert_eq!(battle.impact_age(bolt), Some(0));
            assert_eq!(battle.impact_age(hit), Some(0));
        } else {
            assert!(phases.is_empty());
        }
    }
}

#[test]
fn warning_edges_follow_countdown_without_affecting_the_storm() {
    use rera21_sim::battle::CombatVisualKind;
    fn phases(delay: u32, print_text: bool) -> Vec<(u32, PowerPhase)> {
        let weather = WeatherGlobals {
            deferment: delay,
            print_text,
            duration: 10,
            hit_delay: u32::MAX,
            ..Default::default()
        };
        let mut fx = LightningEffect::new(0, 2, 2, &weather);
        let clouds = Clouds::default();
        let mut battle = Battle::new(4, 4, vec![], vec![false; 16]);
        let mut seen = Vec::new();
        for step in 1..=delay + 2 {
            battle.tick();
            fx.tick(&mut battle, &weather, &clouds);
            assert_eq!(fx.visible(), step > delay);
            for event in battle.combat_visuals() {
                if let CombatVisualKind::Power(phase) = event.kind {
                    seen.push((event.tick, phase));
                }
            }
        }
        seen
    }
    use PowerPhase::{StormApproaching, StormStart};
    assert_eq!(
        phases(250, true),
        [(26, StormApproaching), (251, StormStart)]
    );
    assert_eq!(
        phases(451, true),
        [
            (2, StormApproaching),
            (227, StormApproaching),
            (452, StormStart)
        ]
    );
    assert_eq!(phases(225, true), [(226, StormStart)]);
    assert_eq!(phases(0, true), [(1, StormStart)]);
    assert!(phases(250, false).is_empty());
}

fn step_weather(
    battle: &mut Battle,
    rules: &Rules,
    g: &WeatherGlobals,
    fx: &mut LightningEffect,
    clouds: &mut Clouds,
) -> bool {
    battle.tick_with_environment(|b| {
        clouds.discharge(b, rules, g, fx.side);
        fx.generate(b, g, clouds);
    });
    clouds.expire(battle);
    fx.tick(battle, g, clouds)
}

#[test]
fn lighting_waits_for_manifest_not_deferment() {
    let g = storm(&[
        ("LightningDeferment", "3"),
        ("LightningStormDuration", "5"),
        ("LightningDamage", "10"),
        ("LightningHitDelay", "2"),
        ("LightningScatterDelay", "4"),
        ("LightningCellSpread", "2"),
        ("LightningSeparation", "1"),
    ]);
    let mut fx = LightningEffect::new(0, 2, 2, &g);
    assert!(!fx.visible(), "approaching must not tint the sky");
    let blocked = vec![false; 16];
    let mut battle = Battle::new(4, 4, vec![], blocked);
    let rules = Rules::new(&BTreeMap::new());
    let mut clouds = Clouds::default();
    assert!(!fx.tick(&mut battle, &g, &clouds)); // 3→2
    assert!(!fx.visible());
    assert!(!fx.tick(&mut battle, &g, &clouds)); // 2→1
    assert!(!fx.visible());
    assert!(!fx.tick(&mut battle, &g, &clouds)); // 1→0
    assert!(!fx.visible(), "still approaching at zero deferment");
    assert!(!fx.tick(&mut battle, &g, &clouds)); // → manifest
    assert!(fx.visible(), "manifest starts ion sky profile");
    battle.set_campaign(true);
    assert!(clouds.live.is_empty());
    assert!(!step_weather(&mut battle, &rules, &g, &mut fx, &mut clouds));
    let cloud = clouds.live[0].animation;
    assert_eq!(battle.impact_age(cloud), Some(0));
    for _ in 1..DEFAULT_CLOUD_TICKS {
        assert!(!step_weather(&mut battle, &rules, &g, &mut fx, &mut clouds));
    }
    assert!(battle.impact_age(cloud).is_some());
    assert!(fx.visible());
    assert!((0..16).any(|_| { step_weather(&mut battle, &rules, &g, &mut fx, &mut clouds) }));
    assert_eq!(battle.impact_age(cloud), None);
}

#[test]
fn last_cloud_expires_and_restores_sky_same_tick() {
    // One short cloud, no follow-up bolts: end_left drains on the spawn tick.
    let mut g = storm(&[
        ("LightningDeferment", "0"),
        ("LightningStormDuration", "1"),
        ("LightningDamage", "10"),
        ("LightningHitDelay", "99"),
        ("LightningScatterDelay", "99"),
        ("LightningCellSpread", "0"),
        ("LightningSeparation", "1"),
    ]);
    g.cloud_ticks = vec![4];
    let mut fx = LightningEffect::new(0, 2, 2, &g);
    let blocked = vec![false; 16];
    let mut battle = Battle::new(4, 4, vec![], blocked);
    let rules = Rules::new(&BTreeMap::new());
    let mut clouds = Clouds::default();

    battle.set_campaign(true);
    assert!(!fx.tick(&mut battle, &g, &clouds));
    assert!(fx.visible());
    assert!(clouds.live.is_empty());
    assert_eq!(fx.end_left, 1);
    assert!(!step_weather(&mut battle, &rules, &g, &mut fx, &mut clouds));
    assert_eq!(clouds.live.len(), 1);
    let animation = clouds.live[0].animation;
    assert_eq!(fx.end_left, 0);
    assert_eq!(battle.impact_age(animation), Some(0));
    assert!(clouds.live[0].strike_at.is_some());
    for age in 1..4 {
        assert!(!step_weather(&mut battle, &rules, &g, &mut fx, &mut clouds));
        assert_eq!(battle.impact_age(animation), Some(age));
        assert!(clouds.live[0].strike_at.is_some());
    }
    assert!(step_weather(&mut battle, &rules, &g, &mut fx, &mut clouds));
    assert_eq!(battle.impact_age(animation), None);
    assert!(clouds.live.is_empty());
    assert_eq!(fx.end_left, 0);
}
