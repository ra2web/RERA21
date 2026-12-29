use super::super::{BattleResponse, BattleSession, support::SkyOverlay};
use rera21_sim::battle::{CombatVisualKind, PowerPhase};
use serde_json::json;

fn lightning_map(profile: &str, storm: bool, opening: bool) -> BattleSession {
    let bolts = "90,0,0,0,0,0,0,A,90,0,0,0,0,0,0,B,90,0,0,0,0,0,0,C,90,0,0,0,0,0,0,D";
    let actions = if storm {
        format!("5,102,0,0,0,0,0,0,E,{bolts}")
    } else {
        format!("4,{bolts}")
    };
    let mut request = json!({
        "op": "start", "profileId": profile, "campaign": true,
        "width": 24, "height": 10, "blocked": [],
        "units": [
            {"id": 1, "side": 0, "kind": 1, "hp": 240, "x": 3, "y": 3},
            {"id": 2, "side": 1, "kind": 1, "hp": 240, "x": 3, "y": 8}
        ],
        "types": {"1":"Truck", "2":"Truck"},
        "owners": {"1":"Blue", "2":"Red"},
        "rules": {
            "VehicleTypes": [["0","Truck"]],
            "Truck": [["Strength","500"],["Speed","4"]],
            "General": [["LightningDamage","100"],["LightningWarhead","Shock"],
                ["LightningDeferment","2"],["LightningStormDuration","1"],
                ["LightningHitDelay","1"],["LightningCellSpread","0"]],
            "Warheads": [["0","Shock"]],
            "Shock": [["CellSpread","2"],["Verses","100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"]]
        },
        "scenario": {
            "Basic": [["Player","Blue"]],
            "Houses": [["0","Blue"],["1","Red"]],
            "Blue": [["Country","Greeks"]], "Red": [["Country","Russians"]],
            "Tags": [["start","0,Start,weather"]],
            "Triggers": [["weather","Red,<none>,Weather,0,1,1,1,0"]],
            "Events": [["weather", if opening { "1,8,0,0" } else { "1,13,0,1" }]],
            "Actions": [["weather",actions]],
            "Waypoints": [["0","3003"],["1","3007"],["2","3011"],["3","3015"],["4","3019"]]
        }
    });
    if storm {
        request["rules"]["SuperWeaponTypes"] = json!([["0", "CloudMachine"]]);
        request["rules"]["CloudMachine"] = json!([["Type", "LightningStorm"]]);
    }
    let mut session = BattleSession::new();
    let start = session.handle(&serde_json::to_vec(&request).unwrap());
    assert!(matches!(start, BattleResponse::State { .. }), "{start:?}");
    session.configure_power_art(&[(8, 1)], 1, 77, (0, 0), 0);
    session.configure_lightning(vec![3], "Flash", 4, |_| Default::default());
    assert!(session.battle.as_mut().unwrap().set_free_radar(0, true));
    session
}

#[test]
fn scripted_bolts_share_one_visit_order_and_never_start_a_storm() {
    for profile in ["ra2", "yuri"] {
        for (storm, opening) in [(false, false), (false, true), (true, false)] {
            let mut session = lightning_map(profile, storm, opening);
            let mut clouds = Vec::new();
            let mut bolts = Vec::new();
            let mut hits = Vec::new();
            let mut starts = Vec::new();
            let mut dark = false;
            let mut damage = Vec::new();
            let hp = |s: &BattleSession| s.battle.as_ref().unwrap().units()[0].hp;
            for _ in 0..40 {
                let previous = hp(&session);
                session.step(1, &[]);
                let battle = session.battle.as_ref().unwrap();
                if hp(&session) < previous {
                    damage.push(battle.tick_count());
                }
                if !storm {
                    assert!(battle.radar_enabled(0));
                }
                dark |= matches!(session.support.sky_overlay(), SkyOverlay::Storm);
                for (event, _, _) in session.drain_combat_effects() {
                    if let CombatVisualKind::Power(phase) = event.kind {
                        let cell = (event.tick, event.x);
                        match phase {
                            PowerPhase::StormCloud { lift: 77, .. } => clouds.push(cell),
                            PowerPhase::StormBolt {
                                variant: Some(0), ..
                            } => bolts.push(cell),
                            PowerPhase::StormImpact { .. } => hits.push(cell),
                            PowerPhase::StormStart => starts.push(cell),
                            other => panic!("unexpected phase {other:?}"),
                        }
                    }
                }
            }
            let birth = if opening { 1 } else { 15 };
            let hit = if opening { 7 } else { 22 };
            let mut expected_clouds = vec![(birth, 3), (birth, 7), (birth, 11), (birth, 15)];
            let mut expected_bolts = vec![(hit, 15), (hit, 11), (hit, 7), (hit, 3)];
            if storm {
                expected_clouds.push((18, 19));
                expected_bolts.push((24, 19));
            }
            assert_eq!(dark, storm);
            assert_eq!(starts, if storm { vec![(17, 19)] } else { vec![] });
            assert_eq!(clouds, expected_clouds);
            assert_eq!(bolts, expected_bolts);
            assert_eq!(hits, bolts);
            assert_eq!(damage, [hit]);
        }
    }
}
