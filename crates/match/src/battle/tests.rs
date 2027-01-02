mod base_defense;
mod charge_crew;
mod crushing;
mod defence_orders;
mod depot_billing;
mod disc_drain;
mod gate_entry;
mod guard_after_script;
mod hover_attack_start;
mod miner_shroud;
mod recycle;
mod shrouded_targets;
mod site_blast;
mod soldier_facing;
mod tank_bunker;
mod turret_spin;
mod yard_crew;

use super::*;
use rera21_sim::battle::NavalProfile;
use serde_json::json;

fn start_body() -> serde_json::Value {
    json!({
        "op": "start",
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [4, 5],
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
            {"id": 2, "side": 1, "kind": 1, "x": 6, "y": 4, "hp": 240},
            {"id": 3, "side": 0, "kind": 2, "x": 0, "y": 0, "hp": 800}
        ]
    })
}

fn handle(session: &mut BattleSession, value: &serde_json::Value) -> BattleResponse {
    session.handle(&serde_json::to_vec(value).unwrap())
}

#[test]
fn yielding_between_steps_preserves_state_and_resumes_at_the_next_tick() {
    for accepted in [1, 3, 8] {
        let mut full = BattleSession::new();
        let mut local = BattleSession::new();
        for session in [&mut full, &mut local] {
            assert!(matches!(
                handle(session, &start_body()),
                BattleResponse::State { tick: 0, .. }
            ));
            session.dispatch(Request::Move {
                ids: vec![1],
                x: 4,
                y: 3,
            });
        }
        let mut checks = 0;
        let result = local.step_while(8, &[1], || {
            checks += 1;
            checks < accepted
        });
        assert_eq!(checks, accepted.min(7));
        assert!(matches!(result, BattleResponse::State { tick, .. } if tick == accepted));
        let expected = full.step(accepted, &[1]);
        assert_eq!(
            serde_json::to_value(&result).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
        let resumed = local.step(3, &[1]);
        let expected = full.step(3, &[1]);
        assert_eq!(
            serde_json::to_value(resumed).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
    }
}

#[test]
fn restore_steps_preserve_state_and_can_continue_without_replaying_effects() {
    let (mut live, mut restored) = (BattleSession::new(), BattleSession::new());
    assert!(!restored.advance_saved(1, &[]));
    for session in [&mut live, &mut restored] {
        handle(session, &start_body());
        session.dispatch(Request::Move {
            ids: vec![1],
            x: 3,
            y: 3,
        });
    }
    for n in [1, 2, 3, 5] {
        for _ in 0..n {
            live.step(1, &[1]);
            live.finish_feedback_frame();
        }
        assert!(restored.advance_saved(n, &[1]));
        assert_eq!(restored.saved_state(), live.saved_state());
        assert_eq!(restored.save_stamp(), live.save_stamp());
        assert!(restored.drain_feedback().is_empty());
    }
    assert_eq!(restored.step(1, &[]), live.step(1, &[]));
}

fn rules_sections() -> serde_json::Value {
    json!({
        "InfantryTypes": [["0", "E1"]],
        "VehicleTypes": [["0", "HTK"]],
        "BuildingTypes": [["0", "GACNST"], ["1", "GAPILL"]],
        "E1": [
            ["Strength", "125"],
            ["Speed", "4"],
            ["Sight", "5"],
            ["Armor", "none"],
            ["Primary", "M1Carbine"]
        ],
        "HTK": [
            ["Strength", "300"],
            ["Speed", "6"],
            ["Sight", "6"],
            ["Armor", "heavy"],
            ["Primary", "105mm"]
        ],
        "GACNST": [
            ["Strength", "1000"],
            ["Sight", "4"],
            ["Armor", "concrete"],
            ["Primary", "none"]
        ],
        "GAPILL": [
            ["Strength", "400"],
            ["Sight", "5"],
            ["Armor", "steel"],
            ["Primary", "PillboxGun"]
        ],
        "M1Carbine": [
            ["Damage", "25"],
            ["Range", "5.5"],
            ["ROF", "20"],
            ["Warhead", "SA"]
        ],
        "105mm": [
            ["Damage", "40"],
            ["Range", "4"],
            ["ROF", "40"],
            ["Warhead", "AP"]
        ],
        "PillboxGun": [
            ["Damage", "30"],
            ["Range", "5"],
            ["ROF", "15"],
            ["Warhead", "SA"]
        ],
        "SA": [["Verses", "100%,100%,100%,50%,25%,100%,100%,100%,100%,100%,100%"]],
        "AP": [["Verses", "20%,20%,20%,80%,100%,100%,10%,100%,50%,100%,100%"]]
    })
}

fn scenario_timer_sections() -> serde_json::Value {
    json!({
        "Basic": [["Player", "Greece"]],
        "Greece": [["Country", "Greeks"], ["Allies", "Greece"]],
        "Soviets": [["Country", "Russians"], ["Allies", "Soviets"]],
        "Houses": [["0", "Greece"], ["1", "Soviets"]],
        "Waypoints": [["0", "2003"]],
        "TaskForces": [["0", "tf1"]],
        "tf1": [["0", "2,E1"]],
        "TeamTypes": [["0", "team1"]],
        "team1": [
            ["House", "Soviets"],
            ["TaskForce", "tf1"],
            ["Waypoint", "A"]
        ],
        "Tags": [["tag1", "0,Timer,trig1"]],
        "Triggers": [["trig1", "Soviets,<none>,Rein,0,1,1,1,0"]],
        // Real YR: count,type,p0,p1 — p1=1 second at 15 Hz ends at tick 15.
        "Events": [["trig1", "1,47,0,1"]],
        "Actions": [["trig1", "1,7,0,team1,0,0,0,0,A"]],
        "IsoMapPack5": [["1", "should-be-ignored"]],
        "OverlayPack": [["0", "ignored"]]
    })
}

#[test]
fn placed_flight_guard_can_fire_on_an_enemy_structure_before_lift() {
    for (extra, engages) in [
        (["LegalTarget", "yes"], true),
        (["LegalTarget", "no"], false),
        // Only the owner of the map objects protects an insignificant building.
        (["Insignificant", "yes"], true),
    ] {
        let mut start = start_body();
        start["campaign"] = json!(true);
        start["blocked"] = json!([]);
        start["units"] = json!([
            {"id":1,"side":0,"kind":2,"x":1,"y":1,"hp":400},
            {"id":2,"side":1,"kind":0,"x":5,"y":1,"hp":125}
        ]);
        start["types"] = json!({"1":"GAPILL", "2":"E1"});
        start["guarding"] = json!([2]);
        start["infantrySpots"] = json!([[2, 1]]);
        let mut rules = rules_sections();
        rules["Guard"] = json!([["Rate", ".030"]]);
        rules["GAPILL"] = json!([
            ["Strength", "400"],
            ["Armor", "steel"],
            ["ThreatPosed", "0"],
            extra
        ]);
        rules["E1"] = json!([
            ["Strength", "125"],
            ["Speed", "9"],
            ["Primary", "M1Carbine"],
            ["Locomotor", "Jumpjet"],
            ["MovementZone", "Fly"],
            ["JumpjetClimb", "20"],
            ["FireUp", "2"],
            ["BalloonHover", "yes"],
            ["HoverAttack", "yes"]
        ]);
        start["rules"] = rules;
        let mut session = BattleSession::new();
        assert!(matches!(
            handle(&mut session, &start),
            BattleResponse::State { .. }
        ));
        let battle = session.battle.as_mut().unwrap();
        assert_eq!(battle.unit_sub_cell(2), Some(0));
        for _ in 0..47 {
            battle.tick();
            assert!(battle.shots().is_empty());
            assert_eq!(battle.air_height(2), 0);
        }
        battle.tick();
        assert_eq!(
            battle.shots().iter().any(|s| s.from == 2 && s.to == 1),
            engages
        );
        assert_eq!(battle.air_height(2), 0);
        // Two Guard intervals of 26..=28 ticks, then the first
        // vertical step after the navigation request.
        let mut lift = None;
        for step in 49..=58 {
            battle.tick();
            if battle.air_height(2) != 0 {
                lift.get_or_insert(step);
            }
            assert_eq!(
                battle.air_height(2),
                lift.map_or(0, |first| (step - first + 1) * 20)
            );
            assert_eq!(battle.drive_offsets_256(2).unwrap_or_default()[0], (0, 0));
        }
        assert_eq!(lift.is_some(), engages);
        assert!(lift.is_none_or(|step| (54..=58).contains(&step)));
    }
}

#[test]
fn map_hunt_rallies_an_unarmed_harvester_only_when_the_player_has_a_yard() {
    for yard in [false, true] {
        let mut start = start_body();
        start["campaign"] = json!(true);
        start["width"] = json!(16);
        start["blocked"] = json!([]);
        start["units"] = json!([
            {"id": 1, "side": 0, "kind": 2, "x": 1, "y": 2, "hp": 1000},
            {"id": 2, "side": 1, "kind": 1, "x": 12, "y": 2, "hp": 240}
        ]);
        start["types"] = json!({"1":"GACNST", "2":"HAULER"});
        start["hunting"] = json!([2]);
        let mut rules = rules_sections();
        rules["VehicleTypes"] = json!([["0", "HAULER"]]);
        rules["HAULER"] = json!([
            ["Strength", "240"],
            ["Speed", "6"],
            ["Harvester", "yes"],
            ["StupidHunt", "yes"],
            ["Primary", "none"]
        ]);
        if yard {
            rules["GACNST"]
                .as_array_mut()
                .unwrap()
                .push(json!(["ConstructionYard", "yes"]));
        }
        start["rules"] = rules;
        let mut session = BattleSession::new();
        assert!(matches!(
            handle(&mut session, &start),
            BattleResponse::State { .. }
        ));
        let battle = session.battle.as_mut().unwrap();
        for _ in 0..90 {
            battle.tick();
        }
        assert_eq!(battle.units()[1].x < 12, yard);
    }
}

#[test]
fn map_hunt_reaches_the_target_and_guard_only_engages_in_range() {
    let mut start = start_body();
    start["campaign"] = json!(true);
    start["width"] = json!(16);
    start["blocked"] = json!([]);
    start["units"] = json!([
        {"id": 1, "side": 0, "kind": 1, "x": 1, "y": 1, "hp": 240},
        {"id": 2, "side": 1, "kind": 1, "x": 9, "y": 1, "hp": 240}
    ]);
    start["types"] = json!({"1":"ROTOR", "2":"HTK"});
    let mut rules = rules_sections();
    rules["VehicleTypes"] = json!([["0", "HTK"], ["1", "ROTOR"]]);
    rules["105mm"] = json!([
        ["Damage", "35"],
        ["Range", "6"],
        ["ROF", "40"],
        ["Warhead", "AP"],
        ["OmniFire", "yes"]
    ]);
    rules["ROTOR"] = json!([
        ["Strength", "240"],
        ["Speed", "14"],
        ["Locomotor", "Jumpjet"],
        ["MovementZone", "Fly"],
        ["JumpjetHeight", "500"],
        ["JumpjetClimb", "10"],
        ["JumpjetSpeed", "30"],
        ["HoverAttack", "yes"],
        ["Primary", "105mm"]
    ]);
    start["rules"] = rules;
    start["sleeping"] = json!([2]);
    start["guarding"] = json!([1]);
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &start),
        BattleResponse::State { .. }
    ));
    let battle = session.battle.as_mut().unwrap();
    for _ in 0..90 {
        battle.tick();
    }
    assert_eq!(battle.units()[0].x, 1);
    assert_eq!(battle.air_height(1), 0);
    start["guarding"] = json!([]);
    start["hunting"] = json!([1]);
    assert!(matches!(
        handle(&mut session, &start),
        BattleResponse::State { .. }
    ));
    let battle = session.battle.as_mut().unwrap();
    let hp = battle.units()[1].hp;
    for _ in 0..50 {
        battle.tick();
    }
    assert_eq!(
        battle.units()[1].hp,
        hp,
        "reserving a cell is not yet arrival"
    );
    battle.tick();
    assert_eq!(battle.air_height(1), 500);
    assert_eq!(battle.shots()[0].effect.source_air_height, 500);
    assert!(battle.units()[1].hp < hp);
    for _ in 0..40 {
        battle.tick();
    }
    assert_eq!(battle.units()[0].x, 4, "braking must not keep chasing");
}

#[test]
fn start_step_and_state_round_trip() {
    let mut session = BattleSession::new();
    let started = handle(&mut session, &start_body());
    let BattleResponse::State {
        tick,
        winner,
        units,
        stock,
        shots,
        ..
    } = started
    else {
        panic!("expected state, got {started:?}");
    };
    assert_eq!(tick, 0);
    assert_eq!(winner, None);
    assert_eq!(units.len(), 3);
    assert!(!stock);
    assert!(shots.is_empty());
    assert!(units.iter().any(|unit| unit.id == 1 && unit.side == 0));
    assert!(units.iter().all(|unit| unit.type_id.is_none()));

    let stepped = handle(&mut session, &json!({"op": "step", "ticks": 3}));
    let BattleResponse::State { tick, .. } = stepped else {
        panic!("expected state, got {stepped:?}");
    };
    assert_eq!(tick, 3);
    assert!(matches!(
        handle(&mut session, &json!({"op": "state"})),
        BattleResponse::State { tick: 3, .. }
    ));
}

#[test]
fn factory_tabs_follow_the_order_of_the_buildings_and_skip_other_owners() {
    let mut session = BattleSession::new();
    let building = |id: u32, side: u8, x: i32| json!({"id": id, "side": side, "kind": 2, "x": x, "y": 2, "hp": 100});
    let request = json!({
        "op": "start", "profileId": "yuri", "width": 40, "height": 16, "blocked": [],
        "units": [
            building(1, 1, 1), building(2, 0, 6), building(3, 0, 11), building(4, 0, 16),
            building(5, 0, 21), building(6, 0, 26), building(7, 1, 31)
        ],
        "types": {
            "1": "BARRACKS", "2": "POWER", "3": "DOCK", "4": "FIELD",
            "5": "YARD", "6": "BARRACKS", "7": "YARD"
        },
        "rules": {
            "BuildingTypes": [["0", "POWER"], ["1", "DOCK"], ["2", "FIELD"], ["3", "YARD"], ["4", "BARRACKS"]],
            "POWER": [["Strength", "100"], ["Power", "200"]],
            "DOCK": [["Strength", "100"], ["Factory", "UnitType"], ["Naval", "yes"]],
            "FIELD": [["Strength", "100"], ["Factory", "AircraftType"]],
            "YARD": [["Strength", "100"], ["Factory", "BuildingType"]],
            "BARRACKS": [["Strength", "100"], ["Factory", "InfantryType"]]
        }
    });
    let response = handle(&mut session, &request);
    assert!(
        matches!(response, BattleResponse::State { .. }),
        "{response:?}"
    );
    assert_eq!(session.factory_tabs().collect::<Vec<_>>(), [3, 4, 0, 2]);
}

#[test]
fn failed_start_keeps_previous_battle() {
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &start_body()),
        BattleResponse::State { tick: 0, .. }
    ));
    handle(&mut session, &json!({"op": "step", "ticks": 2}));

    let mut bad = start_body();
    bad["profileId"] = json!("missing");
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("unknown_profile")
    );

    bad = start_body();
    bad["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
        {"id": 1, "side": 1, "kind": 0, "x": 2, "y": 1, "hp": 100}
    ]);
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("invalid_units")
    );

    assert!(matches!(
        handle(&mut session, &json!({"op": "state"})),
        BattleResponse::State { tick: 2, .. }
    ));
}

#[test]
fn start_difficulty_rejects_unknown_and_keeps_session() {
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &start_body()),
        BattleResponse::State { tick: 0, .. }
    ));
    handle(&mut session, &json!({"op": "step", "ticks": 3}));

    let mut bad = start_body();
    bad["difficulty"] = json!("lunatic");
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("invalid_request")
    );

    let mut empty = start_body();
    empty["difficulty"] = json!("");
    assert_eq!(
        handle(&mut session, &empty),
        BattleResponse::error("invalid_request")
    );

    assert!(matches!(
        handle(&mut session, &json!({"op": "state"})),
        BattleResponse::State { tick: 3, .. }
    ));
}

#[test]
fn start_difficulty_omitted_defaults_and_valid_tokens_start() {
    let mut session = BattleSession::new();
    let mut campaign = start_body();
    campaign["campaign"] = json!(true);
    campaign["scenario"] = scenario_timer_sections();
    campaign["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100}
    ]);
    assert!(matches!(
        handle(&mut session, &campaign),
        BattleResponse::State { .. }
    ));

    for token in ["easy", "normal", "hard"] {
        let mut body = campaign.clone();
        body["difficulty"] = json!(token);
        assert!(
            matches!(handle(&mut session, &body), BattleResponse::State { .. }),
            "expected start for {token}"
        );
    }

    // Skirmish still starts when a valid token is present (token unused).
    let mut skirmish = start_body();
    skirmish["difficulty"] = json!("hard");
    assert!(matches!(
        handle(&mut session, &skirmish),
        BattleResponse::State { .. }
    ));
}

#[test]
fn campaign_difficulty_binds_map_overrides_and_independent_controlled_ledgers() {
    let mut body = start_body();
    body["campaign"] = json!(true);
    body["rules"] = rules_sections();
    body["rules"]["General"] = json!([
        ["CampaignMoneyDeltaEasy", "100"],
        ["CampaignMoneyDeltaHard", "-375"]
    ]);
    body["rules"]["Easy"] = json!([["ROF", ".8"]]);
    body["rules"]["Normal"] = json!([["ROF", "90%"]]);
    body["rules"]["Difficult"] = json!([["ROF", "1.2"]]);
    body["scenario"] = json!({
        "Basic": [["Player", "A"]],
        "General": [["CampaignMoneyDeltaEasy", "325"], ["CampaignMoneyDeltaHard", "bad"]],
        "Easy": [["ROF", "50%"]],
        "Difficult": [["ROF", "bad"]],
        "Houses": [["0", "A"], ["1", "B"], ["2", "C"]],
        "A": [["Credits", "20"], ["PlayerControl", "yes"]],
        "B": [["Credits", "2"], ["PlayerControl", "1"]],
        "C": [["Credits", "20"], ["PlayerControl", "no"]]
    });
    let mut session = BattleSession::new();
    for (level, main, second, player, computer) in [
        ("easy", 2325, 525, 50, 120),
        ("normal", 2000, 200, 90, 90),
        ("hard", 1625, 0, 120, 50),
    ] {
        body["difficulty"] = json!(level);
        let BattleResponse::State { credits, .. } = handle(&mut session, &body) else {
            panic!("failed to start {level}");
        };
        let mission = session.mission.as_ref().unwrap();
        assert_eq!(credits, main);
        assert_eq!(mission.plans[0].credits, main);
        assert_eq!(mission.plans[1].credits, second);
        assert_eq!(mission.plans[2].credits, 2000);
        assert_eq!(mission.opening.player_rof.apply(100), player);
        assert_eq!(mission.opening.computer_rof.apply(100), computer);
    }
    // Being the main house does not itself opt into the cash adjustment.
    body["scenario"]["A"][1][1] = json!("no");
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { credits: 2000, .. }
    ));
}

#[test]
fn rejects_bounds_ticks_and_missing_session() {
    let mut session = BattleSession::new();
    assert_eq!(
        handle(&mut session, &json!({"op": "state"})),
        BattleResponse::error("no_session")
    );
    assert_eq!(
        handle(&mut session, &json!({"op": "step", "ticks": 1})),
        BattleResponse::error("no_session")
    );

    assert!(matches!(
        handle(&mut session, &start_body()),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        handle(&mut session, &json!({"op": "step", "ticks": 0})),
        BattleResponse::error("invalid_ticks")
    );
    assert_eq!(
        handle(&mut session, &json!({"op": "step", "ticks": 9})),
        BattleResponse::error("invalid_ticks")
    );

    let mut bad = start_body();
    bad["width"] = json!(0);
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("invalid_size")
    );

    bad = start_body();
    bad["blocked"] = json!([8 * 6]);
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("invalid_layout")
    );

    bad = start_body();
    bad["blocked"] = json!([9]);
    bad["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
        {"id": 2, "side": 1, "kind": 0, "x": 2, "y": 2, "hp": 100}
    ]);
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("invalid_layout")
    );

    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "move", "ids": [], "x": 1, "y": 1})
        ),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(&mut session, &json!("not-an-object")),
        BattleResponse::error("invalid_request")
    );
}

#[test]
fn whole_selection_replaces_queued_orders_without_a_direct_move_bypass() {
    for count in [127u32, 128, 129, 182, 512, 4097] {
        let mut session = BattleSession::new();
        let ids: Vec<_> = (1..=count).rev().collect();
        let mut units: Vec<_> = ids
            .iter()
            .map(|&id| {
                json!({
                    "id":id,"side":0,"kind":1,"x":id%80,"y":id/80,"hp":240
                })
            })
            .collect();
        units.push(json!({"id":count+1,"side":1,"kind":2,"x":159,"y":159,"hp":800}));
        let start = json!({"op":"start","profileId":"ra2","width":160,"height":160,"blocked":[],"units":units});
        assert!(
            matches!(handle(&mut session, &start), BattleResponse::State { .. }),
            "{count}"
        );
        let b = session.battle.as_mut().unwrap();
        assert_eq!(b.order_move(&ids, 100, 92, true), count);
        let mut bad = ids.clone();
        bad.push(count + 1);
        assert!(matches!(
            handle(&mut session, &json!({"op":"move","ids":bad,"x":90,"y":95})),
            BattleResponse::Error { .. }
        ));
        assert!(
            ids.iter()
                .all(|&id| session.battle.as_ref().unwrap().unit_order_depth(id) == 1)
        );
        assert!(matches!(
            handle(&mut session, &json!({"op":"move","ids":ids,"x":90,"y":95})),
            BattleResponse::State { .. }
        ));
        for &id in &ids {
            assert_eq!(
                session.battle.as_ref().unwrap().unit_order_depth(id),
                0,
                "{count}/{id}"
            );
            assert!(
                matches!(
                    session.player_order_target(id),
                    Some(OrderTarget::Move { .. })
                ),
                "{count}/{id}"
            );
        }
        assert!(matches!(
            handle(&mut session, &json!({"op":"stop","ids":ids})),
            BattleResponse::State { .. }
        ));
        assert!(
            ids.iter()
                .all(|&id| session.player_order_target(id).is_none())
        );
    }
}

#[test]
fn large_move_changes_every_position_in_later_snapshots() {
    let mut session = BattleSession::new();
    let ids: Vec<_> = (1..=182u32).collect();
    let mut roster: Vec<_> = ids
        .iter()
        .map(|id| {
            json!({
                "id":id, "side":0, "kind":1, "x":(id % 14)*4+1, "y":(id / 14)*4+1, "hp":240
            })
        })
        .collect();
    roster.push(json!({"id":183,"side":1,"kind":2,"x":155,"y":155,"hp":800}));
    let start = json!({
        "op":"start","profileId":"ra2","width":160,"height":160,
        "blocked":[],"units":roster
    });
    let BattleResponse::State { units: before, .. } = handle(&mut session, &start) else {
        panic!("roster rejected");
    };
    let order = json!({"op":"move","ids":ids,"x":100,"y":100});
    assert!(matches!(
        handle(&mut session, &order),
        BattleResponse::State { .. }
    ));
    let step = json!({"op":"step","ticks":8});
    let mut moved = std::collections::BTreeSet::new();
    for _ in 0..8 {
        let BattleResponse::State { units, .. } = handle(&mut session, &step) else {
            panic!("step rejected");
        };
        for (a, b) in before.iter().zip(units.iter()) {
            assert_eq!(a.id, b.id);
            if a.side == 0 && (a.x, a.y) != (b.x, b.y) {
                moved.insert(b.id);
            }
        }
        if moved.len() == ids.len() {
            break;
        }
    }
    assert_eq!(moved.into_iter().collect::<Vec<_>>(), ids);
}

#[test]
fn move_and_attack_reach_sim_without_panic() {
    let mut session = BattleSession::new();
    handle(&mut session, &start_body());
    assert!(matches!(
        handle(
            &mut session,
            &json!({"op": "move", "ids": [1], "x": 2, "y": 2})
        ),
        BattleResponse::State { .. }
    ));
    assert!(matches!(
        handle(
            &mut session,
            &json!({"op": "attack", "ids": [1], "target": 2})
        ),
        BattleResponse::State { .. }
    ));
}

#[test]
fn yuri_start_marks_stock_economy() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["profileId"] = json!("yuri");
    let started = handle(&mut session, &body);
    let BattleResponse::State { stock, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    assert!(stock);
}

#[test]
fn move_rejects_i32_extremes_and_foreign_ids_without_mutating() {
    let mut session = BattleSession::new();
    handle(&mut session, &start_body());
    let before = handle(&mut session, &json!({"op": "state"}));

    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "move", "ids": [1], "x": i32::MAX, "y": 1})
        ),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "move", "ids": [1], "x": 1, "y": i32::MIN})
        ),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "move", "ids": [2], "x": 2, "y": 2})
        ),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "move", "ids": [1, 99], "x": 2, "y": 2})
        ),
        BattleResponse::error("invalid_request")
    );

    assert_eq!(handle(&mut session, &json!({"op": "state"})), before);
}

#[test]
fn attack_rejects_bad_target_and_enemy_ids_without_mutating() {
    let mut session = BattleSession::new();
    handle(&mut session, &start_body());
    let before = handle(&mut session, &json!({"op": "state"}));

    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "attack", "ids": [1], "target": 1})
        ),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "attack", "ids": [1], "target": 99})
        ),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "attack", "ids": [2], "target": 1})
        ),
        BattleResponse::error("invalid_request")
    );

    assert_eq!(handle(&mut session, &json!({"op": "state"})), before);
}

#[test]
fn attack_move_guard_scatter_reach_sim_without_panic() {
    let mut session = BattleSession::new();
    handle(&mut session, &start_body());
    assert!(matches!(
        handle(
            &mut session,
            &json!({"op": "attackMove", "ids": [1], "x": 2, "y": 2})
        ),
        BattleResponse::State { .. }
    ));
    assert!(matches!(
        handle(&mut session, &json!({"op": "guard", "ids": [1]})),
        BattleResponse::State { .. }
    ));
    assert!(matches!(
        handle(&mut session, &json!({"op": "scatter", "ids": [1]})),
        BattleResponse::State { .. }
    ));
}

#[test]
fn attack_move_guard_scatter_reject_bad_ops_without_mutating() {
    let mut session = BattleSession::new();
    handle(&mut session, &start_body());
    let before = handle(&mut session, &json!({"op": "state"}));

    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "attackMove", "ids": [1], "x": i32::MAX, "y": 1})
        ),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "attackMove", "ids": [1], "x": 1, "y": i32::MIN})
        ),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "attackMove", "ids": [2], "x": 2, "y": 2})
        ),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "attackMove", "ids": [1, 99], "x": 2, "y": 2})
        ),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "attackMove", "ids": [], "x": 1, "y": 1})
        ),
        BattleResponse::error("invalid_request")
    );

    assert_eq!(
        handle(&mut session, &json!({"op": "guard", "ids": [2]})),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(&mut session, &json!({"op": "guard", "ids": [1, 99]})),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(&mut session, &json!({"op": "guard", "ids": []})),
        BattleResponse::error("invalid_request")
    );

    assert_eq!(
        handle(&mut session, &json!({"op": "scatter", "ids": [2]})),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(&mut session, &json!({"op": "scatter", "ids": [1, 99]})),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(&mut session, &json!({"op": "scatter", "ids": []})),
        BattleResponse::error("invalid_request")
    );

    assert_eq!(handle(&mut session, &json!({"op": "state"})), before);
}

#[test]
fn produce_cancel_repair_stop_wire_and_reject_bad_ops() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 40},
        {"id": 2, "side": 1, "kind": 1, "x": 6, "y": 4, "hp": 240},
        {"id": 3, "side": 0, "kind": 2, "x": 0, "y": 0, "hp": 800}
    ]);
    let started = handle(&mut session, &body);
    let BattleResponse::State {
        stock,
        shots,
        queue,
        remaining,
        ..
    } = started
    else {
        panic!("expected state, got {started:?}");
    };
    assert!(!stock);
    assert!(shots.is_empty());
    assert!(queue.is_empty());
    assert_eq!(remaining, 0);

    // Well-formed ops reach sim; success or sim error both leave no_session unused.
    for value in [
        json!({"op": "produce", "kind": 0}),
        json!({"op": "cancel"}),
        json!({"op": "repair", "id": 1}),
        json!({"op": "stop", "ids": [1]}),
    ] {
        let response = handle(&mut session, &value);
        assert!(
            !matches!(
                response,
                BattleResponse::Error {
                    error: "no_session" | "invalid_request"
                }
            ),
            "unexpected match-layer rejection: {response:?}"
        );
    }

    assert_eq!(
        handle(&mut session, &json!({"op": "produce", "kind": 2})),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(&mut session, &json!({"op": "stop", "ids": []})),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(&mut session, &json!({"op": "repair", "id": 2})),
        BattleResponse::error("invalid_request")
    );

    let stepped = handle(&mut session, &json!({"op": "step", "ticks": 2}));
    let BattleResponse::State { shots, .. } = stepped else {
        panic!("expected state, got {stepped:?}");
    };
    assert!(shots.iter().all(|shot| shot.tick <= 2));
}

fn encode_blocked_bits(width: i32, height: i32, set: &[usize]) -> String {
    let cells = usize::try_from(width).unwrap() * usize::try_from(height).unwrap();
    let mut raw = vec![0u8; cells.div_ceil(8)];
    for &i in set {
        raw[i / 8] |= 1 << (i % 8);
    }
    base64::engine::general_purpose::STANDARD.encode(raw)
}

fn start_with_bits(width: i32, height: i32, set: &[usize]) -> serde_json::Value {
    let last = width * height - 1;
    let enemy_x = last % width;
    let enemy_y = last / width;
    // Keep units off blocked cells: player near (0,0) or (1,0), enemy at last free cell.
    let (px, py) = if set.contains(&0) { (1, 0) } else { (0, 0) };
    let (ex, ey) = if set.contains(&(usize::try_from(last).unwrap())) {
        (width - 2, height - 1)
    } else {
        (enemy_x, enemy_y)
    };
    json!({
        "op": "start",
        "profileId": "ra2",
        "width": width,
        "height": height,
        "blocked": [],
        "blockedBits": encode_blocked_bits(width, height, set),
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": px, "y": py, "hp": 100},
            {"id": 2, "side": 1, "kind": 1, "x": ex, "y": ey, "hp": 240}
        ]
    })
}

#[test]
fn blocked_bits_first_and_last_cells() {
    let mut session = BattleSession::new();
    // 8x6 → 48 cells → 6 bytes; first cell bit 0 of byte 0.
    assert!(matches!(
        handle(&mut session, &start_with_bits(8, 6, &[0])),
        BattleResponse::State { .. }
    ));
    // Unit on cell 0 must fail once bit 0 is set.
    let mut on_first = start_with_bits(8, 6, &[0]);
    on_first["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 0, "y": 0, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240}
    ]);
    assert_eq!(
        handle(&mut session, &on_first),
        BattleResponse::error("invalid_layout")
    );

    // Last cell index 47 = bit 7 of byte 5.
    assert!(matches!(
        handle(&mut session, &start_with_bits(8, 6, &[47])),
        BattleResponse::State { .. }
    ));
    let mut on_last = start_with_bits(8, 6, &[47]);
    on_last["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 0, "y": 0, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240}
    ]);
    assert_eq!(
        handle(&mut session, &on_last),
        BattleResponse::error("invalid_layout")
    );

    // 3x3 → 9 cells → 2 bytes; last cell uses bit 0 of byte 1 only.
    assert!(matches!(
        handle(&mut session, &start_with_bits(3, 3, &[0, 8])),
        BattleResponse::State { .. }
    ));
}

#[test]
fn blocked_bits_rejects_invalid_encoding_and_wrong_size() {
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &start_body()),
        BattleResponse::State { tick: 0, .. }
    ));
    handle(&mut session, &json!({"op": "step", "ticks": 2}));

    let mut bad = start_with_bits(8, 6, &[0]);
    bad["blockedBits"] = json!("!!!!");
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("invalid_layout")
    );

    // One byte short of ceil(48/8)=6.
    bad = start_with_bits(8, 6, &[0]);
    bad["blockedBits"] = json!(base64::engine::general_purpose::STANDARD.encode([0u8; 5]));
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("invalid_layout")
    );

    // Excess high bits in final byte must be zero (9 cells → rem=1).
    let mut raw = [0u8; 2];
    raw[1] = 0b0000_0010; // bit 1 set while only bit 0 is in-range
    bad = start_with_bits(3, 3, &[]);
    bad["blockedBits"] = json!(base64::engine::general_purpose::STANDARD.encode(raw));
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("invalid_layout")
    );

    // Both channels non-empty.
    bad = start_body();
    bad["blockedBits"] = json!(encode_blocked_bits(8, 6, &[0]));
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("invalid_layout")
    );

    // Failed bits start must not reset the live session.
    assert!(matches!(
        handle(&mut session, &json!({"op": "state"})),
        BattleResponse::State { tick: 2, .. }
    ));
}

#[test]
fn optional_surface_bits_accept_and_reject_without_clobber() {
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &start_body()),
        BattleResponse::State { tick: 0, .. }
    ));
    handle(&mut session, &json!({"op": "step", "ticks": 2}));

    // Empty optional masks stay compatible (legacy start).
    let mut body = start_body();
    body["waterBits"] = json!("");
    body["voidBits"] = json!("");
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { tick: 0, .. }
    ));

    // Valid empty water/void bitmaps (all false) for 8x6.
    body = start_body();
    body["waterBits"] = json!(encode_blocked_bits(8, 6, &[]));
    body["voidBits"] = json!(encode_blocked_bits(8, 6, &[]));
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { tick: 0, .. }
    ));
    handle(&mut session, &json!({"op": "step", "ticks": 1}));

    // Bad waterBits must not clobber the live session.
    let mut bad = start_body();
    bad["waterBits"] = json!("!!!!");
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("invalid_layout")
    );
    assert!(matches!(
        handle(&mut session, &json!({"op": "state"})),
        BattleResponse::State { tick: 1, .. }
    ));

    // Wrong-sized voidBits likewise.
    bad = start_body();
    bad["voidBits"] = json!(base64::engine::general_purpose::STANDARD.encode([0u8; 5]));
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("invalid_layout")
    );
    assert!(matches!(
        handle(&mut session, &json!({"op": "state"})),
        BattleResponse::State { tick: 1, .. }
    ));
}

#[test]
fn blocked_bits_accepts_max_size_and_legacy_empty_bits() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["width"] = json!(2048);
    body["height"] = json!(2048);
    body["blocked"] = json!([]);
    body["blockedBits"] = json!(encode_blocked_bits(2048, 2048, &[]));
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 0, "y": 0, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 2047, "y": 2047, "hp": 240}
    ]);
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));

    // Legacy requests omit blockedBits; empty blocked still works.
    let mut legacy = start_body();
    legacy["blocked"] = json!([]);
    assert!(matches!(
        handle(&mut session, &legacy),
        BattleResponse::State { .. }
    ));
}

#[test]
fn start_accepts_thousand_cell_map() {
    let mut session = BattleSession::new();
    // 40×25 = 1000 cells.
    let mut body = start_body();
    body["width"] = json!(40);
    body["height"] = json!(25);
    body["blocked"] = json!([]);
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 0, "y": 0, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 39, "y": 24, "hp": 240}
    ]);
    let started = handle(&mut session, &body);
    let BattleResponse::State { units, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    assert_eq!(units.len(), 2);
}

#[test]
fn start_accepts_four_hundred_plus_entities() {
    let mut session = BattleSession::new();
    let width = 32;
    let height = 32;
    let mut units = Vec::new();
    for i in 0..400 {
        let x = i % width;
        let y = i / width;
        let side = if i < 200 { 0 } else { 1 };
        units.push(json!({
            "id": i + 1,
            "side": side,
            "kind": 0,
            "x": x,
            "y": y,
            "hp": 100
        }));
    }
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": width,
        "height": height,
        "blocked": [],
        "units": units
    });
    let started = handle(&mut session, &body);
    let BattleResponse::State { units, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    assert_eq!(units.len(), 400);
}

#[test]
fn campaign_allows_single_side_and_ally_rejects_orders() {
    let mut session = BattleSession::new();

    // Without campaign, missing enemy is rejected.
    let mut missing_enemy = start_body();
    missing_enemy["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100}
    ]);
    assert_eq!(
        handle(&mut session, &missing_enemy),
        BattleResponse::error("invalid_units")
    );

    // Campaign may start with only the player side.
    let mut campaign = start_body();
    campaign["campaign"] = json!(true);
    campaign["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
        {"id": 3, "side": 2, "kind": 0, "x": 2, "y": 1, "hp": 100}
    ]);
    assert!(matches!(
        handle(&mut session, &campaign),
        BattleResponse::State { .. }
    ));

    // Ally side=2 is not player-owned and cannot be ordered or attacked.
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "move", "ids": [3], "x": 3, "y": 1})
        ),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "attack", "ids": [1], "target": 3})
        ),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(&mut session, &json!({"op": "stop", "ids": [3]})),
        BattleResponse::error("invalid_request")
    );

    // Normal start still rejects side=2.
    let mut ally_skirmish = start_body();
    ally_skirmish["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 6, "y": 4, "hp": 240},
        {"id": 3, "side": 2, "kind": 0, "x": 2, "y": 2, "hp": 100}
    ]);
    assert_eq!(
        handle(&mut session, &ally_skirmish),
        BattleResponse::error("invalid_units")
    );

    // Campaign may also start with only the enemy side.
    let mut enemy_only = start_body();
    enemy_only["campaign"] = json!(true);
    enemy_only["units"] = json!([
        {"id": 2, "side": 1, "kind": 1, "x": 6, "y": 4, "hp": 240}
    ]);
    assert!(matches!(
        handle(&mut session, &enemy_only),
        BattleResponse::State { .. }
    ));
}

#[test]
fn map_health_uses_type_strength_without_intermediate_rounding() {
    let cases = [
        (0, 1, 0),
        (1, 1, 2),
        (24, 37, 70),
        (254, 396, 744),
        (255, 400, 747),
        (256, 400, 750),
    ];
    for (fraction, tank, base) in cases {
        assert_eq!(map_hp(1, fraction, 400), tank);
        assert_eq!(map_hp(KIND_BASE, fraction, 750), base);
    }
    assert_eq!(map_hp(0, 24, 125), 11);
    assert_eq!(map_hp(1, 24, 150), 14);
    assert_eq!(map_hp(1, 0, 0), 0);
    assert_eq!(map_hp(1, 0, 2), 2);
    assert_eq!(map_hp(KIND_BASE, 128, i32::MAX), i32::MAX / 2);
}

#[test]
fn mirage_mixed_group_sends_only_the_right_weapons_to_the_hidden_object() {
    for force in [false, true] {
        let mut session = BattleSession::new();
        let mut body = start_body();
        body["rules"] = rules_sections();
        body["rules"]["General"] = json!([
            ["DefaultMirageDisguises", "BUSH"],
            ["AttackCursorOnDisguise", "no"]
        ]);
        body["rules"]["VehicleTypes"] = json!([["0", "HTK"], ["1", "MASK"]]);
        body["rules"]["MASK"] = json!([
            ["Strength", "300"],
            ["Speed", "6"],
            ["Sight", "6"],
            ["CanDisguise", "yes"],
            ["DisguiseWhenStill", "yes"],
            ["Primary", "none"]
        ]);
        body["rules"]["M1Carbine"]
            .as_array_mut()
            .unwrap()
            .push(json!(["TerrainFire", "yes"]));
        body["types"] = json!({"1":"E1", "2":"MASK", "3":"GACNST", "4":"HTK", "5":"MASK"});
        body["units"][1]["x"] = json!(5);
        body["units"][1]["y"] = json!(2);
        body["units"].as_array_mut().unwrap().extend([
            json!({"id":4, "side":0, "kind":1, "x":2, "y":1, "hp":210}),
            json!({"id":5, "side":0, "kind":1, "x":2, "y":3, "hp":210}),
        ]);
        assert!(matches!(
            handle(&mut session, &body),
            BattleResponse::State { .. }
        ));
        session.step(1, &[]);
        assert!(!session.can_attack_terrain(&[4, 5], 5, 2, false));
        assert!(session.can_attack_terrain(&[5, 4, 1], 5, 2, false));
        assert!(matches!(
            session.dispatch(Request::AttackTerrain {
                ids: vec![5, 4, 1],
                x: 5,
                y: 2,
                force,
            }),
            BattleResponse::State { .. }
        ));
        assert_eq!(session.terrain_attack_endpoint(1), Some((5, 2, 0)));
        assert_eq!(session.terrain_attack_endpoint(4).is_some(), force);
        assert_eq!(session.terrain_attack_endpoint(5), None);
        assert!(matches!(
            session.player_order_target(5),
            Some(OrderTarget::Move { .. })
        ));
    }
}

#[test]
fn mirage_visible_terrain_has_no_inspection_or_shroud_leak() {
    for attack in [true, false] {
        let mut session = BattleSession::new();
        let mut body = start_body();
        body["rules"] = rules_sections();
        body["rules"]["General"] = json!([
            ["DefaultMirageDisguises", "BUSH,BUSH"],
            ["InfantryBlinkDisguiseTime", "21"],
            ["AttackCursorOnDisguise", if attack { "yes" } else { "no" }]
        ]);
        body["rules"]["HTK"] = json!([
            ["Strength", "300"],
            ["Speed", "6"],
            ["Sight", "6"],
            ["CanDisguise", "yes"],
            ["DisguiseWhenStill", "yes"],
            ["Primary", "none"]
        ]);
        body["types"] = json!({"1":"E1", "2":"HTK", "3":"GACNST"});
        body["units"][1]["x"] = json!(4);
        body["units"][1]["y"] = json!(1);
        assert!(matches!(
            handle(&mut session, &body),
            BattleResponse::State { .. }
        ));
        let BattleResponse::State { units, .. } = session.step(1, &[]) else {
            panic!("expected live scene")
        };
        let battle = session.battle.as_ref().unwrap();
        assert_eq!(battle.ability_globals().mirage_len, 2);
        assert_eq!(battle.terrain_disguise(2).unwrap().blink_ticks, 21);
        assert!(units.iter().all(|u| u.id != 2));
        assert_eq!(
            session.terrain_images().next(),
            Some(TerrainImage {
                x: 4,
                y: 1,
                lift: 0,
                type_id: "BUSH",
            })
        );
        assert!(!session.can_attack(&[1], 2));
        assert_eq!(session.can_attack_terrain(&[1], 4, 1, false), attack);
        assert!(session.can_attack_terrain(&[1], 4, 1, true));
        assert!(!session.can_attack_terrain(&[1], 5, 1, true));
        assert!(matches!(
            session.dispatch(Request::AttackTerrain {
                ids: vec![1],
                x: 4,
                y: 1,
                force: !attack,
            }),
            BattleResponse::State { .. }
        ));
        assert_eq!(session.terrain_attack_endpoint(1), Some((4, 1, 0)));
        session.vision = Some(VisionState::new(8, 6));
        assert!(session.terrain_images().next().is_none());
        assert!(!session.can_attack_terrain(&[1], 4, 1, true));
        assert_eq!(session.terrain_attack_endpoint(1), None);
    }
}

#[test]
fn fire_slots_follow_the_profile_across_restarts_and_failed_starts() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["rules"] = rules_sections();
    body["rules"]["AudioVisual"] = json!([["DamageFireTypes", "A, B,A"]]);
    body["rules"]["General"] = json!([["DamageFireTypes", "C"]]);
    for (id, expected) in [("ra2", vec!["A", "B", "A"]), ("yuri", vec!["C"])] {
        body["profileId"] = json!(id);
        assert!(matches!(
            handle(&mut session, &body),
            BattleResponse::State { .. }
        ));
        let mut clips = Vec::new();
        session.configure_damage_fires(
            |_, _| None,
            |name| {
                clips.push(name.to_owned());
                DamageFireClip::default()
            },
            |_| Vec::new(),
        );
        assert_eq!(clips, expected);
        body["profileId"] = json!("invalid");
        assert!(matches!(
            handle(&mut session, &body),
            BattleResponse::Error { .. }
        ));
        assert!(session.damage_fire_types().eq(expected));
    }
}

#[test]
fn rules_scale_hp_and_expose_type_metadata() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["rules"] = rules_sections();
    body["types"] = json!({
        "1": "E1",
        "2": "HTK",
        "3": "GACNST"
    });
    let started = handle(&mut session, &body);
    let BattleResponse::State { units, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    let e1 = units.iter().find(|u| u.id == 1).unwrap();
    assert_eq!(e1.type_id.as_deref(), Some("E1"));
    assert_eq!(e1.max_hp, Some(125));
    assert_eq!(e1.sight, Some(5));
    assert_eq!(e1.hp, 125);

    let tank = units.iter().find(|u| u.id == 2).unwrap();
    assert_eq!(tank.type_id.as_deref(), Some("HTK"));
    assert_eq!(tank.max_hp, Some(300));
    assert_eq!(tank.hp, 300);

    let yard = units.iter().find(|u| u.id == 3).unwrap();
    assert_eq!(yard.type_id.as_deref(), Some("GACNST"));
    assert_eq!(yard.max_hp, Some(1000));
    assert_eq!(yard.hp, 1000);
    assert_eq!(yard.sight, Some(4));
}

#[test]
fn rules_scale_partial_baseline_hp() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["rules"] = rules_sections();
    body["types"] = json!({ "1": "E1" });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 50},
        {"id": 2, "side": 1, "kind": 1, "x": 6, "y": 4, "hp": 240}
    ]);
    let started = handle(&mut session, &body);
    let BattleResponse::State { units, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    let e1 = units.iter().find(|u| u.id == 1).unwrap();
    // 50/100 * 125 = 62
    assert_eq!(e1.hp, 62);
    assert_eq!(e1.max_hp, Some(125));
    let unknown = units.iter().find(|u| u.id == 2).unwrap();
    assert_eq!(unknown.hp, 240);
    assert!(unknown.type_id.is_none());
    assert!(unknown.max_hp.is_none());
}

#[test]
fn unknown_type_keeps_legacy_hp_without_metadata() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["rules"] = rules_sections();
    body["types"] = json!({ "1": "MISSING" });
    let started = handle(&mut session, &body);
    let BattleResponse::State { units, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    let unit = units.iter().find(|u| u.id == 1).unwrap();
    assert_eq!(unit.hp, 100);
    assert_eq!(unit.type_id.as_deref(), Some("MISSING"));
    assert!(unit.max_hp.is_none());
    assert!(unit.sight.is_none());
}

#[test]
fn team_veterancy_overrides_only_new_reinforcements() {
    for (action, level, expected) in [
        (7, 3, 2),
        (80, 2, 1),
        (107, 3, 2),
        (7, 0, 0),
        (7, 1, 1),
        (7, 4, 1),
    ] {
        let mut session = BattleSession::new();
        let mut body = start_body();
        body["campaign"] = json!(true);
        body["rules"] = rules_sections();
        body["rules"]["Countries"] = json!([["0", "Greeks"], ["1", "Russians"]]);
        body["rules"]["Russians"] = json!([["Side", "Nod"], ["VeteranInfantry", "E1"]]);
        body["scenario"] = scenario_timer_sections();
        body["scenario"]["team1"]
            .as_array_mut()
            .unwrap()
            .push(json!(["VeteranLevel", level.to_string()]));
        body["scenario"]["Actions"] = json!([["trig1", format!("1,{action},0,team1,0,0,0,0,A")]]);
        body["types"] = json!({"1":"E1","2":"E1"});
        body["owners"] = json!({"1":"Greece","2":"Soviets"});
        body["units"] = json!([
            {"id":1,"side":0,"kind":0,"x":1,"y":1,"hp":100},
            {"id":2,"side":1,"kind":0,"x":6,"y":5,"hp":100}
        ]);
        body["mapVeterancy"] = json!([[2, 0]]);
        assert!(matches!(
            handle(&mut session, &body),
            BattleResponse::State { .. }
        ));
        for ticks in [8, 7] {
            handle(&mut session, &json!({"op":"step","ticks":ticks}));
        }
        assert_eq!(session.battle.as_ref().unwrap().units().len(), 4);
        assert_eq!(
            [session.unit_rank(3), session.unit_rank(4)],
            [expected; 2],
            "action {action} level {level}"
        );
        assert_eq!(session.unit_rank(2), 0);
    }
}

#[test]
fn map_trigger_seconds_count_from_the_first_live_frame_in_both_profiles() {
    for profile in ["ra2", "yuri"] {
        for kind in [13, 47] {
            let mut body = start_body();
            body["campaign"] = json!(true);
            body["profileId"] = json!(profile);
            body["width"] = json!(12);
            body["height"] = json!(12);
            body["blocked"] = json!([]);
            body["rules"] = rules_sections();
            body["scenario"] = scenario_timer_sections();
            body["scenario"]["Events"] = json!([["trig1", format!("1,{kind},0,1")]]);
            body["types"] = json!({"1": "E1"});
            body["units"] = json!([
                {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100}
            ]);
            let mut session = BattleSession::new();
            assert!(matches!(
                open_spot_fixture(&mut session, &body),
                BattleResponse::State { tick: 0, .. }
            ));
            for (steps, expected) in [(8, 1), (7, 1), (1, 3)] {
                let state = handle(&mut session, &json!({"op": "step", "ticks": steps}));
                let BattleResponse::State { units, .. } = state else {
                    panic!("missing scenario state for {profile} and event {kind}: {state:?}");
                };
                assert_eq!(units.len(), expected, "{profile} event {kind}");
            }
        }
    }
}

#[test]
fn campaign_scenario_reinforces_on_timer_with_stable_ids() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["campaign"] = json!(true);
    body["rules"] = rules_sections();
    body["scenario"] = scenario_timer_sections();
    body["types"] = json!({ "1": "E1" });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100}
    ]);
    let started = handle(&mut session, &body);
    let BattleResponse::State { units, tick, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    assert_eq!(tick, 0);
    assert_eq!(units.len(), 1);

    // Events=1,47,0,1 → the first second ends on tick 15.
    handle(&mut session, &json!({"op": "step", "ticks": 8}));
    handle(&mut session, &json!({"op": "step", "ticks": 6}));
    let mid = handle(&mut session, &json!({"op": "state"}));
    let BattleResponse::State { units, tick, .. } = mid else {
        panic!("expected state, got {mid:?}");
    };
    assert_eq!(tick, 14);
    assert_eq!(units.len(), 1);

    // Tick 15 fires once.
    handle(&mut session, &json!({"op": "step", "ticks": 1}));
    let after = handle(&mut session, &json!({"op": "state"}));
    let BattleResponse::State { units, tick, .. } = after else {
        panic!("expected state, got {after:?}");
    };
    assert_eq!(tick, 15);
    let reinforcements: Vec<_> = units
        .iter()
        .filter(|u| u.id > 1 && u.type_id.as_deref() == Some("E1"))
        .collect();
    assert_eq!(reinforcements.len(), 2);
    assert_eq!(reinforcements[0].id, 2);
    assert_eq!(reinforcements[1].id, 3);
    assert_eq!(reinforcements[0].side, 1);
    assert_eq!(reinforcements[0].max_hp, Some(125));
    assert_eq!(reinforcements[0].hp, 125);

    // One-shot: further time does not repeat.
    handle(&mut session, &json!({"op": "step", "ticks": 8}));
    let later = handle(&mut session, &json!({"op": "state"}));
    let BattleResponse::State { units, tick, .. } = later else {
        panic!("expected state, got {later:?}");
    };
    assert_eq!(tick, 23);
    assert_eq!(
        units
            .iter()
            .filter(|u| u.id > 1 && u.type_id.as_deref() == Some("E1"))
            .count(),
        2
    );
}

#[test]
fn verses_missing_default_full_and_explicit_zero_kept() {
    assert_eq!(verses_array(&[]), [1000; VERSE_SLOTS]);
    let mut expected = [1000; VERSE_SLOTS];
    expected[0] = 500;
    expected[1] = 0;
    expected[2] = 250;
    assert_eq!(verses_array(&[500, 0, 250]), expected);

    // Weapon with empty Verses still configures non-zero verses so damage applies.
    let techno = Techno {
        construction: None,
        burst_tail: Box::default(),
        id: "E1".into(),
        index: 0,
        kind: 0,
        strength: 125,
        speed: 4,
        sight: 5,
        reveal_to_all: false,
        cost: 0,
        power: 0,
        image: String::new(),
        owner: Vec::new(),
        prerequisites: Vec::new(),
        armor: "none".into(),
        primary: Some(crate::rules::Weapon {
            radiation: None,
            flak_scatter_256: 0,
            damage: 25,
            range_256: 5 * 256,
            rof: 20,
            warhead: String::new(),
            verses: Vec::new(),
            targets: 1,
            ballistics: rera21_sim::battle::Ballistics::default(),
            guided: false,
            omni: false,
        }),
        secondary: None,
        harvester: false,
        refinery: false,
        factory: String::new(),
        mobility: 0,
        tech_level: 0,
        build_cat: String::new(),
        deploys_into: String::new(),
        deploy_facing: 4,
        undeploys_into: String::new(),
        passengers: 0,
        size: 1,
        size_limit: 1,
        open_topped: false,
        brace: false,
        infantry_deploy: None,
        special: rera21_sim::battle::Special::default(),
        spin: None,
        quarters: Default::default(),
        naval: NavalProfile::default(),
        body_rates: None,
        wing: None,
        movement_scale: 0,
        locomotor: None,
        fixed_route: false,
        speed_class: None,
        jumpjet: None,
        lift_motion: [0; 7],
        drive_acceleration: None,
        marquee: Some(true),
        selectable_combatant: true,
        search: Default::default(),
        threat_posed: None,
        to_protect: false,
        unsellable: false,
        c4_delay: None,
        close_range: false,
        can_c4: false,
        guard_range_256: 0,
        air_range_bonus_256: 0,
        no_passive: false,
        foundation: None,
        water_bound: false,
        adjacent: 1,
        insignificant: false,
        tick_tank: false,
        returnable: false,
        needs_engineer: false,
        wall: false,
        can_be_occupied: false,
        construction_yard: false,
        turret: None,
        turret_spins: false,
        turret_rotate_sound: false,
        pips_draw_for_all: false,
        body_turn: None,
    };
    let spec = techno_to_spec(&techno);
    assert_eq!(spec.damage, 25);
    assert_eq!(spec.verses, [1000; VERSE_SLOTS]);
    assert_eq!(spec.targets, 1);
    assert!(spec.secondary.is_none());
}

fn sample_weapon(targets: u8, damage: i32, range_256: i32, rof: u16) -> crate::rules::Weapon {
    crate::rules::Weapon {
        radiation: None,
        flak_scatter_256: 0,
        damage,
        range_256,
        rof,
        warhead: String::new(),
        verses: vec![1000; VERSE_SLOTS],
        targets,
        ballistics: rera21_sim::battle::Ballistics::default(),
        guided: false,
        omni: false,
    }
}

fn sample_techno(
    primary: Option<crate::rules::Weapon>,
    secondary: Option<crate::rules::Weapon>,
) -> Techno {
    let promoted = primary.is_none() && secondary.is_some();
    let mut naval = NavalProfile::default();
    naval.promoted = promoted;
    Techno {
        construction: None,
        burst_tail: Box::default(),
        id: "UNIT".into(),
        index: 0,
        kind: 1,
        strength: 300,
        speed: 6,
        sight: 6,
        reveal_to_all: false,
        cost: 0,
        power: 0,
        image: String::new(),
        owner: Vec::new(),
        prerequisites: Vec::new(),
        armor: "heavy".into(),
        primary,
        secondary,
        harvester: false,
        refinery: false,
        factory: String::new(),
        mobility: 0,
        tech_level: 0,
        build_cat: String::new(),
        deploys_into: String::new(),
        deploy_facing: 4,
        undeploys_into: String::new(),
        passengers: 0,
        size: 1,
        size_limit: 1,
        open_topped: false,
        brace: false,
        infantry_deploy: None,
        special: rera21_sim::battle::Special::default(),
        spin: None,
        quarters: Default::default(),
        naval,
        body_rates: None,
        wing: None,
        movement_scale: 0,
        locomotor: None,
        fixed_route: false,
        speed_class: None,
        jumpjet: None,
        lift_motion: [0; 7],
        drive_acceleration: None,
        marquee: Some(true),
        selectable_combatant: true,
        search: Default::default(),
        threat_posed: None,
        to_protect: false,
        unsellable: false,
        c4_delay: None,
        close_range: false,
        can_c4: false,
        guard_range_256: 0,
        air_range_bonus_256: 0,
        no_passive: false,
        foundation: None,
        water_bound: false,
        adjacent: 1,
        insignificant: false,
        tick_tank: false,
        returnable: false,
        needs_engineer: false,
        wall: false,
        can_be_occupied: false,
        construction_yard: false,
        turret: None,
        turret_spins: false,
        turret_rotate_sound: false,
        pips_draw_for_all: false,
        body_turn: None,
    }
}

#[test]
fn techno_to_spec_binds_targets_and_secondary() {
    let techno = sample_techno(
        Some(sample_weapon(1, 40, 4 * 256, 40)),
        Some(sample_weapon(2, 25, 8 * 256, 15)),
    );
    let spec = techno_to_spec(&techno);
    assert_eq!(spec.targets, 1);
    assert_eq!(spec.damage, 40);
    assert_eq!(spec.range_256, 4 * 256);
    assert_eq!(spec.rof, 40);
    let secondary = spec.secondary.expect("secondary bound");
    assert_eq!(secondary.targets, 2);
    assert_eq!(secondary.damage, 25);
    assert_eq!(secondary.range_256, 8 * 256);
    assert_eq!(secondary.rof, 15);
}

#[test]
fn techno_to_spec_promotes_lone_secondary_without_duplicating() {
    let techno = sample_techno(None, Some(sample_weapon(2, 30, 6 * 256, 20)));
    assert!(techno.naval.promoted);
    let spec = techno_to_spec(&techno);
    assert_eq!(spec.targets, 2);
    assert_eq!(spec.damage, 30);
    assert_eq!(spec.range_256, 6 * 256);
    assert_eq!(spec.rof, 20);
    assert!(spec.secondary.is_none());
}

#[test]
fn configuring_a_new_type_replaces_air_range_without_changing_the_weapon() {
    let mut battle = Battle::new(
        16,
        4,
        vec![
            Unit {
                id: 1,
                side: 0,
                kind: 1,
                x: 1,
                y: 1,
                hp: 200,
            },
            Unit {
                id: 2,
                side: 1,
                kind: 1,
                x: 9,
                y: 1,
                hp: 200,
            },
        ],
        vec![false; 64],
    );
    assert!(battle.set_mobility(2, rera21_sim::battle::MOBILITY_FLY));
    let mut techno = sample_techno(Some(sample_weapon(3, 25, 6 * 256, 50)), None);
    techno.air_range_bonus_256 = 4 * 256;
    assert!(configure_techno(&mut battle, 1, &techno));
    assert!(battle.in_attack_range(0, 1, 8));
    techno.air_range_bonus_256 = 0;
    assert!(configure_techno(&mut battle, 1, &techno));
    assert!(!battle.in_attack_range(0, 1, 8));
}

#[test]
fn configure_techno_binds_naval_profile() {
    let mut battle = Battle::new(
        4,
        4,
        vec![Unit {
            id: 1,
            side: 0,
            x: 1,
            y: 1,
            hp: 100,
            kind: 0,
        }],
        vec![false; 16],
    );
    let mut techno = sample_techno(
        Some(sample_weapon(1, 25, 5 * 256, 20)),
        Some(sample_weapon(1, 55, 5 * 256, 40)),
    );
    {
        let mut naval = NavalProfile::default();
        naval.land = 2;
        naval.sea = 4;
        naval.floats = true;
        naval.naval = true;
        techno.naval = naval;
    }
    assert!(configure_techno(&mut battle, 1, &techno));
    assert!(!configure_techno(&mut battle, 99, &techno));
}

#[test]
fn configure_techno_binds_turret_guided_omni_and_skips_without() {
    let mut battle = Battle::new(
        4,
        4,
        vec![
            Unit {
                id: 1,
                side: 0,
                x: 1,
                y: 1,
                hp: 240,
                kind: 1,
            },
            Unit {
                id: 2,
                side: 0,
                x: 2,
                y: 1,
                hp: 240,
                kind: 1,
            },
        ],
        vec![false; 16],
    );
    let mut gun = sample_weapon(1, 25, 5 * 256, 20);
    gun.guided = false;
    gun.omni = false;
    let mut missile = sample_weapon(1, 40, 6 * 256, 30);
    missile.guided = true;
    missile.omni = true;
    let mut turreted = sample_techno(Some(gun), Some(missile.clone()));
    turreted.turret = Some(360);
    turreted.body_turn = Some(360);
    assert!(configure_techno(&mut battle, 1, &turreted));
    // Map raw 64 is east → 270° after map-forward (owned in sim); no extra remap here.
    assert!(battle.seed_turret(1, 64));
    assert_eq!(battle.turret_yaw32(1), Some(270 * 32));

    let mut plain = sample_techno(Some(sample_weapon(1, 25, 5 * 256, 20)), None);
    plain.body_turn = Some(0);
    assert!(plain.turret.is_none());
    assert!(configure_techno(&mut battle, 2, &plain));
    assert!(!battle.seed_turret(2, 0));
    assert_eq!(battle.turret_yaw32(2), None);
    assert!(battle.seed_body_yaw(2, 128));
    assert_eq!(
        battle.scripted_body_yaw32(2),
        None,
        "seed alone is not scripted"
    );

    // Lone secondary promotes into primary guided/omni slot.
    let mut only_sec = sample_techno(None, Some(missile));
    only_sec.turret = Some(180);
    only_sec.body_turn = Some(180);
    assert!(only_sec.naval.promoted);
    assert!(configure_techno(&mut battle, 1, &only_sec));
    assert!(battle.seed_turret(1, 0));
    assert_eq!(battle.turret_yaw32(1), Some(0));
}

#[test]
fn barred_type_skips_acquire_allows_attack_and_capture() {
    // Armed player base must not auto-hit a barred neighbor.
    let mut battle = Battle::new(
        4,
        1,
        vec![
            Unit {
                id: 1,
                side: 0,
                kind: KIND_BASE,
                x: 0,
                y: 0,
                hp: 400,
            },
            Unit {
                id: 2,
                side: 1,
                kind: KIND_BASE,
                x: 1,
                y: 0,
                hp: 400,
            },
        ],
        vec![false; 4],
    );
    let mut gun = sample_techno(Some(sample_weapon(1, 25, 5 * 256, 8)), None);
    gun.kind = KIND_BASE;
    let mut mark = sample_techno(None, None);
    mark.kind = KIND_BASE;
    mark.search.barred = true;
    assert!(configure_techno(&mut battle, 1, &gun));
    assert!(configure_techno(&mut battle, 2, &mark));
    for _ in 0..40 {
        battle.tick();
    }
    assert_eq!(battle.units().iter().find(|u| u.id == 2).unwrap().hp, 400);
    battle.attack(&[1], 2);
    for _ in 0..40 {
        battle.tick();
    }
    assert!(battle.units().iter().find(|u| u.id == 2).unwrap().hp < 400);

    // Engineer capture still consumes a barred capturable building.
    let mut battle = Battle::new(
        4,
        1,
        vec![
            Unit {
                id: 1,
                side: 0,
                kind: 0,
                x: 0,
                y: 0,
                hp: 100,
            },
            Unit {
                id: 2,
                side: 1,
                kind: KIND_BASE,
                x: 1,
                y: 0,
                hp: 400,
            },
        ],
        vec![false; 4],
    );
    let mut eng = sample_techno(None, None);
    eng.special.engineer = true;
    let mut cap = sample_techno(None, None);
    cap.kind = KIND_BASE;
    cap.search.barred = true;
    cap.special.capturable = true;
    assert!(configure_techno(&mut battle, 1, &eng));
    assert!(configure_techno(&mut battle, 2, &cap));
    assert!(battle.capture(1, 2));
    for _ in 0..8 {
        battle.tick();
    }
    let owned = battle.units().iter().find(|u| u.id == 2).unwrap();
    assert_eq!(owned.side, 0);
    assert!(owned.hp > 0);
}

#[test]
fn flak_scatter_follows_the_bound_slot_and_clears_on_transform() {
    let unit = Unit {
        id: 1,
        side: 0,
        kind: 1,
        x: 0,
        y: 0,
        hp: 300,
    };
    let mut battle = Battle::new(4, 1, vec![unit], vec![false; 4]);
    let mut techno = sample_techno(
        Some(sample_weapon(1, 20, 5 * 256, 15)),
        Some(sample_weapon(2, 40, 12 * 256, 20)),
    );
    techno.secondary.as_mut().unwrap().flak_scatter_256 = 512;
    assert!(configure_techno(&mut battle, 1, &techno));
    assert_eq!(battle.impact_profile(1, 0).flak_scatter_256, 0);
    assert_eq!(battle.impact_profile(1, 1).flak_scatter_256, 512);
    techno.primary = None;
    assert!(configure_techno(&mut battle, 1, &techno));
    assert_eq!(battle.impact_profile(1, 0).flak_scatter_256, 512);
    assert_eq!(battle.impact_profile(1, 1).flak_scatter_256, 0);
    techno.secondary.as_mut().unwrap().flak_scatter_256 = 0;
    assert!(configure_techno(&mut battle, 1, &techno));
    assert_eq!(battle.impact_profile(1, 0).flak_scatter_256, 0);
}

#[test]
fn configure_techno_binds_weapon_rad_hit_impact() {
    let mut battle = Battle::new(
        4,
        1,
        vec![Unit {
            id: 1,
            side: 0,
            kind: 1,
            x: 0,
            y: 0,
            hp: 300,
        }],
        vec![true; 4],
    );
    use crate::rules::RadHitSpec;
    let mut techno = sample_techno(
        Some(sample_weapon(1, 20, 5 * 256, 15)),
        Some(sample_weapon(1, 10, 4 * 256, 20)),
    );
    techno.primary.as_mut().unwrap().radiation = Some(RadHitSpec {
        level: 80,
        radius_256: 768,
    });
    techno.secondary.as_mut().unwrap().radiation = Some(RadHitSpec {
        level: 40,
        radius_256: 512,
    });
    assert!(configure_techno(&mut battle, 1, &techno));
    let primary = battle.impact_profile(1, 0);
    assert_eq!(primary.rad_level, 80);
    assert_eq!(primary.rad_radius_256, 768);
    let secondary = battle.impact_profile(1, 1);
    assert_eq!(secondary.rad_level, 40);
    assert_eq!(secondary.rad_radius_256, 512);
    // A lone secondary moves to slot zero on transformation.
    techno.primary = None;
    assert!(configure_techno(&mut battle, 1, &techno));
    assert_eq!(battle.impact_profile(1, 0).rad_level, 40);
    assert_eq!(battle.impact_profile(1, 1).rad_level, 0);
    techno.secondary.as_mut().unwrap().radiation = None;
    assert!(configure_techno(&mut battle, 1, &techno));
    assert_eq!(battle.impact_profile(1, 0).rad_level, 0);
    assert_eq!(battle.impact_profile(1, 1).rad_radius_256, 0);
}

fn vehicle_loss_map() -> serde_json::Value {
    json!({
        "op": "start", "profileId": "ra2", "width": 8, "height": 4, "blocked": [],
        "rules": {
            "InfantryTypes": [["0", "GUNNER"]],
            "VehicleTypes": [["0", "HULL"]],
            "GUNNER": [["Strength", "200"], ["Sight", "7"], ["Primary", "Cannon"]],
            "HULL": [["Strength", "20"], ["Sight", "2"], ["Explosion", "Blast"]],
            "Cannon": [["Damage", "100"], ["Range", "6"], ["ROF", "80"],
                       ["Projectile", "Shell"], ["Warhead", "Payload"]],
            "Shell": [["Arcing", "no"]],
            "Payload": [["Verses", "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"]]
        },
        "types": {"1": "GUNNER", "2": "HULL", "3": "HULL"},
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
            {"id": 2, "side": 1, "kind": 1, "x": 3, "y": 1, "hp": 20},
            {"id": 3, "side": 1, "kind": 1, "x": 7, "y": 3, "hp": 20}
        ]
    })
}

#[test]
fn a_batched_building_loss_keeps_its_type_and_center_after_culling() {
    let mut start = vehicle_loss_map();
    start["rules"]["BuildingTypes"] = json!([["0", "WORKSHOP"]]);
    start["rules"]["WORKSHOP"] =
        json!([["Strength", "20"], ["Explosion", "Blast"], ["Sight", "2"]]);
    start["units"][1]["kind"] = json!(2);
    start["types"]["2"] = json!("WORKSHOP");
    start["foundations"] = json!({"2":[3,2]});
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &start),
        BattleResponse::State { .. }
    ));
    session.configure_combat_losses(|name, _| {
        if name == "WORKSHOP" {
            debris::Profile {
                explosions: 1,
                explosions_ticks: vec![24],
                ..Default::default()
            }
        } else {
            debris::Profile::default()
        }
    });
    handle(&mut session, &json!({"op":"attack", "ids":[1], "target":2}));
    let response = handle(&mut session, &json!({"op":"step", "ticks":8}));
    let BattleResponse::State { units, .. } = response else {
        panic!()
    };
    assert!(!units.iter().any(|u| u.id == 2));
    let mut deaths = session.drain_combat_effects();
    let (event, kind, loss) = deaths.next().unwrap();
    assert_eq!(event.kind, CombatVisualKind::BuildingDeath);
    assert_eq!(event.footprint, (3, 2));
    assert_eq!(kind.as_deref(), Some("WORKSHOP"));
    let loss = loss.unwrap();
    assert_eq!(&loss.origin[..2], &[4 * 256, 256 + 128]);
    assert_eq!(loss.explosion, Some(0));
    assert!(deaths.next().is_none());
}

#[test]
fn fragment_trails_landing_and_marks_are_independent_of_presentation_batches() {
    let start = vehicle_loss_map();
    let run = |steps: &[u32]| {
        let mut session = BattleSession::new();
        assert!(matches!(
            handle(&mut session, &start),
            BattleResponse::State { .. }
        ));
        let effect = |name: &[u8]| {
            let mut e = debris::Effect {
                ticks: 9,
                ..Default::default()
            };
            e.name[..name.len()].copy_from_slice(name);
            e
        };
        session.configure_vehicle_losses(|_, _| debris::Profile {
            min: 1,
            max: 2,
            pieces: vec![debris::Launch {
                horizontal: 0,
                vertical: (0, 0),
                spin: (0, 0),
                voxel: false,
                delay: (1, 1),
            }],
            materials: vec![debris::Material {
                interval: 2,
                trailer: effect(b"TRAIL"),
                expire: effect(b"CONTACT"),
                ..Default::default()
            }],
            ..Default::default()
        });
        let mut marks = GroundMarks::new(
            8,
            vec![true; 32],
            vec![FieldSmudge {
                x: 0,
                y: 0,
                kind: 4,
                width: 1,
                height: 1,
                crater: false,
                burn: true,
            }],
        );
        marks.animation(
            "CONTACT",
            GroundEffect {
                scorch: true,
                delay: 4,
                ..Default::default()
            },
        );
        session.configure_ground_marks(marks);
        let order = json!({"op": "attack", "ids": [1], "target": 2});
        assert!(matches!(
            handle(&mut session, &order),
            BattleResponse::State { .. }
        ));
        let mut events = Vec::new();
        let mut effects = Vec::new();
        let mut now = 0;
        for &n in steps {
            now += n;
            let state = handle(&mut session, &json!({"op":"step", "ticks": n}));
            assert!(matches!(state, BattleResponse::State { tick, .. } if tick == now));
            events.extend(session.drain_combat_effects());
            effects.extend(session.drain_fragment_effects());
            assert_eq!(session.drain_fragment_effects().count(), 0);
        }
        assert_eq!(events.len(), 1);
        let loss = events[0].2.as_ref().unwrap();
        assert_eq!(loss.pieces.len(), 1);
        assert!(session.fragment_sample(loss.first_piece_id).is_none());
        assert!(effects.iter().any(|e| e.name == effect(b"TRAIL").name));
        let contact = effects.last().unwrap();
        assert!(contact.on_ground && contact.name == effect(b"CONTACT").name);
        assert_eq!(contact.position, [768, 256, 0]);
        let marks = session.ground_marks().to_vec();
        assert_eq!(marks.len(), 1);
        assert_eq!((marks[0].x, marks[0].y, marks[0].kind), (3, 1, 4));
        (events, effects, marks)
    };
    assert_eq!(run(&[1; 16]), run(&[3, 5, 8]));
}

#[test]
fn a_batched_vehicle_loss_keeps_its_type_after_removal_and_drains_once() {
    let mut session = BattleSession::new();
    let start = vehicle_loss_map();
    assert!(matches!(
        handle(&mut session, &start),
        BattleResponse::State { .. }
    ));
    let order = json!({"op": "attack", "ids": [1], "target": 2});
    assert!(matches!(
        handle(&mut session, &order),
        BattleResponse::State { .. }
    ));
    let state = handle(&mut session, &json!({"op": "step", "ticks": 8}));
    let BattleResponse::State { units, tick, .. } = state else {
        panic!()
    };
    assert!(!units.iter().any(|u| u.id == 2));
    let events: Vec<_> = session.drain_combat_visuals().collect();
    assert_eq!(events.len(), 1);
    let (event, name) = &events[0];
    assert_eq!(event.kind, CombatVisualKind::VehicleDeath);
    assert_eq!(name.as_deref(), Some("HULL"));
    assert!(event.tick < tick);
    assert_eq!((event.target, event.x, event.y), (2, 3, 1));
    assert!(session.drain_combat_visuals().next().is_none());
}

#[test]
fn renewed_battle_uses_current_impact_rules_for_instant_and_delayed_fire() {
    let mut session = BattleSession::new();
    for (arc, bright, anim, expected, light) in [
        ("no", "yes", "TINY,SMALL,MED", "MED", Some(21u8)),
        ("yes", "no", "DUST,SPARK", "SPARK", None),
    ] {
        let body = json!({
            "op": "start", "profileId": "ra2", "width": 8, "height": 4, "blocked": [],
            "rules": {
                "InfantryTypes": [["0", "GUNNER"], ["1", "MARK"]],
                "GUNNER": [["Strength", "200"], ["Sight", "7"], ["Primary", "Cannon"]],
                "MARK": [["Strength", "400"], ["Sight", "2"]],
                "Cannon": [["Damage", "65"], ["Range", "6"], ["ROF", "80"],
                           ["Projectile", "Shell"], ["Warhead", "Payload"], ["Bright", "yes"]],
                "Shell": [["Arcing", arc]],
                "Payload": [["Verses", "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"],
                            ["AnimList", anim], ["Bright", bright]]
            },
            "types": { "1": "GUNNER", "2": "MARK" },
            "units": [
                {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
                {"id": 2, "side": 1, "kind": 0, "x": 3, "y": 1, "hp": 100}
            ]
        });
        assert!(matches!(
            handle(&mut session, &body),
            BattleResponse::State { .. }
        ));
        let order = json!({"op": "attack", "ids": [1], "target": 2});
        assert!(matches!(
            handle(&mut session, &order),
            BattleResponse::State { .. }
        ));
        let mut shots = Vec::new();
        let mut impacts = Vec::new();
        for _ in 0..4 {
            let BattleResponse::State {
                shots: launches,
                impacts: contacts,
                ..
            } = handle(&mut session, &json!({"op": "step", "ticks": 4}))
            else {
                panic!("expected a running battle");
            };
            shots.extend(*launches);
            if let Some(rows) = contacts {
                impacts.extend(*rows);
            }
        }
        assert_eq!(shots.len(), 1);
        assert_eq!(impacts.len(), 1);
        assert_eq!(shots[0].anim, expected);
        assert_eq!(shots[0].impact_light, None);
        assert_eq!(shots[0].flight > 0, arc == "yes");
        assert_eq!(impacts[0].tick, shots[0].tick + u32::from(shots[0].flight));
        assert_eq!(impacts[0].anim, expected);
        assert_eq!(impacts[0].impact_light, light);
        let json = serde_json::to_value(&impacts[0]).unwrap();
        assert_eq!(
            json.get("impact_light").and_then(|n| n.as_u64()),
            light.map(u64::from)
        );
    }
}

#[test]
fn guard_range_limits_auto_fire_explicit_attack_still_hits() {
    // GuardRange=3 with weapon Range=8: Chebyshev 5 stays in weapon range but
    // outside auto-acquire; idle ticks must not damage; explicit attack may.
    let rules = json!({
        "InfantryTypes": [["0", "GUNNER"], ["1", "MARK"]],
        "GUNNER": [
            ["Strength", "200"],
            ["Speed", "0"],
            ["Sight", "8"],
            ["Armor", "none"],
            ["Primary", "LongGun"],
            ["GuardRange", "3"]
        ],
        "MARK": [
            ["Strength", "400"],
            ["Speed", "0"],
            ["Sight", "2"],
            ["Armor", "none"],
            ["Primary", "none"]
        ],
        "LongGun": [
            ["Damage", "25"],
            ["Range", "8"],
            ["ROF", "8"],
            ["Warhead", "SA"]
        ],
        "SA": [["Verses", "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"]]
    });
    let mut session = BattleSession::new();
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 10,
        "height": 4,
        "blocked": [],
        "rules": rules,
        "types": { "1": "GUNNER", "2": "MARK" },
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 0, "y": 0, "hp": 100},
            {"id": 2, "side": 1, "kind": 0, "x": 5, "y": 0, "hp": 100}
        ]
    });
    let started = handle(&mut session, &body);
    let BattleResponse::State { mut tick, .. } = started else {
        panic!("expected state after start");
    };
    for _ in 0..5 {
        let stepped = handle(&mut session, &json!({"op": "step", "ticks": 8}));
        let BattleResponse::State { tick: next, .. } = stepped else {
            panic!("expected state after idle step");
        };
        assert!(next > tick, "idle step must advance tick");
        tick = next;
    }
    let BattleResponse::State { units, .. } = handle(&mut session, &json!({"op": "state"})) else {
        panic!("expected state after idle");
    };
    let mark = units.iter().find(|u| u.id == 2).expect("mark present");
    assert_eq!(
        mark.hp, 400,
        "auto-acquire must not fire at dist 5 with GuardRange 3"
    );

    assert!(matches!(
        handle(
            &mut session,
            &json!({"op": "attack", "ids": [1], "target": 2})
        ),
        BattleResponse::State { .. }
    ));
    for _ in 0..5 {
        let stepped = handle(&mut session, &json!({"op": "step", "ticks": 8}));
        let BattleResponse::State { tick: next, .. } = stepped else {
            panic!("expected state after attack step");
        };
        assert!(next > tick, "attack step must advance tick");
        tick = next;
    }
    let BattleResponse::State { units, .. } = handle(&mut session, &json!({"op": "state"})) else {
        panic!("expected state after attack");
    };
    let mark = units.iter().find(|u| u.id == 2).expect("mark present");
    assert!(
        mark.hp < 400,
        "explicit attack must still damage within weapon range"
    );
}

#[test]
fn unsellable_blocks_player_sell_script_still_sells() {
    let rules = json!({
        "InfantryTypes": [["0", "E1"]],
        "BuildingTypes": [["0", "PROP"]],
        "E1": [
            ["Strength", "100"],
            ["Speed", "4"],
            ["Sight", "5"]
        ],
        "PROP": [
            ["Strength", "200"],
            ["Cost", "400"],
            ["Sight", "2"],
            ["Unsellable", "yes"],
            ["Insignificant", "yes"]
        ]
    });
    let mut session = BattleSession::new();
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [],
        "rules": rules,
        "types": { "1": "E1", "2": "E1", "3": "PROP" },
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
            {"id": 2, "side": 1, "kind": 0, "x": 6, "y": 4, "hp": 100},
            {"id": 3, "side": 0, "kind": 2, "x": 3, "y": 2, "hp": 200}
        ]
    });
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        handle(&mut session, &json!({"op": "sell", "id": 3})),
        BattleResponse::error("invalid_request")
    );
    let BattleResponse::State { units, .. } = handle(&mut session, &json!({"op": "state"})) else {
        panic!("expected state");
    };
    assert!(units.iter().any(|u| u.id == 3 && u.hp > 0));

    // Campaign action 60 sells the same unsellable id via scenario_sell.
    let mut session = BattleSession::new();
    let mut campaign = body;
    campaign["campaign"] = json!(true);
    campaign["objectTags"] = json!({ "3": "tagSell" });
    campaign["scenario"] = json!({
        "Basic": [["Player", "Greece"]],
        "Greece": [["Country", "Greeks"], ["Allies", "Greece"]],
        "Soviets": [["Country", "Russians"], ["Allies", "Soviets"]],
        "Houses": [["0", "Greece"], ["1", "Soviets"]],
        "Tags": [["tagSell", "0,Sell,sellTrig"]],
        "Triggers": [["sellTrig", "Greece,<none>,Sell,0,1,1,1,0"]],
        "Events": [["sellTrig", "1,8,0,0"]],
        "Actions": [["sellTrig", "1,60,0,0,0,0,0,0,A"]]
    });
    let BattleResponse::State { units, .. } = handle(&mut session, &campaign) else {
        panic!("expected campaign state");
    };
    assert!(!units.iter().any(|u| u.id == 3 && u.hp > 0));
}

#[test]
fn techno_to_spec_unarmed_targets_zero() {
    let techno = sample_techno(None, None);
    let spec = techno_to_spec(&techno);
    assert_eq!(spec.targets, 0);
    assert_eq!(spec.damage, 0);
    assert_eq!(spec.range_256, 0);
    assert!(spec.secondary.is_none());
}

#[test]
fn first_production_catalog_respects_house_level_and_country() {
    for (campaign, level) in [(true, 8), (true, 10), (false, 8), (false, 10)] {
        let mut body = start_body();
        body["rules"] = rules_sections();
        body["rules"]["VehicleTypes"] = json!([["0", "HTK"], ["1", "HEAVY"], ["2", "LIGHT"]]);
        for (name, tech) in [("LIGHT", 8), ("HEAVY", 10)] {
            body["rules"][name] = json!([
                ["Owner", "Americans,French"],
                ["RequiredHouses", "Americans"],
                ["Cost", "1000"],
                ["TechLevel", tech.to_string()]
            ]);
        }
        if campaign {
            body["campaign"] = json!(true);
            body["scenario"] = json!({
                "Basic": [["Player", "West"]],
                "West": [["Country", "Americans"], ["TechLevel", level.to_string()]],
                "Houses": [["0", "West"]]
            });
        } else {
            body["playerCountry"] = json!("Americans");
            body["rules"]["MultiplayerDialogSettings"] = json!([["TechLevel", level.to_string()]]);
        }
        let response = handle(&mut BattleSession::new(), &body);
        let BattleResponse::State { catalog, .. } = response else {
            panic!("start failed")
        };
        let has = |name: &str| catalog.iter().any(|c| c.type_id.eq_ignore_ascii_case(name));
        assert!(has("LIGHT"), "{campaign} {level}");
        assert_eq!(has("HEAVY"), level >= 10, "{campaign} {level}");
    }
}

#[test]
fn lab_infiltration_respects_owner_profile_and_production_level() {
    for (profile, owner, planning, level, weapon, expected) in [
        ("ra2", "North", "1", 8, "", [true, false, false, false]),
        ("ra2", "North", "1", 9, "", [true, true, false, false]),
        ("ra2", "South", "0", 9, "", [false, false, true, false]),
        ("yuri", "South", "0", 9, "", [true, true, false, false]),
        ("yuri", "North", "1", 9, "", [false, false, true, false]),
        ("yuri", "North", "2", 9, "", [false, false, false, true]),
        ("ra2", "North", "0", 9, "SPECIAL", [false; 4]),
        (
            "yuri",
            "North",
            "0",
            9,
            "SPECIAL",
            [true, true, false, false],
        ),
    ] {
        let mut body = start_body();
        body["blocked"] = json!([]);
        body["campaign"] = json!(true);
        body["profileId"] = json!(profile);
        body["scenario"] = json!({
            "Basic":[["Player","Blue"]],
            "Houses":[["0","Blue"],["1","Amber"]],
            "Blue":[["Country","South"],["TechLevel",level.to_string()]],
            "Amber":[["Country",owner]]
        });
        body["rules"] = json!({
            "Countries":[["0","North"],["1","South"]],
            "North":[["Side","GDI"]], "South":[["Side","Nod"]],
            "AI":[["BuildTech","LAB"]],
            "BuildingTypes":[["0","HALL"],["1","LAB"]],
            "InfantryTypes":[["0","AGENT"],["1","EARLY"],["2","LATE"],["3","SECOND"],["4","THIRD"]],
            "HALL":[["Strength","800"],["Factory","InfantryType"],["Owner","North,South"]],
            "SuperWeaponTypes":[["0","SPECIAL"]],
            "LAB":[["Strength","800"],["Spyable","yes"],["AIBasePlanningSide",planning],["SuperWeapon",weapon]],
            "AGENT":[["Strength","100"],["Infiltrate","yes"],["Speed","4"]]
        });
        for (name, tech, key) in [
            ("EARLY", "1", "RequiresStolenAlliedTech"),
            ("LATE", "9", "RequiresStolenAlliedTech"),
            ("SECOND", "1", "RequiresStolenSovietTech"),
            ("THIRD", "1", "RequiresStolenThirdTech"),
        ] {
            body["rules"][name] = json!([
                ["Owner", "North,South"],
                ["Cost", "100"],
                ["TechLevel", tech],
                ["Prerequisite", "HALL"],
                [key, "yes"]
            ]);
        }
        body["types"] = json!({"1":"HALL","2":"LAB","3":"AGENT"});
        body["owners"] = json!({"1":"Blue","2":"Amber","3":"Blue"});
        body["units"] = json!([
            {"id":1,"side":0,"kind":2,"x":1,"y":1,"hp":800},
            {"id":2,"side":1,"kind":2,"x":4,"y":3,"hp":800},
            {"id":3,"side":0,"kind":0,"x":3,"y":3,"hp":100}
        ]);
        let cards = |response: BattleResponse| {
            let BattleResponse::State { catalog, .. } = response else {
                panic!("expected battle state")
            };
            ["EARLY", "LATE", "SECOND", "THIRD"].map(|id| {
                catalog
                    .iter()
                    .any(|card| card.type_id.eq_ignore_ascii_case(id))
            })
        };
        let mut session = BattleSession::new();
        assert_eq!(cards(handle(&mut session, &body)), [false; 4]);
        let order = session.contextual_order(&[3], 2).unwrap();
        assert_eq!(cards(session.dispatch(order)), [false; 4]);
        assert_eq!(
            cards(session.step(2, &[])),
            expected,
            "{profile} {owner} {planning} {level} {weapon}"
        );
        let cue = session.drain_infiltration_cues().next().unwrap();
        assert_eq!(
            cue.kind,
            if !weapon.is_empty() && profile == "ra2" {
                InfiltrationKind::SuperWeapon(0)
            } else {
                InfiltrationKind::Technology
            }
        );
    }
}

#[test]
fn infiltration_updates_already_visible_cards_per_factory() {
    let mut body = start_body();
    body["rules"] = rules_sections();
    body["types"] = json!({"1":"E1","2":"HTK","3":"GACNST"});
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    assert!(!session.veteran_cameo("E1"));
    session.factory.add_veteran_type(1);
    assert!(session.veteran_cameo("E1"));
    assert!(!session.veteran_cameo("HTK"));
    session.factory.add_veteran_type(2);
    assert!(session.veteran_cameo("HTK"));
    assert!(!session.veteran_cameo("GACNST"));
    assert!(!session.veteran_cameo("unknown"));
    assert_eq!(session.unit_rank(1), 0);
}

#[test]
fn factory_rank_is_idempotent_and_preserves_an_equipped_unit() {
    let mut body = start_body();
    body["rules"] = rules_sections();
    body["types"] = json!({"1":"E1","2":"HTK","3":"GACNST"});
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    let b = session.battle.as_mut().unwrap();
    let rules = session.rules.as_ref().unwrap();
    let inf = rules.get("E1").unwrap();
    let inf_bit = factory::veteran_bit_for_factory_kind(1).unwrap();
    let veh_bit = factory::veteran_bit_for_factory_kind(2).unwrap();
    let before = b.units().to_vec();
    factory::promote_if_veteran(b, rules, inf, 1, veh_bit);
    assert_eq!(
        b.veteran_level(1),
        Some(rera21_sim::battle::VeteranLevel::None)
    );
    for _ in 0..2 {
        factory::promote_if_veteran(b, rules, inf, 1, inf_bit);
        assert_eq!(
            b.veteran_level(1),
            Some(rera21_sim::battle::VeteranLevel::Veteran)
        );
    }
    assert_eq!(before, b.units());
    assert_eq!(b.elite_promotion_tick(1), None);
}

#[test]
fn scenario_rank_and_house_lists_are_independent_and_silent() {
    let mut body = start_body();
    body["rules"] = rules_sections();
    body["rules"]["Countries"] = json!([["0", "North"], ["1", "South"]]);
    body["rules"]["North"] = json!([["Side", "GDI"], ["VeteranInfantry", "E1"]]);
    body["rules"]["South"] = json!([["Side", "Nod"], ["VeteranUnits", "HTK"]]);
    body["types"] = json!({"1":"E1","2":"HTK","3":"GACNST"});
    for (country, map, expected) in [
        ("North", json!([]), [1, 0]),
        ("South", json!([]), [0, 0]),
        ("South", json!([[1, 125], [2, 200]]), [1, 2]),
    ] {
        body["playerCountry"] = json!(country);
        body["mapVeterancy"] = map;
        let mut session = BattleSession::new();
        assert!(matches!(
            handle(&mut session, &body),
            BattleResponse::State { .. }
        ));
        assert_eq!([session.unit_rank(1), session.unit_rank(2)], expected);
        assert_eq!(session.unit_rank(3), 0);
        assert!(
            session
                .drain_combat_effects()
                .all(|(e, _, _)| { !matches!(e.kind, CombatVisualKind::Promoted { .. }) })
        );
    }
}

#[test]
fn skirmish_country_is_applied_before_the_first_catalog() {
    let mut body = start_body();
    body["rules"] = rules_sections();
    body["rules"]["BuildingTypes"] = json!([["0", "GACNST"], ["1", "AMRADR"], ["2", "GAAIRC"]]);
    body["rules"]["GACNST"] = json!([["Factory", "BuildingType"], ["Strength", "1000"]]);
    body["rules"]["AMRADR"] = json!([
        ["Owner", "Americans,French"],
        ["RequiredHouses", "Americans"],
        ["Cost", "1000"],
        ["TechLevel", "3"]
    ]);
    body["rules"]["GAAIRC"] = json!([
        ["Owner", "Americans,French"],
        ["ForbiddenHouses", "Americans"],
        ["Cost", "1000"],
        ["TechLevel", "3"]
    ]);
    for (country, expected, hidden) in [
        ("Americans", "AMRADR", "GAAIRC"),
        ("French", "GAAIRC", "AMRADR"),
    ] {
        let mut session = BattleSession::new();
        body["playerCountry"] = json!(country);
        let BattleResponse::State { catalog, .. } = handle(&mut session, &body) else {
            panic!("invalid opening")
        };
        assert!(
            catalog
                .iter()
                .any(|c| c.type_id.eq_ignore_ascii_case(expected))
        );
        assert!(
            !catalog
                .iter()
                .any(|c| c.type_id.eq_ignore_ascii_case(hidden))
        );
    }
}

#[test]
fn skirmish_ai_with_rules_starts_without_error() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["rules"] = rules_sections();
    body["skirmishAi"] = json!(true);
    body["types"] = json!({ "1": "E1", "2": "HTK", "3": "GACNST" });
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));

    // Campaign must not enable base AI even with skirmishAi + rules.
    let mut campaign = start_body();
    campaign["campaign"] = json!(true);
    campaign["rules"] = rules_sections();
    campaign["skirmishAi"] = json!(true);
    campaign["types"] = json!({ "1": "E1" });
    campaign["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100}
    ]);
    assert!(matches!(
        handle(&mut session, &campaign),
        BattleResponse::State { .. }
    ));

    // Legacy no-rules start stays compatible with skirmishAi ignored for base AI.
    let mut legacy = start_body();
    legacy["skirmishAi"] = json!(true);
    assert!(matches!(
        handle(&mut session, &legacy),
        BattleResponse::State { .. }
    ));
}

#[test]
fn spawn_arrivals_limits_huge_count_skips_taken_ids_and_stops_when_full() {
    let mut battle = Battle::new(
        4,
        4,
        vec![Unit {
            id: 1,
            side: 0,
            x: 0,
            y: 0,
            hp: 100,
            kind: 0,
        }],
        vec![false; 16],
    );
    let mut unit_meta = HashMap::new();
    unit_meta.insert(1, UnitMeta::default());
    // Pretend id 2 is reserved so spawn must skip it.
    unit_meta.insert(2, UnitMeta::default());
    let mut next_id = 2;
    spawn_arrivals(
        &mut LiveBattle::new(&mut battle, &Rules::default(), &mut unit_meta, &mut next_id),
        None,
        &mut support::Support::default(),
        vec![Arrival {
            type_id: "E1".into(),
            owner: "Soviets".into(),
            side: 1,
            x: 1,
            y: 1,
            count: u16::MAX,
            heading: 0,
            at_waypoint: false,
            ground_team_lines: 1,
            group: 0,
            veteran_percent: None,
            airlift: None,
        }],
    );
    // Map has 16 cells; one occupied → at most 15 new units, never overwrite id 1/2.
    assert!(battle.units().len() <= 16);
    assert!(battle.units().iter().any(|u| u.id == 1));
    assert!(battle.units().iter().all(|u| u.id != 2));
    assert!(unit_meta.contains_key(&1));
    let spawned: Vec<_> = battle.units().iter().filter(|u| u.id > 1).collect();
    assert!(!spawned.is_empty());
    assert!(spawned.iter().all(|u| u.id >= 3));
    assert!(battle.units().len() < 1 + usize::from(u16::MAX));
}

#[test]
fn invalid_rules_payload_does_not_clobber_live_session() {
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &start_body()),
        BattleResponse::State { tick: 0, .. }
    ));
    handle(&mut session, &json!({"op": "step", "ticks": 2}));

    let mut bad = start_body();
    bad["rules"] = json!("not-sections");
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("invalid_request")
    );
    assert!(matches!(
        handle(&mut session, &json!({"op": "state"})),
        BattleResponse::State { tick: 2, .. }
    ));
}

#[test]
fn legacy_start_without_rules_or_scenario_stays_compatible() {
    let mut session = BattleSession::new();
    let started = handle(&mut session, &start_body());
    let BattleResponse::State { units, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    assert_eq!(units.len(), 3);
    assert_eq!(units.iter().find(|u| u.id == 1).unwrap().hp, 100);
    assert_eq!(units.iter().find(|u| u.id == 2).unwrap().hp, 240);
    assert_eq!(units.iter().find(|u| u.id == 3).unwrap().hp, 800);
    assert!(
        units
            .iter()
            .all(|u| u.type_id.is_none() && u.max_hp.is_none())
    );
}

#[test]
fn scale_hp_helpers_match_baseline_targets() {
    assert_eq!(scale_hp(100, 0, 125), 125);
    assert_eq!(scale_hp(50, 0, 125), 62);
    assert_eq!(scale_hp(240, 1, 300), 300);
    assert_eq!(scale_hp(800, 2, 1000), 1000);
    assert_eq!(armor_index("heavy"), 5);
    assert_eq!(armor_index("none"), 0);
    assert_eq!(armor_index("special_1"), 9);
}

/// WinnerIs / LoserIs house id sits in action params[1].
fn win_lose_action(kind: u32, house_id: u32) -> String {
    format!("1,{kind},0,{house_id},0,0,0,0,A")
}

fn campaign_end_scenario(
    win_kind: u32,
    house_id: u32,
    reinforce_at_seconds: u32,
) -> serde_json::Value {
    json!({
        "Basic": [["Player", "Greece"]],
        "Greece": [["Country", "Greeks"], ["Allies", "Greece"], ["Credits", "10"]],
        "Soviets": [["Country", "Russians"], ["Allies", "Soviets"]],
        "Houses": [["0", "Greece"], ["1", "Soviets"]],
        "Waypoints": [["0", "2003"]],
        "TaskForces": [["0", "tf1"]],
        "tf1": [["0", "2,E1"]],
        "TeamTypes": [["0", "team1"]],
        "team1": [
            ["House", "Soviets"],
            ["TaskForce", "tf1"],
            ["Waypoint", "A"]
        ],
        "Tags": [
            ["tagWin", "0,End,winTrig"],
            ["tagRein", "0,Rein,reinTrig"]
        ],
        "Triggers": [
            ["winTrig", "Greece,<none>,End,0,1,1,1,0"],
            ["reinTrig", "Soviets,<none>,Rein,0,1,1,1,0"]
        ],
        // AnyEvent ends immediately at tick 0; reinforce later must be skipped after end.
        "Events": [
            ["winTrig", "1,8,0,0"],
            ["reinTrig", format!("1,47,0,{reinforce_at_seconds}")]
        ],
        "Actions": [
            ["winTrig", win_lose_action(win_kind, house_id)],
            ["reinTrig", "1,7,0,team1,0,0,0,0,A"]
        ]
    })
}

#[test]
fn skirmish_omits_mission_field() {
    let mut session = BattleSession::new();
    let started = handle(&mut session, &start_body());
    let BattleResponse::State { mission, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    assert!(mission.is_none());
    let encoded = serde_json::to_value(handle(&mut session, &json!({"op": "state"}))).unwrap();
    assert!(encoded.get("mission").is_none());
}

#[test]
fn campaign_snapshot_exposes_mission_and_syncs_tick0_winner() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["campaign"] = json!(true);
    body["rules"] = rules_sections();
    // WinnerIs (1) for Houses id 0 (Greece / player) → winner 0.
    body["scenario"] = campaign_end_scenario(1, 0, 1);
    body["types"] = json!({ "1": "E1" });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100}
    ]);
    let started = handle(&mut session, &body);
    let BattleResponse::State {
        mission,
        winner,
        units,
        tick,
        ..
    } = started
    else {
        panic!("expected state, got {started:?}");
    };
    assert_eq!(tick, 0);
    assert_eq!(winner, Some(0));
    let mission = mission.expect("campaign responses include mission");
    assert_eq!(mission.winner, Some(0));
    assert_eq!(units.len(), 1);

    let encoded = serde_json::to_value(handle(&mut session, &json!({"op": "state"}))).unwrap();
    assert_eq!(encoded["winner"], json!(0));
    assert_eq!(encoded["mission"]["winner"], json!(0));
    assert!(encoded["mission"]["texts"].is_array());
    assert!(encoded["mission"]["revision"].is_number());
}

#[test]
fn a_declared_mission_plays_on_for_the_savour_delay_with_the_controls_locked() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["campaign"] = json!(true);
    body["rules"] = rules_sections();
    let mut scenario = campaign_end_scenario(1, 0, 1);
    // Declare the result one second in.
    for row in scenario["Events"].as_array_mut().unwrap() {
        row[1] = json!("1,13,0,1");
    }
    body["scenario"] = scenario;
    body["types"] = json!({ "1": "E1" });
    body["units"] = json!([{"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100}]);
    handle(&mut session, &body);
    session.settlement.set_savour_delay(5);
    let step = |session: &mut BattleSession| {
        let BattleResponse::State { tick, winner, .. } =
            handle(session, &json!({"op": "step", "ticks": 1}))
        else {
            panic!("step");
        };
        (tick, winner)
    };
    while session.mission_announcement().is_none() {
        assert_eq!(step(&mut session).1, None);
    }
    let declared = step(&mut session).0 - 1;
    assert_eq!(declared, 15);
    assert_eq!(session.mission_announcement(), Some(0));
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "move", "ids": [1], "x": 2, "y": 2})
        ),
        BattleResponse::error("input_locked")
    );
    for tick in declared + 2..declared + 5 {
        assert_eq!(step(&mut session), (tick, None));
    }
    assert_eq!(step(&mut session), (declared + 5, Some(0)));
    // The battle is over and stays where it is.
    assert_eq!(step(&mut session), (declared + 5, Some(0)));
}

#[test]
fn campaign_end_blocks_mission_and_economy_in_same_and_later_steps() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["campaign"] = json!(true);
    body["rules"] = rules_sections();
    // LoserIs (2) naming player house → player defeat → winner 1.
    // Reinforce would fire at scenario second 1 (tick 15) if mission kept advancing.
    body["scenario"] = campaign_end_scenario(2, 0, 1);
    body["faction"] = json!(0);
    body["types"] = json!({ "1": "E1", "3": "GACNST" });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
        {"id": 3, "side": 0, "kind": 2, "x": 0, "y": 0, "hp": 800}
    ]);
    let started = handle(&mut session, &body);
    let BattleResponse::State {
        winner,
        mission,
        credits,
        units,
        ..
    } = started
    else {
        panic!("expected state, got {started:?}");
    };
    assert_eq!(winner, Some(1));
    assert_eq!(mission.as_ref().and_then(|m| m.winner), Some(1));
    let credits_at_end = credits;
    let unit_count_at_end = units.len();
    assert_eq!(unit_count_at_end, 2);

    // Same-batch and later steps must not reinforce (would add 2× E1) or spend/earn.
    handle(&mut session, &json!({"op": "step", "ticks": 8}));
    handle(&mut session, &json!({"op": "step", "ticks": 8}));
    let after = handle(&mut session, &json!({"op": "state"}));
    let BattleResponse::State {
        winner,
        units,
        credits,
        mission,
        tick,
        ..
    } = after
    else {
        panic!("expected state, got {after:?}");
    };
    assert_eq!(tick, 0);
    assert_eq!(winner, Some(1));
    assert_eq!(mission.as_ref().and_then(|m| m.winner), Some(1));
    assert_eq!(units.len(), unit_count_at_end);
    assert!(units.iter().all(|u| u.id <= 3));
    assert_eq!(credits, credits_at_end);

    // The controls stay locked after the end.
    assert_eq!(
        handle(&mut session, &json!({"op": "step", "ticks": 0})),
        BattleResponse::error("invalid_ticks")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "move", "ids": [], "x": 1, "y": 1})
        ),
        BattleResponse::error("input_locked")
    );
}

#[test]
fn boxed_state_fields_keep_flat_json_shape() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["shroud"] = json!(true);
    let started = handle(&mut session, &body);
    let encoded = serde_json::to_value(&started).unwrap();
    assert!(encoded.get("units").and_then(|v| v.as_array()).is_some());
    assert!(encoded.get("shots").and_then(|v| v.as_array()).is_some());
    assert!(encoded.get("impacts").is_none());
    assert!(encoded.get("catalog").and_then(|v| v.as_array()).is_some());
    assert!(encoded.get("depleted").and_then(|v| v.as_array()).is_some());
    // `queue` / `current` are boxed in-process but stay bare array / null in JSON.
    assert!(encoded.get("queue").and_then(|v| v.as_array()).is_some());
    assert!(encoded.get("current").is_some());
    assert!(encoded.get("current").unwrap().is_null());
    let vision = encoded.get("vision").expect("shroud on");
    assert!(vision.get("width").is_some());
    assert!(vision.get("bits").is_some());
    assert!(encoded.get("mission").is_none());
    assert!(encoded.get("cargo").is_none());
    // Optional effects disappear from the wire when absent.
    let shot = serde_json::to_value(ShotDto {
        laser: None,
        impact_light: None,
        animation_id: 0,
        rotary_pair: None,
        gunner_mode: None,
        elite: false,
        from: 1,
        to: 2,
        x: 0,
        y: 0,
        tx: 1,
        ty: 1,
        tick: 0,
        flight: 0,
        style: 0,
        anim: String::new(),
        beam: None,
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        source_lift: 0,
        source_air_height: 0,
        target_air_height: 0,
        arc: None,
        projectile_position: None,
        target_lift: 0,
    })
    .unwrap();
    assert_eq!(shot.get("tick").and_then(|v| v.as_u64()), Some(0));
    assert_eq!(shot.get("flight").and_then(|v| v.as_u64()), Some(0));
    assert_eq!(shot.get("style").and_then(|v| v.as_u64()), Some(0));
    assert_eq!(shot.get("anim").and_then(|v| v.as_str()), Some(""));
    assert!(shot.get("beam").is_none());
    assert!(shot.get("impact_light").is_none());
    assert_eq!(shot.get("slot").and_then(|v| v.as_u64()), Some(0));
    assert_eq!(shot.get("yaw32").and_then(|v| v.as_u64()), Some(0));
    let beamed = serde_json::to_value(ShotDto {
        laser: None,
        impact_light: None,
        animation_id: 0,
        rotary_pair: None,
        gunner_mode: None,
        elite: false,
        from: 1,
        to: 2,
        x: 0,
        y: 0,
        tx: 1,
        ty: 1,
        tick: 0,
        flight: 0,
        style: 0,
        anim: String::new(),
        beam: Some([17, 190, 224]),
        slot: 1,
        yaw32: 2880,
        hull_yaw32: 0,
        source_lift: 0,
        source_air_height: 0,
        target_air_height: 0,
        arc: None,
        projectile_position: None,
        target_lift: 0,
    })
    .unwrap();
    assert_eq!(
        beamed
            .get("beam")
            .and_then(|v| v.as_array())
            .map(|a| { a.iter().filter_map(|x| x.as_u64()).collect::<Vec<_>>() }),
        Some(vec![17, 190, 224])
    );
    assert_eq!(beamed.get("slot").and_then(|v| v.as_u64()), Some(1));
    assert_eq!(beamed.get("yaw32").and_then(|v| v.as_u64()), Some(2880));
}

/// DestroyedAll(house 0) ∧ ElapsedScenarioTime(1s) + LoserIs(0).
/// Player still alive at tick 16 must not settle; reply ABI omits owners.
fn destroy_all_timer_lose_scenario() -> serde_json::Value {
    json!({
        "Basic": [["Player", "Greece"]],
        "Greece": [["Country", "Greeks"], ["Allies", "Greece"], ["Credits", "10"]],
        "Soviets": [["Country", "Russians"], ["Allies", "Soviets"]],
        // Countries.0 must not override Houses.0 when resolving house id 0.
        "Countries": [["0", "ExtraCountry"]],
        "ExtraCountry": [["Country", "ExtraCountry"]],
        "Houses": [["0", "Greece"], ["1", "Soviets"]],
        "Tags": [["tagLose", "0,Lose,loseTrig"]],
        "Triggers": [["loseTrig", "Greece,<none>,Lose,0,1,1,1,0"]],
        "Events": [["loseTrig", "2,11,0,0,13,0,1"]],
        "Actions": [["loseTrig", win_lose_action(2, 0)]]
    })
}

#[test]
fn campaign_owners_wire_and_population_timer_does_not_early_lose() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["campaign"] = json!(true);
    body["rules"] = rules_sections();
    body["scenario"] = destroy_all_timer_lose_scenario();
    body["types"] = json!({ "1": "E1" });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
        {"id": 2, "side": 1, "kind": 0, "x": 6, "y": 4, "hp": 100}
    ]);
    // Real ids accepted; unknown id 99 ignored (bounded, real-id only).
    body["owners"] = json!({
        "1": "Greece",
        "99": "Nobody",
        "2": "Soviets"
    });

    let started = handle(&mut session, &body);
    let encoded = serde_json::to_value(&started).unwrap();
    assert!(encoded.get("owners").is_none());
    let BattleResponse::State {
        winner,
        units,
        mission,
        tick,
        ..
    } = started
    else {
        panic!("expected state, got {started:?}");
    };
    assert_eq!(tick, 0);
    assert_eq!(winner, None);
    assert!(mission.is_some());
    assert!(units.iter().any(|u| u.id == 1 && u.side == 0 && u.hp > 0));

    // Timer half of Events=2,11,0,0,13,0,1 opens at tick 15; DestroyedAll must still block.
    handle(&mut session, &json!({"op": "step", "ticks": 8}));
    handle(&mut session, &json!({"op": "step", "ticks": 8}));
    let after = handle(&mut session, &json!({"op": "state"}));
    let encoded = serde_json::to_value(&after).unwrap();
    assert!(encoded.get("owners").is_none());
    let BattleResponse::State {
        winner,
        units,
        mission,
        tick,
        ..
    } = after
    else {
        panic!("expected state, got {after:?}");
    };
    assert_eq!(tick, 16);
    assert_eq!(winner, None);
    assert_eq!(mission.as_ref().and_then(|m| m.winner), None);
    assert!(units.iter().any(|u| u.id == 1 && u.side == 0 && u.hp > 0));
}

/// Real map form `Events=1,61,2,0,CARRIER` → reinforce when known type is absent.
fn tech_type_absent_scenario() -> serde_json::Value {
    json!({
        "Basic": [["Player", "Greece"]],
        "Greece": [["Country", "Greeks"], ["Allies", "Greece"], ["Credits", "10"]],
        "Soviets": [["Country", "Russians"], ["Allies", "Soviets"]],
        "Houses": [["0", "Greece"], ["1", "Soviets"]],
        "Waypoints": [["0", "2003"]],
        "TaskForces": [["0", "tfCarrier"]],
        "tfCarrier": [["0", "2,E1"]],
        "TeamTypes": [["0", "teamCarrier"]],
        "teamCarrier": [
            ["House", "Soviets"],
            ["TaskForce", "tfCarrier"],
            ["Waypoint", "A"]
        ],
        "Tags": [["tagAbsent", "0,Absent,absentTrig"]],
        "Triggers": [["absentTrig", "Soviets,<none>,Absent,0,1,1,1,0"]],
        "Events": [["absentTrig", "1,61,2,0,CARRIER"]],
        "Actions": [["absentTrig", "1,7,0,teamCarrier,0,0,0,0,A"]]
    })
}

fn rules_with_carrier() -> serde_json::Value {
    let mut rules = rules_sections();
    let vehicle_types = rules["VehicleTypes"].as_array_mut().unwrap();
    vehicle_types.push(json!(["1", "CARRIER"]));
    rules["CARRIER"] = json!([
        ["Strength", "50"],
        ["Speed", "4"],
        ["Sight", "5"],
        ["Armor", "heavy"],
        ["Primary", "none"]
    ]);
    rules
}

#[test]
fn observe_types_wires_absent_alive_and_last_destroyed() {
    // --- known rules type absent at tick 0 → event 61 reinforces ---
    let mut session = BattleSession::new();
    let mut absent = start_body();
    absent["campaign"] = json!(true);
    absent["rules"] = rules_with_carrier();
    absent["scenario"] = tech_type_absent_scenario();
    absent["types"] = json!({ "3": "GACNST" });
    absent["units"] = json!([
        {"id": 3, "side": 0, "kind": 2, "x": 0, "y": 0, "hp": 800}
    ]);
    let started = handle(&mut session, &absent);
    let BattleResponse::State {
        units,
        tick,
        winner,
        ..
    } = started
    else {
        panic!("expected state, got {started:?}");
    };
    assert_eq!(tick, 0);
    assert_eq!(winner, None);
    let reinforced: Vec<_> = units
        .iter()
        .filter(|u| u.id != 3 && u.type_id.as_deref() == Some("E1"))
        .collect();
    assert_eq!(
        reinforced.len(),
        2,
        "absent CARRIER at tick 0 must fire 61 and reinforce"
    );

    // --- known type still alive → event 61 must not fire ---
    let mut session = BattleSession::new();
    let mut alive = start_body();
    alive["campaign"] = json!(true);
    alive["rules"] = rules_with_carrier();
    alive["scenario"] = tech_type_absent_scenario();
    alive["types"] = json!({ "1": "E1", "4": "CARRIER" });
    alive["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
        {"id": 4, "side": 1, "kind": 1, "x": 3, "y": 1, "hp": 1}
    ]);
    let started = handle(&mut session, &alive);
    let BattleResponse::State { units, tick, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    assert_eq!(tick, 0);
    assert!(
        units
            .iter()
            .any(|u| u.id == 4 && u.type_id.as_deref() == Some("CARRIER"))
    );
    assert_eq!(
        units
            .iter()
            .filter(|u| u.id > 4 && u.type_id.as_deref() == Some("E1"))
            .count(),
        0,
        "living CARRIER must hold event 61"
    );
    handle(&mut session, &json!({"op": "step", "ticks": 4}));
    let mid = handle(&mut session, &json!({"op": "state"}));
    let BattleResponse::State { units, .. } = mid else {
        panic!("expected state, got {mid:?}");
    };
    assert!(units.iter().any(|u| u.id == 4 && u.hp > 0));
    assert_eq!(
        units
            .iter()
            .filter(|u| u.id > 4 && u.type_id.as_deref() == Some("E1"))
            .count(),
        0
    );

    // --- last CARRIER destroyed → next mission advance fires 61 ---
    assert!(matches!(
        handle(
            &mut session,
            &json!({"op": "attack", "ids": [1], "target": 4})
        ),
        BattleResponse::State { .. }
    ));
    let mut saw_reinforce = false;
    for _ in 0..32 {
        handle(&mut session, &json!({"op": "step", "ticks": 1}));
        let frame = handle(&mut session, &json!({"op": "state"}));
        let BattleResponse::State { units, .. } = frame else {
            panic!("expected state, got {frame:?}");
        };
        let carrier_alive = units
            .iter()
            .any(|u| u.type_id.as_deref() == Some("CARRIER") && u.hp > 0);
        let extras = units
            .iter()
            .filter(|u| u.id > 4 && u.type_id.as_deref() == Some("E1"))
            .count();
        if !carrier_alive {
            if extras >= 2 {
                saw_reinforce = true;
                break;
            }
        } else {
            assert_eq!(extras, 0, "must not reinforce while CARRIER still lives");
        }
    }
    assert!(
        saw_reinforce,
        "destroying the last CARRIER must let event 61 reinforce"
    );
}

#[test]
fn start_gem_cells_default_compatible_and_deserializes() {
    // Legacy start JSON without gemCells → empty gem_cells.
    let Request::Start(legacy) = serde_json::from_value(start_body()).unwrap() else {
        panic!("expected start request");
    };
    assert!(legacy.gem_cells.is_empty());
    assert!(legacy.ore.is_empty());

    let mut body = start_body();
    body["ore"] = json!([[1, 2, 3]]);
    body["gemCells"] = json!([[4, 5], [6, 7]]);
    let Request::Start(req) = serde_json::from_value(body).unwrap() else {
        panic!("expected start request");
    };
    assert_eq!(req.ore, vec![[1, 2, 3]]);
    assert_eq!(req.gem_cells, vec![[4, 5], [6, 7]]);
}

#[test]
fn object_tags_default_compatible_and_omitted_from_snapshot() {
    let mut session = BattleSession::new();
    // Legacy start JSON without objectTags must still deserialize.
    let started = handle(&mut session, &start_body());
    let encoded = serde_json::to_value(&started).unwrap();
    assert!(encoded.get("objectTags").is_none());
    assert!(matches!(started, BattleResponse::State { tick: 0, .. }));

    let mut campaign = start_body();
    campaign["campaign"] = json!(true);
    campaign["rules"] = rules_sections();
    campaign["scenario"] = destroy_all_timer_lose_scenario();
    campaign["types"] = json!({ "1": "E1" });
    campaign["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
        {"id": 2, "side": 1, "kind": 0, "x": 6, "y": 4, "hp": 100}
    ]);
    campaign["objectTags"] = json!({
        "1": "tagLose",
        "not-a-id": "ignored",
        "2": "",
        "99": "nobody"
    });
    let started = handle(&mut session, &campaign);
    let encoded = serde_json::to_value(&started).unwrap();
    assert!(encoded.get("objectTags").is_none());
    assert!(encoded.get("owners").is_none());
    let BattleResponse::State {
        tick,
        winner,
        mission,
        units,
        ..
    } = started
    else {
        panic!("expected state, got {started:?}");
    };
    assert_eq!(tick, 0);
    assert_eq!(winner, None);
    assert!(mission.is_some());
    assert!(units.iter().any(|u| u.id == 1));
    // Unit DTOs must not grow a tags field either.
    let unit = serde_json::to_value(&units[0]).unwrap();
    assert!(unit.get("objectTags").is_none());
    assert!(unit.get("tag").is_none());
}

#[test]
fn object_tags_do_not_impose_a_unit_limit() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    let tags: serde_json::Map<_, _> = (0..=4096)
        .map(|i| (i.to_string(), json!(format!("tag{i}"))))
        .collect();
    body["objectTags"] = serde_json::Value::Object(tags);
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { tick: 0, .. }
    ));
}

#[test]
fn registerable_object_tags_keeps_decimal_nonempty_only() {
    let mut raw = BTreeMap::new();
    raw.insert("1".into(), "alpha".into());
    raw.insert("bad".into(), "x".into());
    raw.insert("2".into(), String::new());
    raw.insert("3".into(), "beta".into());
    let kept = registerable_object_tags(&raw);
    assert_eq!(kept.len(), 2);
    assert_eq!(kept.get("1").map(String::as_str), Some("alpha"));
    assert_eq!(kept.get("3").map(String::as_str), Some("beta"));
    assert!(!kept.contains_key("bad"));
    assert!(!kept.contains_key("2"));
}

fn sample_shot(from: u32, to: u32, x: i32, y: i32, tx: i32, ty: i32) -> ShotDto {
    ShotDto {
        laser: None,
        impact_light: None,
        animation_id: 0,
        rotary_pair: None,
        gunner_mode: None,
        elite: false,
        from,
        to,
        x,
        y,
        tx,
        ty,
        tick: 1,
        flight: 2,
        style: 1,
        anim: String::new(),
        beam: None,
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
        source_lift: 0,
        source_air_height: 0,
        target_air_height: 0,
        arc: None,
        projectile_position: None,
        target_lift: 0,
    }
}

/// Sorted by id — required for `unit_by_sorted_id` binary search.
fn fog_battle() -> Battle {
    Battle::new(
        8,
        6,
        vec![
            Unit {
                id: 1,
                side: 0,
                kind: 0,
                x: 1,
                y: 1,
                hp: 100,
            },
            Unit {
                id: 2,
                side: 1,
                kind: 0,
                x: 7,
                y: 5,
                hp: 100,
            },
            Unit {
                id: 3,
                side: 1,
                kind: 0,
                x: 3,
                y: 3,
                hp: 100,
            },
        ],
        vec![false; 8 * 6],
    )
}

fn vision_revealing(cells: &[(i32, i32)]) -> VisionState {
    let mut vision = VisionState::new(8, 6);
    for &(x, y) in cells {
        vision.apply_effect(crate::mission::SightEffect::Reveal { x, y, radius: 0 });
    }
    vision
}

#[test]
fn damage_cues_hide_unknown_victims_and_drain_once() {
    let mut session = BattleSession::new();
    let mut b = fog_battle();
    assert_eq!(b.power_damage(1, 3, 2, 1, true), 3);
    assert_eq!(b.power_damage(2, 7, 1, 0, true), 7);
    assert_eq!(b.power_damage(3, 4, 0, 0, true), 4);
    session.battle = Some(b);
    session.vision = Some(vision_revealing(&[(1, 1), (3, 3)]));
    for _ in 0..2 {
        session.collect_tick_fx(&mut Vec::new(), &mut Vec::new());
    }
    let hits: Vec<_> = session
        .drain_damage_cues()
        .map(|e| (e.target, e.x, e.y, e.current, e.sourced))
        .collect();
    assert_eq!(hits, [(1, 1, 1, 97, true), (3, 3, 3, 96, false)]);
    assert_eq!(session.drain_damage_cues().count(), 0);
    session
        .battle
        .as_mut()
        .unwrap()
        .power_damage(1, 2, 0, 0, true);
    assert_eq!(session.drain_damage_cues().next().unwrap().current, 95);
    session.collect_tick_fx(&mut Vec::new(), &mut Vec::new());
    assert_eq!(session.drain_damage_cues().count(), 0);
}

#[test]
fn shroud_off_leaves_shots_and_impacts_untouched() {
    let battle = fog_battle();
    let shot = sample_shot(2, 1, 7, 5, 1, 1);
    let impact = sample_shot(2, 3, 7, 5, 3, 3);
    let (shots, impacts) =
        shroud_projectiles(vec![shot.clone()], vec![impact.clone()], &battle, None);
    assert_eq!(shots, vec![shot]);
    assert_eq!(impacts, vec![impact]);
}

#[test]
fn shroud_preserves_rad_beam_color() {
    let battle = fog_battle();
    let vision = vision_revealing(&[(1, 1), (3, 3)]);
    let mut beamed = sample_shot(2, 3, 1, 1, 3, 3);
    beamed.beam = Some([17, 190, 224]);
    let (shots, _) = shroud_projectiles(vec![beamed.clone()], Vec::new(), &battle, Some(&vision));
    assert_eq!(shots.len(), 1);
    assert_eq!(shots[0].beam, Some([17, 190, 224]));
    let dto = shot_dto(
        &Shot {
            effect: Default::default(),
            from: 1,
            to: 2,
            x: 0,
            y: 0,
            tx: 1,
            ty: 1,
            tick: 3,
            flight: 0,
            style: 0,
            anim: [0; 16],
            beam: Some([9, 8, 7]),
            slot: 1,
            yaw32: 270 * 32,
            hull_yaw32: 0,
        },
        None,
    );
    assert_eq!(dto.beam, Some([9, 8, 7]));
    assert_eq!(dto.slot, 1);
    assert_eq!(dto.yaw32, 270 * 32);
    // The trail can remain visible without disclosing a hidden firing unit.
    let mut oriented = sample_shot(2, 3, 1, 1, 3, 3);
    oriented.beam = Some([1, 2, 3]);
    oriented.slot = 1;
    oriented.source_lift = 4;
    oriented.source_air_height = 500;
    oriented.target_air_height = 320;
    oriented.yaw32 = 90 * 32;
    oriented.hull_yaw32 = 180 * 32;
    let (shots, _) = shroud_projectiles(vec![oriented], Vec::new(), &battle, Some(&vision));
    assert_eq!(shots[0].from, SHROUD_CLEARED_ID);
    assert_eq!(shots[0].slot, 0);
    assert_eq!(shots[0].yaw32, 0);
    assert_eq!(shots[0].hull_yaw32, 0);
    assert_eq!(shots[0].source_lift, 0);
    assert_eq!(shots[0].source_air_height, 0);
    assert_eq!(shots[0].target_air_height, 320);
}

#[test]
fn redirected_arc_checks_both_endpoints_and_keeps_the_legacy_sprite_without_rules() {
    use rera21_sim::battle::{ShotContact, ShotEffect};
    let battle = fog_battle();
    let arc = Shot {
        effect: ShotEffect {
            laser: None,
            profile: 7,
            damage: 70,
            contact: ShotContact::Redirected {
                intended_x: 7,
                intended_y: 5,
            },
            ..ShotEffect::default()
        },
        from: 1,
        to: 2,
        x: 1,
        y: 1,
        tx: 3,
        ty: 3,
        tick: 2,
        flight: 6,
        style: 1,
        anim: *b"LEGACY_IMPACT_FX",
        beam: None,
        slot: 0,
        yaw32: 90 * 32,
        hull_yaw32: 0,
    };
    let mut shots = Vec::new();
    for cells in [[(1, 1), (3, 3)], [(1, 1), (7, 5)], [(3, 3), (7, 5)]] {
        let vision = vision_revealing(&cells);
        append_visible_fx(
            &mut shots,
            &[arc],
            &battle,
            Some(&vision),
            None,
            FxRoute::Launch,
            |_, _, _| {},
        );
        assert!(shots.is_empty());
    }
    let vision = vision_revealing(&[(1, 1), (3, 3), (7, 5)]);
    append_visible_fx(
        &mut shots,
        &[arc],
        &battle,
        Some(&vision),
        None,
        FxRoute::Launch,
        |_, _, _| {},
    );
    assert_eq!(shots.len(), 1);
    assert_eq!((shots[0].tx, shots[0].ty), (3, 3));
    assert_eq!(shots[0].anim, "LEGACY_IMPACT_FX");
    assert_eq!(shots[0].impact_light, None);
}

#[test]
fn dense_mixed_volley_preserves_every_visible_event_in_order() {
    let battle = fog_battle();
    let vision = vision_revealing(&[(1, 1), (3, 3)]);
    let shot = Shot {
        effect: Default::default(),
        from: 1,
        to: 3,
        x: 1,
        y: 1,
        tx: 3,
        ty: 3,
        tick: 5,
        flight: 0,
        style: 0,
        anim: [0; 16],
        beam: None,
        slot: 0,
        yaw32: 0,
        hull_yaw32: 0,
    };
    let mut events = vec![shot; 200];
    events.push(Shot {
        tx: 7,
        ty: 5,
        ..shot
    });
    events.extend((0..171).map(|i| Shot {
        beam: Some([i, 220, 40]),
        ..shot
    }));
    let mut shots = Vec::new();
    append_visible_fx(
        &mut shots,
        &events,
        &battle,
        Some(&vision),
        None,
        FxRoute::Launch,
        |_, _, _| {},
    );
    assert_eq!(shots.len(), 371);
    assert!(shots[..200].iter().all(|s| s.beam.is_none()));
    for (i, effect) in shots[200..].iter().enumerate() {
        assert_eq!(effect.beam, Some([i as u8, 220, 40]));
    }
    let mut impacts = Vec::new();
    append_visible_fx(
        &mut impacts,
        &events,
        &battle,
        Some(&vision),
        None,
        FxRoute::Contact,
        |_, _, _| {},
    );
    assert_eq!(impacts.len(), 371);
    let covered = VisionState::new(8, 6);
    let (shots, impacts) = shroud_projectiles(shots, impacts, &battle, Some(&covered));
    assert!(shots.is_empty() && impacts.is_empty());
}

#[test]
fn visible_weapon_reports_survive_reshroud_but_hidden_fire_stays_silent() {
    use rera21_sim::battle::ShotEffect;
    let battle = fog_battle();
    let vision = vision_revealing(&[(1, 1), (3, 3)]);
    let fire = Shot {
        effect: ShotEffect {
            report: Some((12, 57)),
            elite: true,
            gunner_mode: Some(4),
            ..ShotEffect::default()
        },
        from: 1,
        to: 3,
        x: 1,
        y: 1,
        tx: 3,
        ty: 3,
        tick: 5,
        flight: 0,
        style: 0,
        anim: [0; 16],
        beam: None,
        slot: 1,
        yaw32: 0,
        hull_yaw32: 0,
    };
    let mut reports = Vec::new();
    let mut shots = Vec::new();
    let events = [
        fire,
        Shot { from: 2, ..fire },
        Shot {
            tick: 6,
            tx: 7,
            ty: 5,
            ..fire
        },
        Shot {
            effect: ShotEffect {
                report: None,
                ..fire.effect
            },
            ..fire
        },
        Shot {
            effect: ShotEffect {
                rotary_pair: Some((1, true)),
                ..fire.effect
            },
            ..fire
        },
    ];
    append_visible_fx(
        &mut shots,
        &events,
        &battle,
        Some(&vision),
        None,
        FxRoute::Launch,
        |event, visible, _| {
            reports.extend(WeaponCue::released(event, visible, &battle, Some(&vision)))
        },
    );
    assert_eq!(
        reports.len(),
        2,
        "a hidden destination cannot silence a visible muzzle"
    );
    assert_eq!(
        reports.pop(),
        Some(WeaponCue {
            tick: 6,
            ..reports[0]
        })
    );
    let covered = VisionState::new(8, 6);
    let (shots, _) = shroud_projectiles(shots, vec![], &battle, Some(&covered));
    assert!(shots.is_empty());
    assert_eq!(
        reports,
        [WeaponCue {
            tick: 5,
            from: 1,
            x: 1,
            y: 1,
            slot: 1,
            elite: true,
            gunner_mode: Some(4),
            variant: 57,
            occupant: false,
            type_key: 12,
        }]
    );
}

#[test]
fn shroud_shot_requires_both_endpoints_and_scrubs_fog_ids() {
    let battle = fog_battle();
    // Only friendly cell + mid explored; fog shooter at (7,5) and mid target (3,3).
    let vision = vision_revealing(&[(1, 1), (3, 3)]);
    let leak = sample_shot(2, 3, 7, 5, 3, 3);
    let both = sample_shot(2, 3, 1, 1, 3, 3);
    let (shots, impacts) = shroud_projectiles(vec![leak, both], Vec::new(), &battle, Some(&vision));
    assert!(impacts.is_empty());
    assert_eq!(shots.len(), 1);
    assert_eq!(shots[0].x, 1);
    assert_eq!(shots[0].y, 1);
    assert_eq!(shots[0].tx, 3);
    assert_eq!(shots[0].ty, 3);
    // Shooter still in fog → id cleared; target at explored (3,3) kept.
    assert_eq!(shots[0].from, SHROUD_CLEARED_ID);
    assert_eq!(shots[0].to, 3);
}

#[test]
fn shroud_impact_keeps_explored_landing_and_scrubs_source_target() {
    let battle = fog_battle();
    // Landing (3,3) explored; muzzle (7,5) and fog target cell stay dark.
    let vision = vision_revealing(&[(1, 1), (3, 3)]);
    let impact = sample_shot(2, 2, 7, 5, 3, 3);
    let hidden_land = sample_shot(1, 2, 1, 1, 7, 5);
    let (shots, impacts) = shroud_projectiles(
        Vec::new(),
        vec![impact, hidden_land],
        &battle,
        Some(&vision),
    );
    assert!(shots.is_empty());
    assert_eq!(impacts.len(), 1);
    assert_eq!(impacts[0].from, SHROUD_CLEARED_ID);
    assert_eq!(impacts[0].to, SHROUD_CLEARED_ID);
    assert_eq!(impacts[0].x, 3);
    assert_eq!(impacts[0].y, 3);
    assert_eq!(impacts[0].tx, 3);
    assert_eq!(impacts[0].ty, 3);
}

#[test]
fn queue_v2_ops_parse_and_idle_omits_queues() {
    let mut session = BattleSession::new();
    for body in [
        json!({"op": "place", "x": 1, "y": 2}),
        json!({"op": "place", "x": 1, "y": 2, "typeId": "GAPOWR"}),
        json!({"op": "cancelBuild"}),
        json!({"op": "cancelBuild", "typeId": "GAPOWR"}),
        json!({"op": "pauseBuild", "typeId": "GAPOWR"}),
    ] {
        assert_eq!(
            handle(&mut session, &body),
            BattleResponse::error("no_session"),
            "{body}"
        );
    }
    let started = handle(&mut session, &start_body());
    let encoded = serde_json::to_value(&started).unwrap();
    assert!(encoded.get("queues").is_none());
}

#[test]
fn queue_v2_dispatch_pause_cancel_type_and_queues_json() {
    let mut session = BattleSession::new();
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 10,
        "height": 10,
        "blocked": [],
        "faction": 0,
        "rules": {
            "BuildingTypes": [["0", "GACNST"], ["1", "GAPOWR"]],
            "GACNST": [
                ["Strength", "1000"],
                ["Cost", "5000"],
                ["Power", "0"],
                ["Factory", "BuildingType"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "-1"],
                ["Sight", "4"]
            ],
            "GAPOWR": [
                ["Strength", "750"],
                ["Cost", "800"],
                ["Power", "200"],
                ["Prerequisite", "GACNST"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "1"],
                ["Sight", "4"],
                ["BuildCat", "Power"]
            ]
        },
        "types": { "1": "GACNST" },
        "units": [
            {"id": 1, "side": 0, "kind": 2, "x": 2, "y": 2, "hp": 800},
            {"id": 2, "side": 1, "kind": 1, "x": 9, "y": 9, "hp": 240}
        ]
    });
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    let built = handle(&mut session, &json!({"op": "build", "typeId": "GAPOWR"}));
    let BattleResponse::State {
        queues, current, ..
    } = built
    else {
        panic!("expected state after build, got {built:?}");
    };
    assert!(current.is_some());
    let queues = queues.expect("non-empty queues after build");
    assert_eq!(queues.len(), 1);
    assert_eq!(queues[0].tab, 0);
    assert_eq!(queues[0].head.type_id, "GAPOWR");
    assert!(!queues[0].paused);
    assert_eq!(queues[0].items, vec!["GAPOWR".to_string()]);

    let encoded = serde_json::to_value(handle(
        &mut session,
        &json!({"op": "pauseBuild", "typeId": "GAPOWR"}),
    ))
    .unwrap();
    assert_eq!(encoded["queues"][0]["paused"], true);
    assert_eq!(encoded["queues"][0]["head"]["typeId"], "GAPOWR");

    // Typed cancel refunds; wrong type must not clear this queue.
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "cancelBuild", "typeId": "GAPILL"})
        ),
        BattleResponse::error("invalid_type")
    );
    let after = handle(
        &mut session,
        &json!({"op": "cancelBuild", "typeId": "GAPOWR"}),
    );
    let BattleResponse::State {
        queues, current, ..
    } = after
    else {
        panic!("expected state after cancel, got {after:?}");
    };
    assert!(current.is_none());
    assert!(queues.is_none());
}

fn garrison_rules() -> serde_json::Value {
    json!({
        "InfantryTypes": [["0", "GI"]],
        "VehicleTypes": [["0", "HTK"]],
        "BuildingTypes": [["0", "CIVH"], ["1", "GACNST"]],
        "GI": [
            ["Strength", "125"],
            ["Speed", "4"],
            ["Sight", "5"],
            ["Occupier", "yes"],
            ["Primary", "M1Carbine"]
        ],
        "HTK": [
            ["Strength", "300"],
            ["Speed", "6"],
            ["Sight", "6"],
            ["Primary", "105mm"]
        ],
        "CIVH": [
            ["Strength", "400"],
            ["Sight", "4"],
            ["CanBeOccupied", "yes"],
            ["ClickRepairable", "no"],
            ["MaxNumberOccupants", "5"]
        ],
        "GACNST": [
            ["Strength", "1000"],
            ["Sight", "4"],
            ["Primary", "none"]
        ],
        "M1Carbine": [
            ["Damage", "25"],
            ["Range", "5"],
            ["ROF", "20"],
            ["Warhead", "SA"]
        ],
        "105mm": [
            ["Damage", "40"],
            ["Range", "4"],
            ["ROF", "40"],
            ["Warhead", "AP"]
        ],
        "SA": [["Verses", "100%,100%,100%,50%,25%,100%,100%,100%,100%,100%,100%"]],
        "AP": [["Verses", "20%,20%,20%,80%,100%,100%,10%,100%,50%,100%,100%"]]
    })
}

fn boarded_repair_gunner(profile: &str, x: i32, y: i32, controlled: bool) -> BattleSession {
    let mut body = start_body();
    body["profileId"] = json!(profile);
    body["width"] = json!(10);
    body["rules"] = json!({
        "InfantryTypes": [["0","MECH"]],
        "VehicleTypes": [["0","RIG"],["1","TRUCK"]],
        "MECH": [["Strength","100"],["Speed","4"],["Size","1"],["IFVMode","1"]],
        "RIG": [["Strength","200"],["Speed","6"],["Sight","6"],["Gunner","yes"],
            ["Primary","Gun"],["WeaponCount","3"],["Weapon1","Gun"],["Weapon2","Tool"],["Weapon3","LongGun"],
            ["Turret","yes"],["ROT","8"],["TurretCount","4"],
            ["ToolTurretWeapon","1"],["ToolTurretIndex","2"],
            ["Passengers","1"],["SizeLimit","1"]],
        "TRUCK": [["Strength","300"],["Speed","5"],["Armor","heavy"]],
        "Gun": [["Damage","15"],["Range","3"],["ROF","20"]],
        "LongGun": [["Damage","10"],["Range","8"],["ROF","30"]],
        "Tool": [["Damage","-50"],["Range","1.8"],["ROF","80"],
            ["Warhead","Repair"],["Projectile","Beam"],["UseSparkParticles","yes"]],
        "Repair": [["Verses","0%,0%,0%,100%,100%,100%,0%,0%,0%,100%,100%"]],
        "Beam": [["Inviso","yes"]]
    });
    body["types"] = json!({"1":"RIG","2":"TRUCK","3":"MECH","4":"TRUCK"});
    // The session accepts vehicle health on a 240-point scale.
    body["units"] = json!([
        {"id":1,"side":0,"kind":1,"x":2,"y":3,"hp":240},
        {"id":2,"side":0,"kind":1,"x":x,"y":y,"hp":220},
        {"id":3,"side":0,"kind":0,"x":1,"y":3,"hp":100},
        {"id":4,"side":1,"kind":1,"x":7,"y":5,"hp":180}
    ]);
    if controlled {
        body["rules"]["InfantryTypes"] = json!([["0", "MECH"], ["1", "PSI"]]);
        body["rules"]["PSI"] = json!([["Strength", "100"], ["Sight", "6"], ["Primary", "Link"]]);
        body["rules"]["Link"] = json!([
            ["Damage", "1"],
            ["Range", "5"],
            ["ROF", "10"],
            ["Warhead", "Capture"]
        ]);
        body["rules"]["Capture"] = json!([
            ["MindControl", "yes"],
            [
                "Verses",
                "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"
            ]
        ]);
        body["units"][0]["side"] = json!(1);
        body["units"][1]["side"] = json!(1);
        for (id, x) in [(5, 2), (6, 4)] {
            body["types"][id.to_string()] = json!("PSI");
            body["units"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id":id,"side":0,"kind":0,"x":x,"y":4,"hp":100}));
        }
    }
    let mut session = BattleSession::new();
    let start = handle(&mut session, &body);
    assert!(matches!(start, BattleResponse::State { .. }), "{start:?}");
    if controlled {
        for (id, target) in [(5, 1), (6, 2)] {
            assert!(matches!(
                session.dispatch(Request::Attack {
                    ids: vec![id],
                    target
                }),
                BattleResponse::State { .. }
            ));
        }
        for _ in 0..32 {
            session.step(1, &[]);
            if session.battle.as_ref().unwrap().control_links().count() == 2 {
                break;
            }
        }
        let battle = session.battle.as_ref().unwrap();
        assert!(battle.is_controlled(1) && battle.is_controlled(2));
    }
    assert!(session.contextual_order(&[1], 2).is_none());
    let load = session.contextual_order(&[3], 1).unwrap();
    assert!(matches!(
        session.dispatch(load),
        BattleResponse::State { .. }
    ));
    for _ in 0..100 {
        if session.repair_only_selection(&[1]) {
            break;
        }
        session.step(1, &[]);
    }
    assert!(session.repair_only_selection(&[1]));
    assert!(!session.repair_only_selection(&[1, 2]));
    assert_eq!(session.vehicle_mount(1).map(|(_, model)| model), Some(2));
    session
}

#[test]
fn guard_uses_the_carriers_first_two_weapons_for_search_and_the_rider_for_repairs() {
    // The carrier scans twice the longer range (3 cells) while the
    // passenger needs to be within 1.8 cells to actually repair.
    for profile in ["ra2", "yuri"] {
        for (distance, served, controlled) in [
            (2, true, false),
            (5, true, false),
            (6, false, false),
            (2, true, true),
        ] {
            let mut session = boarded_repair_gunner(profile, 2 + distance, 3, controlled);
            assert!(matches!(
                handle(&mut session, &json!({"op":"guard","ids":[1]})),
                BattleResponse::State { .. }
            ));
            for _ in 0..200 {
                session.step(1, &[]);
            }
            let units = session.battle.as_ref().unwrap().units();
            let carrier = units.iter().find(|u| u.id == 1).unwrap();
            let truck = units.iter().find(|u| u.id == 2).unwrap();
            assert_eq!(
                truck.hp,
                if served { 300 } else { 275 },
                "{profile} {distance}"
            );
            assert_eq!(carrier.x > 2, served, "{profile} {distance}");
        }
    }
}

#[test]
fn boarding_a_repair_gunner_changes_the_contextual_order_and_rechecks_health() {
    check_repair_round(boarded_repair_gunner("ra2", 3, 4, false));
}

#[test]
fn a_mission_repair_order_needs_both_command_rights_and_the_carriers_alliance() {
    let mut session = boarded_repair_gunner("ra2", 3, 4, false);
    let b = session.battle.as_mut().unwrap();
    b.set_campaign(true);
    b.scenario_transfer(&[1], rera21_sim::battle::SIDE_ALLY);
    b.configure_mission_houses(Some(5), [(5, 7), (8, 7)]);
    b.assign_mission_house(1, 7);
    b.assign_mission_house(4, 8);
    b.set_mission_controlled_houses([7]);
    assert!(session.repair_only_selection(&[1]));
    assert!(session.contextual_order(&[1], 4).is_none());

    let b = session.battle.as_mut().unwrap();
    b.set_house_alliance(7, 8, true);
    assert!(!b.orders_allied(SIDE_PLAYER, rera21_sim::battle::SIDE_ENEMY));
    let request = session.contextual_order(&[1], 4).unwrap();
    assert!(matches!(&request, Request::RepairTarget { ids, target: 4 } if ids == &[1]));
    assert!(matches!(
        session.dispatch(request),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        session.player_order_target(1),
        Some(OrderTarget::Repair { target: 4 })
    );

    session
        .battle
        .as_mut()
        .unwrap()
        .set_mission_controlled_houses([]);
    assert!(!session.repair_only_selection(&[1]));
    assert!(session.contextual_order(&[1], 4).is_none());
    assert!(!session.battle.as_ref().unwrap().can_repair_target(1, 4));
}

#[test]
fn a_repair_gunner_can_board_a_controlled_vehicle_and_repair_another() {
    for profile in ["ra2", "yuri"] {
        check_repair_round(boarded_repair_gunner(profile, 3, 4, true));
    }
}

fn check_repair_round(mut session: BattleSession) {
    let truck_hp = |s: &BattleSession| {
        s.battle
            .as_ref()
            .unwrap()
            .units()
            .iter()
            .find(|u| u.id == 2)
            .unwrap()
            .hp
    };
    assert_eq!(truck_hp(&session), 275);
    let request = session.contextual_order(&[1, 2], 2).unwrap();
    assert!(matches!(&request, Request::RepairTarget { ids, target: 2 } if ids == &[1]));
    assert!(matches!(
        session.dispatch(request),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        session.player_order_target(1),
        Some(OrderTarget::Repair { target: 2 })
    );
    let mut reports = 0;
    for _ in 0..64 {
        let before = truck_hp(&session);
        let BattleResponse::State { shots, tick, .. } = session.step(1, &[]) else {
            panic!()
        };
        let after = truck_hp(&session);
        let batch = session.round_batch();
        if after == before {
            assert_eq!(batch.weapon_cues().count(), 0);
            continue;
        }
        // The gunner's weapon reports from the vehicle, once per dose.
        let [(cue, source)] = batch.weapon_cues().collect::<Vec<_>>()[..] else {
            panic!()
        };
        assert_eq!((cue.tick, cue.from, cue.gunner_mode), (tick, 1, Some(1)));
        assert_eq!(source, Some("rig"));
        assert!(
            shots
                .iter()
                .any(|s| s.from == 1 && s.projectile_position.is_some())
        );
        reports += 1;
    }
    assert_eq!((truck_hp(&session), reports), (300, 1));
    assert!(session.contextual_order(&[1], 2).is_none());
    for target in [2, 4] {
        let value = json!({"op":"repairTarget","ids":[1],"target":target});
        assert!(!matches!(
            handle(&mut session, &value),
            BattleResponse::State { .. }
        ));
    }
}

fn contextual_fixture(side: u8, marks: serde_json::Value) -> BattleSession {
    contextual_fixture_with_health(side, marks, 400)
}

fn contextual_fixture_with_health(
    side: u8,
    marks: serde_json::Value,
    building_hp: i32,
) -> BattleSession {
    let mut body = start_body();
    let mut rules = garrison_rules();
    rules["GI"] = json!([
        ["Strength", "100"],
        ["Speed", "4"],
        ["Sight", "5"],
        ["Cost", "200"],
        ["Infiltrate", "yes"],
        ["C4", "yes"]
    ]);
    rules["HTK"] = json!([
        ["Strength", "300"],
        ["Speed", "6"],
        ["Sight", "6"],
        ["Size", "3"],
        ["Turret", "yes"],
        ["Primary", "105mm"]
    ]);
    rules["CIVH"] = marks;
    rules["CombatDamage"] = json!([["C4Delay", "0.1"]]);
    body["rules"] = rules;
    body["types"] = json!({"1":"GI", "2":"GI", "3":"CIVH", "4":"HTK", "5":"GI"});
    body["foundations"] = json!({"3":[2, 2]});
    body["units"] = json!([
        {"id":1, "side":0, "kind":0, "x":2, "y":2, "hp":50},
        {"id":2, "side":1, "kind":0, "x":7, "y":5, "hp":100},
        {"id":3, "side":side, "kind":2, "x":3, "y":2, "hp":building_hp},
        {"id":4, "side":0, "kind":1, "x":2, "y":3, "hp":240},
        {"id":5, "side":0, "kind":0, "x":0, "y":4, "hp":100}
    ]);
    let mut session = BattleSession::new();
    let result = handle(&mut session, &body);
    assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
    session
}

#[test]
fn contextual_entry_spy_and_neutral_c4_use_distinct_orders() {
    let mut session = contextual_fixture(1, json!([["Strength", "400"], ["Spyable", "yes"]]));
    let order = session.contextual_order(&[1], 3).unwrap();
    assert!(matches!(order, Request::Infiltrate { id: 1, target: 3 }));
    assert!(matches!(
        session.dispatch(order),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        session
            .battle
            .as_ref()
            .unwrap()
            .player_interaction_target(1),
        Some(3)
    );
    session.step(1, &[]);
    assert!(
        !session
            .battle
            .as_ref()
            .unwrap()
            .units()
            .iter()
            .any(|u| u.id == 1 && u.hp > 0)
    );

    let mut shelter = contextual_fixture(
        3,
        json!([
            ["Strength", "400"],
            ["CanBeOccupied", "yes"],
            ["MaxNumberOccupants", "2"]
        ]),
    );
    assert!(shelter.contextual_order(&[4], 3).is_none());
    let order = shelter.contextual_order(&[1], 3).unwrap();
    assert!(matches!(order, Request::Demolish { id: 1, target: 3 }));
    assert!(matches!(
        shelter.dispatch(order),
        BattleResponse::State { .. }
    ));
    shelter.step(1, &[]);
    assert!(shelter.battle.as_ref().unwrap().charged(3));

    let mut own = contextual_fixture(0, json!([["Strength", "400"], ["Spyable", "yes"]]));
    assert!(own.contextual_order(&[1], 3).is_none());
    assert_eq!(
        own.dispatch(Request::Infiltrate { id: 1, target: 3 }),
        BattleResponse::error("invalid_infiltration")
    );
}

#[test]
fn a_recruit_joins_a_selection_and_obeys_stop_only_outside_its_producer() {
    let mut session = contextual_fixture(0, json!([["Strength", "400"]]));
    let battle = session.battle.as_mut().unwrap();
    let recruit = Unit {
        id: 9,
        side: 0,
        x: 4,
        y: 3,
        hp: 100,
        kind: 0,
    };
    assert!(battle.spawn_barracks_infantry(recruit, 0, 3, 0));
    battle.send_recruit(9, 3, Some((4, 4)));
    assert!(session.recruit_inside(9));
    let destination = session.battle.as_ref().unwrap().player_order_target(9);
    assert!(destination.is_some());
    session.dispatch(Request::Stop { ids: vec![9] });
    session.dispatch(Request::Deploy { id: 9 });
    let battle = session.battle.as_ref().unwrap();
    assert_eq!(battle.player_order_target(9), destination);
    assert_eq!(session.marquee_candidate(9), Some(false));
    for _ in 0..80 {
        session.step(1, &[]);
    }
    assert!(!session.recruit_inside(9));
    assert_eq!(session.marquee_candidate(9), Some(true));
    let unit = unit_by_sorted_id(session.battle.as_ref().unwrap().units(), 9).unwrap();
    assert_eq!((unit.x, unit.y), (4, 4));
}

#[test]
fn contextual_entry_bunker_is_one_berth_without_passenger_rules() {
    let mut session = contextual_fixture(
        0,
        json!([
            ["Strength", "400"],
            ["Bunker", "yes"],
            ["NumberImpassableRows", "0"]
        ]),
    );
    let order = session.contextual_order(&[1, 4, 4], 3).unwrap();
    assert!(matches!(&order, Request::EnterFacility { ids, target: 3 } if ids == &[4]));
    assert!(matches!(
        session.dispatch(order),
        BattleResponse::State { .. }
    ));
    assert!(!session.battle.as_ref().unwrap().is_carried(4));
    for _ in 0..160 {
        session.step(1, &[]);
        if session.in_tank_berth(4) {
            break;
        }
    }
    assert!(session.in_tank_berth(4));
    assert!(!session.battle.as_ref().unwrap().is_carried(4));
    assert!(session.contextual_order(&[3], 3).is_none());
    assert_eq!(session.marquee_candidate(4), Some(false));
    assert_eq!(session.marquee_candidate(3), Some(false));
    let exit = session.contextual_order(&[4], 4).unwrap();
    assert!(matches!(exit, Request::Deploy { id: 4 }));
    assert!(matches!(
        session.dispatch(exit),
        BattleResponse::State { .. }
    ));
    assert!(session.in_tank_berth(4));
    for _ in 0..16 {
        session.step(1, &[]);
    }
    assert!(!session.in_tank_berth(4));
    assert_eq!(session.body_yaw32(4), Some(90 * 32));
}

#[test]
fn contextual_entry_reactor_reserves_space_and_stop_releases_it() {
    let mut session = contextual_fixture(
        0,
        json!([
            ["Strength", "400"],
            ["InfantryAbsorb", "yes"],
            ["Passengers", "1"]
        ]),
    );
    assert!(session.contextual_order(&[4], 3).is_none());
    let enter = session.contextual_order(&[5], 3).unwrap();
    assert!(matches!(
        session.dispatch(enter),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        session
            .battle
            .as_ref()
            .unwrap()
            .player_interaction_target(5),
        Some(3)
    );
    assert!(session.contextual_order(&[1], 3).is_none());
    session.dispatch(Request::Stop { ids: vec![5] });
    let enter = session.contextual_order(&[1], 3).unwrap();
    assert!(matches!(
        session.dispatch(enter),
        BattleResponse::State { .. }
    ));
    assert!(session.battle.as_ref().unwrap().is_carried(1));
}

#[test]
fn absorber_settles_power_before_the_next_empty_layer_visit() {
    // The session accepts building health on an 800-point scale.
    for (baseline, bonus) in [(800, 100), (400, 50)] {
        let mut session = contextual_fixture_with_health(
            0,
            json!([
                ["Strength", "400"],
                ["InfantryAbsorb", "yes"],
                ["Passengers", "5"],
                ["Power", "150"],
                ["ExtraPower", "100"]
            ]),
            baseline,
        );
        session.step(1, &[]);
        assert!(matches!(
            session.facility_pose(3),
            Some(FacilityPose::Absorber { loaded: false, .. })
        ));
        let command = session.contextual_order(&[1], 3).unwrap();
        session.dispatch(command);
        session.step(1, &[]);
        assert!(matches!(
            session.facility_pose(3),
            Some(FacilityPose::Absorber { loaded: true, .. })
        ));
        assert_eq!(session.facilities.extra_power(0), bonus);
        let command = session.contextual_order(&[3], 3).unwrap();
        assert!(matches!(command, Request::Unload { id: 3 }));
        session.dispatch(command);
        session.step(1, &[]);
        assert_eq!(session.facilities.extra_power(0), 0);
        assert!(matches!(
            session.facility_pose(3),
            Some(FacilityPose::Absorber { loaded: true, .. })
        ));
        session.step(1, &[]);
        assert!(matches!(
            session.facility_pose(3),
            Some(FacilityPose::Absorber {
                loaded: false,
                elapsed: Some(0)
            })
        ));
    }
}

#[test]
fn hospital_treatment_obeys_mission_and_infantry_repair_rates() {
    let mut body = start_body();
    body["rules"] = garrison_rules();
    body["rules"]["GI"] = json!([["Strength", "100"], ["Speed", "4"]]);
    body["rules"]["CIVH"] = json!([["Strength", "800"], ["Hospital", "yes"]]);
    body["rules"]["General"] = json!([["IRepairRate", ".001"], ["IRepairStep", "20"]]);
    body["rules"]["Repair"] = json!([["Rate", ".08"]]);
    body["types"] = json!({"1":"GI", "2":"GI", "3":"CIVH"});
    body["foundations"] = json!({"3":[2, 2]});
    body["units"] = json!([
        {"id":1, "side":0, "kind":0, "x":1, "y":1, "hp":50},
        {"id":2, "side":1, "kind":0, "x":7, "y":5, "hp":100},
        {"id":3, "side":0, "kind":2, "x":2, "y":1, "hp":800}
    ]);
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    let order = session.contextual_order(&[1], 3).unwrap();
    session.dispatch(order);
    for (tick, hp) in [(70, 50), (71, 70), (72, 90)] {
        let now = session.battle.as_ref().unwrap().tick_count();
        for _ in now..tick {
            session.step(1, &[]);
        }
        let b = session.battle.as_ref().unwrap();
        assert_eq!(b.passengers().find(|(_, u)| u.id == 1).unwrap().1.hp, hp);
    }
    session.step(1, &[]);
    let b = session.battle.as_ref().unwrap();
    let patient = unit_by_sorted_id(b.units(), 1).unwrap();
    assert_eq!((patient.hp, patient.x, patient.y), (100, 1, 3));
    assert!(session.contextual_order(&[1], 3).is_none());
}

#[test]
fn contextual_entry_hospital_and_grinder_admit_different_units() {
    let mut hospital = contextual_fixture(0, json!([["Strength", "400"], ["Hospital", "yes"]]));
    assert!(hospital.contextual_order(&[5], 3).is_none());
    let enter = hospital.contextual_order(&[1], 3).unwrap();
    assert!(matches!(
        hospital.dispatch(enter),
        BattleResponse::State { .. }
    ));
    assert!(hospital.battle.as_ref().unwrap().is_carried(1));
    let mut grinder = contextual_fixture(0, json!([["Strength", "400"], ["Grinding", "yes"]]));
    let before = grinder.battle.as_ref().unwrap().credits();
    let enter = grinder.contextual_order(&[1], 3).unwrap();
    assert!(matches!(
        grinder.dispatch(enter),
        BattleResponse::State { .. }
    ));
    assert_eq!(grinder.battle.as_ref().unwrap().credits(), before + 100);
    assert!(matches!(
        grinder.drain_facility_cues().collect::<Vec<_>>().as_slice(),
        [(
            FacilityCue::Recycled {
                building: 3,
                side: SIDE_PLAYER,
                grinding: true,
                ..
            },
            _
        )]
    ));
    assert_eq!(grinder.drain_facility_cues().count(), 0);
}

#[test]
fn both_modes_validate_neutral_mobile_types_and_map_owners() {
    let mut body = start_body();
    body["campaign"] = json!(true);
    body["rules"] = garrison_rules();
    body["types"] = json!({ "1": "GI", "3": "GI", "4": "HTK" });
    body["owners"] = json!({
        "3": "  Civilian ",
        "4": "Special"
    });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
        {"id": 3, "side": 3, "kind": 0, "x": 3, "y": 2, "hp": 100},
        {"id": 4, "side": 3, "kind": 1, "x": 5, "y": 2, "hp": 240}
    ]);
    let started = handle(&mut BattleSession::new(), &body);
    let BattleResponse::State { units, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    assert!(
        units
            .iter()
            .any(|u| u.id == 3 && u.side == 3 && u.kind == 0)
    );
    assert!(
        units
            .iter()
            .any(|u| u.id == 4 && u.side == 3 && u.kind == 1)
    );

    // Neutral mobiles coexist with both seats but cannot replace an opponent.
    let mut skirmish = body.clone();
    skirmish["campaign"] = json!(false);
    skirmish["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
        {"id": 3, "side": 3, "kind": 0, "x": 3, "y": 2, "hp": 100}
    ]);
    skirmish["sleeping"] = json!([3]);
    let mut session = BattleSession::new();
    let BattleResponse::State { units, .. } = handle(&mut session, &skirmish) else {
        panic!("a registered civilian should enter the battle");
    };
    assert!(
        units
            .iter()
            .any(|u| u.side == SIDE_NEUTRAL && u.type_id.as_deref() == Some("GI"))
    );
    let mut without_enemy = skirmish.clone();
    without_enemy["units"].as_array_mut().unwrap().remove(1);
    assert_eq!(
        handle(&mut BattleSession::new(), &without_enemy),
        BattleResponse::error("invalid_units")
    );
    skirmish["owners"] = json!({});
    assert_eq!(
        handle(&mut BattleSession::new(), &skirmish),
        BattleResponse::error("invalid_units")
    );

    // Foundation / empty owner / kind mismatch stay invalid_units.
    let mut with_foundation = body.clone();
    with_foundation["foundations"] = json!({ "3": [1, 1] });
    assert_eq!(
        handle(&mut BattleSession::new(), &with_foundation),
        BattleResponse::error("invalid_units")
    );
    let mut bad_owner = body.clone();
    bad_owner["owners"] = json!({ "3": "Allies", "4": "Special" });
    assert_eq!(
        handle(&mut BattleSession::new(), &bad_owner),
        BattleResponse::error("invalid_units")
    );
    let mut kind_mismatch = body.clone();
    kind_mismatch["types"] = json!({ "1": "GI", "3": "HTK", "4": "HTK" });
    assert_eq!(
        handle(&mut BattleSession::new(), &kind_mismatch),
        BattleResponse::error("invalid_units")
    );

    // Overlap with another mobile uses the same layout gate.
    let mut overlap = body.clone();
    overlap["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 3, "y": 2, "hp": 100},
        {"id": 3, "side": 3, "kind": 0, "x": 3, "y": 2, "hp": 100}
    ]);
    assert_eq!(
        handle(&mut BattleSession::new(), &overlap),
        BattleResponse::error("invalid_layout")
    );
}

#[test]
fn visible_shelter_slots_are_public_but_fog_and_non_shelters_stay_private() {
    let mut body = start_body();
    body["rules"] = garrison_rules();
    body["types"] = json!({ "1": "GI", "2": "HTK", "3": "CIVH" });
    for side in [0, 1, 3] {
        body["units"] = json!([
            {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
            {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
            {"id": 3, "side": side, "kind": 2, "x": 3, "y": 2, "hp": 400}
        ]);
        let mut session = BattleSession::new();
        assert!(matches!(
            handle(&mut session, &body),
            BattleResponse::State { .. }
        ));
        session.vision = Some(vision_revealing(&[(3, 2)]));
        {
            let (slots, mut occupants) = session.shelter_occupants(3, &[]).unwrap();
            assert_eq!(slots, 5);
            assert_eq!(occupants.next(), None);
        }
        assert!(session.shelter_occupants(2, &[]).is_none());
        if side != 0 {
            session.vision = Some(VisionState::new(8, 6));
            assert!(session.shelter_occupants(3, &[]).is_none());
        }
    }
}

#[test]
fn fortification_sale_closes_admission_and_preserves_the_garrison() {
    let mut body = start_body();
    body["rules"] = garrison_rules();
    body["rules"]["General"] = json!([["BuildupTime", "0.01"], ["RefundPercent", "30%"]]);
    body["rules"]["CIVH"].as_array_mut().unwrap().extend([
        json!(["Cost", "700"]),
        json!(["TechLevel", "1"]),
        json!(["Crewed", "no"]),
        json!(["BuildupFrames", "4"]),
    ]);
    body["types"] = json!({ "1": "GI", "2": "HTK", "3": "CIVH", "4": "GI" });
    body["foundations"] = json!({ "3": [2, 2] });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
        {"id": 3, "side": 0, "kind": 2, "x": 3, "y": 2, "hp": 400},
        {"id": 4, "side": 0, "kind": 0, "x": 2, "y": 3, "hp": 95}
    ]);
    let mut session = BattleSession::new();
    for gate in [json!(["TechLevel", "-1"]), json!(["Unsellable", "yes"])] {
        let mut blocked = body.clone();
        blocked["rules"]["CIVH"].as_array_mut().unwrap().push(gate);
        assert!(matches!(
            handle(&mut session, &blocked),
            BattleResponse::State { .. }
        ));
        assert!(!session.can_sell_structure(3));
    }
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    assert!(session.can_sell_structure(3));
    assert!(matches!(
        handle(&mut session, &json!({"op":"garrison","ids":[1],"target":3})),
        BattleResponse::State { .. }
    ));
    for _ in 0..8 {
        handle(&mut session, &json!({"op":"step","ticks":1}));
        if session.battle.as_ref().unwrap().is_carried(1) {
            break;
        }
    }
    assert!(session.battle.as_ref().unwrap().is_carried(1));
    assert!(session.can_sell_structure(3));
    session.battle.as_mut().unwrap().set_economy(1000);
    let sell = json!({"op":"sell","id":3});
    assert!(matches!(
        handle(&mut session, &sell),
        BattleResponse::State { .. }
    ));
    assert!(!session.can_garrison(&[4], 3));
    assert_eq!(
        handle(&mut session, &sell),
        BattleResponse::error("invalid_request")
    );
    for tick in 1..=9 {
        handle(&mut session, &json!({"op":"step","ticks":1}));
        let b = session.battle.as_ref().unwrap();
        assert_eq!(b.is_carried(1), tick < 2);
        assert_eq!(unit_by_sorted_id(b.units(), 3).is_some(), tick < 8);
        assert_eq!(b.credits(), if tick < 8 { 1000 } else { 1210 });
    }
    let b = session.battle.as_ref().unwrap();
    assert!(unit_by_sorted_id(b.units(), 1).is_some_and(|u| u.side == 0 && u.hp > 0));
    assert_eq!(b.units().len(), 3);
}

#[test]
fn shelter_guns_are_bound_only_while_a_firing_seat_is_occupied() {
    let mut body = start_body();
    body["rules"] = garrison_rules();
    body["rules"]["CombatDamage"] = json!([["OccupyWeaponRange", "6"]]);
    body["rules"]["CIVH"].as_array_mut().unwrap().extend([
        json!(["Primary", "105mm"]),
        json!(["Secondary", "M1Carbine"]),
    ]);
    body["types"] = json!({ "1": "GI", "2": "HTK", "3": "CIVH" });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
        {"id": 3, "side": 3, "kind": 2, "x": 3, "y": 2, "hp": 400}
    ]);
    let reach = |s: &BattleSession| s.battle.as_ref().unwrap().current_weapon_range_256(3);
    for (profile, faction, cells) in [("ra2", 0, 4), ("ra2", 1, 5), ("yuri", 0, 6), ("yuri", 1, 6)]
    {
        body["profileId"] = json!(profile);
        body["faction"] = json!(faction);
        let mut session = BattleSession::new();
        assert!(matches!(
            handle(&mut session, &body),
            BattleResponse::State { .. }
        ));
        assert_eq!(reach(&session), Some(0));
        let order = json!({"op": "garrison", "ids": [1], "target": 3});
        assert!(matches!(
            handle(&mut session, &order),
            BattleResponse::State { .. }
        ));
        for _ in 0..8 {
            handle(&mut session, &json!({"op": "step", "ticks": 1}));
            if session.occupied_shelter(3) {
                break;
            }
        }
        assert_eq!(reach(&session), Some(cells * 256));
        let unload = json!({"op": "unload", "id": 3});
        assert!(matches!(
            handle(&mut session, &unload),
            BattleResponse::State { .. }
        ));
        assert_eq!(reach(&session), Some(0));
    }
}

#[test]
fn neutral_shelter_start_garrison_sell_unload_and_rejects() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["rules"] = garrison_rules();
    body["types"] = json!({ "1": "GI", "2": "HTK", "3": "CIVH" });
    body["foundations"] = json!({ "3": [2, 2] });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
        {"id": 3, "side": 3, "kind": 2, "x": 3, "y": 2, "hp": 400}
    ]);
    // 2×2 from (3,2) covers (3,2)(4,2)(3,3)(4,3) — free of blocked [4,5].
    let started = handle(&mut session, &body);
    let BattleResponse::State { units, cargo, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    let shelter = units.iter().find(|u| u.id == 3).expect("neutral shelter");
    assert_eq!(shelter.side, 3);
    assert_eq!(shelter.kind, 2);
    assert!(cargo.is_none());

    // A neutral building does not need a capacity. A wall is an overlay.
    let mut bad = body.clone();
    bad["types"] = json!({ "1": "GI", "2": "HTK", "3": "GACNST" });
    assert!(matches!(
        handle(&mut BattleSession::new(), &bad),
        BattleResponse::State { .. }
    ));
    bad["rules"]["GACNST"]
        .as_array_mut()
        .unwrap()
        .push(json!(["Wall", "yes"]));
    assert_eq!(
        handle(&mut BattleSession::new(), &bad),
        BattleResponse::error("invalid_units")
    );
    let mut bad_kind = body.clone();
    bad_kind["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
        {"id": 3, "side": 3, "kind": 0, "x": 3, "y": 2, "hp": 100}
    ]);
    assert_eq!(
        handle(&mut BattleSession::new(), &bad_kind),
        BattleResponse::error("invalid_units")
    );
    // Footprint hitting blocked cells → invalid_layout.
    let mut blocked_fp = body.clone();
    blocked_fp["foundations"] = json!({ "3": [3, 1] });
    blocked_fp["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
        {"id": 3, "side": 3, "kind": 2, "x": 2, "y": 0, "hp": 400}
    ]);
    // cells (2,0)(3,0)(4,0) — index 4 is blocked in start_body.
    assert_eq!(
        handle(&mut BattleSession::new(), &blocked_fp),
        BattleResponse::error("invalid_layout")
    );

    assert!(matches!(
        handle(
            &mut session,
            &json!({"op": "garrison", "ids": [1], "target": 3})
        ),
        BattleResponse::State { .. }
    ));
    // Adjacent GI embarks within a few ticks; building flips to side 0.
    let mut occupied = false;
    for _ in 0..8 {
        let stepped = handle(&mut session, &json!({"op": "step", "ticks": 1}));
        let BattleResponse::State { units, cargo, .. } = stepped else {
            panic!("expected state");
        };
        if units.iter().any(|u| u.id == 3 && u.side == 0)
            && cargo.as_ref().is_some_and(|c| {
                c.iter()
                    .any(|e| e.carrier == 3 && e.passengers.contains(&1))
            })
        {
            let rows = cargo.as_deref().unwrap();
            let (slots, occupants) = session.shelter_occupants(3, rows).unwrap();
            assert_eq!(slots, 5);
            assert!(occupants.eq([Some("GI")]));
            occupied = true;
            break;
        }
    }
    assert!(occupied, "garrison should embark adjacent occupier");

    assert_eq!(
        handle(&mut session, &json!({"op": "sell", "id": 3})),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(&mut session, &json!({"op": "repair", "id": 3})),
        BattleResponse::error("invalid_request")
    );

    let unloaded = handle(&mut session, &json!({"op": "unload", "id": 3}));
    let BattleResponse::State { units, cargo, .. } = unloaded else {
        panic!("expected state after unload, got {unloaded:?}");
    };
    assert!(
        cargo.is_none()
            || cargo
                .as_ref()
                .is_some_and(|c| !c.iter().any(|e| e.carrier == 3))
    );
    let rows = cargo.as_deref().unwrap_or_default();
    let (slots, mut occupants) = session.shelter_occupants(3, rows).unwrap();
    assert_eq!(slots, 5);
    assert_eq!(occupants.next(), None);
    let shelter = units.iter().find(|u| u.id == 3).expect("shelter remains");
    assert_eq!(shelter.side, 3);
    assert!(units.iter().any(|u| u.id == 1 && u.side == 0 && u.hp > 0));
}

fn capturable_site_rules() -> serde_json::Value {
    json!({
        "InfantryTypes": [["0", "ENG"], ["1", "GI"]],
        "VehicleTypes": [["0", "HTK"]],
        "BuildingTypes": [["0", "GAGAP"], ["1", "CIVH"], ["2", "GACNST"]],
        "ENG": [
            ["Strength", "100"],
            ["Speed", "4"],
            ["Sight", "5"],
            ["Engineer", "yes"],
            ["Primary", "none"]
        ],
        "GI": [
            ["Strength", "125"],
            ["Speed", "4"],
            ["Sight", "5"],
            ["Occupier", "yes"],
            ["Primary", "M1Carbine"]
        ],
        "HTK": [
            ["Strength", "300"],
            ["Speed", "6"],
            ["Sight", "6"],
            ["Primary", "105mm"]
        ],
        "GAGAP": [
            ["Strength", "400"],
            ["Sight", "4"],
            ["Capturable", "yes"]
        ],
        "CIVH": [
            ["Strength", "400"],
            ["Sight", "4"],
            ["CanBeOccupied", "yes"],
            ["MaxNumberOccupants", "5"],
            ["Capturable", "yes"]
        ],
        "GACNST": [
            ["Strength", "1000"],
            ["Sight", "4"],
            ["Primary", "none"]
        ],
        "M1Carbine": [
            ["Damage", "25"],
            ["Range", "5"],
            ["ROF", "20"],
            ["Warhead", "SA"]
        ],
        "105mm": [
            ["Damage", "40"],
            ["Range", "4"],
            ["ROF", "40"],
            ["Warhead", "AP"]
        ],
        "SA": [["Verses", "100%,100%,100%,50%,25%,100%,100%,100%,100%,100%,100%"]],
        "AP": [["Verses", "20%,20%,20%,80%,100%,100%,10%,100%,50%,100%,100%"]]
    })
}

#[test]
fn visible_charge_precedes_engineer_repair_and_clears_without_consuming_the_unit() {
    let mut body = start_body();
    body["rules"] = capturable_site_rules();
    body["rules"]["ENG"] = json!([
        ["Strength", "100"],
        ["Speed", "4"],
        ["Sight", "6"],
        ["Engineer", "yes"],
        ["BombSight", "4"],
        ["Primary", "Kit"]
    ]);
    body["rules"]["Kit"] = json!([
        ["Damage", "1"],
        ["ROF", "20"],
        ["Range", "1.5"],
        ["CellRangefinding", "yes"],
        ["Projectile", "Beam"],
        ["Warhead", "Disarm"],
        ["FireOnce", "yes"]
    ]);
    body["rules"]["Beam"] = json!([["Inviso", "yes"]]);
    body["rules"]["Disarm"] = json!([["BombDisarm", "yes"]]);
    body["rules"]["GAGAP"] = json!([
        ["Strength", "750"],
        ["Repairable", "yes"],
        ["Bombable", "yes"]
    ]);
    body["types"] = json!({"1":"ENG","2":"GACNST","3":"GAGAP"});
    body["foundations"] = json!({"3":[2,2]});
    body["units"] = json!([
        {"id":1,"side":0,"kind":0,"x":2,"y":2,"hp":100},
        {"id":2,"side":1,"kind":2,"x":7,"y":5,"hp":800},
        {"id":3,"side":0,"kind":2,"x":3,"y":2,"hp":324}
    ]);
    let mut session = BattleSession::new();
    let start = handle(&mut session, &body);
    assert!(matches!(start, BattleResponse::State { .. }), "{start:?}");
    let b = session.battle.as_mut().unwrap();
    let hp = b.units()[2].hp;
    b.set_combat_damage(rera21_sim::battle::CombatDamage {
        ivan_timed_delay: 240,
        ..Default::default()
    });
    b.warhead_hit(
        1,
        2,
        0,
        0,
        Some(rera21_sim::battle::WarheadEffects {
            ivan_bomb: true,
            ..Default::default()
        }),
    );
    assert!(b.has_ivan_charge(3));
    assert_eq!(session.charge_ticks(3), None);
    assert!(matches!(
        session.contextual_order(&[1], 3),
        Some(Request::EngineerRepair { .. })
    ));
    session.step(2, &[]);
    assert!(session.charge_ticks(3).is_some());
    let request = session.contextual_order(&[1], 3).unwrap();
    assert!(matches!(&request, Request::DisarmCharge { ids, target: 3 } if ids == &[1]));
    assert!(matches!(
        session.dispatch(request),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        session.player_order_target(1),
        Some(OrderTarget::Attack { target: 3 })
    );
    for _ in 0..40 {
        session.step(1, &[]);
        if session.charge_ticks(3).is_none() {
            break;
        }
    }
    let b = session.battle.as_ref().unwrap();
    assert!(!b.has_ivan_charge(3));
    assert!(b.units().iter().any(|u| u.id == 1 && u.hp > 0));
    assert_eq!(b.units().iter().find(|u| u.id == 3).unwrap().hp, hp);
    assert!(matches!(
        session.contextual_order(&[1], 3),
        Some(Request::EngineerRepair { .. })
    ));
    assert_eq!(
        session.dispatch(Request::DisarmCharge {
            ids: vec![1],
            target: 3
        }),
        BattleResponse::error("invalid_disarm")
    );
}

#[test]
fn building_repair_excludes_only_single_cell_vehicle_deployments() {
    let mut body = start_body();
    body["rules"] = capturable_site_rules();
    body["types"] = json!({ "1": "ENG", "2": "HTK", "3": "GAGAP" });
    body["units"][2]["hp"] = json!(400);
    for (vehicle, size, allowed) in [
        ("HTK", [1, 1], false),
        ("HTK", [1, 2], true),
        ("HTK", [2, 1], true),
        ("", [1, 1], true),
    ] {
        body["rules"]["GAGAP"] = json!([
            ["Strength", "800"],
            ["Cost", "400"],
            ["UndeploysInto", vehicle]
        ]);
        body["foundations"] = json!({ "3": size });
        let mut session = BattleSession::new();
        let start = handle(&mut session, &body);
        assert!(matches!(start, BattleResponse::State { .. }), "{start:?}");
        assert_eq!(session.can_repair_structure(3), allowed);
        let response = session.dispatch(Request::Repair { id: 3 });
        assert_eq!(matches!(response, BattleResponse::State { .. }), allowed);
        assert_eq!(session.repairing_structure(3), allowed);
    }
}

#[test]
fn building_repair_uses_rules_for_occupied_sites_and_explicit_order_state() {
    let mut body = start_body();
    body["rules"] = garrison_rules();
    body["rules"]["General"] = json!([
        ["RepairStep", "8"],
        ["RepairPercent", "15%"],
        ["RepairRate", ".016"]
    ]);
    body["types"] = json!({ "1": "GI", "2": "HTK", "3": "CIVH" });
    body["units"][2]["hp"] = json!(400);
    for (repairable, click, allowed) in [
        ("yes", "no", false),
        ("no", "yes", false),
        ("yes", "yes", true),
    ] {
        body["rules"]["CIVH"] = json!([
            ["Strength", "600"],
            ["Cost", "1500"],
            ["Soylent", "400"],
            ["CanBeOccupied", "yes"],
            ["MaxNumberOccupants", "5"],
            ["Repairable", repairable],
            ["ClickRepairable", click]
        ]);
        let mut session = BattleSession::new();
        let start = handle(&mut session, &body);
        assert!(matches!(start, BattleResponse::State { .. }), "{start:?}");
        assert_eq!(session.can_repair_structure(3), allowed);
        let response = session.dispatch(Request::Repair { id: 3 });
        assert_eq!(matches!(response, BattleResponse::State { .. }), allowed);
        assert_eq!(session.repairing_structure(3), allowed);
        if !allowed {
            continue;
        }
        let status = |s: &BattleSession| {
            let b = s.battle.as_ref().unwrap();
            (
                b.units().iter().find(|u| u.id == 3).unwrap().hp,
                b.credits(),
            )
        };
        let credits = status(&session).1;
        assert_eq!(status(&session).0, 300);
        session.apply_extern_pending(ExternPending {
            repairs: vec![(3, true), (3, true)],
            ..Default::default()
        });
        assert!(session.repairing_structure(3));
        let step = handle(&mut session, &json!({"op": "step", "ticks": 1}));
        assert!(matches!(step, BattleResponse::State { .. }), "{step:?}");
        assert_eq!(status(&session), (308, credits - 3));
        session.apply_extern_pending(ExternPending {
            repairs: vec![(3, false), (3, false)],
            ..Default::default()
        });
        assert!(!session.repairing_structure(3));
        let _ = handle(&mut session, &json!({"op": "step", "ticks": 14}));
        assert_eq!(status(&session), (308, credits - 3));
    }
}

#[test]
fn contextual_entry_engineer_repair_survives_facility_refresh() {
    for (side, explicit, allow) in [
        (0, None, true),
        (0, Some("no"), false),
        (0, Some("yes"), true),
        (2, None, true),
    ] {
        let mut body = start_body();
        body["campaign"] = json!(side == 2);
        body["rules"] = capturable_site_rules();
        let site = &mut body["rules"]["GAGAP"];
        *site = json!([
            ["Strength", "750"],
            ["Spyable", "yes"],
            ["Capturable", "yes"],
            ["ClickRepairable", "no"]
        ]);
        if let Some(value) = explicit {
            site.as_array_mut()
                .unwrap()
                .push(json!(["Repairable", value]));
        }
        body["types"] = json!({"1":"ENG", "2":"HTK", "3":"GAGAP"});
        body["foundations"] = json!({"3":[2, 2]});
        body["units"] = json!([
            {"id":1, "side":0, "kind":0, "x":2, "y":2, "hp":100},
            {"id":2, "side":1, "kind":1, "x":7, "y":5, "hp":240},
            {"id":3, "side":side, "kind":2, "x":3, "y":2, "hp":324}
        ]);
        let mut session = BattleSession::new();
        let start = handle(&mut session, &body);
        assert!(matches!(start, BattleResponse::State { .. }), "{start:?}");
        for _ in 0..3 {
            assert_eq!(
                matches!(
                    session.contextual_order(&[1], 3),
                    Some(Request::EngineerRepair { id: 1, target: 3 })
                ),
                allow
            );
            session.step(1, &[]);
        }
        let response = session.dispatch(Request::EngineerRepair { id: 1, target: 3 });
        assert_eq!(matches!(response, BattleResponse::State { .. }), allow);
        session.step(1, &[]);
        let units = session.battle.as_ref().unwrap().units();
        let site = units.iter().find(|u| u.id == 3).unwrap();
        assert_eq!(site.side, side);
        assert_eq!(site.hp == 750, allow);
        assert_eq!(units.iter().any(|u| u.id == 1 && u.hp > 0), !allow);
    }
}

#[test]
fn neutral_bridge_hut_does_not_require_garrison_or_capture_flags() {
    let mut body = start_body();
    body["rules"] = capturable_site_rules();
    body["rules"]["GAGAP"] = json!([
        ["Strength", "800"],
        ["BridgeRepairHut", "yes"],
        ["Repairable", "yes"]
    ]);
    body["types"] = json!({ "1": "ENG", "2": "HTK", "3": "GAGAP" });
    body["owners"] = json!({ "3": "Neutral" });
    body["foundations"] = json!({ "3": [1, 1] });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
        {"id": 3, "side": 3, "kind": 2, "x": 3, "y": 2, "hp": 800}
    ]);
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    assert!(
        session
            .battle
            .as_ref()
            .unwrap()
            .quarters(3)
            .unwrap()
            .bridge_repair_hut
    );
    body["rules"]["GAGAP"][1][1] = json!("no");
    let mut ordinary = BattleSession::new();
    assert!(matches!(
        handle(&mut ordinary, &body),
        BattleResponse::State { .. }
    ));
    assert!(
        !ordinary
            .battle
            .as_ref()
            .unwrap()
            .quarters(3)
            .is_some_and(|site| site.bridge_repair_hut)
    );
    body["rules"]["GAGAP"][0][1] = json!("0");
    assert_eq!(
        handle(&mut BattleSession::new(), &body),
        BattleResponse::error("invalid_units")
    );
}

#[test]
fn engineer_line_keeps_the_object_until_replaced_without_exposing_the_route() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["rules"] = capturable_site_rules();
    body["types"] = json!({ "1": "ENG", "2": "HTK", "3": "GAGAP" });
    body["foundations"] = json!({ "3": [2, 2] });
    body["units"] = json!([
        {"id":1, "side":0, "kind":0, "x":1, "y":2, "hp":100},
        {"id":2, "side":1, "kind":1, "x":7, "y":5, "hp":240},
        {"id":3, "side":3, "kind":2, "x":5, "y":2, "hp":800}
    ]);
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    let req = session.contextual_order(&[1], 3).unwrap();
    assert!(matches!(req, Request::Capture { .. }));
    assert!(matches!(
        session.dispatch(req),
        BattleResponse::State { .. }
    ));
    let route = session.battle.as_ref().unwrap().player_order_target(1);
    assert!(matches!(route, Some(OrderTarget::Move { .. })));
    assert_eq!(
        session.player_order_target(1),
        Some(OrderTarget::Approach { target: 3 })
    );
    session.dispatch(Request::Move {
        ids: vec![1],
        x: 0,
        y: 1,
    });
    assert_eq!(
        session.player_order_target(1),
        Some(OrderTarget::Move { x: 0, y: 1 })
    );
}

#[test]
fn neutral_capturable_site_start_capture_mission_and_rejects() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["campaign"] = json!(true);
    body["rules"] = capturable_site_rules();
    body["scenario"] = json!({
        "Basic": [["Player", "Greece"]],
        "Greece": [["Country", "Greeks"], ["Allies", "Greece"]],
        "Houses": [["0", "Greece"]]
    });
    body["types"] = json!({ "1": "ENG", "2": "HTK", "3": "GAGAP" });
    body["owners"] = json!({ "3": "Neutral" });
    body["objectTags"] = json!({ "3": "capTag" });
    body["foundations"] = json!({ "3": [1, 1] });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
        {"id": 3, "side": 3, "kind": 2, "x": 3, "y": 2, "hp": 800}
    ]);
    let started = handle(&mut session, &body);
    let BattleResponse::State { units, winner, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    assert_eq!(winner, None);
    let site = units.iter().find(|u| u.id == 3).expect("capturable site");
    assert_eq!(site.side, 3);
    assert_eq!(site.kind, 2);
    let neutral_house = session
        .campaign_house_slot("Neutral")
        .expect("neutral house");
    let player_house = session.campaign_house_slot("Greece").expect("player house");
    assert_ne!(neutral_house, player_house);
    assert_eq!(session.campaign_unit_house(3), Some(neutral_house));
    assert!(session.registered_owners.contains(&3));
    assert!(session.mission.as_ref().unwrap().owns(1, "Greece"));

    // Shelter (capacity > 0) is not a capture target at the match layer.
    let mut shelter_body = body.clone();
    shelter_body["types"] = json!({ "1": "ENG", "2": "HTK", "3": "CIVH" });
    let mut shelter_session = BattleSession::new();
    assert!(matches!(
        handle(&mut shelter_session, &shelter_body),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        handle(
            &mut shelter_session,
            &json!({"op": "capture", "id": 1, "target": 3})
        ),
        BattleResponse::error("invalid_capture")
    );
    // Capacity-0 capturable sites are not shelters — garrison stays rejected.
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "garrison", "ids": [1], "target": 3})
        ),
        BattleResponse::error("invalid_garrison")
    );

    assert!(matches!(
        handle(
            &mut session,
            &json!({"op": "capture", "id": 1, "target": 3})
        ),
        BattleResponse::State { .. }
    ));
    let mut captured = false;
    for _ in 0..8 {
        let stepped = handle(&mut session, &json!({"op": "step", "ticks": 1}));
        let BattleResponse::State { units, .. } = stepped else {
            panic!("expected state");
        };
        if let Some(site) = units.iter().find(|u| u.id == 3)
            && site.side == 0
        {
            captured = true;
            assert!(site.hp > 0, "building survives capture");
            break;
        }
    }
    assert!(captured, "adjacent engineer should capture within 8 steps");
    // Occupancy id unchanged; mission rebinds captured base to Basic.Player.
    assert_eq!(session.campaign_unit_house(3), Some(player_house));
    assert!(session.registered_owners.contains(&3));
    assert!(session.mission.as_ref().unwrap().owns(3, "Greece"));
    let after = handle(&mut session, &json!({"op": "state"}));
    let BattleResponse::State { units, .. } = after else {
        panic!("expected state");
    };
    let site = units.iter().find(|u| u.id == 3).expect("id kept");
    assert_eq!(site.id, 3);
    assert_eq!(site.side, 0);
    assert!(
        !units.iter().any(|u| u.id == 1 && u.hp > 0),
        "engineer consumed"
    );

    // The map can place an ordinary non-capturable building.
    let mut ordinary = body.clone();
    ordinary["types"] = json!({ "1": "ENG", "2": "HTK", "3": "GACNST" });
    assert!(matches!(
        handle(&mut BattleSession::new(), &ordinary),
        BattleResponse::State { .. }
    ));
    ordinary["rules"]["GACNST"]
        .as_array_mut()
        .unwrap()
        .push(json!(["InvisibleInGame", "yes"]));
    assert_eq!(
        handle(&mut BattleSession::new(), &ordinary),
        BattleResponse::error("invalid_units")
    );
    // Unknown type / forged kind stay invalid.
    let mut unknown = body.clone();
    unknown["types"] = json!({ "1": "ENG", "2": "HTK", "3": "NOPE" });
    assert_eq!(
        handle(&mut BattleSession::new(), &unknown),
        BattleResponse::error("invalid_units")
    );
}

#[test]
fn capturable_site_requires_explored_target_under_shroud() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["shroud"] = json!(true);
    body["rules"] = capturable_site_rules();
    body["types"] = json!({ "1": "ENG", "2": "HTK", "3": "GAGAP" });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 0, "y": 0, "hp": 100, "sight": 1},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
        {"id": 3, "side": 3, "kind": 2, "x": 6, "y": 0, "hp": 800}
    ]);
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "capture", "id": 1, "target": 3})
        ),
        BattleResponse::error("invalid_capture")
    );
}

#[test]
fn garrison_requires_explored_target_under_shroud() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["shroud"] = json!(true);
    body["rules"] = garrison_rules();
    body["types"] = json!({ "1": "GI", "2": "HTK", "3": "CIVH" });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 0, "y": 0, "hp": 100, "sight": 1},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
        {"id": 3, "side": 3, "kind": 2, "x": 6, "y": 0, "hp": 400}
    ]);
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "garrison", "ids": [1], "target": 3})
        ),
        BattleResponse::error("invalid_garrison")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "garrison", "ids": [], "target": 3})
        ),
        BattleResponse::error("invalid_garrison")
    );
}

#[test]
fn scaled_garrison_walks_inside_with_real_stride() {
    // Foot locomotor: adjacent GI stays visible, reports stride into the
    // footprint, then embarks — overlays keep the interior aim throughout.
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["blocked"] = json!([]);
    let mut rules = garrison_rules();
    rules["GI"] = json!([
        ["Strength", "125"],
        ["Speed", "12"],
        ["Sight", "5"],
        ["Occupier", "yes"],
        ["Locomotor", "Infantry"],
        ["Primary", "M1Carbine"]
    ]);
    body["rules"] = rules;
    body["types"] = json!({ "1": "GI", "2": "HTK", "3": "CIVH" });
    body["foundations"] = json!({ "3": [1, 1] });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 3, "y": 4, "hp": 100, "sight": 6},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
        {"id": 3, "side": 3, "kind": 2, "x": 4, "y": 4, "hp": 400}
    ]);
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    assert!(matches!(
        handle(
            &mut session,
            &json!({"op": "garrison", "ids": [1], "target": 3})
        ),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        session.player_order_target(1),
        Some(OrderTarget::Approach { target: 3 }),
        "match overlay aims interior during Move-Inside"
    );
    let mut saw_stride = false;
    let mut embarked = false;
    for _ in 0..64 {
        let stepped = handle(&mut session, &json!({"op": "step", "ticks": 1}));
        let BattleResponse::State { units, cargo, .. } = stepped else {
            panic!("expected state");
        };
        if let Some(u) = units.iter().find(|u| u.id == 1) {
            if u.stride > 0 {
                saw_stride = true;
            }
            assert_eq!(
                session.player_order_target(1),
                Some(OrderTarget::Approach { target: 3 })
            );
        }
        if cargo.as_ref().is_some_and(|c| {
            c.iter()
                .any(|e| e.carrier == 3 && e.passengers.contains(&1))
        }) {
            embarked = true;
            break;
        }
    }
    assert!(saw_stride, "DTO must expose authoritative ingress stride");
    assert!(embarked, "embark after walking onto the footprint");
    assert_eq!(session.player_order_target(1), None);
}

#[test]
fn garrison_order_target_aims_interior_not_edge_path() {
    // Multi enter: match overlays converge on the shelter interior while
    // sim Move tracks the near edge for each actor. Cancel / fog / ordinary move
    // stay gated separately (shelter death clearing covered in sim).
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["blocked"] = json!([]);
    body["rules"] = garrison_rules();
    body["types"] = json!({ "1": "GI", "2": "HTK", "3": "CIVH", "4": "GI" });
    body["foundations"] = json!({ "3": [1, 1] });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 0, "y": 0, "hp": 100, "sight": 6},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
        {"id": 3, "side": 3, "kind": 2, "x": 4, "y": 4, "hp": 400},
        {"id": 4, "side": 0, "kind": 0, "x": 0, "y": 1, "hp": 100, "sight": 6}
    ]);
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));

    let ordered = handle(
        &mut session,
        &json!({"op": "garrison", "ids": [1, 4], "target": 3}),
    );
    assert!(
        matches!(ordered, BattleResponse::State { .. }),
        "expected garrison state, got {ordered:?}"
    );
    let battle = session.battle.as_ref().expect("live battle");
    let sim1 = battle.player_order_target(1);
    let sim4 = battle.player_order_target(4);
    let Some(OrderTarget::Move { x: px, y: py }) = sim1 else {
        panic!("sim must keep the door / edge Move, got {sim1:?}");
    };
    assert_eq!((px, py), (3, 3), "first actor approaches from the diagonal");
    assert_eq!(
        sim4,
        Some(OrderTarget::Move { x: 3, y: 4 }),
        "the second actor takes its own approach to the same footprint"
    );
    assert_eq!(
        session.player_order_target(1),
        Some(OrderTarget::Approach { target: 3 }),
        "match remaps to shelter interior"
    );
    assert_eq!(
        session.player_order_target(4),
        Some(OrderTarget::Approach { target: 3 }),
        "multi-enter lines converge on the same interior"
    );

    // Cancel one unit — its overlay clears; the other keeps the interior.
    let cancelled = handle(&mut session, &json!({"op": "stop", "ids": [1]}));
    assert!(matches!(cancelled, BattleResponse::State { .. }));
    assert_eq!(session.player_order_target(1), None);
    assert_eq!(
        session.player_order_target(4),
        Some(OrderTarget::Approach { target: 3 })
    );

    // Ordinary move is unchanged (no garrison remap).
    let moved = handle(
        &mut session,
        &json!({"op": "move", "ids": [1], "x": 1, "y": 0}),
    );
    assert!(matches!(moved, BattleResponse::State { .. }));
    assert_eq!(
        session.player_order_target(1),
        Some(OrderTarget::Move { x: 1, y: 0 })
    );

    // Move-cancel the remaining approach — overlay clears with the reservation.
    let cleared = handle(
        &mut session,
        &json!({"op": "move", "ids": [4], "x": 0, "y": 1}),
    );
    assert!(matches!(cleared, BattleResponse::State { .. }));
    assert_eq!(
        session.player_order_target(4),
        Some(OrderTarget::Move { x: 0, y: 1 })
    );
    assert!(
        session
            .battle
            .as_ref()
            .unwrap()
            .garrison_target_of(4)
            .is_none()
    );

    // Fog: hide the shelter cell after a fresh approach — match withholds.
    let mut fog = BattleSession::new();
    let mut fbody = body.clone();
    fbody["shroud"] = json!(true);
    assert!(matches!(
        handle(&mut fog, &fbody),
        BattleResponse::State { .. }
    ));
    assert!(matches!(
        handle(
            &mut fog,
            &json!({"op": "garrison", "ids": [1], "target": 3})
        ),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        fog.player_order_target(1),
        Some(OrderTarget::Approach { target: 3 })
    );
    fog.vision
        .as_mut()
        .expect("shroud vision")
        .apply_effect(SightEffect::Hide {
            x: 4,
            y: 4,
            radius: 0,
        });
    assert_eq!(
        fog.battle.as_ref().unwrap().garrison_display_cell(1),
        Some((4, 4)),
        "sim still holds the interior aim under fog"
    );
    assert_eq!(
        fog.player_order_target(1),
        None,
        "match must not expose an unexplored garrison shelter"
    );
}

#[test]
fn garrison_query_order_cancel_owner_and_death() {
    // TechLevel=-1 map CIVH + TechLevel=1 bunker: query, order, cancel, empty owner, death.
    let mut session = BattleSession::new();
    let mut body = start_body();
    let mut rules = garrison_rules();
    rules["CIVH"] = json!([
        ["Strength", "400"],
        ["Sight", "4"],
        ["CanBeOccupied", "yes"],
        ["MaxNumberOccupants", "5"],
        ["TechLevel", "-1"]
    ]);
    rules["NABNKR"] = json!([
        ["Strength", "600"],
        ["Sight", "4"],
        ["CanBeOccupied", "yes"],
        ["MaxNumberOccupants", "5"],
        ["TechLevel", "1"]
    ]);
    rules["BuildingTypes"] = json!([["0", "CIVH"], ["1", "GACNST"], ["2", "NABNKR"]]);
    body["rules"] = rules;
    body["types"] = json!({ "1": "GI", "2": "HTK", "3": "CIVH", "4": "GI" });
    body["foundations"] = json!({ "3": [1, 1] });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
        {"id": 3, "side": 3, "kind": 2, "x": 3, "y": 2, "hp": 400},
        {"id": 4, "side": 0, "kind": 0, "x": 0, "y": 0, "hp": 100}
    ]);
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    assert!(session.can_garrison(&[1], 3));
    assert!(!session.can_garrison(&[2], 3), "enemy vehicle rejected");
    assert!(!session.can_garrison(&[], 3));

    // Far GI approach then cancel via Move.
    assert!(matches!(
        handle(
            &mut session,
            &json!({"op": "garrison", "ids": [4], "target": 3})
        ),
        BattleResponse::State { .. }
    ));
    assert!(matches!(
        handle(
            &mut session,
            &json!({"op": "move", "ids": [4], "x": 0, "y": 0})
        ),
        BattleResponse::State { .. }
    ));

    // Adjacent GI embarks; same-owner join stays legal.
    assert!(matches!(
        handle(
            &mut session,
            &json!({"op": "garrison", "ids": [1], "target": 3})
        ),
        BattleResponse::State { .. }
    ));
    let mut occupied = false;
    for _ in 0..8 {
        let stepped = handle(&mut session, &json!({"op": "step", "ticks": 1}));
        let BattleResponse::State { units, cargo, .. } = stepped else {
            panic!("expected state");
        };
        if units.iter().any(|u| u.id == 3 && u.side == 0)
            && cargo.as_ref().is_some_and(|c| {
                c.iter()
                    .any(|e| e.carrier == 3 && e.passengers.contains(&1))
            })
        {
            occupied = true;
            break;
        }
    }
    assert!(occupied, "adjacent occupier embarks");
    assert!(session.can_garrison(&[4], 3), "same-owner join still legal");

    // Unload restores civilian for TechLevel=-1.
    let unloaded = handle(&mut session, &json!({"op": "unload", "id": 3}));
    let BattleResponse::State { units, .. } = unloaded else {
        panic!("expected unload state");
    };
    let shelter = units.iter().find(|u| u.id == 3).expect("shelter");
    assert_eq!(shelter.side, 3, "map garrison empties to civilian");

    // Faction bunker (player-owned, TechLevel=1): empty keeps owner.
    let mut bunker = BattleSession::new();
    let mut bbody = start_body();
    bbody["rules"] = body["rules"].clone();
    bbody["types"] = json!({ "1": "GI", "2": "HTK", "3": "NABNKR" });
    bbody["foundations"] = json!({ "3": [1, 1] });
    bbody["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
        {"id": 3, "side": 0, "kind": 2, "x": 3, "y": 2, "hp": 600}
    ]);
    assert!(matches!(
        handle(&mut bunker, &bbody),
        BattleResponse::State { .. }
    ));
    assert!(bunker.can_garrison(&[1], 3));
    assert!(matches!(
        handle(
            &mut bunker,
            &json!({"op": "garrison", "ids": [1], "target": 3})
        ),
        BattleResponse::State { .. }
    ));
    for _ in 0..8 {
        let _ = handle(&mut bunker, &json!({"op": "step", "ticks": 1}));
    }
    let out = handle(&mut bunker, &json!({"op": "unload", "id": 3}));
    let BattleResponse::State { units, cargo, .. } = out else {
        panic!("expected bunker unload");
    };
    assert!(
        cargo
            .as_ref()
            .is_none_or(|c| !c.iter().any(|e| e.carrier == 3))
    );
    let pad = units.iter().find(|u| u.id == 3).expect("bunker");
    assert_eq!(pad.side, 0, "faction bunker keeps owner when emptied");

    // Different ownership: empty enemy base with capacity is not enterable.
    assert!(
        !session.can_garrison(&[1], 2),
        "hostile vehicle is not a shelter"
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "garrison", "ids": [1], "target": 2})
        ),
        BattleResponse::error("invalid_garrison")
    );
}

#[test]
fn unit_dto_omits_zero_flash_until_and_emits_nonzero() {
    let quiet = UnitDto {
        id: 1,
        side: 0,
        kind: 0,
        x: 0,
        y: 0,
        hp: 10,
        type_id: None,
        max_hp: None,
        sight: None,
        sortie: false,
        stride: 0,
        stride_age: 0,
        air_height: 0,
        shared_control: false,
        flash_until: 0,
    };
    let encoded = serde_json::to_value(&quiet).unwrap();
    assert!(encoded.get("flashUntil").is_none());
    assert!(encoded.get("strideAge").is_none());
    assert!(encoded.get("airHeight").is_none());

    let lit = UnitDto {
        air_height: 500,
        flash_until: 45,
        ..quiet.clone()
    };
    let encoded = serde_json::to_value(&lit).unwrap();
    assert_eq!(encoded.get("flashUntil"), Some(&json!(45)));
    assert_eq!(encoded.get("airHeight"), Some(&json!(500)));

    let aged = UnitDto {
        stride: 9,
        stride_age: 4,
        ..quiet
    };
    let encoded = serde_json::to_value(&aged).unwrap();
    assert_eq!(encoded.get("stride"), Some(&json!(9)));
    assert_eq!(encoded.get("strideAge"), Some(&json!(4)));
}

#[test]
fn stride_age_batched_steps_and_idle_compat() {
    let mut session = BattleSession::new();
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 8,
        "height": 1,
        "blocked": [],
        // start may carry strideAge; snapshots ignore it (visual/sim not start-driven).
        "rules": {
            "InfantryTypes": [["0", "E1"]],
            "VehicleTypes": [["0", "HTK"]],
            "E1": [
                ["Strength", "100"],
                ["Speed", "12"],
                ["Sight", "5"],
                ["Locomotor", "Infantry"],
                ["Armor", "none"]
            ],
            "HTK": [
                ["Strength", "240"],
                ["Speed", "6"],
                ["Sight", "6"],
                ["Armor", "heavy"]
            ]
        },
        "types": { "1": "E1", "2": "HTK" },
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 0, "y": 0, "hp": 100, "strideAge": 99},
            {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 0, "hp": 240}
        ]
    });
    let started = handle(&mut session, &body);
    let BattleResponse::State { units, winner, .. } = &started else {
        panic!("expected state, got {started:?}");
    };
    // Both sides living → no instant winner; start hp is baseline (100/240).
    assert_eq!(*winner, None);
    let u1 = units.iter().find(|u| u.id == 1).expect("unit 1");
    let u2 = units.iter().find(|u| u.id == 2).expect("unit 2");
    assert_eq!(u1.hp, 100);
    assert_eq!(u2.hp, 240);
    assert_eq!((u2.x, u2.y), (7, 0));
    assert_eq!(u1.stride, 0);
    assert_eq!(u1.stride_age, 0);
    let encoded = serde_json::to_value(u1).unwrap();
    assert!(encoded.get("strideAge").is_none());

    // One-cell goal so the unit goes Idle after landing (no second step).
    assert!(matches!(
        handle(
            &mut session,
            &json!({"op": "move", "ids": [1], "x": 1, "y": 0})
        ),
        BattleResponse::State { .. }
    ));
    // First cell step: scale 100 / Speed 12 → stride 9; age 0 on the landing tick.
    // step ticks stay in 1..=8.
    let landed = handle(&mut session, &json!({"op": "step", "ticks": 1}));
    let BattleResponse::State { units, winner, .. } = &landed else {
        panic!("expected state, got {landed:?}");
    };
    assert_eq!(*winner, None);
    let u1 = units.iter().find(|u| u.id == 1).expect("unit 1");
    assert_eq!(u1.x, 1);
    assert_eq!(u1.stride, 9);
    assert_eq!(u1.stride_age, 0);

    // Batched cooling ticks report the real elapsed stride age.
    let cooled = handle(&mut session, &json!({"op": "step", "ticks": 4}));
    let BattleResponse::State { units, winner, .. } = &cooled else {
        panic!("expected state, got {cooled:?}");
    };
    assert_eq!(*winner, None);
    let u1 = units.iter().find(|u| u.id == 1).expect("unit 1");
    let u2 = units.iter().find(|u| u.id == 2).expect("unit 2");
    assert_eq!(u1.x, 1);
    assert_eq!(u1.stride, 9);
    assert_eq!(u1.stride_age, 4);
    // Enemy stays put (no weapons / no orders) so batch age is undisturbed.
    assert_eq!((u2.x, u2.y), (7, 0));
    assert_eq!(u2.hp, 240);
    let encoded = serde_json::to_value(u1).unwrap();
    assert_eq!(encoded.get("strideAge"), Some(&json!(4)));

    // Finish cooldown while Idle → age returns to 0 (not moving).
    let idle = handle(&mut session, &json!({"op": "step", "ticks": 5}));
    let BattleResponse::State { units, winner, .. } = &idle else {
        panic!("expected state, got {idle:?}");
    };
    assert_eq!(*winner, None);
    let u1 = units.iter().find(|u| u.id == 1).expect("unit 1");
    let u2 = units.iter().find(|u| u.id == 2).expect("unit 2");
    assert_eq!(u1.x, 1);
    assert_eq!(u1.stride, 0);
    assert_eq!(u1.stride_age, 0);
    assert_eq!((u2.x, u2.y), (7, 0));
    assert_eq!(u2.hp, 240);
}

#[test]
fn building_flash_respects_profile_and_house_through_campaign_snapshots() {
    for (profile, end) in [("ra2", 0), ("yuri", 30)] {
        let mut session = BattleSession::new();
        let mut body = start_body();
        body["profileId"] = json!(profile);
        body["campaign"] = json!(true);
        body["rules"] = rules_sections();
        body["units"] = json!([
            {"id":1,"side":0,"kind":2,"x":0,"y":0,"hp":800},
            {"id":2,"side":1,"kind":2,"x":6,"y":4,"hp":800}
        ]);
        body["types"] = json!({"1":"GAPILL","2":"GAPILL"});
        body["owners"] = json!({"1":"Greece","2":"Cuba"});
        body["scenario"] = json!({
            "Basic": [["Player","Greece"]],
            "Houses": [["0","Greece"],["1","Cuba"]],
            "Greece": [["Country","Greeks"],["Allies","Greece"]],
            "Cuba": [["Country","Confederation"],["Allies","Cuba"]],
            "Tags": [["tag","0,n,trig"]],
            "Triggers": [["trig","Greece,<none>,n,0,1,1,1,0"]],
            "Events": [["trig","1,8,0,0"]],
            "Actions": [["trig","1,131,9,GAPILL,0,0,0,0,30"]]
        });
        for (request, expected) in [
            (body, end),
            (json!({"op":"step","ticks":8}), end),
            (json!({"op":"step","ticks":8}), end),
            (json!({"op":"step","ticks":8}), end),
            (json!({"op":"step","ticks":5}), end),
            (json!({"op":"step","ticks":1}), 0),
        ] {
            let state = handle(&mut session, &request);
            let BattleResponse::State { units, .. } = state else {
                panic!("{state:?}");
            };
            assert_eq!(units.len(), 2);
            assert_eq!(
                [units[0].flash_until, units[1].flash_until],
                [expected, 0],
                "{profile}"
            );
        }
    }
}

#[test]
fn snapshot_omits_flash_until_without_mission() {
    let mut session = BattleSession::new();
    let started = handle(&mut session, &start_body());
    let BattleResponse::State { units, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    assert!(!units.is_empty());
    for unit in units.iter() {
        assert_eq!(unit.flash_until, 0);
        let encoded = serde_json::to_value(unit).unwrap();
        assert!(encoded.get("flashUntil").is_none());
    }
}

/// Non-hardcoded building: rules Foundation paints a real multi-cell reserve.
#[test]
fn custom_rules_foundation_occupies_cells_at_start() {
    let mut session = BattleSession::new();
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [4, 5],
        "rules": {
            "BuildingTypes": [["0", "CUSTB"]],
            "VehicleTypes": [["0", "HTK"]],
            "CUSTB": [
                ["Strength", "800"],
                ["Sight", "4"],
                ["Foundation", "3x2"]
            ],
            "HTK": [
                ["Strength", "300"],
                ["Speed", "6"],
                ["Sight", "6"]
            ]
        },
        "types": { "1": "CUSTB", "2": "HTK" },
        "units": [
            {"id": 1, "side": 0, "kind": 2, "x": 1, "y": 1, "hp": 800},
            {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240}
        ]
    });
    let started = handle(&mut session, &body);
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "expected state, got {started:?}"
    );
    let battle = session.battle.as_ref().expect("battle started");
    // 3×2 from (1,1) → retained size after reserve.
    assert_eq!(battle.structure_size(1), Some((3, 2)));
    // Interior / edge cells of the footprint are occupied.
    assert!(!battle.can_place(1, 1, 1, 1));
    assert!(!battle.can_place(3, 1, 1, 1));
    assert!(!battle.can_place(2, 2, 1, 1));
    // Just outside the rectangle stays free.
    assert!(battle.can_place(4, 1, 1, 1));
    assert!(battle.can_place(1, 3, 1, 1));
}

/// start.foundations[id] beats rules Techno Foundation; invalid axes reject.
#[test]
fn explicit_foundation_override_beats_rules_size() {
    let mut body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [],
        "rules": {
            "BuildingTypes": [["0", "CUSTB"]],
            "VehicleTypes": [["0", "HTK"]],
            "CUSTB": [
                ["Strength", "800"],
                ["Sight", "4"],
                ["Foundation", "3x2"]
            ],
            "HTK": [
                ["Strength", "300"],
                ["Speed", "6"],
                ["Sight", "6"]
            ]
        },
        "types": { "1": "CUSTB", "2": "HTK" },
        "foundations": { "1": [2, 2] },
        "units": [
            {"id": 1, "side": 0, "kind": 2, "x": 1, "y": 1, "hp": 800},
            {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240}
        ]
    });
    let mut session = BattleSession::new();
    let started = handle(&mut session, &body);
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "expected state, got {started:?}"
    );
    let battle = session.battle.as_ref().expect("battle started");
    assert_eq!(battle.structure_size(1), Some((2, 2)));
    // Override 2×2 covers (1,1)..(2,2); (3,1) from rules 3×2 is free.
    assert!(!battle.can_place(2, 2, 1, 1));
    assert!(battle.can_place(3, 1, 1, 1));

    body["foundations"] = json!({ "1": [0, 2] });
    assert_eq!(
        handle(&mut BattleSession::new(), &body),
        BattleResponse::error("invalid_layout")
    );
    body["foundations"] = json!({ "1": [13, 2] });
    assert_eq!(
        handle(&mut BattleSession::new(), &body),
        BattleResponse::error("invalid_layout")
    );
    body["width"] = json!(14);
    let mut wide = BattleSession::new();
    assert!(matches!(
        handle(&mut wide, &body),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        wide.battle.as_ref().unwrap().structure_size(1),
        Some((13, 2))
    );
}

/// Naval / WaterBound buildings set water mobility before reserve so footprints paint on water.
#[test]
fn water_bound_building_reserves_on_water_at_start() {
    // 2×2 water pad at (2,2)..(3,3) on an 8×6 map.
    let water = [2 + 2 * 8, 3 + 2 * 8, 2 + 3 * 8, 3 + 3 * 8];
    let mut session = BattleSession::new();
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [],
        "waterBits": encode_blocked_bits(8, 6, &water),
        "voidBits": encode_blocked_bits(8, 6, &[]),
        "rules": {
            "BuildingTypes": [["0", "GAYARD"], ["1", "LANDB"]],
            "VehicleTypes": [["0", "HTK"]],
            "GAYARD": [
                ["Strength", "1000"],
                ["Sight", "4"],
                ["Foundation", "2x2"],
                ["Adjacent", "12"],
                ["Factory", "UnitType"],
                ["Naval", "yes"]
            ],
            "LANDB": [
                ["Strength", "800"],
                ["Sight", "4"],
                ["Foundation", "2x2"]
            ],
            "HTK": [
                ["Strength", "300"],
                ["Speed", "6"],
                ["Sight", "6"]
            ]
        },
        "types": { "1": "GAYARD", "2": "HTK", "3": "LANDB" },
        "units": [
            {"id": 1, "side": 0, "kind": 2, "x": 2, "y": 2, "hp": 800},
            {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
            {"id": 3, "side": 0, "kind": 2, "x": 0, "y": 0, "hp": 800}
        ]
    });
    let started = handle(&mut session, &body);
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "expected state, got {started:?}"
    );
    let battle = session.battle.as_ref().expect("battle started");
    assert_eq!(battle.structure_size(1), Some((2, 2)));
    assert!(!battle.can_place_water(2, 2, 1, 1));
    assert!(!battle.can_place_water(3, 3, 1, 1));
    // Land building on dry land still reserves via the original land path.
    assert_eq!(battle.structure_size(3), Some((2, 2)));
    assert!(!battle.can_place(0, 0, 1, 1));
}

/// Without water_bound, a building on water keeps land mobility and fails water reserve.
#[test]
fn land_building_on_water_skips_structure_reserve() {
    let water = [1 + 8, 2 + 8, 1 + 2 * 8, 2 + 2 * 8];
    let mut session = BattleSession::new();
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [],
        "waterBits": encode_blocked_bits(8, 6, &water),
        "voidBits": encode_blocked_bits(8, 6, &[]),
        "rules": {
            "BuildingTypes": [["0", "LANDB"]],
            "VehicleTypes": [["0", "HTK"]],
            "LANDB": [
                ["Strength", "800"],
                ["Sight", "4"],
                ["Foundation", "2x2"]
            ],
            "HTK": [
                ["Strength", "300"],
                ["Speed", "6"],
                ["Sight", "6"]
            ]
        },
        "types": { "1": "LANDB", "2": "HTK" },
        "units": [
            {"id": 1, "side": 0, "kind": 2, "x": 1, "y": 1, "hp": 800},
            {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240}
        ]
    });
    let started = handle(&mut session, &body);
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "expected state, got {started:?}"
    );
    let battle = session.battle.as_ref().expect("battle started");
    assert_eq!(battle.structure_size(1), None);
    // Anchor still holds (1,1); a free water cell remains water-placeable.
    assert!(battle.can_place_water(2, 2, 1, 1));
}

/// Campaign reinforce of a water_bound building spirals onto water near the waypoint.
#[test]
fn campaign_reinforces_water_bound_building_onto_water() {
    let water = [
        4 + 2 * 8,
        5 + 2 * 8,
        4 + 3 * 8,
        5 + 3 * 8,
        4 + 4 * 8,
        5 + 4 * 8,
    ];
    let mut session = BattleSession::new();
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [],
        "campaign": true,
        "waterBits": encode_blocked_bits(8, 6, &water),
        "voidBits": encode_blocked_bits(8, 6, &[]),
        "rules": {
            "BuildingTypes": [["0", "NAYARD"]],
            "InfantryTypes": [["0", "E1"]],
            "NAYARD": [
                ["Strength", "1000"],
                ["Sight", "4"],
                ["Foundation", "2x2"],
                ["Adjacent", "12"],
                ["Factory", "UnitType"],
                ["Naval", "yes"]
            ],
            "E1": [
                ["Strength", "125"],
                ["Speed", "4"],
                ["Sight", "5"]
            ]
        },
        "types": { "1": "E1" },
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100}
        ],
        "scenario": {
            "Basic": [["Player", "Greece"]],
            "Greece": [["Country", "Greeks"], ["Allies", "Greece"]],
            "Soviets": [["Country", "Russians"], ["Allies", "Soviets"]],
            "Houses": [["0", "Greece"], ["1", "Soviets"]],
            "Waypoints": [["0", "2004"]],
            "TaskForces": [["0", "tfYard"]],
            "tfYard": [["0", "1,NAYARD"]],
            "TeamTypes": [["0", "teamYard"]],
            "teamYard": [
                ["House", "Greece"],
                ["TaskForce", "tfYard"],
                ["Waypoint", "A"]
            ],
            "Tags": [["tagYard", "0,Yard,yardTrig"]],
            "Triggers": [["yardTrig", "Greece,<none>,Yard,0,1,1,1,0"]],
            "Events": [["yardTrig", "1,8,0,0"]],
            "Actions": [["yardTrig", "1,7,0,teamYard,0,0,0,0,A"]]
        }
    });
    let started = handle(&mut session, &body);
    let BattleResponse::State { units, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    let yard: Vec<_> = units
        .iter()
        .filter(|u| u.type_id.as_deref() == Some("NAYARD"))
        .collect();
    assert_eq!(yard.len(), 1, "AnyEvent must reinforce the naval yard once");
    let yard = yard[0];
    assert_eq!(yard.kind, 2);
    // Strength 1000 vs baseline 800 → scaled from start hp 800 path via techno strength.
    assert_eq!(yard.hp, 1000);
    assert_eq!(yard.max_hp, Some(1000));
    assert!(
        water.contains(&usize::try_from(yard.x + yard.y * 8).unwrap()),
        "water-bound reinforce must sit on water, got ({},{})",
        yard.x,
        yard.y
    );
}

/// Old crowded start: a later mobile sits on a non-anchor cell of a multi-cell
/// ordinary building. Prepare must not mark the full footprint into occupied.
#[test]
fn crowded_start_allows_mobile_on_ordinary_building_non_anchor() {
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [],
        "rules": {
            "BuildingTypes": [["0", "CUSTB"]],
            "InfantryTypes": [["0", "GI"]],
            "VehicleTypes": [["0", "HTK"]],
            "CUSTB": [
                ["Strength", "800"],
                ["Sight", "4"],
                ["Foundation", "3x2"]
            ],
            "GI": [
                ["Strength", "125"],
                ["Speed", "4"],
                ["Sight", "5"]
            ],
            "HTK": [
                ["Strength", "300"],
                ["Speed", "6"],
                ["Sight", "6"]
            ]
        },
        "types": { "1": "CUSTB", "2": "GI", "3": "HTK" },
        "units": [
            {"id": 1, "side": 0, "kind": 2, "x": 1, "y": 1, "hp": 800},
            // Non-anchor of 3×2 from (1,1): covers (1..3,1..2).
            {"id": 2, "side": 0, "kind": 0, "x": 2, "y": 1, "hp": 100},
            {"id": 3, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240}
        ]
    });
    let mut session = BattleSession::new();
    let started = handle(&mut session, &body);
    let BattleResponse::State { units, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    assert!(units.iter().any(|u| u.id == 1 && u.kind == 2 && u.hp > 0));
    assert!(
        units
            .iter()
            .any(|u| u.id == 2 && u.kind == 0 && u.x == 2 && u.y == 1)
    );
    assert!(units.iter().any(|u| u.id == 3 && u.side == 1));

    // Same-cell anchor clash still rejects.
    let mut anchor_clash = body.clone();
    anchor_clash["units"] = json!([
        {"id": 1, "side": 0, "kind": 2, "x": 1, "y": 1, "hp": 800},
        {"id": 2, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
        {"id": 3, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240}
    ]);
    assert_eq!(
        handle(&mut BattleSession::new(), &anchor_clash),
        BattleResponse::error("invalid_layout")
    );

    // Neutral shelters remain strict: mobile on non-anchor footprint is invalid_layout.
    let mut shelter = start_body();
    shelter["rules"] = garrison_rules();
    shelter["types"] = json!({ "1": "GI", "2": "HTK", "3": "CIVH" });
    shelter["foundations"] = json!({ "3": [2, 2] });
    shelter["units"] = json!([
        {"id": 3, "side": 3, "kind": 2, "x": 3, "y": 2, "hp": 400},
        {"id": 1, "side": 0, "kind": 0, "x": 4, "y": 2, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240}
    ]);
    assert_eq!(
        handle(&mut BattleSession::new(), &shelter),
        BattleResponse::error("invalid_layout")
    );
}

#[test]
fn public_control_counts_require_a_visible_structure_and_keep_mobile_slots_private() {
    let body = json!({
        "op":"start", "profileId":"yuri", "width":16, "height":10, "blocked":[], "shroud":true,
        "rules":{
            "VehicleTypes":[["0","VAN"]], "BuildingTypes":[["0","MAST"],["1","POST"]],
            "VAN":[["Strength","100"],["Speed","5"],["Primary","Link"],["PipsDrawForAll","yes"]],
            "MAST":[["Strength","250"],["Primary","Link"],["PipsDrawForAll","yes"]],
            "POST":[["Strength","250"],["Primary","Link"]],
            "Link":[["Damage","4"],["Range","5"],["ROF","30"],["Warhead","Wave"]],
            "Wave":[["MindControl","yes"],["Verses","100%"]]
        },
        "types":{"1":"VAN","2":"MAST","3":"POST","4":"MAST","5":"VAN"},
        "units":[
            {"id":1,"kind":1,"side":0,"x":2,"y":3,"hp":100,"sight":4},
            {"id":2,"kind":2,"side":1,"x":3,"y":3,"hp":250},
            {"id":3,"kind":2,"side":1,"x":2,"y":4,"hp":250},
            {"id":4,"kind":2,"side":1,"x":14,"y":7,"hp":250},
            {"id":5,"kind":1,"side":1,"x":2,"y":2,"hp":100}
        ]
    });
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    for id in 1..=5 {
        assert_eq!(
            session
                .battle
                .as_ref()
                .unwrap()
                .control_load(id)
                .unwrap()
                .capacity,
            4
        );
        assert_eq!(session.control_load(id).is_some(), id <= 2, "id={id}");
    }
}

#[test]
fn airfield_contact_replays_through_return_and_sale() {
    for profile in ["ra2", "yuri"] {
        let start = json!({
            "op": "start", "profileId": profile, "width": 28, "height": 24, "blocked": [],
            "rules": {
                "General": [["FlightLevel", "1500"]],
                "AircraftTypes": [["0", "JET"]],
                "VehicleTypes": [["0", "TRUCK"]],
                "BuildingTypes": [["0", "PORT"]],
                "PORT": [["Strength", "600"], ["Helipad", "yes"], ["NumberOfDocks", "1"],
                         ["Cost", "500"], ["Factory", "AircraftType"], ["Sight", "8"]],
                "JET": [["Strength", "150"], ["Speed", "14"], ["Sight", "6"], ["ROT", "3"],
                        ["AirportBound", "yes"], ["Dock", "PORT"]],
                "TRUCK": [["Strength", "250"], ["Speed", "5"], ["Sight", "5"]]
            },
            "types": { "1": "PORT", "2": "JET", "3": "TRUCK", "4": "TRUCK" },
            "units": [
                {"id": 1, "side": 0, "kind": 2, "x": 8, "y": 8, "hp": 600},
                {"id": 2, "side": 0, "kind": 1, "x": 8, "y": 8, "hp": 150},
                {"id": 3, "side": 1, "kind": 1, "x": 26, "y": 23, "hp": 250},
                {"id": 4, "side": 0, "kind": 1, "x": 1, "y": 1, "hp": 250}
            ]
        });
        let (mut live, mut restored) = (BattleSession::new(), BattleSession::new());
        for session in [&mut live, &mut restored] {
            assert!(matches!(
                handle(session, &start),
                BattleResponse::State { .. }
            ));
            session.dispatch(Request::Move {
                ids: vec![2],
                x: 16,
                y: 8,
            });
        }
        let replay = |live: &mut BattleSession, restored: &mut BattleSession, steps| {
            for _ in 0..steps {
                live.step(1, &[2]);
                live.finish_feedback_frame();
            }
            assert!(restored.advance_saved(steps, &[]));
            assert_eq!(restored.save_stamp(), live.save_stamp());
            assert_eq!(restored.sync_stamp(), live.sync_stamp());
        };
        replay(&mut live, &mut restored, 25);
        assert!(live.battle.as_ref().unwrap().aircraft_airborne(2));
        replay(&mut live, &mut restored, 425);
        for session in [&mut live, &mut restored] {
            let battle = session.battle.as_ref().unwrap();
            assert!(!battle.aircraft_airborne(2));
            assert!(battle.airfield_slot_reserved(1, 0));
            assert!(matches!(
                handle(session, &json!({"op": "sell", "id": 1})),
                BattleResponse::State { .. }
            ));
        }
        replay(&mut live, &mut restored, 1);
        assert!(live.battle.as_ref().unwrap().aircraft_airborne(2));
        replay(&mut live, &mut restored, 250);
        let survivors = live.battle.as_ref().unwrap().units();
        assert!(!survivors.iter().any(|u| u.id == 2));
    }
}

#[test]
fn aircraft_capacity_uses_initial_load_and_hides_enemy_ammo() {
    let body = json!({
        "op": "start", "profileId": "ra2", "width": 8, "height": 6, "blocked": [],
        "rules": {
            "AircraftTypes": [["0", "JET"]],
            "VehicleTypes": [["0", "TRUCK"]],
            "JET": [["Strength", "200"], ["Speed", "10"], ["Sight", "6"],
                    ["AirportBound", "yes"], ["Ammo", "3"], ["InitialAmmo", "2"]],
            "TRUCK": [["Strength", "250"], ["Speed", "5"], ["Sight", "5"]]
        },
        "types": { "1": "JET", "2": "JET", "3": "TRUCK" },
        "units": [
            {"id": 1, "side": 0, "kind": 1, "x": 2, "y": 2, "hp": 200},
            {"id": 2, "side": 1, "kind": 1, "x": 3, "y": 2, "hp": 200},
            {"id": 3, "side": 0, "kind": 1, "x": 1, "y": 3, "hp": 250}
        ]
    });
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    assert_eq!(session.aircraft_ammo(1), Some((2, 3)));
    assert_eq!(
        session.battle.as_ref().unwrap().aircraft_ammo(2),
        Some((2, 3))
    );
    assert_eq!(session.aircraft_ammo(2), None);
    assert_eq!(session.aircraft_ammo(3), None);
    assert_eq!(session.docked_aircraft(1), None);
    assert_eq!(session.docked_aircraft(3), None);
}

/// Air + ground may share a start cell; dual-air / void / dual-ground still reject.
#[test]
fn air_ground_layers_share_cell_and_reject_same_layer() {
    let air_rules = json!({
        "InfantryTypes": [["0", "GI"]],
        "VehicleTypes": [["0", "HTK"]],
        "AircraftTypes": [["0", "ORCA"]],
        "BuildingTypes": [["0", "CUSTB"]],
        "GI": [
            ["Strength", "125"],
            ["Speed", "4"],
            ["Sight", "5"]
        ],
        "HTK": [
            ["Strength", "300"],
            ["Speed", "6"],
            ["Sight", "6"]
        ],
        "ORCA": [
            ["Strength", "200"],
            ["Speed", "10"],
            ["Sight", "6"]
        ],
        "CUSTB": [
            ["Strength", "800"],
            ["Sight", "4"],
            ["Foundation", "1x1"]
        ]
    });

    // Opening: flyer over infantry at the same coordinate (air + ground layers).
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [],
        "rules": air_rules,
        "types": { "1": "GI", "2": "ORCA", "3": "CUSTB", "4": "HTK" },
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
            {"id": 2, "side": 0, "kind": 1, "x": 2, "y": 2, "hp": 240},
            {"id": 3, "side": 0, "kind": 2, "x": 0, "y": 0, "hp": 800},
            {"id": 4, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240}
        ]
    });
    let mut session = BattleSession::new();
    let started = handle(&mut session, &body);
    let BattleResponse::State { units, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    assert!(
        units
            .iter()
            .any(|u| u.id == 1 && u.kind == 0 && u.x == 2 && u.y == 2 && u.hp > 0)
    );
    assert!(
        units
            .iter()
            .any(|u| u.id == 2 && u.kind == 1 && u.x == 2 && u.y == 2 && u.hp > 0)
    );

    // Flyer may also sit over a building anchor.
    let mut over_building = body.clone();
    over_building["types"] = json!({ "1": "ORCA", "2": "CUSTB", "3": "HTK" });
    over_building["units"] = json!([
        {"id": 1, "side": 0, "kind": 1, "x": 3, "y": 3, "hp": 240},
        {"id": 2, "side": 0, "kind": 2, "x": 3, "y": 3, "hp": 800},
        {"id": 3, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240}
    ]);
    let over = handle(&mut BattleSession::new(), &over_building);
    let BattleResponse::State {
        units: over_units, ..
    } = over
    else {
        panic!("expected state over building, got {over:?}");
    };
    assert!(
        over_units
            .iter()
            .any(|u| u.id == 1 && u.x == 3 && u.y == 3 && u.hp > 0)
    );
    assert!(over_units.iter().any(|u| u.id == 2
        && u.kind == 2
        && u.x == 3
        && u.y == 3
        && u.hp > 0));

    // Two flyers on the same cell → invalid_layout.
    let mut dual_air = body.clone();
    dual_air["types"] = json!({ "1": "ORCA", "2": "ORCA", "3": "HTK" });
    dual_air["units"] = json!([
        {"id": 1, "side": 0, "kind": 1, "x": 2, "y": 2, "hp": 240},
        {"id": 2, "side": 0, "kind": 1, "x": 2, "y": 2, "hp": 240},
        {"id": 3, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240}
    ]);
    assert_eq!(
        handle(&mut BattleSession::new(), &dual_air),
        BattleResponse::error("invalid_layout")
    );

    // Flyer on a void cell → invalid_layout (surfaces bound).
    let mut on_void = body.clone();
    on_void["types"] = json!({ "1": "ORCA", "2": "HTK" });
    on_void["voidBits"] = json!(encode_blocked_bits(8, 6, &[2 + 2 * 8]));
    on_void["units"] = json!([
        {"id": 1, "side": 0, "kind": 1, "x": 2, "y": 2, "hp": 240},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240}
    ]);
    assert_eq!(
        handle(&mut BattleSession::new(), &on_void),
        BattleResponse::error("invalid_layout")
    );

    // Two ground units on the same cell still reject.
    let mut dual_ground = body.clone();
    dual_ground["types"] = json!({ "1": "GI", "2": "GI", "3": "HTK" });
    dual_ground["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
        {"id": 2, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
        {"id": 3, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240}
    ]);
    assert_eq!(
        handle(&mut BattleSession::new(), &dual_ground),
        BattleResponse::error("invalid_layout")
    );
}

fn oil_facility_rules() -> serde_json::Value {
    json!({
        "InfantryTypes": [["0", "ENG"]],
        "VehicleTypes": [["0", "HTK"]],
        "BuildingTypes": [["0", "OIL"], ["1", "GACNST"]],
        "ENG": [
            ["Strength", "100"],
            ["Speed", "4"],
            ["Sight", "5"],
            ["Engineer", "yes"],
            ["Primary", "none"]
        ],
        "HTK": [
            ["Strength", "300"],
            ["Speed", "6"],
            ["Sight", "6"],
            ["Primary", "105mm"]
        ],
        "OIL": [
            ["Strength", "800"],
            ["Sight", "4"],
            ["Capturable", "yes"],
            ["ProduceCashStartup", "500"],
            ["ProduceCashAmount", "25"],
            ["ProduceCashDelay", "100"]
        ],
        "GACNST": [
            ["Strength", "1000"],
            ["Sight", "4"],
            ["Primary", "none"]
        ],
        "105mm": [
            ["Damage", "40"],
            ["Range", "4"],
            ["ROF", "40"],
            ["Warhead", "AP"]
        ],
        "AP": [["Verses", "20%,20%,20%,80%,100%,100%,10%,100%,50%,100%,100%"]]
    })
}

#[test]
fn oil_startup_bonus_resets_on_restart_and_keeps_session_on_bad_start() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["rules"] = oil_facility_rules();
    body["types"] = json!({ "1": "ENG", "2": "HTK", "3": "OIL" });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
        {"id": 2, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240},
        {"id": 3, "side": 3, "kind": 2, "x": 3, "y": 2, "hp": 800}
    ]);

    let started = handle(&mut session, &body);
    let BattleResponse::State {
        credits: start_credits,
        ..
    } = started
    else {
        panic!("expected state, got {started:?}");
    };
    assert_eq!(start_credits, SKIRMISH_ECONOMY_CREDITS);

    assert!(matches!(
        handle(
            &mut session,
            &json!({"op": "capture", "id": 1, "target": 3})
        ),
        BattleResponse::State { .. }
    ));

    let mut captured_credits = None;
    for _ in 0..8 {
        let stepped = handle(&mut session, &json!({"op": "step", "ticks": 1}));
        let BattleResponse::State { units, credits, .. } = stepped else {
            panic!("expected state");
        };
        if units.iter().any(|u| u.id == 3 && u.side == 0) {
            captured_credits = Some(credits);
            break;
        }
    }
    let after_capture = captured_credits.expect("engineer should capture oil within 8 steps");
    assert_eq!(
        after_capture,
        start_credits.saturating_add(500),
        "neutral→player pays ProduceCashStartup once"
    );

    // Successful restart rebuilds Facilities; credits return to opening stock.
    let restarted = handle(&mut session, &body);
    let BattleResponse::State {
        tick,
        credits: restart_credits,
        ..
    } = restarted
    else {
        panic!("expected state, got {restarted:?}");
    };
    assert_eq!(tick, 0);
    assert_eq!(restart_credits, SKIRMISH_ECONOMY_CREDITS);

    handle(&mut session, &json!({"op": "step", "ticks": 2}));
    let mid = handle(&mut session, &json!({"op": "state"}));
    let BattleResponse::State {
        tick: mid_tick,
        credits: mid_credits,
        ..
    } = mid
    else {
        panic!("expected state");
    };
    assert_eq!(mid_tick, 2);

    let mut bad = body.clone();
    bad["profileId"] = json!("missing");
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("unknown_profile")
    );
    let kept = handle(&mut session, &json!({"op": "state"}));
    let BattleResponse::State {
        tick: kept_tick,
        credits: kept_credits,
        ..
    } = kept
    else {
        panic!("expected state");
    };
    assert_eq!(kept_tick, mid_tick);
    assert_eq!(kept_credits, mid_credits);
}

/// Oil income must be available before the first production installment.
#[test]
fn same_tick_oil_funds_buildspeed_queue_before_factory_charge() {
    const OIL_AMOUNT: u32 = 25;
    let mut session = BattleSession::new();
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 10,
        "height": 10,
        "blocked": [],
        "faction": 0,
        "startingCredits": 0,
        "rules": {
            "General": [
                ["BuildSpeed", ".7"],
                ["MultipleFactory", ".8"],
                ["WallBuildSpeedCoefficient", "3"],
                ["LowPowerPenaltyModifier", "1"],
                ["MinLowPowerProductionSpeed", ".5"],
                ["MaxLowPowerProductionSpeed", ".8"]
            ],
            "BuildingTypes": [["0", "GACNST"], ["1", "GAPOWR"], ["2", "OIL"]],
            "GACNST": [
                ["Strength", "1000"],
                ["Cost", "3000"],
                ["Power", "0"],
                ["Factory", "BuildingType"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "-1"],
                ["Sight", "4"]
            ],
            "GAPOWR": [
                ["Strength", "750"],
                ["Cost", "800"],
                ["Power", "200"],
                ["Prerequisite", "GACNST"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "1"],
                ["Sight", "4"],
                ["BuildCat", "Power"]
            ],
            "OIL": [
                ["Strength", "800"],
                ["Sight", "4"],
                ["Capturable", "yes"],
                ["ProduceCashStartup", "0"],
                ["ProduceCashAmount", "25"],
                ["ProduceCashDelay", "10"]
            ]
        },
        "types": { "1": "GACNST", "2": "OIL" },
        "units": [
            {"id": 1, "side": 0, "kind": 2, "x": 2, "y": 2, "hp": 800},
            {"id": 2, "side": 0, "kind": 2, "x": 4, "y": 2, "hp": 800},
            {"id": 3, "side": 1, "kind": 1, "x": 9, "y": 9, "hp": 240}
        ]
    });
    let started = handle(&mut session, &body);
    let BattleResponse::State {
        credits: start_credits,
        ..
    } = started
    else {
        panic!("expected state, got {started:?}");
    };
    assert_eq!(start_credits, 0);

    let built = handle(&mut session, &json!({"op": "build", "typeId": "GAPOWR"}));
    let BattleResponse::State {
        credits: after_build,
        queues,
        current,
        ..
    } = built
    else {
        panic!("expected state after build, got {built:?}");
    };
    assert_eq!(
        after_build, 0,
        "BuildSpeed path must not pre-deduct on enqueue"
    );
    assert!(current.is_some());
    let queues = queues.expect("queued GAPOWR");
    assert_eq!(queues[0].head.type_id, "GAPOWR");
    assert_eq!(
        queues[0].head.total, 486,
        "800 plant / single yard / full power"
    );

    let stepped = handle(&mut session, &json!({"op": "step", "ticks": 1}));
    let BattleResponse::State {
        credits,
        queues: after_queues,
        current: after_current,
        ..
    } = stepped
    else {
        panic!("expected state after step, got {stepped:?}");
    };
    assert_eq!(credits, 0, "no grant or charge before either timer expires");
    let after_queues = after_queues.expect("queue survives charge");
    assert_eq!(after_queues[0].head.type_id, "GAPOWR");
    assert!(!after_queues[0].head.ready);
    assert_eq!(after_queues[0].head.total, 486);
    assert_eq!(after_queues[0].head.remaining, 486);
    let after_current = after_current.expect("current head");
    assert_eq!(after_current.type_id, "GAPOWR");
    assert_eq!(after_current.remaining, 486);

    // First stage completes on step nine.
    let stepped2 = handle(&mut session, &json!({"op": "step", "ticks": 8}));
    let BattleResponse::State {
        credits: credits2,
        queues: queues2,
        current: current2,
        ..
    } = stepped2
    else {
        panic!("expected state after second step, got {stepped2:?}");
    };
    assert_eq!(credits2, OIL_AMOUNT - 15);
    let queues2 = queues2.expect("queue survives first charge");
    assert_eq!(queues2[0].head.type_id, "GAPOWR");
    assert!(!queues2[0].head.ready);
    assert_eq!(queues2[0].head.remaining, 477);
    let current2 = current2.expect("current head after first charge");
    assert_eq!(current2.type_id, "GAPOWR");
    assert_eq!(current2.remaining, 477);
}

/// Minimal rules for session `{op:support}` paradrop tests.
fn para_support_rules(recharge: &str) -> serde_json::Value {
    json!({
        "SuperWeaponTypes": [["0", "ParaDrop"]],
        "ParaDrop": [
            ["Type", "ParaDrop"],
            ["RechargeTime", recharge],
            ["SidebarImage", "PARAICON"],
            ["IsPowered", "no"]
        ],
        "InfantryTypes": [["0", "E1"]],
        "AircraftTypes": [["0", "PDPLANE"]],
        "BuildingTypes": [["0", "GAPAD"], ["1", "GACNST"]],
        "E1": [
            ["Strength", "125"],
            ["Speed", "4"],
            ["Sight", "5"]
        ],
        "PDPLANE": [
            ["Strength", "200"],
            ["Speed", "12"],
            ["Sight", "6"]
        ],
        "GAPAD": [
            ["Strength", "1000"],
            ["Sight", "4"],
            ["SuperWeapon", "ParaDrop"]
        ],
        "GACNST": [
            ["Strength", "1000"],
            ["Sight", "4"]
        ],
        "General": [
            ["AllyParaDropInf", "E1"],
            ["AllyParaDropNum", "1"],
            ["SovParaDropInf", "E1"],
            ["SovParaDropNum", "1"],
            ["YuriParaDropInf", "E1"],
            ["YuriParaDropNum", "1"],
            ["AmerParaDropInf", "E1"],
            ["AmerParaDropNum", "1"]
        ]
    })
}

fn para_support_start(recharge: &str) -> serde_json::Value {
    json!({
        "op": "start",
        "profileId": "ra2",
        "width": 12,
        "height": 12,
        "blocked": [],
        "faction": 0,
        "rules": para_support_rules(recharge),
        "types": { "1": "GAPAD", "2": "E1" },
        "units": [
            {"id": 1, "side": 0, "kind": 2, "x": 2, "y": 2, "hp": 800},
            {"id": 2, "side": 1, "kind": 0, "x": 10, "y": 10, "hp": 100}
        ]
    })
}

#[test]
fn chrono_shift_confirms_both_cells_and_preserves_the_group_offsets() {
    let mut s = BattleSession::new();
    let mut start = para_support_start("0");
    start["rules"]["ParaDrop"][0][1] = json!("ChronoSphere");
    start["rules"]["VehicleTypes"] = json!([["0", "V"]]);
    start["rules"]["V"] = json!([
        ["Strength", "100"],
        ["Speed", "4"],
        ["Locomotor", "Vehicle"]
    ]);
    start["rules"]["InfantryTypes"] = json!([["0", "E1"], ["1", "T"]]);
    start["rules"]["T"] = json!([
        ["Strength", "100"],
        ["Speed", "4"],
        ["Locomotor", "Chrono"],
        ["Teleporter", "yes"]
    ]);
    start["types"] = json!({"1":"GAPAD","2":"E1","3":"V","4":"T","5":"E1"});
    start["units"] = json!([
        {"id":1,"side":0,"kind":2,"x":2,"y":2,"hp":800},
        {"id":2,"side":1,"kind":0,"x":10,"y":10,"hp":100},
        {"id":3,"side":0,"kind":1,"x":4,"y":4,"hp":100},
        {"id":4,"side":0,"kind":0,"x":4,"y":5,"hp":100},
        {"id":5,"side":0,"kind":0,"x":3,"y":4,"hp":100}
    ]);
    assert!(matches!(
        handle(&mut s, &start),
        BattleResponse::State { .. }
    ));
    let step = json!({"op":"step","ticks":1});
    // Even a zero-duration grant becomes ready on the first charge update.
    handle(&mut s, &step);
    assert!(s.can_place_chrono_source("ParaDrop", [4, 4]));
    let mut shift = json!({"op":"chronoShift","key":"ParaDrop","source":[4,4],"target":[-1,7]});
    assert_eq!(
        handle(&mut s, &shift),
        BattleResponse::error("invalid_support")
    );
    assert!(s.can_place_chrono_source("ParaDrop", [4, 4]));
    shift["target"] = json!([7, 7]);
    assert!(matches!(
        handle(&mut s, &shift),
        BattleResponse::State { .. }
    ));
    handle(&mut s, &step);
    let events: Vec<_> = s
        .drain_combat_visuals()
        .map(|(event, _)| event.kind)
        .collect();
    assert!(events.contains(&CombatVisualKind::ChronoBlast { destination: false }));
    assert!(events.contains(&CombatVisualKind::ChronoBlast { destination: true }));
    assert!(s.in_chrono_transition(3) && s.in_chrono_transition(4));
    let coord = |s: &BattleSession, id| {
        unit_by_sorted_id(s.battle.as_ref().unwrap().units(), id)
            .filter(|u| u.hp > 0)
            .map(|u| (u.x, u.y))
    };
    assert_eq!(coord(&s, 5), None);
    for _ in 0..61 {
        handle(&mut s, &step);
    }
    assert_eq!(coord(&s, 3), Some((4, 4)));
    handle(&mut s, &step);
    assert_eq!(coord(&s, 3), Some((7, 7)));
    assert_eq!(coord(&s, 4), Some((7, 8)));
    assert_eq!(s.warp_arrivals().count(), 2);
    assert_eq!(
        s.drain_combat_visuals()
            .filter(|(event, _)| matches!(
                event.kind,
                CombatVisualKind::WarpArrival {
                    defer_ring: true,
                    ..
                }
            ))
            .count(),
        2
    );
    handle(&mut s, &step);
    assert!(!s.in_chrono_transition(3));
}

#[test]
fn airborne_camera_is_audible_without_uncovering_its_ground_cell() {
    let mut s = BattleSession::new();
    let mut start = para_support_start("0");
    start["shroud"] = json!(true);
    assert!(matches!(
        handle(&mut s, &start),
        BattleResponse::State { .. }
    ));
    let (x, y) = (11, 11);
    assert!(!s.explored_cell(x, y));
    let b = s.battle.as_mut().unwrap();
    for side in [rera21_sim::battle::SIDE_ENEMY, SIDE_PLAYER] {
        b.power_visual(side, x, y, PowerPhase::SpyCamera);
    }
    s.collect_tick_fx(&mut Vec::new(), &mut Vec::new());
    let cameras = s
        .drain_combat_effects()
        .filter_map(|(e, _, _)| {
            matches!(e.kind, CombatVisualKind::Power(PowerPhase::SpyCamera)).then_some(e.side)
        })
        .collect::<Vec<_>>();
    assert_eq!(cameras, [SIDE_PLAYER]);
    assert!(!s.explored_cell(x, y));
}

#[test]
fn reconnaissance_accepts_shroud_without_reporting_unrevealed_units() {
    let mut start = para_support_start("0");
    start["shroud"] = json!(true);
    start["rules"]["ParaDrop"][0][1] = json!("PsychicReveal");
    start["rules"]["CombatDamage"] = json!([["PsychicRevealRadius", "2"]]);
    start["units"] = json!([
        {"id":1,"side":0,"kind":2,"x":0,"y":0,"hp":800,"sight":1},
        {"id":2,"side":1,"kind":0,"x":10,"y":10,"hp":100},
        {"id":3,"side":1,"kind":0,"x":10,"y":1,"hp":100}
    ]);
    start["types"]["3"] = json!("E1");
    let mut s = BattleSession::new();
    let step = json!({"op":"step","ticks":1});
    assert!(matches!(
        handle(&mut s, &start),
        BattleResponse::State { .. }
    ));
    handle(&mut s, &step);
    assert!(!s.explored_cell(10, 10));
    let mut action = json!({"op":"support","key":"ParaDrop","x":12,"y":10});
    assert_eq!(
        handle(&mut s, &action),
        BattleResponse::error("invalid_support")
    );
    action["x"] = json!(10);
    let BattleResponse::State { units, .. } = handle(&mut s, &action) else {
        panic!("reconnaissance refused an unexplored playable cell");
    };
    assert!(units.iter().all(|u| u.side == SIDE_PLAYER));
    let BattleResponse::State { units, .. } = handle(&mut s, &step) else {
        panic!("missing state after exposure");
    };
    assert!(units.iter().any(|u| u.id == 2));
    assert!(!units.iter().any(|u| u.id == 3));
    assert!(s.explored_cell(10, 10));
    assert!(!s.explored_cell(10, 1));
}

#[test]
fn support_rejects_no_session_lock_end_bounds_grant_and_cooldown() {
    // No live fight → dedicated no_session (not bounds-on-zero-map).
    assert_eq!(
        handle(
            &mut BattleSession::new(),
            &json!({"op": "support", "key": "ParaDrop", "x": 1, "y": 1})
        ),
        BattleResponse::error("no_session")
    );

    // Campaign AnyEvent → LockInput (46) at tick 0.
    let mut locked = BattleSession::new();
    let mut lock_body = start_body();
    lock_body["campaign"] = json!(true);
    lock_body["scenario"] = json!({
        "Basic": [["Player", "Greece"]],
        "Greece": [["Country", "Greeks"], ["Allies", "Greece"]],
        "Houses": [["0", "Greece"]],
        "Tags": [["t", "0,n,trig"]],
        "Triggers": [["trig", "Greece,<none>,n,0,1,1,1,0"]],
        "Events": [["trig", "1,8,0,0"]],
        "Actions": [["trig", "1,46,0,0,0,0,0,0,A"]]
    });
    assert!(matches!(
        handle(&mut locked, &lock_body),
        BattleResponse::State { .. }
    ));
    let locked_mission = handle(&mut locked, &json!({"op": "state"}));
    let BattleResponse::State { mission, .. } = &locked_mission else {
        panic!("expected state");
    };
    assert!(mission.as_ref().is_some_and(|m| m.input_locked));
    assert_eq!(
        handle(
            &mut locked,
            &json!({"op": "support", "key": "ParaDrop", "x": 1, "y": 1})
        ),
        BattleResponse::error("input_locked")
    );

    // Immediate campaign winner blocks support.
    let mut ended = BattleSession::new();
    let mut end_body = start_body();
    end_body["campaign"] = json!(true);
    end_body["rules"] = rules_sections();
    end_body["scenario"] = campaign_end_scenario(1, 0, 1);
    end_body["types"] = json!({ "1": "E1" });
    end_body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100}
    ]);
    assert!(matches!(
        handle(&mut ended, &end_body),
        BattleResponse::State {
            winner: Some(0),
            ..
        }
    ));
    assert_eq!(
        handle(
            &mut ended,
            &json!({"op": "support", "key": "ParaDrop", "x": 1, "y": 1})
        ),
        BattleResponse::error("input_locked")
    );

    // Live session: out of bounds / unknown key / cooldown / missing grant.
    let mut session = BattleSession::new();
    let started = handle(&mut session, &para_support_start("1"));
    let BattleResponse::State { support, .. } = &started else {
        panic!("expected state, got {started:?}");
    };
    let support = support.as_ref().expect("GAPAD grants ParaDrop");
    assert_eq!(support.len(), 1);
    assert!(!support[0].ready);
    assert_eq!(support[0].remaining, 900);

    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "support", "key": "ParaDrop", "x": -1, "y": 2})
        ),
        BattleResponse::error("invalid_support")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "support", "key": "ParaDrop", "x": 2, "y": 99})
        ),
        BattleResponse::error("invalid_support")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "support", "key": "MissingDrop", "x": 4, "y": 4})
        ),
        BattleResponse::error("invalid_support")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "support", "key": "ParaDrop", "x": 4, "y": 4})
        ),
        BattleResponse::error("invalid_support"),
        "cooldown must reject before ready"
    );

    // Building without SuperWeapon never owns the power.
    let mut bare = BattleSession::new();
    let mut bare_body = para_support_start("0");
    bare_body["types"] = json!({ "1": "GACNST", "2": "E1" });
    assert!(matches!(
        handle(&mut bare, &bare_body),
        BattleResponse::State { support: None, .. }
    ));
    assert_eq!(
        handle(
            &mut bare,
            &json!({"op": "support", "key": "ParaDrop", "x": 4, "y": 4})
        ),
        BattleResponse::error("invalid_support")
    );
}

#[test]
fn paradrops_target_unexplored_ground_without_revealing_its_occupants() {
    for profile in ["ra2", "yuri"] {
        for kind in ["ParaDrop", "AmerParaDrop"] {
            let mut game = BattleSession::new();
            let mut start = para_support_start("0");
            start["profileId"] = json!(profile);
            start["rules"]["ParaDrop"][0][1] = json!(kind);
            start["shroud"] = json!(true);
            assert!(matches!(
                handle(&mut game, &start),
                BattleResponse::State { .. }
            ));
            handle(&mut game, &json!({"op":"step","ticks":1}));
            assert!(!game.explored_cell(10, 10));

            let mut order = json!({"op":"support","key":"ParaDrop","x":12,"y":10});
            assert_eq!(
                handle(&mut game, &order),
                BattleResponse::error("invalid_support")
            );
            order["x"] = json!(10);
            let BattleResponse::State {
                units,
                support: Some(powers),
                ..
            } = handle(&mut game, &order)
            else {
                panic!("{profile} {kind} refused playable ground under shroud");
            };
            assert!(!powers[0].ready);
            assert_eq!(units.iter().filter(|u| u.sortie).count(), 1);
            assert!(!units.iter().any(|u| u.id == 2));
            assert_eq!(
                handle(&mut game, &order),
                BattleResponse::error("invalid_support")
            );
        }
    }
}

#[test]
fn campaign_paradrop_uses_the_airfields_house_for_both_plane_and_passenger() {
    let mut body = para_support_start("0.1");
    body["campaign"] = json!(true);
    body["width"] = json!(32);
    body["height"] = json!(32);
    body["scenario"] = json!({
        "Basic":[["Player","Blue"]],
        "Houses":[["0","Blue"],["1","Amber"],["2","Gold"]],
        "Blue":[["Country","North"]],
        "Amber":[["Country","North"],["IQ","3"],["Edge","East"]],
        "Gold":[["Country","South"],["IQ","5"],["Edge","West"]]
    });
    body["rules"]["Countries"] = json!([["0", "North"], ["1", "South"]]);
    body["rules"]["North"] = json!([["Side", "GDI"]]);
    body["rules"]["South"] = json!([["Side", "Nod"]]);
    body["rules"]["IQ"] = json!([["SuperWeapons", "4"], ["MaxIQLevels", "5"]]);
    body["rules"]["InfantryTypes"] = json!([["0", "E1"], ["1", "E2"]]);
    body["rules"]["E2"] = body["rules"]["E1"].clone();
    body["rules"]["General"][2][1] = json!("E2");
    body["types"] = json!({"1":"GACNST","2":"GAPAD","3":"GAPAD"});
    body["owners"] = json!({"1":"Blue","2":"Amber","3":"Gold"});
    body["units"] = json!([
        {"id":1,"side":0,"kind":2,"x":9,"y":14,"hp":800},
        {"id":2,"side":1,"kind":2,"x":22,"y":25,"hp":800},
        {"id":3,"side":1,"kind":2,"x":24,"y":21,"hp":800}
    ]);
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    let gold = session.campaign_house_slot("Gold").unwrap();
    let mut launched = false;
    for _ in 0..400 {
        handle(&mut session, &json!({"op":"step","ticks":1}));
        let b = session.battle.as_ref().unwrap();
        for u in b.units().iter().filter(|u| u.id > 3 && u.hp > 0) {
            assert_eq!(b.mission_house(u.id), Some(gold));
            if b.sortie_home(u.id).is_some() {
                if !launched {
                    assert_eq!(u.x, 0);
                    assert_eq!(b.sortie_home(u.id), Some(3));
                    launched = true;
                }
            } else {
                assert!(launched);
                assert_eq!(session.unit_meta[&u.id].type_id.as_deref(), Some("E2"));
                assert!(
                    !session
                        .mission
                        .as_ref()
                        .unwrap()
                        .known_owner_differs(u.id, "Gold")
                );
                assert!(
                    session
                        .mission
                        .as_ref()
                        .unwrap()
                        .known_owner_differs(u.id, "Amber")
                );
                return;
            }
        }
    }
    panic!("No passenger released");
}

#[test]
fn campaign_support_fires_on_house_strategy_visits_with_independent_clocks() {
    let mut body = para_support_start("0.1");
    body["campaign"] = json!(true);
    body["width"] = json!(40);
    body["height"] = json!(40);
    body["scenario"] = json!({
        "Basic":[["Player","Blue"]],
        "Houses":[["0","Blue"],["1","Amber"],["2","Gold"]],
        "Blue":[["Country","North"],["IQ","5"]],
        "Amber":[["Country","South"],["IQ","4"]],
        "Gold":[["Country","South"],["IQ","5"]]
    });
    body["rules"]["Countries"] = json!([["0", "North"], ["1", "South"]]);
    body["rules"]["North"] = json!([["Side", "GDI"]]);
    body["rules"]["South"] = json!([["Side", "Nod"]]);
    body["rules"]["ParaDrop"] = json!([
        ["Type", "PsychicReveal"],
        ["RechargeTime", "0.1"],
        ["ShowTimer", "yes"],
        ["IsPowered", "no"]
    ]);
    body["types"] = json!({"1":"GAPAD","2":"GAPAD","3":"GAPAD"});
    body["owners"] = json!({"1":"Blue","2":"Amber","3":"Gold"});
    body["units"] = json!([
        {"id":1,"side":0,"kind":2,"x":5,"y":5,"hp":800},
        {"id":2,"side":1,"kind":2,"x":30,"y":25,"hp":800},
        {"id":3,"side":1,"kind":2,"x":30,"y":30,"hp":800}
    ]);
    for minimum in [4, 5] {
        body["rules"]["IQ"] = json!([["SuperWeapons", minimum.to_string()], ["MaxIQLevels", "5"]]);
        let mut session = BattleSession::new();
        let open = handle(&mut session, &body);
        assert!(matches!(open, BattleResponse::State { .. }), "{open:?}");
        let clocks = |s: &BattleSession| {
            s.tactical_clocks()
                .filter(|c| c.weapon.is_some())
                .map(|c| (c.house.unwrap(), c.remaining))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let blue = session.campaign_house_slot("Blue").unwrap();
        let amber = session.campaign_house_slot("Amber").unwrap();
        let gold = session.campaign_house_slot("Gold").unwrap();
        for _ in 0..12 {
            handle(&mut session, &json!({"op":"step","ticks":8}));
        }
        let ready = clocks(&session);
        assert_eq!(ready.len(), 3);
        assert!(ready.values().all(|&v| v == 0));
        for _ in 0..4 {
            handle(&mut session, &json!({"op":"step","ticks":8}));
        }
        let fired = clocks(&session);
        assert_eq!(fired[&blue], 0);
        assert_eq!(fired[&amber] > 0, minimum == 4);
        assert!(fired[&gold] > 0);
        for _ in 0..14 {
            handle(&mut session, &json!({"op":"step","ticks":8}));
        }
        let again = clocks(&session);
        assert!(again[&gold] > 0);
        assert_eq!(again[&amber] > 0, minimum == 4);
    }
}

#[test]
fn mission_weapon_waits_until_its_house_has_had_enough_power() {
    let mut body = para_support_start("0.2");
    body["campaign"] = json!(true);
    body["width"] = json!(40);
    body["height"] = json!(40);
    body["scenario"] = json!({
        "Basic":[["Player","Blue"]],
        "Houses":[["0","Blue"],["1","Amber"],["2","Gold"]],
        "Blue":[["Country","North"]],
        "Amber":[["Country","North"]],
        "Gold":[["Country","North"]]
    });
    body["rules"]["Countries"] = json!([["0", "North"]]);
    body["rules"]["North"] = json!([["Side", "GDI"]]);
    body["rules"]["ParaDrop"] = json!([
        ["Type", "PsychicReveal"],
        ["RechargeTime", "0.2"],
        ["ShowTimer", "yes"],
        ["IsPowered", "no"]
    ]);
    body["rules"]["GAPAD"]
        .as_array_mut()
        .unwrap()
        .push(json!(["Power", "-100"]));
    body["rules"]["BuildingTypes"]
        .as_array_mut()
        .unwrap()
        .push(json!(["9", "PLANT"]));
    body["rules"]["PLANT"] = json!([["Strength", "800"], ["Power", "150"]]);
    body["types"] = json!({"1":"GACNST","2":"GAPAD","3":"GAPAD","4":"PLANT"});
    body["owners"] = json!({"1":"Blue","2":"Amber","3":"Gold","4":"Gold"});
    body["units"] = json!([
        {"id":1,"side":0,"kind":2,"x":5,"y":5,"hp":800},
        {"id":2,"side":1,"kind":2,"x":30,"y":25,"hp":800},
        {"id":3,"side":1,"kind":2,"x":30,"y":30,"hp":800},
        {"id":4,"side":1,"kind":2,"x":20,"y":30,"hp":800}
    ]);
    let mut session = BattleSession::new();
    let open = handle(&mut session, &body);
    assert!(matches!(open, BattleResponse::State { .. }), "{open:?}");
    let slot = |s: &BattleSession, name| s.campaign_house_slot(name).unwrap();
    let (amber, gold) = (slot(&session, "Amber"), slot(&session, "Gold"));
    let step = |session: &mut BattleSession| {
        for _ in 0..5 {
            handle(session, &json!({"op":"step","ticks":4}));
        }
        let left = |house| {
            let mut clocks = session.tactical_clocks();
            clocks.find(|c| c.house == Some(house)).map(|c| c.remaining)
        };
        (left(amber), left(gold))
    };
    let (held, running) = step(&mut session);
    assert_eq!(held, None, "a mission hides a clock that never ran");
    assert_eq!(running, Some(160));
    // The plant changes hands. A weapon that already runs needs no power.
    let mission = session.mission.as_mut().unwrap();
    mission.bind_battle_owner(session.battle.as_mut().unwrap(), 4, "Amber");
    let (started, running) = step(&mut session);
    assert_eq!(started, Some(160));
    assert_eq!(running, Some(140));
}

#[test]
fn skirmish_weapon_counts_the_drain_of_its_own_building() {
    let mut body = para_support_start("0.2");
    body["skirmishAi"] = json!(true);
    body["rules"]["ParaDrop"]
        .as_array_mut()
        .unwrap()
        .push(json!(["ShowTimer", "yes"]));
    let pad = body["rules"]["GAPAD"].as_array_mut().unwrap();
    pad.push(json!(["Power", "-100"]));
    body["types"] = json!({"1":"GACNST","2":"GACNST"});
    body["units"] = json!([
        {"id":1,"side":0,"kind":2,"x":2,"y":2,"hp":1000},
        {"id":2,"side":1,"kind":2,"x":8,"y":8,"hp":1000}
    ]);
    // The computer counts its power only now and then, so try every offset.
    for wait in 1..=16 {
        let mut session = BattleSession::new();
        let open = handle(&mut session, &body);
        assert!(matches!(open, BattleResponse::State { .. }), "{open:?}");
        assert_eq!(session.opponents.len(), 1);
        let step = json!({"op":"step","ticks":1});
        for _ in 0..wait {
            handle(&mut session, &step);
        }
        let unit = Unit {
            id: 90,
            side: 1,
            x: 8,
            y: 4,
            hp: 1000,
            kind: KIND_BASE,
        };
        assert!(session.battle.as_mut().unwrap().reinforce_as(unit, 0));
        let meta = UnitMeta {
            type_id: Some("GAPAD".into()),
            max_hp: Some(1000),
            sight: None,
        };
        session.unit_meta.insert(90, meta);
        for _ in 0..40 {
            handle(&mut session, &step);
        }
        let left = session.tactical_clocks().map(|c| c.remaining).next();
        assert_eq!(left, Some(180), "after {wait} steps");
    }
}

#[test]
fn campaign_129_132_133_open_and_normal_turn_charge() {
    // Open: AnyEvent → 132 overlay + 129 at 90% on player-owned ParaDrop (rules index 0).
    let mut session = BattleSession::new();
    let mut body = para_support_start("10");
    body["campaign"] = json!(true);
    body["scenario"] = json!({
        "Basic": [["Player", "Greece"]],
        "Greece": [["Country", "Greeks"], ["Allies", "Greece"]],
        "Houses": [["0", "Greece"]],
        "Tags": [["t", "0,n,open"], ["u", "0,n,later"]],
        "Triggers": [
            ["open", "Greece,<none>,n,0,1,1,1,0"],
            ["later", "Greece,<none>,n,0,1,1,1,0"]
        ],
        "Events": [
            ["open", "1,8,0,0"],
            ["later", "1,13,0,1"]
        ],
        "Actions": [
            ["open", "2,132,0,0,0,0,0,0,4500,129,0,0,0,0,0,0,90"],
            ["later", "1,133,0,0,0,0,0,0,0"]
        ]
    });
    let opened = handle(&mut session, &body);
    let BattleResponse::State { support, .. } = &opened else {
        panic!("expected open state, got {opened:?}");
    };
    let open_view = support.as_ref().expect("GAPAD grants ParaDrop");
    assert_eq!(
        open_view[0].total, 4500,
        "132 overlays full recharge on open"
    );
    // 90% of 4500 with SetPercentage fixed-point → 451 remaining.
    assert_eq!(open_view[0].remaining, 451);
    assert!(!open_view[0].ready);

    // One second after opening, 133 restores the original duration.
    for ticks in [8, 7] {
        let state = handle(&mut session, &json!({"op": "step", "ticks": ticks}));
        assert!(matches!(state, BattleResponse::State { .. }));
    }
    let after = handle(&mut session, &json!({"op": "state"}));
    let BattleResponse::State { support, .. } = &after else {
        panic!("expected state after step");
    };
    let later = support.as_ref().expect("still owned");
    assert_eq!(
        later[0].total, 9000,
        "133 restores rules RechargeTime ticks"
    );
    // All 15 charge ticks are preserved across the reset.
    assert_eq!(later[0].remaining, 436);

    // Enemy-owned trigger must not rewrite player charge (side gate).
    let mut foe = BattleSession::new();
    let mut foe_body = para_support_start("1");
    foe_body["campaign"] = json!(true);
    foe_body["scenario"] = json!({
        "Basic": [["Player", "Greece"]],
        "Greece": [["Country", "Greeks"], ["Allies", "Greece"]],
        "Soviets": [["Country", "Russians"], ["Allies", "Soviets"]],
        "Houses": [["0", "Greece"], ["1", "Soviets"]],
        "Tags": [["t", "0,n,enemy"]],
        "Triggers": [["enemy", "Soviets,<none>,n,0,1,1,1,0"]],
        "Events": [["enemy", "1,8,0,0"]],
        "Actions": [["enemy", "1,129,0,0,0,0,0,0,50"]]
    });
    let foe_open = handle(&mut foe, &foe_body);
    let BattleResponse::State { support, .. } = &foe_open else {
        panic!("expected state");
    };
    assert_eq!(
        support.as_ref().unwrap()[0].remaining,
        900,
        "enemy-side 129 must not touch player support"
    );
}

#[test]
fn falling_passenger_keeps_one_commandable_pose_through_touchdown() {
    use rera21_sim::battle::{KIND_INFANTRY, MOBILITY_LAND, SIDE_PLAYER, Unit};
    let mut session = BattleSession::new();
    let _ = handle(&mut session, &para_support_start("0"));
    let battle = session.battle.as_mut().unwrap();
    let mut reports = battle.board_airlift(1);
    let unit = Unit {
        id: 3,
        side: SIDE_PLAYER,
        kind: KIND_INFANTRY,
        x: 4,
        y: 4,
        hp: 125,
    };
    assert!(
        battle
            .release_paratrooper(unit, MOBILITY_LAND, 1, 450, false, &mut reports)
            .is_some()
    );
    for height in [450, 0] {
        if height == 0 {
            assert!(!session.battle.as_mut().unwrap().advance_paratrooper(3, 0));
        }
        let BattleResponse::State { units, .. } = session.state() else {
            panic!("expected state")
        };
        let mut matches = units.iter().filter(|u| u.id == 3);
        let pose = matches.next().unwrap();
        assert!(matches.next().is_none());
        assert!(pose.player_commands() && !pose.sortie);
        assert_eq!(pose.air_height, height);
    }
}

#[test]
fn support_launch_marks_plane_sortie_and_rejects_player_orders() {
    let mut session = BattleSession::new();
    let started = handle(&mut session, &para_support_start("0"));
    let BattleResponse::State { support, .. } = &started else {
        panic!("expected state, got {started:?}");
    };
    assert!(support.as_ref().is_some_and(|s| !s[0].ready));

    // RechargeTime=0 becomes ready after one charge tick.
    handle(&mut session, &json!({"op": "step", "ticks": 1}));
    let ready = handle(&mut session, &json!({"op": "state"}));
    let BattleResponse::State { support, units, .. } = &ready else {
        panic!("expected state");
    };
    assert!(support.as_ref().is_some_and(|s| s[0].ready));
    let before_ids: HashSet<u32> = units.iter().map(|u| u.id).collect();

    let launched = handle(
        &mut session,
        &json!({"op": "support", "key": "ParaDrop", "x": 4, "y": 4}),
    );
    let BattleResponse::State { units, support, .. } = &launched else {
        panic!("expected state after launch, got {launched:?}");
    };
    assert!(
        support.as_ref().is_some_and(|s| !s[0].ready),
        "successful launch resets charge"
    );
    let plane = units
        .iter()
        .find(|u| u.sortie && !before_ids.contains(&u.id))
        .expect("paradrop plane must appear with sortie=true");
    assert_eq!(plane.type_id.as_deref(), Some("PDPLANE"));
    assert_eq!(plane.side, 0);
    assert!(plane.hp > 0);

    // Sortie craft are not player-orderable (move / stop / attack-move / guard).
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "move", "ids": [plane.id], "x": 5, "y": 5})
        ),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(&mut session, &json!({"op": "stop", "ids": [plane.id]})),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "attackMove", "ids": [plane.id], "x": 5, "y": 5})
        ),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(
        handle(&mut session, &json!({"op": "guard", "ids": [plane.id]})),
        BattleResponse::error("invalid_request")
    );
}

#[test]
fn start_request_default_is_empty_with_normal_difficulty() {
    let req = StartRequest::default();
    assert_eq!(req.profile_id, "");
    assert_eq!(req.width, 0);
    assert_eq!(req.height, 0);
    assert!(req.blocked.is_empty());
    assert!(req.blocked_bits.is_empty());
    assert!(req.water_bits.is_empty());
    assert!(req.void_bits.is_empty());
    assert!(req.units.is_empty());
    assert!(!req.campaign);
    assert!(req.rules.is_none());
    assert!(req.scenario.is_none());
    assert!(req.types.is_empty());
    assert_eq!(req.faction, 0);
    assert!(req.ore.is_empty());
    assert!(req.gem_cells.is_empty());
    assert!(!req.shroud);
    assert!(req.owners.is_empty());
    assert!(req.object_tags.is_empty());
    assert!(req.sleeping.is_empty());
    assert!(!req.skirmish_ai);
    assert_eq!(req.difficulty, "normal");
    assert!(req.foundations.is_empty());
    assert!(req.starting_credits.is_none());
    assert!(req.skirmish_seats.is_empty());
    assert!(!req.short_game);
    assert_eq!(req.simulation_seed, 0);
}

#[test]
fn simulation_seed_defaults_and_accepts_json_field() {
    // Missing field → 0 (serde default + Default).
    let bare: StartRequest = serde_json::from_value(json!({
        "profileId": "",
        "width": 1,
        "height": 1,
        "blocked": [],
        "units": []
    }))
    .expect("start without simulationSeed");
    assert_eq!(bare.simulation_seed, 0);
    assert_eq!(StartRequest::default().simulation_seed, 0);

    // Explicit native seed survives typed decode.
    let seeded: StartRequest = serde_json::from_value(json!({
        "profileId": "",
        "width": 1,
        "height": 1,
        "blocked": [],
        "units": [],
        "simulationSeed": 5489
    }))
    .expect("start with simulationSeed");
    assert_eq!(seeded.simulation_seed, 5489);
}

#[test]
fn fresh_skirmish_seed_is_nonzero_and_diverges() {
    let a = fresh_skirmish_seed();
    let b = fresh_skirmish_seed();
    assert_ne!(a, 0);
    assert_ne!(b, 0);
    assert_ne!(a, b);
    // Exported Random must accept the host seed for country-range draws.
    let mut rng = Random::from_seed(a);
    let draw = rng.range_inclusive(0, 9);
    assert!(draw <= 9);
    let mut again = Random::from_seed(a);
    assert_eq!(again.range_inclusive(0, 9), draw);
}

#[test]
fn starting_credits_explicit_default_and_overflow_via_handle_and_dispatch() {
    fn parse(value: &serde_json::Value) -> Request {
        serde_json::from_value(value.clone()).expect("request json")
    }
    fn skirmish_with_rules() -> serde_json::Value {
        let mut body = start_body();
        body["rules"] = rules_sections();
        body["skirmishAi"] = json!(true);
        body["types"] = json!({ "1": "E1", "2": "HTK", "3": "GACNST" });
        body
    }

    // Explicit: native JSON + typed dispatch agree on custom opening credits.
    let mut explicit = skirmish_with_rules();
    explicit["startingCredits"] = json!(5_000);
    let mut via_handle = BattleSession::new();
    let mut via_dispatch = BattleSession::new();
    let started_h = handle(&mut via_handle, &explicit);
    let started_d = via_dispatch.dispatch(parse(&explicit));
    assert_eq!(started_h, started_d);
    let BattleResponse::State {
        credits: explicit_credits,
        ..
    } = started_h
    else {
        panic!("expected state, got {started_h:?}");
    };
    assert_eq!(explicit_credits, 5_000);

    // Default: omit startingCredits → skirmish 10000 on both entries.
    let omitted = skirmish_with_rules();
    let Request::Start(legacy) = parse(&omitted) else {
        panic!("expected start");
    };
    assert!(legacy.starting_credits.is_none());
    let mut default_h = BattleSession::new();
    let mut default_d = BattleSession::new();
    let def_h = handle(&mut default_h, &omitted);
    let def_d = default_d.dispatch(parse(&omitted));
    assert_eq!(def_h, def_d);
    let BattleResponse::State {
        credits: default_credits,
        ..
    } = def_h
    else {
        panic!("expected state, got {def_h:?}");
    };
    assert_eq!(default_credits, SKIRMISH_ECONOMY_CREDITS);

    for ok in [0_u32, 100_000, 100_001, u32::MAX] {
        let mut body = skirmish_with_rules();
        body["startingCredits"] = json!(ok);
        let mut h = BattleSession::new();
        let mut d = BattleSession::new();
        let resp_h = handle(&mut h, &body);
        let resp_d = d.dispatch(parse(&body));
        assert_eq!(resp_h, resp_d);
        let BattleResponse::State { credits, .. } = resp_h else {
            panic!("expected state for {ok}");
        };
        assert_eq!(credits, ok);
    }

    handle(&mut via_handle, &json!({"op": "step", "ticks": 2}));
    via_dispatch.dispatch(Request::Step {
        ticks: 2,
        selected: Vec::new(),
    });
    let mid_h = handle(&mut via_handle, &json!({"op": "state"}));
    let mid_d = via_dispatch.dispatch(Request::State {});
    assert_eq!(mid_h, mid_d);
    let BattleResponse::State {
        tick: mid_tick,
        credits: mid_credits,
        ..
    } = mid_h
    else {
        panic!("expected mid state");
    };
    assert_eq!(mid_tick, 2);

    let mut over = skirmish_with_rules();
    over["startingCredits"] = json!(u64::from(u32::MAX) + 1);
    assert_eq!(
        handle(&mut via_handle, &over),
        BattleResponse::error("invalid_request")
    );
    let kept_h = handle(&mut via_handle, &json!({"op": "state"}));
    let kept_d = via_dispatch.dispatch(Request::State {});
    assert_eq!(kept_h, kept_d);
    let BattleResponse::State {
        tick: kept_tick,
        credits: kept_credits,
        ..
    } = kept_h
    else {
        panic!("expected kept state");
    };
    assert_eq!(kept_tick, mid_tick);
    assert_eq!(kept_credits, mid_credits);

    // Campaign ignores startingCredits (no skirmish override / no range reject).
    let mut campaign = start_body();
    campaign["campaign"] = json!(true);
    campaign["rules"] = rules_sections();
    campaign["startingCredits"] = json!(100_001);
    campaign["scenario"] = json!({
        "Basic": [["Player", "Greece"]],
        "Greece": [["Country", "Greeks"], ["Allies", "Greece"], ["Credits", "42"]],
        "Houses": [["0", "Greece"]],
    });
    campaign["types"] = json!({ "1": "E1" });
    campaign["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100}
    ]);
    let camp = handle(&mut BattleSession::new(), &campaign);
    let BattleResponse::State {
        credits: camp_credits,
        ..
    } = camp
    else {
        panic!("expected campaign state, got {camp:?}");
    };
    assert_eq!(camp_credits, 4_200);
}

#[test]
fn handle_and_dispatch_agree_on_normal_error_and_boundary() {
    fn parse(value: &serde_json::Value) -> Request {
        serde_json::from_value(value.clone()).expect("request json")
    }

    // Normal: start then step via both entries yield identical responses.
    let body = start_body();
    let mut via_handle = BattleSession::new();
    let mut via_dispatch = BattleSession::new();
    let started_h = handle(&mut via_handle, &body);
    let started_d = via_dispatch.dispatch(parse(&body));
    assert_eq!(started_h, started_d);
    assert!(matches!(started_h, BattleResponse::State { tick: 0, .. }));

    let step = json!({"op": "step", "ticks": 3});
    let stepped_h = handle(&mut via_handle, &step);
    let stepped_d = via_dispatch.dispatch(parse(&step));
    assert_eq!(stepped_h, stepped_d);
    assert!(matches!(stepped_h, BattleResponse::State { tick: 3, .. }));

    // Error: unknown profile rejected equally; prior fight kept on both paths.
    let mut bad = start_body();
    bad["profileId"] = json!("missing");
    let err_h = handle(&mut via_handle, &bad);
    let err_d = via_dispatch.dispatch(parse(&bad));
    assert_eq!(err_h, err_d);
    assert_eq!(err_h, BattleResponse::error("unknown_profile"));
    assert!(matches!(
        handle(&mut via_handle, &json!({"op": "state"})),
        BattleResponse::State { tick: 3, .. }
    ));
    assert!(matches!(
        via_dispatch.dispatch(Request::State {}),
        BattleResponse::State { tick: 3, .. }
    ));

    // Boundary: ticks 1 and 8 both accepted; ticks 0 / 9 rejected equally.
    for ticks in [1_u32, 8] {
        let mut h = BattleSession::new();
        let mut d = BattleSession::new();
        assert_eq!(
            handle(&mut h, &start_body()),
            d.dispatch(parse(&start_body()))
        );
        let step = json!({"op": "step", "ticks": ticks});
        assert_eq!(handle(&mut h, &step), d.dispatch(parse(&step)));
    }
    for ticks in [0_u32, 9] {
        let mut h = BattleSession::new();
        let mut d = BattleSession::new();
        handle(&mut h, &start_body());
        d.dispatch(parse(&start_body()));
        let step = json!({"op": "step", "ticks": ticks});
        let resp_h = handle(&mut h, &step);
        let resp_d = d.dispatch(parse(&step));
        assert_eq!(resp_h, resp_d);
        assert_eq!(resp_h, BattleResponse::error("invalid_ticks"));
    }

    // Boundary: locked input rejects move on both entries; start/step/state still allowed.
    let mut lock_body = start_body();
    lock_body["campaign"] = json!(true);
    lock_body["scenario"] = json!({
        "Basic": [["Player", "Greece"]],
        "Greece": [["Country", "Greeks"], ["Allies", "Greece"]],
        "Houses": [["0", "Greece"]],
        "Tags": [["t", "0,n,trig"]],
        "Triggers": [["trig", "Greece,<none>,n,0,1,1,1,0"]],
        "Events": [["trig", "1,8,0,0"]],
        "Actions": [["trig", "1,46,0,0,0,0,0,0,A"]]
    });
    let mut locked_h = BattleSession::new();
    let mut locked_d = BattleSession::new();
    assert!(matches!(
        handle(&mut locked_h, &lock_body),
        BattleResponse::State { .. }
    ));
    assert!(matches!(
        locked_d.dispatch(parse(&lock_body)),
        BattleResponse::State { .. }
    ));
    let move_cmd = json!({"op": "move", "ids": [1], "x": 2, "y": 2});
    assert_eq!(
        handle(&mut locked_h, &move_cmd),
        BattleResponse::error("input_locked")
    );
    assert_eq!(
        locked_d.dispatch(parse(&move_cmd)),
        BattleResponse::error("input_locked")
    );
    assert!(matches!(
        handle(&mut locked_h, &json!({"op": "state"})),
        BattleResponse::State { .. }
    ));
    assert!(matches!(
        locked_d.dispatch(Request::State {}),
        BattleResponse::State { .. }
    ));
}

#[test]
fn skirmish_empty_seats_stay_legacy_compatible() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["skirmishSeats"] = json!([]);
    let BattleResponse::State { units, .. } = handle(&mut session, &body) else {
        panic!("empty seats must start like legacy");
    };
    assert!(units.iter().any(|u| u.side == 0));
    assert!(units.iter().any(|u| u.side == 1));

    // Skip computer seat 1: only sides 0 and 4.
    let mut skip = start_body();
    skip["width"] = json!(12);
    skip["height"] = json!(8);
    skip["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
        {"id": 2, "side": 4, "kind": 0, "x": 10, "y": 6, "hp": 100},
        {"id": 3, "side": 0, "kind": 2, "x": 0, "y": 0, "hp": 800}
    ]);
    skip["skirmishSeats"] = json!([
        {"side": 0, "team": 0, "cpu": 0},
        {"side": 4, "team": 0, "cpu": 2}
    ]);
    let BattleResponse::State { units, .. } = handle(&mut session, &skip) else {
        panic!("skipped seat 1 with side 4 must start");
    };
    assert!(units.iter().any(|u| u.side == 4));
    assert!(!units.iter().any(|u| u.side == 1));
}

#[test]
fn skirmish_illegal_start_does_not_pollute_session() {
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &start_body()),
        BattleResponse::State { tick: 0, .. }
    ));
    handle(&mut session, &json!({"op": "step", "ticks": 2}));

    let mut bad = start_body();
    bad["skirmishSeats"] = json!([
        {"side": 0, "team": 1, "cpu": 0},
        {"side": 1, "team": 1, "cpu": 2}
    ]);
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("invalid_request"),
        "all-same non-zero team must reject"
    );

    let mut campaign = start_body();
    campaign["campaign"] = json!(true);
    campaign["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100}
    ]);
    campaign["skirmishSeats"] = json!([
        {"side": 0, "team": 0, "cpu": 0},
        {"side": 1, "team": 0, "cpu": 1}
    ]);
    assert_eq!(
        handle(&mut session, &campaign),
        BattleResponse::error("invalid_request")
    );

    assert!(matches!(
        handle(&mut session, &json!({"op": "state"})),
        BattleResponse::State { tick: 2, .. }
    ));
}

#[test]
fn skirmish_same_team_command_boundary() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["width"] = json!(12);
    body["height"] = json!(8);
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
        {"id": 2, "side": 1, "kind": 0, "x": 3, "y": 1, "hp": 100},
        {"id": 3, "side": 4, "kind": 0, "x": 10, "y": 6, "hp": 100},
        {"id": 4, "side": 0, "kind": 2, "x": 0, "y": 0, "hp": 800}
    ]);
    body["skirmishSeats"] = json!([
        {"side": 0, "team": 1, "cpu": 0},
        {"side": 1, "team": 1, "cpu": 2},
        {"side": 4, "team": 0, "cpu": 1}
    ]);
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "attack", "ids": [1], "target": 2})
        ),
        BattleResponse::error("invalid_request"),
        "same-team ally is not a legal attack target"
    );
    assert!(
        matches!(
            handle(
                &mut session,
                &json!({"op": "attack", "ids": [1], "target": 3})
            ),
            BattleResponse::State { .. }
        ),
        "hostile side 4 must accept attack"
    );
}

#[test]
fn skirmish_rejects_seat_list_longer_than_solo_limit() {
    let mut session = BattleSession::new();
    let mut seats = vec![
        json!({"side": 0, "team": 0, "cpu": 0}),
        json!({"side": 1, "team": 0, "cpu": 1}),
    ];
    while seats.len() <= rera21_profiles::seats::SOLO_MAX_SEATS {
        seats.push(json!({"side": 1, "team": 0, "cpu": 1}));
    }
    let mut body = start_body();
    body["skirmishSeats"] = json!(seats);
    assert_eq!(
        handle(&mut session, &body),
        BattleResponse::error("invalid_request"),
        "excess seats must reject before seat scan"
    );
}

#[test]
fn skirmish_ally_opens_vision_enemy_stays_hidden() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["shroud"] = json!(true);
    body["width"] = json!(16);
    body["height"] = json!(12);
    body["blocked"] = json!([]);
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 0, "y": 0, "hp": 100, "sight": 1},
        {"id": 2, "side": 1, "kind": 0, "x": 1, "y": 0, "hp": 100, "sight": 4},
        {"id": 3, "side": 4, "kind": 0, "x": 15, "y": 11, "hp": 100, "sight": 1},
        {"id": 4, "side": 0, "kind": 2, "x": 0, "y": 1, "hp": 800, "sight": 1}
    ]);
    body["skirmishSeats"] = json!([
        {"side": 0, "team": 2, "cpu": 0},
        {"side": 1, "team": 2, "cpu": 2},
        {"side": 4, "team": 0, "cpu": 1}
    ]);
    let BattleResponse::State { units, vision, .. } = handle(&mut session, &body) else {
        panic!("expected shroud skirmish start");
    };
    assert!(vision.is_some());
    assert!(
        units.iter().any(|u| u.id == 2 && u.side == 1),
        "configured ally must stay visible"
    );
    assert!(
        !units.iter().any(|u| u.id == 3),
        "far hostile must stay hidden under shroud"
    );
    // Ally sight near (1,0) should explore that cell for the player.
    let bits = vision.as_ref().expect("vision").bits.as_str();
    assert!(!bits.is_empty());
}

/// Player infantry-only vs enemy yard: short game ends, normal keeps fighting.
fn seated_infantry_vs_yard(short_game: bool) -> serde_json::Value {
    json!({
        "op": "start",
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [],
        "shortGame": short_game,
        "skirmishSeats": [
            {"side": 0, "team": 0, "cpu": 0},
            {"side": 1, "team": 0, "cpu": 2}
        ],
        "rules": rules_sections(),
        "types": { "1": "E1", "2": "GACNST" },
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
            {"id": 2, "side": 1, "kind": 2, "x": 6, "y": 4, "hp": 800}
        ]
    })
}

#[test]
fn only_local_defeat_opens_the_closing_world_and_projected_planes() {
    let mut session = BattleSession::new();
    let mut req = seated_infantry_vs_yard(true);
    req["shroud"] = json!(true);
    req["width"] = json!(64);
    req["height"] = json!(64);
    req["units"][1]["x"] = json!(48);
    req["units"][1]["y"] = json!(48);
    let far = |s: &BattleSession| {
        (
            s.explored_cell(32, 32),
            s.screen_sight.as_ref().unwrap().plane.is_explored(32, 32),
        )
    };
    for (local, enemy) in [(0, 1), (1, 0)] {
        req["units"][0]["side"] = json!(local);
        req["units"][1]["side"] = json!(enemy);
        let start = handle(&mut session, &req);
        assert!(matches!(start, BattleResponse::State { .. }), "{start:?}");
        session.settlement.set_savour_delay(3);
        assert!(session.skirmish_announced_defeats().is_empty());
        assert_eq!(far(&session), (false, false));
        let initial_radar = session.local_radar_online();
        assert_ne!(initial_radar, Some(true));
        for tick in 1..=3 {
            let state = handle(&mut session, &json!({"op":"step","ticks":1}));
            let BattleResponse::State { units, .. } = state else {
                panic!()
            };
            let defeated = local == 0;
            assert_eq!(far(&session), (defeated, defeated));
            let radar = if defeated && tick < 3 {
                Some(true)
            } else {
                initial_radar
            };
            assert_eq!(session.local_radar_online(), radar);
            let bank = session.bindings.vision_bank().unwrap();
            assert!(!bank.get(0).unwrap().is_explored(32, 32));
            assert!(units.iter().any(|u| u.id == 2));
            if tick < 3 {
                assert_eq!(session.skirmish_announcement(), Some(enemy));
                assert_eq!(session.skirmish_announced_defeats(), &[local]);
            } else {
                assert_eq!(session.skirmish_announcement(), None);
                assert!(session.skirmish_announced_defeats().is_empty());
            }
        }
    }
}

#[test]
fn skirmish_assists_are_fixed_at_start_and_part_of_sync() {
    let mut baseline = BattleSession::new();
    let req = seated_infantry_vs_yard(false);
    assert!(matches!(
        handle(&mut baseline, &req),
        BattleResponse::State { .. }
    ));
    let mut stamps = std::collections::BTreeSet::new();
    for miner in [false, true] {
        for ai in [false, true] {
            let mut start = req.clone();
            start["skirmishAssists"] = json!({"minerLane": miner, "aiExit": ai});
            let mut a = BattleSession::new();
            let mut b = BattleSession::new();
            for session in [&mut a, &mut b] {
                assert!(matches!(
                    handle(session, &start),
                    BattleResponse::State { .. }
                ));
                let world = session.battle.as_ref().unwrap();
                assert_eq!(
                    (world.miner_lane_assist(), world.ai_exit_assist()),
                    (miner, ai)
                );
            }
            if !miner && !ai {
                assert_eq!(a.sync_stamp(), baseline.sync_stamp());
                assert_eq!(a.save_stamp(), baseline.save_stamp());
            }
            assert!(stamps.insert(a.sync_stamp().unwrap()));
            for _ in 0..20 {
                for session in [&mut a, &mut b] {
                    assert!(matches!(
                        handle(session, &json!({"op":"step","ticks":1})),
                        BattleResponse::State { .. }
                    ));
                }
                let world = a.battle.as_mut().unwrap();
                world.set_miner_lane_assist(!miner);
                world.set_ai_exit_assist(!ai);
                assert_eq!(
                    (world.miner_lane_assist(), world.ai_exit_assist()),
                    (miner, ai)
                );
                assert_eq!(a.sync_stamp(), b.sync_stamp());
            }
            assert!(matches!(handle(&mut a, &req), BattleResponse::State { .. }));
            assert_eq!(a.sync_stamp(), baseline.sync_stamp());
        }
    }
    let mut story = start_body();
    story["campaign"] = json!(true);
    story["skirmishAssists"] = json!({"minerLane": true, "aiExit": true});
    assert!(matches!(
        handle(&mut baseline, &story),
        BattleResponse::State { .. }
    ));
    let b = baseline.battle.as_ref().unwrap();
    assert!(!b.miner_lane_assist() && !b.ai_exit_assist());
}

#[test]
fn short_game_json_settlement_differs_and_restart_clears() {
    // JSON → StartRequest.short_game.
    let Request::Start(omitted) =
        serde_json::from_value(seated_infantry_vs_yard(false)).expect("start json")
    else {
        panic!("expected start");
    };
    assert!(!omitted.short_game);
    let Request::Start(flagged) =
        serde_json::from_value(seated_infantry_vs_yard(true)).expect("start json")
    else {
        panic!("expected start");
    };
    assert!(flagged.short_game);

    // Normal: infantry alone still counts → no finish on first check.
    let mut normal = BattleSession::new();
    let started_n = handle(&mut normal, &seated_infantry_vs_yard(false));
    let BattleResponse::State {
        winner: start_n,
        units: units_n,
        ..
    } = &started_n
    else {
        panic!("expected state, got {started_n:?}");
    };
    assert_eq!(*start_n, None);
    assert!(
        units_n.iter().any(|u| u.id == 1 && u.kind == 0 && u.hp > 0),
        "start snapshot must keep living infantry"
    );
    let stepped_n = handle(&mut normal, &json!({"op": "step", "ticks": 1}));
    let BattleResponse::State {
        winner: after_n, ..
    } = stepped_n
    else {
        panic!("expected state, got {stepped_n:?}");
    };
    assert_eq!(
        after_n, None,
        "normal game keeps infantry-only player alive"
    );
    assert!(!normal.settlement.defeated(0));

    // Short: no building / base unit → player loses on tick-0 check.
    let mut short = BattleSession::new();
    let started_s = handle(&mut short, &seated_infantry_vs_yard(true));
    let BattleResponse::State {
        winner: start_s,
        units: units_s,
        ..
    } = &started_s
    else {
        panic!("expected state, got {started_s:?}");
    };
    assert_eq!(*start_s, None, "start snapshot must not settle before step");
    assert!(
        units_s.iter().any(|u| u.id == 1 && u.kind == 0 && u.hp > 0),
        "start snapshot must keep undeployed living roster"
    );
    let stepped_s = handle(&mut short, &json!({"op": "step", "ticks": 1}));
    let BattleResponse::State {
        winner: after_s, ..
    } = stepped_s
    else {
        panic!("expected state, got {stepped_s:?}");
    };
    assert_eq!(
        after_s,
        Some(1),
        "short game finishes when player has no base"
    );
    assert!(short.settlement.defeated(0));

    // Successful restart rebuilds settlement; prior defeat must not linger.
    let restarted = handle(&mut short, &seated_infantry_vs_yard(false));
    let BattleResponse::State {
        winner: again,
        tick,
        ..
    } = restarted
    else {
        panic!("expected state, got {restarted:?}");
    };
    assert_eq!(tick, 0);
    assert_eq!(again, None);
    assert!(!short.settlement.defeated(0));
    assert!(!short.settlement.defeated(1));

    // Failed start must not wipe the live session / settlement.
    let mut bad = seated_infantry_vs_yard(false);
    bad["profileId"] = json!("missing");
    assert_eq!(
        handle(&mut short, &bad),
        BattleResponse::error("unknown_profile")
    );
    let BattleResponse::State {
        winner: kept,
        tick: kept_tick,
        ..
    } = handle(&mut short, &json!({"op": "state"}))
    else {
        panic!("expected preserved state");
    };
    assert_eq!(kept_tick, 0);
    assert_eq!(kept, None);
    assert!(!short.settlement.defeated(0));
}

#[test]
fn player_order_target_attack_sorted_id_lookup() {
    // Precondition: Battle::units stays strictly sorted by id so Attack
    // visibility can use unit_by_sorted_id (binary search) safely.
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["blocked"] = json!([]);
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100, "sight": 4},
        {"id": 5, "side": 1, "kind": 1, "x": 2, "y": 1, "hp": 240},
        {"id": 3, "side": 0, "kind": 2, "x": 0, "y": 0, "hp": 800, "sight": 1},
        {"id": 9, "side": 1, "kind": 0, "x": 3, "y": 1, "hp": 100}
    ]);
    let started = handle(&mut session, &body);
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "expected start state, got {started:?}"
    );
    let units = session.battle.as_ref().unwrap().units();
    assert!(
        units.windows(2).all(|w| w[0].id < w[1].id),
        "units must be strictly sorted by id"
    );
    for unit in units {
        assert_eq!(
            unit_by_sorted_id(units, unit.id).map(|u| u.id),
            Some(unit.id)
        );
    }
    assert!(unit_by_sorted_id(units, 2).is_none());
    assert!(unit_by_sorted_id(units, 999).is_none());

    let attacked = handle(
        &mut session,
        &json!({"op": "attack", "ids": [1], "target": 5}),
    );
    assert!(
        matches!(attacked, BattleResponse::State { .. }),
        "expected attack state, got {attacked:?}"
    );
    assert_eq!(
        session.player_order_target(1),
        Some(OrderTarget::Attack { target: 5 }),
        "visible Attack target must resolve via sorted-id lookup"
    );
    // Non-player / absent attacker id stays None (sim gates).
    assert_eq!(session.player_order_target(5), None);
    assert_eq!(session.player_order_target(99), None);
}

#[test]
fn group_target_keeps_all_attackers_and_emits_one_receipt() {
    let mut units: Vec<_> = (1..=182)
        .map(|id| {
            json!({
                "id": id, "side": 0, "kind": 1, "hp": 240,
                "x": (id - 1) % 16, "y": (id - 1) / 16
            })
        })
        .collect();
    units.push(json!({"id": 183, "side": 1, "kind": 1, "hp": 240, "x": 16, "y": 12}));
    let mut session = BattleSession::new();
    let start = json!({"op":"start","profileId":"ra2","width":18,"height":14,
        "blocked":[],"units":units});
    assert!(matches!(
        handle(&mut session, &start),
        BattleResponse::State { .. }
    ));
    let ids = (1..=182).rev().chain([2, 40, 182]).collect();
    assert!(matches!(
        session.dispatch(Request::GroupTarget { ids, target: 183 }),
        BattleResponse::State { .. }
    ));
    for id in 1..=182 {
        assert_eq!(
            session.player_order_target(id),
            Some(OrderTarget::Attack { target: 183 })
        );
    }
    let receipts = session.drain_feedback();
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].kind, feedback::OrderFeedback::Attack);
    assert_eq!(receipts[0].target, 183);
    assert!(matches!(
        session.dispatch(Request::GroupTarget {
            ids: vec![1, 183],
            target: 183
        }),
        BattleResponse::Error { .. }
    ));
    assert!(session.drain_feedback().is_empty());
}

#[test]
fn local_move_feedback_is_one_object_per_accepted_order_only() {
    let mut start = start_body();
    start["units"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": 4, "side": 0, "kind": 1, "x": 2, "y": 1, "hp": 240}));
    let order = json!({"op": "move", "ids": [1, 4], "x": 4, "y": 2});
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &start),
        BattleResponse::State { .. }
    ));
    assert!(matches!(
        handle(&mut session, &order),
        BattleResponse::State { .. }
    ));
    assert_eq!(session.impact_age(1), None);
    session.set_local_move_flash_ticks(3);
    let bad = json!({"op": "move", "ids": [2], "x": 4, "y": 2});
    assert!(matches!(
        handle(&mut session, &bad),
        BattleResponse::Error { .. }
    ));
    assert_eq!(session.impact_age(1), None);
    assert!(matches!(
        handle(&mut session, &order),
        BattleResponse::State { .. }
    ));
    assert_eq!(session.impact_age(1), Some(0));
    assert_eq!(session.impact_age(2), None);
    let battle = session.battle.as_mut().unwrap();
    for age in [Some(1), Some(2), None] {
        battle.tick();
        assert_eq!(battle.impact_age(1), age);
    }
    battle.set_local_move_flash_ticks(1);
    battle.note_player_move_flash();
    battle.tick();
    assert_eq!(battle.impact_age(2), Some(1));
}

#[test]
fn player_order_target_after_move_stop_and_shroud() {
    // Successful move exposes the assigned cell; stop clears it.
    let mut session = BattleSession::new();
    let started = handle(&mut session, &start_body());
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "expected start state, got {started:?}"
    );
    assert_eq!(session.player_order_target(1), None);

    let moved = handle(
        &mut session,
        &json!({"op": "move", "ids": [1], "x": 4, "y": 2}),
    );
    assert!(
        matches!(moved, BattleResponse::State { .. }),
        "expected move state, got {moved:?}"
    );
    assert_eq!(
        session.player_order_target(1),
        Some(OrderTarget::Move { x: 4, y: 2 })
    );
    assert_eq!(
        session.battle.as_ref().unwrap().player_order_target(1),
        Some(OrderTarget::Move { x: 4, y: 2 }),
        "match must mirror sim Move"
    );

    let stopped = handle(&mut session, &json!({"op": "stop", "ids": [1]}));
    assert!(
        matches!(stopped, BattleResponse::State { .. }),
        "expected stop state, got {stopped:?}"
    );
    assert_eq!(session.player_order_target(1), None);

    // Attack under shroud: hide the target cell → match withholds while sim keeps it.
    let mut fog = BattleSession::new();
    let mut body = start_body();
    body["shroud"] = json!(true);
    body["blocked"] = json!([]);
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100, "sight": 2},
        {"id": 2, "side": 1, "kind": 1, "x": 2, "y": 1, "hp": 240},
        {"id": 3, "side": 0, "kind": 2, "x": 0, "y": 0, "hp": 800, "sight": 1}
    ]);
    let fog_started = handle(&mut fog, &body);
    assert!(
        matches!(fog_started, BattleResponse::State { .. }),
        "expected shroud start, got {fog_started:?}"
    );
    let attacked = handle(&mut fog, &json!({"op": "attack", "ids": [1], "target": 2}));
    assert!(
        matches!(attacked, BattleResponse::State { .. }),
        "expected attack state, got {attacked:?}"
    );
    assert_eq!(
        fog.player_order_target(1),
        Some(OrderTarget::Attack { target: 2 })
    );

    fog.vision
        .as_mut()
        .expect("shroud vision")
        .apply_effect(SightEffect::Hide {
            x: 2,
            y: 1,
            radius: 0,
        });
    assert_eq!(
        fog.battle.as_ref().unwrap().player_order_target(1),
        Some(OrderTarget::Attack { target: 2 }),
        "sim must still hold Attack after hide"
    );
    assert_eq!(
        fog.player_order_target(1),
        None,
        "match must not expose an unexplored Attack target"
    );
}

#[test]
fn seed_turrets_and_yaw_respect_tick0_visibility_and_no_turret() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["shroud"] = json!(true);
    body["blocked"] = json!([]);
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 1, "x": 1, "y": 1, "hp": 240, "sight": 2},
        {"id": 2, "side": 1, "kind": 1, "x": 6, "y": 4, "hp": 240},
        {"id": 3, "side": 0, "kind": 0, "x": 0, "y": 0, "hp": 100, "sight": 1}
    ]);
    let started = handle(&mut session, &body);
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "expected start state, got {started:?}"
    );

    {
        let battle = session.battle.as_mut().unwrap();
        let mut turreted = sample_techno(Some(sample_weapon(1, 25, 5 * 256, 20)), None);
        turreted.turret = Some(360);
        turreted.body_turn = Some(360);
        assert!(configure_techno(battle, 1, &turreted));
        assert!(configure_techno(battle, 2, &turreted));
        // Infantry / no-turret: hull bind only (ROT 0 snap).
        let mut infantry = sample_techno(Some(sample_weapon(1, 10, 3 * 256, 15)), None);
        infantry.kind = 0;
        infantry.body_turn = Some(0);
        assert!(configure_techno(battle, 3, &infantry));
    }

    let mut facings = HashMap::new();
    facings.insert(1, 64u8);
    facings.insert(2, 128u8);
    facings.insert(3, 1u8);
    session.seed_turrets(&facings);
    // Friendly turret: map raw 64 → east 270° (map-forward in sim; match does not remap).
    assert_eq!(session.turret_yaw32(1), Some(270 * 32));
    // Enemy in unexplored fog must not leak yaw.
    assert_eq!(session.turret_yaw32(2), None);
    assert_eq!(
        session.battle.as_ref().unwrap().turret_yaw32(2),
        Some(180 * 32),
        "sim may hold fog turret yaw while match withholds"
    );
    // No turret → None on both surfaces; hull seed is not a scripted overlay.
    assert_eq!(session.turret_yaw32(3), None);
    assert_eq!(session.battle.as_ref().unwrap().turret_yaw32(3), None);
    assert_eq!(session.scripted_body_yaw32(3), None, "seed is not scripted");

    // After tick 0, further seeds are ignored.
    let stepped = handle(&mut session, &json!({"op": "step", "ticks": 1}));
    let BattleResponse::State { tick: 1, .. } = stepped else {
        panic!("expected step State tick=1, got {stepped:?}");
    };
    let mut again = HashMap::new();
    again.insert(1, 0u8);
    session.seed_turrets(&again);
    assert_eq!(session.turret_yaw32(1), Some(270 * 32));
    // Seeded yaw holds; fog enemy still withheld.
    assert_eq!(session.turret_yaw32(2), None);
    assert_eq!(
        session.battle.as_ref().unwrap().turret_yaw32(2),
        Some(180 * 32),
        "sim keeps fog turret yaw after tick; match must not leak it"
    );
}

#[test]
fn body_turn_rules_seed_script_and_visibility_chain() {
    // Real rules → configure_techno → seed → ForceFacing → session query.
    fn secs(entries: &[(&str, &[(&str, &str)])]) -> crate::rules::Sections {
        let mut map = crate::rules::Sections::new();
        for (name, pairs) in entries {
            map.insert(
                (*name).to_string(),
                pairs
                    .iter()
                    .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                    .collect(),
            );
        }
        map
    }
    let rules = Rules::new(&secs(&[
        ("InfantryTypes", &[("0", "E1")]),
        ("VehicleTypes", &[("0", "MTNK")]),
        (
            "E1",
            &[
                ("Strength", "125"),
                ("Speed", "4"),
                ("Sight", "4"),
                ("Primary", "M60"),
            ],
        ),
        (
            "MTNK",
            &[
                ("Strength", "300"),
                ("Sight", "4"),
                ("Turret", "yes"),
                ("ROT", "5"),
                ("Primary", "105mm"),
            ],
        ),
        (
            "M60",
            &[
                ("Damage", "15"),
                ("Range", "4"),
                ("ROF", "20"),
                ("Projectile", "Bullet"),
            ],
        ),
        (
            "105mm",
            &[
                ("Damage", "40"),
                ("Range", "5"),
                ("ROF", "50"),
                ("Projectile", "Bullet"),
            ],
        ),
        ("Bullet", &[("AG", "yes")]),
    ]));
    let e1 = rules.get("E1").expect("E1").clone();
    let mtnk = rules.get("MTNK").expect("MTNK").clone();
    assert_eq!(e1.body_turn, Some(0));
    assert_eq!(e1.turret, None);
    assert_eq!(e1.speed, 4);
    assert_eq!(mtnk.body_turn, Some(225));
    assert_eq!(mtnk.turret, Some(225));
    const ROT5_STEP: u16 = 225;
    const YAW_EAST: u16 = 270 * 32;
    const YAW_CIRCLE: u16 = 360 * 32;

    let mut session = BattleSession::new();
    let mut body = start_body();
    body["shroud"] = json!(true);
    body["blocked"] = json!([]);
    body["campaign"] = json!(true);
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100, "sight": 3},
        {"id": 2, "side": 0, "kind": 1, "x": 2, "y": 1, "hp": 240, "sight": 3},
        {"id": 3, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240}
    ]);
    let started = handle(&mut session, &body);
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "expected start, got {started:?}"
    );

    {
        let battle = session.battle.as_mut().unwrap();
        assert!(configure_techno(battle, 1, &e1));
        assert!(configure_techno(battle, 2, &mtnk));
        assert!(configure_techno(battle, 3, &mtnk));
    }
    let mut facings = HashMap::new();
    facings.insert(1, 0u8);
    facings.insert(2, 0u8);
    // Seed north so ForceFacing octant 2 (east, raw 64) actually turns —
    // same-dir early return must not leave scripted unset (raw 192 is west).
    facings.insert(3, 0u8);
    session.seed_turrets(&facings);

    {
        let battle = session.battle.as_mut().unwrap();
        // Octant 6 → 90° west (CCW); infantry ROT 0 snaps immediately.
        battle.script_force_facing(0, &[1], 6);
        // Non-zero ROT vehicle turns from north toward west (scripted while turning).
        battle.script_force_facing(0, &[2], 6);
        // Fog enemy: north → east slow turn (desired 8640).
        battle.script_force_facing(1, &[3], 2);
    }

    assert_eq!(session.scripted_body_yaw32(1), Some(90 * 32));
    assert_eq!(
        session.scripted_body_yaw32(2),
        Some(0),
        "non-zero ROT vehicle is scripted before the first turn step"
    );
    assert_eq!(session.turret_yaw32(2), Some(0), "barrel not force-synced");
    assert!(!session.battle.as_ref().unwrap().body_turn_idle(2));
    // Fogged enemy: slow turn keeps seed yaw until the first tick; session withholds.
    assert_eq!(session.scripted_body_yaw32(3), None);
    {
        let battle = session.battle.as_ref().unwrap();
        assert_eq!(
            battle.scripted_body_yaw32(3),
            Some(0),
            "north→east slow turn stays at seed yaw before the first step"
        );
        assert!(
            !battle.body_turn_idle(3),
            "turn must be in progress toward east before ticks"
        );
    }

    // First tick: ROT 5 step 225; short arc toward east is clockwise → 11520-225.
    {
        let battle = session.battle.as_mut().unwrap();
        battle.tick();
        assert_eq!(
            battle.scripted_body_yaw32(3),
            Some(YAW_CIRCLE - ROT5_STEP),
            "first step of the east short arc"
        );
        assert!(!battle.body_turn_idle(3));
    }
    assert_eq!(session.scripted_body_yaw32(3), None);
    // Own reverse vehicle still scripted after the shared first tick.
    assert!(session.scripted_body_yaw32(2).is_some());

    // Finite ticks: reach east target and complete; fog stays withheld.
    let mut done = false;
    for _ in 0..20 {
        {
            let battle = session.battle.as_ref().unwrap();
            if battle.body_turn_idle(3) && battle.scripted_body_yaw32(3) == Some(YAW_EAST) {
                done = true;
                break;
            }
        }
        assert_eq!(session.scripted_body_yaw32(3), None);
        session.battle.as_mut().unwrap().tick();
    }
    assert!(done, "fog enemy must finish the east turn within 20 steps");
    {
        let battle = session.battle.as_ref().unwrap();
        assert_eq!(
            battle.scripted_body_yaw32(3),
            Some(YAW_EAST),
            "completed ForceFacing target is east 8640"
        );
        assert!(battle.body_turn_idle(3));
    }
    assert_eq!(session.scripted_body_yaw32(3), None);

    // Order alone does not clear; only a committed cell cross does.
    {
        let battle = session.battle.as_mut().unwrap();
        let (x0, y0) = {
            let u = battle.units().iter().find(|u| u.id == 1).unwrap();
            (u.x, u.y)
        };
        battle.script_move(0, &[1], 1, 2);
        assert_eq!(
            battle.scripted_body_yaw32(1),
            Some(90 * 32),
            "move order must not clear scripted overlay before a cell step"
        );
        assert!(battle.scripted_body_yaw32(2).is_some());
        let mut crossed = false;
        for _ in 0..8 {
            battle.tick();
            let u = battle.units().iter().find(|u| u.id == 1).unwrap();
            if (u.x, u.y) != (x0, y0) {
                crossed = true;
                break;
            }
        }
        assert!(
            crossed,
            "Speed-backed infantry must leave the seed cell within 8 steps"
        );
    }
    assert_eq!(
        session.scripted_body_yaw32(1),
        None,
        "cell cross clears scripted body for travel fallback"
    );
    assert!(session.scripted_body_yaw32(2).is_some());
}

#[test]
fn a_house_colored_ray_names_the_mission_house_of_its_shooter() {
    let mut session = BattleSession::new();
    // Both computer houses are on one side. The two targets are 18 cells apart.
    let body = json!({
        "op": "start", "profileId": "ra2", "width": 30, "height": 8, "blocked": [],
        "campaign": true,
        "scenario": {
            "Basic": [["Player", "Local"]],
            "Houses": [["0", "Local"], ["1", "First"], ["2", "Second"]],
            "Local": [["Country", "West"], ["PlayerControl", "yes"]],
            "First": [["Country", "East"], ["Allies", "First,Second"]],
            "Second": [["Country", "East"], ["Allies", "First,Second"]]
        },
        "rules": {
            "Countries": [["0", "West"], ["1", "East"]],
            "VehicleTypes": [["0", "GUN"], ["1", "PLATE"]],
            "GUN": [["Strength", "300"], ["Sight", "8"], ["Primary", "Beam"]],
            "PLATE": [["Strength", "9000"], ["Sight", "8"]],
            "Beam": [["Damage", "10"], ["Range", "6"], ["ROF", "20"], ["Projectile", "Ray"],
                     ["Warhead", "Heat"], ["IsLaser", "yes"], ["IsHouseColor", "yes"],
                     ["LaserDuration", "15"]],
            "Spark": [["Damage", "5"], ["Range", "3"], ["Projectile", "Splinter"],
                      ["Warhead", "Heat"], ["IsLaser", "yes"], ["IsHouseColor", "yes"],
                      ["LaserDuration", "15"]],
            "Ray": [["Inviso", "yes"], ["ShrapnelWeapon", "Spark"], ["ShrapnelCount", "2"]],
            "Splinter": [["Inviso", "yes"]],
            "Heat": [["Verses", "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"]]
        },
        "types": {"1": "PLATE", "2": "PLATE", "3": "GUN", "4": "GUN", "5": "GUN", "6": "PLATE"},
        "owners": {"1": "Local", "2": "Local", "3": "First", "4": "Second", "5": "Local",
                   "6": "First"},
        "units": [
            {"id": 1, "side": 0, "kind": 1, "x": 6, "y": 3, "hp": 9000},
            {"id": 2, "side": 0, "kind": 1, "x": 24, "y": 3, "hp": 9000},
            {"id": 3, "side": 1, "kind": 1, "x": 2, "y": 3, "hp": 300},
            {"id": 4, "side": 1, "kind": 1, "x": 28, "y": 3, "hp": 300},
            {"id": 5, "side": 0, "kind": 1, "x": 12, "y": 3, "hp": 300},
            {"id": 6, "side": 1, "kind": 1, "x": 16, "y": 3, "hp": 9000}
        ]
    });
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    handle(
        &mut session,
        &json!({"op": "attack", "ids": [5], "target": 6}),
    );
    let mut rays = std::collections::BTreeSet::new();
    for _ in 0..120 {
        let state = handle(&mut session, &json!({"op": "step", "ticks": 1}));
        let BattleResponse::State { shots, .. } = state else {
            panic!()
        };
        for shot in shots.iter() {
            let ray = shot.laser.unwrap();
            // The splinters are thinner than the ray that they come from.
            assert_eq!(ray.width, if ray.reflected { 1 } else { 2 });
            rays.insert((shot.from, ray.reflected, ray.owner));
        }
    }
    let owners = [(3, 1, "First"), (4, 1, "Second"), (5, 0, "Local")];
    let expected = owners.into_iter().flat_map(|(id, side, name)| {
        let house = session.campaign_house_slot(name);
        assert!(house.is_some());
        [false, true].map(|reflected| (id, reflected, Some((side, house))))
    });
    assert_eq!(rays, expected.collect());
}

#[test]
fn a_drain_ray_has_no_report_of_its_weapon() {
    for drains in [true, false] {
        let mut session = BattleSession::new();
        let body = json!({
            "op": "start", "profileId": "yuri", "width": 12, "height": 12, "blocked": [],
            "campaign": true,
            "rules": {
                "VehicleTypes": [["0", "SAUCER"]],
                "BuildingTypes": [["0", "PLANT"]],
                "SAUCER": [["Strength", "300"], ["Sight", "8"], ["Primary", "Ray"]],
                "PLANT": [["Strength", "9000"], ["Power", "200"], ["Drainable", "yes"]],
                "Ray": [["Damage", "1"], ["Range", "4"], ["ROF", "20"], ["Projectile", "Light"],
                        ["Warhead", "Heat"], ["Report", "Horn"],
                        ["DrainWeapon", if drains { "yes" } else { "no" }]],
                "Light": [["Inviso", "yes"]],
                "Heat": [["Verses", "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"]]
            },
            "types": {"1": "SAUCER", "2": "PLANT"},
            "units": [
                {"id": 1, "side": 0, "kind": 1, "x": 4, "y": 5, "hp": 300},
                {"id": 2, "side": 1, "kind": 2, "x": 6, "y": 5, "hp": 9000}
            ]
        });
        assert!(matches!(
            handle(&mut session, &body),
            BattleResponse::State { .. }
        ));
        handle(
            &mut session,
            &json!({"op": "attack", "ids": [1], "target": 2}),
        );
        let (mut linked, mut reports) = (false, 0);
        for _ in 0..60 {
            handle(&mut session, &json!({"op": "step", "ticks": 1}));
            linked |= session.visible_drains().any(|link| link == (1, 2));
            reports += session.round_batch().weapon_cues().count();
        }
        assert_eq!(linked, drains);
        assert_eq!(reports == 0, drains, "{reports}");
    }
}

#[test]
fn prism_head_age_survives_hidden_visits_without_revealing_the_tower() {
    use rera21_sim::battle::{PrismSupport, UnitAbilityBind};
    let mut session = BattleSession::new();
    let mut battle = Battle::new(
        8,
        6,
        vec![
            Unit {
                id: 1,
                side: 0,
                kind: KIND_BASE,
                x: 1,
                y: 1,
                hp: 100,
            },
            Unit {
                id: 2,
                side: 1,
                kind: KIND_BASE,
                x: 6,
                y: 4,
                hp: 100,
            },
        ],
        vec![false; 48],
    );
    battle.set_laser_profiles(
        &[],
        Some(PrismSupport {
            type_key: 7,
            animated_fire: true,
            ..Default::default()
        }),
    );
    assert!(battle.configure_abilities(
        2,
        UnitAbilityBind {
            type_key: 7,
            ..Default::default()
        }
    ));
    session.battle = Some(battle);
    session.vision = Some(vision_revealing(&[(1, 1)]));
    for _ in 0..6 {
        session.battle.as_mut().unwrap().tick();
        assert_eq!(session.prism_head(2), None);
    }
    session.vision = Some(vision_revealing(&[(6, 4)]));
    assert_eq!(session.prism_head(1), None);
    assert_eq!(session.prism_head(2), Some(PrismHead::Rotating(5)));
    assert_eq!(session.prism_head(3), None);
}

#[test]
fn shrouded_structures_list_only_what_the_snapshot_leaves_out() {
    let unit = |id, kind, x| Unit {
        id,
        side: 1,
        kind,
        x,
        y: 4,
        hp: 100,
    };
    let mut session = BattleSession::new();
    session.battle = Some(Battle::new(
        8,
        6,
        vec![unit(1, KIND_BASE, 1), unit(2, KIND_BASE, 4), unit(3, 1, 6)],
        vec![false; 48],
    ));
    for id in 1..=3 {
        let meta = session.unit_meta.entry(id).or_default();
        meta.type_id = Some("TOWER".into());
    }
    let ids = |session: &mut BattleSession, x: i32| {
        let _ = session.snapshot_visible(Vec::new(), Vec::new());
        let mut ids = Vec::new();
        session.visit_shrouded_art(
            |kind, cx, _, _| kind == Some("TOWER") && cx >= x,
            |_, u, _| ids.push(u.id),
        );
        ids
    };
    // Without a shroud nothing is missing.
    assert!(ids(&mut session, 0).is_empty());
    session.vision = Some(vision_revealing(&[(7, 0)]));
    assert_eq!(ids(&mut session, 0), [1, 2]);
    assert_eq!(ids(&mut session, 2), [2]);
    session.vision = Some(vision_revealing(&[(1, 4)]));
    assert_eq!(ids(&mut session, 0), [2]);

    let mut drawn = Vec::new();
    session.visit_shrouded_art(
        |_, _, _, _| true,
        |_, u, pose| drawn.push((u.id, pose.is_some(), u.max_hp)),
    );
    assert_eq!(drawn, [(2, false, None), (3, true, None)]);
    assert_eq!(session.surface_position(3), None);
    assert_eq!(session.vehicle_attitude(3), None);
    assert_eq!(session.render_body_yaw32(3), None);
}

#[test]
fn selected_structure_uses_live_producer_and_grid_rules() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["blocked"] = json!([]);
    body["rules"] = json!({
        "BuildingTypes": [["0", "PLANT"], ["1", "SHOP"], ["2", "DRAIN"]],
        "PLANT": [["Strength", "800"], ["Power", "315"]],
        "SHOP": [["Strength", "800"], ["Power", "27"], ["Factory", "InfantryType"]],
        "DRAIN": [["Strength", "800"], ["Power", "-10"]]
    });
    body["types"] = json!({"1":"PLANT", "2":"PLANT", "3":"SHOP", "4":"DRAIN"});
    body["units"] = json!([
        {"id":1,"side":0,"kind":2,"x":1,"y":1,"hp":800},
        {"id":2,"side":1,"kind":2,"x":6,"y":4,"hp":800},
        {"id":3,"side":0,"kind":2,"x":2,"y":1,"hp":800},
        {"id":4,"side":0,"kind":2,"x":3,"y":1,"hp":800}
    ]);
    let start = handle(&mut session, &body);
    let BattleResponse::State { power, .. } = start else {
        panic!("{start:?}")
    };
    assert_eq!((power.output, power.drain), (342, 10));
    assert_eq!(session.structure_readout(1), Some(StructureReadout::Grid));
    assert_eq!(session.structure_readout(2), None);
    assert_eq!(
        session.structure_readout(3),
        Some(StructureReadout::Primary)
    );
    assert_eq!(session.structure_readout(4), None);
}

#[test]
fn building_operation_uses_power_switch_and_ownership() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["blocked"] = json!([]);
    body["rules"] = json!({
        "BuildingTypes": [["0", "DEF"], ["1", "SITE"]],
        "DEF": [["Strength", "800"], ["Powered", "yes"], ["Power", "-1"]],
        "SITE": [["Strength", "800"], ["NeedsEngineer", "yes"], ["Capturable", "yes"]]
    });
    body["types"] = json!({ "1": "DEF", "2": "SITE", "3": "DEF" });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 2, "x": 1, "y": 1, "hp": 800},
        {"id": 2, "side": 3, "kind": 2, "x": 4, "y": 1, "hp": 800},
        {"id": 3, "side": 1, "kind": 2, "x": 7, "y": 4, "hp": 800}
    ]);
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    assert_eq!(session.building_operational(2, true), Some(false));
    session.battle.as_mut().unwrap().set_control_power(false);
    assert_eq!(session.building_operational(1, false), Some(false));
    session.battle.as_mut().unwrap().set_control_power(true);
    assert_eq!(session.building_operational(1, false), Some(true));
    assert_eq!(session.structure_supplied(1, false), Some(true));
    assert!(
        session
            .battle
            .as_mut()
            .unwrap()
            .set_building_turned_on(1, false)
    );
    assert_eq!(session.building_operational(1, false), Some(false));
    assert_eq!(session.structure_supplied(1, false), Some(false));
    assert_eq!(session.structure_supplied(2, true), Some(false));
}

#[test]
fn a_blackout_marks_every_structure_of_its_house_but_a_shortage_does_not() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["blocked"] = json!([]);
    body["rules"] = json!({
        "BuildingTypes": [["0", "PLANT"], ["1", "DEF"]],
        "PLANT": [["Strength", "800"], ["Power", "20"]],
        "DEF": [["Strength", "800"], ["Powered", "yes"], ["Power", "-50"]]
    });
    body["types"] = json!({ "1": "PLANT", "2": "PLANT", "3": "DEF", "4": "PLANT" });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 2, "x": 1, "y": 1, "hp": 800},
        {"id": 2, "side": 0, "kind": 2, "x": 4, "y": 1, "hp": 800},
        {"id": 3, "side": 0, "kind": 2, "x": 7, "y": 1, "hp": 800},
        {"id": 4, "side": 1, "kind": 2, "x": 7, "y": 4, "hp": 800}
    ]);
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    let dark = |session: &BattleSession| [1, 2, 3, 4].map(|id| session.structure_blacked_out(id));
    assert!(!session.factory.control_powered(), "40 of 50");
    assert_eq!(dark(&session), [Some(false); 4]);
    session.factory.apply_power_blackout(2);
    assert_eq!(
        dark(&session),
        [Some(true), Some(true), Some(true), Some(false)]
    );
    session.factory.decay_blackout();
    assert_eq!(dark(&session), [Some(false); 4]);
    assert_eq!(session.structure_blacked_out(99), None);
}

#[test]
fn a_spy_in_one_plant_blacks_out_the_whole_computer_house_for_a_while() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["blocked"] = json!([]);
    body["skirmishAi"] = json!(true);
    body["rules"] = json!({
        "General": [["SpyPowerBlackout", "6"]],
        "BuildingTypes": [["0", "PLANT"]],
        "InfantryTypes": [["0", "SPY"]],
        "PLANT": [["Strength", "800"], ["Power", "20"], ["Spyable", "yes"]],
        "SPY": [["Strength", "100"], ["Infiltrate", "yes"], ["Speed", "4"]]
    });
    body["types"] = json!({ "1": "PLANT", "2": "PLANT", "3": "PLANT", "4": "SPY" });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 2, "x": 1, "y": 1, "hp": 800},
        {"id": 2, "side": 1, "kind": 2, "x": 5, "y": 3, "hp": 800},
        {"id": 3, "side": 1, "kind": 2, "x": 5, "y": 1, "hp": 800},
        {"id": 4, "side": 0, "kind": 0, "x": 4, "y": 3, "hp": 100}
    ]);
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    assert!(session.battle.as_mut().unwrap().infiltrate(4, 2));
    let dark = |session: &BattleSession| [1, 2, 3].map(|id| session.structure_blacked_out(id));
    let mut steps = 0;
    for _ in 0..40 {
        handle(&mut session, &json!({"op": "step", "ticks": 1}));
        if dark(&session) == [Some(false), Some(true), Some(true)] {
            steps += 1;
        } else {
            assert_eq!(dark(&session), [Some(false); 3]);
        }
    }
    assert_eq!(steps, 5);
    assert_eq!(dark(&session), [Some(false); 3]);
}

#[test]
fn spy_blackout_in_a_campaign_turns_off_only_the_target_house_and_recovers() {
    for profile in ["ra2", "yuri"] {
        for (raw, frames) in [
            ("0", 0),
            ("1", 1),
            ("2", 2),
            ("6", 6),
            ("+6", 6),
            ("-2", 0),
            ("$6", 6),
            ("6h", 6),
            ("AH", 10),
            ("$FFFFFFFE", 0),
        ] {
            check_campaign_blackout(profile, raw, frames);
        }
    }
}

fn check_campaign_blackout(profile: &str, raw: &str, frames: u32) {
    let mut body = start_body();
    body["blocked"] = json!([]);
    body["profileId"] = json!(profile);
    body["campaign"] = json!(true);
    body["scenario"] = json!({
        "Basic":[["Player","Blue"]],
        "Houses":[["0","Blue"],["1","Amber"],["2","Gold"]],
        "Blue":[["Country","North"]],
        "Amber":[["Country","South"]],
        "Gold":[["Country","South"]]
    });
    body["rules"] = json!({
        "Countries":[["0","North"],["1","South"]],
        "North":[["Side","GDI"]],
        "South":[["Side","Nod"]],
        "General":[["SpyPowerBlackout",raw]],
        "BuildingTypes":[["0","PLANT"],["1","TOWER"]],
        "InfantryTypes":[["0","AGENT"]],
        "PLANT":[["Strength","800"],["Power","150"],["Spyable","yes"]],
        "TOWER":[["Strength","800"],["Powered","yes"],["Power","-50"]],
        "AGENT":[["Strength","100"],["Infiltrate","yes"],["Speed","4"]]
    });
    body["types"] = json!({"1":"PLANT","2":"PLANT","3":"TOWER","4":"PLANT","5":"TOWER","6":"AGENT","7":"PLANT"});
    body["owners"] =
        json!({"1":"Blue","2":"Amber","3":"Amber","4":"Gold","5":"Gold","6":"Blue","7":"Amber"});
    body["units"] = json!([
        {"id":1,"side":0,"kind":2,"x":1,"y":1,"hp":800},
        {"id":2,"side":1,"kind":2,"x":4,"y":3,"hp":800},
        {"id":3,"side":1,"kind":2,"x":4,"y":1,"hp":800},
        {"id":4,"side":1,"kind":2,"x":7,"y":1,"hp":800},
        {"id":5,"side":1,"kind":2,"x":7,"y":4,"hp":800},
        {"id":6,"side":0,"kind":0,"x":3,"y":3,"hp":100},
        {"id":7,"side":1,"kind":2,"x":1,"y":4,"hp":800}
    ]);
    let mut session = BattleSession::new();
    let open = handle(&mut session, &body);
    assert!(matches!(open, BattleResponse::State { .. }), "{open:?}");
    let amber = session.campaign_house_slot("Amber").unwrap();
    let check = |s: &BattleSession, remaining: u32| {
        let outage = remaining > 0;
        for id in [1, 4, 5] {
            assert_eq!(s.structure_blacked_out(id), Some(false));
        }
        for id in [2, 3, 7] {
            assert_eq!(s.structure_blacked_out(id), Some(outage));
        }
        assert_eq!(s.building_operational(3, false), Some(!outage));
        assert_eq!(s.structure_supplied(3, false), Some(!outage));
        assert_eq!(s.building_operational(5, false), Some(true));
        let mut timers = s.tactical_clocks().filter(|c| c.weapon.is_none());
        assert_eq!(
            timers.next().map(|c| (c.house, c.remaining)),
            outage.then_some((Some(amber), remaining))
        );
        assert!(timers.next().is_none());
    };
    session.step(1, &[]);
    check(&session, 0);
    assert!(session.contextual_order(&[6], 1).is_none());
    let order = session.contextual_order(&[6], 2).unwrap();
    assert!(matches!(order, Request::Infiltrate { id: 6, target: 2 }));
    assert!(matches!(
        session.dispatch(order),
        BattleResponse::State { .. }
    ));
    check(&session, 0);
    session.step(1, &[]);
    let cue = session.drain_infiltration_cues().next().unwrap();
    assert_eq!(cue.kind, InfiltrationKind::Power);
    assert_eq!(cue.victim_house, Some(amber));
    for remaining in (2..=frames).rev() {
        check(&session, remaining);
        session.step(1, &[]);
    }
    check(&session, 0);
}

#[test]
fn outages_restart_together_on_the_house_visit_not_on_a_grid_refresh() {
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &start_body()),
        BattleResponse::State { .. }
    ));
    let mut ai = opponent::Opponent::new(1000);
    let battle = session.battle.as_mut().unwrap();
    battle.set_campaign(true);
    let saved = battle.save_stamp();
    let sync = battle.sync_stamp();
    for frames in [6, 2, 6, 1, 6, 0, 2, 6] {
        session.factory.apply_power_blackout(frames);
        ai.apply_power_blackout(frames);
        battle.blackout_mission_house(7, 1, frames);
        let expected = if frames < 2 { 0 } else { frames };
        assert_eq!(session.factory.blackout_frames(), expected);
        assert_eq!(ai.blackout_frames(), expected);
        battle.begin_house_grid();
        battle.begin_house_grid();
        assert_eq!(
            battle.mission_blackouts().next(),
            (expected > 0).then_some((1, 7, expected))
        );
        assert_eq!(battle.save_stamp() != saved, expected > 0);
        assert_eq!(battle.sync_stamp() != sync, expected > 0);
        session.factory.decay_blackout();
        ai.decay_blackout();
        battle.advance_mission_blackouts();
        let next = if frames == 6 { 5 } else { 0 };
        assert_eq!(session.factory.blackout_frames(), next);
        assert_eq!(ai.blackout_frames(), next);
        assert_eq!(
            battle.mission_blackouts().next(),
            (next > 0).then_some((1, 7, next))
        );
    }
}

#[test]
fn foreign_defenses_draw_only_from_their_own_house_and_recover() {
    let mut body = start_body();
    body["blocked"] = json!([]);
    body["rules"] = json!({
        "BuildingTypes": [["0", "TOWER"], ["1", "PLANT"], ["2", "ZERO"]],
        "TOWER": [["Strength", "800"], ["Powered", "yes"], ["Power", "-50"]],
        "PLANT": [["Strength", "800"], ["Power", "100"]],
        "ZERO": [["Strength", "800"], ["Powered", "yes"], ["Power", "0"]]
    });
    body["types"] = json!({ "1": "ZERO", "2": "TOWER", "3": "PLANT", "4": "ZERO" });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 2, "x": 1, "y": 1, "hp": 800},
        {"id": 2, "side": 1, "kind": 2, "x": 4, "y": 1, "hp": 800},
        {"id": 3, "side": 1, "kind": 2, "x": 6, "y": 4, "hp": 800},
        {"id": 4, "side": 1, "kind": 2, "x": 7, "y": 1, "hp": 800}
    ]);
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    session.opponents.clear();
    let b = session.battle.as_mut().unwrap();
    b.set_campaign(true);
    b.assign_mission_house(2, 11);
    b.assign_mission_house(3, 12);
    b.assign_mission_house(4, 11);
    let check = |s: &mut BattleSession, on| {
        s.step(1, &[]);
        let b = s.battle.as_ref().unwrap();
        assert_eq!(b.building_operational(2, false), Some(on));
        assert_eq!(b.building_operational(4, false), Some(true));
    };
    check(&mut session, false);
    let b = session.battle.as_mut().unwrap();
    b.assign_mission_house(3, 11);
    b.scenario_damage(6, 4, 400);
    check(&mut session, true);
    session.battle.as_mut().unwrap().scenario_damage(6, 4, 1);
    check(&mut session, false);
}

#[test]
fn buildup_and_structure_size_respect_visibility() {
    let mut session = BattleSession::new();
    let mut body = start_body();
    body["shroud"] = json!(true);
    body["blocked"] = json!([]);
    body["rules"] = json!({
        "BuildingTypes": [["0", "CUSTB"]],
        "VehicleTypes": [["0", "HTK"]],
        "CUSTB": [
            ["Strength", "800"],
            ["Sight", "4"],
            ["Foundation", "2x2"]
        ],
        "HTK": [
            ["Strength", "300"],
            ["Speed", "6"],
            ["Sight", "6"]
        ]
    });
    body["types"] = json!({ "1": "CUSTB", "2": "CUSTB", "3": "HTK" });
    body["units"] = json!([
        {"id": 1, "side": 0, "kind": 2, "x": 1, "y": 1, "hp": 800, "sight": 2},
        {"id": 2, "side": 1, "kind": 2, "x": 6, "y": 4, "hp": 800},
        {"id": 3, "side": 0, "kind": 1, "x": 0, "y": 0, "hp": 240, "sight": 1}
    ]);
    let started = handle(&mut session, &body);
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "expected start state, got {started:?}"
    );

    // Friendly footprint is visible; preset building has no buildup window.
    assert_eq!(session.structure_size(1), Some((2, 2)));
    assert!(session.buildup(1).is_none());
    assert!(session.battle.as_mut().unwrap().begin_buildup(1, 54));
    assert_eq!(session.buildup(1), Some((0, 54)));
    assert_eq!(session.building_operational(1, false), Some(false));
    assert_eq!(
        session.battle.as_ref().unwrap().buildup(1),
        Some((0, 54)),
        "match mirrors sim buildup for a visible ally"
    );

    // Enemy in unexplored fog: sim may hold size / buildup; match withholds.
    assert!(session.battle.as_mut().unwrap().begin_buildup(2, 54));
    assert_eq!(
        session.battle.as_ref().unwrap().structure_size(2),
        Some((2, 2)),
        "sim retains fog enemy footprint"
    );
    assert_eq!(
        session.battle.as_ref().unwrap().buildup(2),
        Some((0, 54)),
        "sim retains fog enemy buildup"
    );
    // It is missing in the list of structures to draw while it goes up.
    let _ = session.snapshot_visible(Vec::new(), Vec::new());
    session.visit_shrouded_art(|_, _, _, _| true, |_, u, _| assert_ne!(u.id, 2));
    assert_eq!(session.structure_size(2), None);
    assert_eq!(session.buildup(2), None);
    assert_eq!(session.building_operational(2, false), None);

    // Non-structure / missing id stay None on the session surface.
    assert_eq!(session.structure_size(3), None);
    assert_eq!(session.buildup(3), None);
    assert_eq!(session.structure_size(99), None);
    assert_eq!(session.buildup(99), None);
}

fn opening_spot_fixture(profile: &str) -> serde_json::Value {
    json!({
        "op": "start", "profileId": profile, "width": 12, "height": 12, "blocked": [],
        "rules": rules_sections(),
        "skirmishSeats": [
            {"side": 0, "team": 0, "cpu": 0},
            {"side": 1, "team": 0, "cpu": 1}
        ],
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100, "typeId": "E1"},
            {"id": 2, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100, "typeId": "E1"},
            {"id": 3, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100, "typeId": "E1"},
            {"id": 4, "side": 1, "kind": 1, "x": 10, "y": 10, "hp": 240, "typeId": "HTK"}
        ]
    })
}

fn open_spot_fixture(session: &mut BattleSession, data: &serde_json::Value) -> BattleResponse {
    session.start_native(
        serde_json::from_value(data.clone()).unwrap(),
        NativeOpening {
            playable: vec![true; 144],
            ground_levels: vec![0; 144],
            facings: &HashMap::new(),
            terrain: Vec::new(),
            overlays: Vec::new(),
            smudges: Vec::new(),
            ramps: Vec::new(),
            terrain_objects: Vec::new(),
            bridges: Vec::new(),
        },
    )
}

fn escort_fixture(profile: &str) -> serde_json::Value {
    let mut body = opening_spot_fixture(profile);
    body["infantrySpots"] = json!([[1, 2], [2, 3], [3, 4]]);
    body["openingEscorts"] = json!([1, 4]);
    body["rules"]["General"] = json!([["BaseUnit", "MobileYard"]]);
    body["rules"]["SpecialFlags"] = json!([["InitialVeteran", "yes"]]);
    body["rules"]["VehicleTypes"] = json!([["0", "HTK"], ["1", "MobileYard"]]);
    body["rules"]["MobileYard"] = json!([["Strength", "900"], ["Speed", "4"]]);
    body["units"].as_array_mut().unwrap().push(json!({
        "id": 5, "side": 1, "kind": 1, "x": 9, "y": 9, "hp": 240, "typeId": "MobileYard"
    }));
    body
}

#[test]
fn opening_escorts_bind_house_watch_and_scenario_rank_only_to_purchases() {
    use rera21_sim::battle::RecruitMission;
    let mut session = BattleSession::new();
    for profile in ["ra2", "yuri"] {
        for start in [open_spot_fixture, handle] {
            let mut body = escort_fixture(profile);
            assert!(matches!(
                start(&mut session, &body),
                BattleResponse::State { .. }
            ));
            let battle = session.battle.as_ref().unwrap();
            assert!(battle.inventory_mission(1) == Some(RecruitMission::Guard));
            assert!(battle.inventory_mission(4) == Some(RecruitMission::AreaGuard));
            assert!(battle.inventory_mission(5) == Some(RecruitMission::Guard));
            assert_eq!(
                [1, 2, 3, 4, 5].map(|id| session.unit_rank(id)),
                [1, 0, 0, 1, 0]
            );

            body["online"] = json!(true);
            body["skirmishSeats"][1]["cpu"] = json!(0);
            body["rules"]["General"] =
                json!([["BaseUnit", "MobileYard"], ["InitialVeteran", "yes"]]);
            body["rules"]
                .as_object_mut()
                .unwrap()
                .remove("SpecialFlags");
            assert!(matches!(
                start(&mut session, &body),
                BattleResponse::State { .. }
            ));
            assert!(
                session.battle.as_ref().unwrap().inventory_mission(4)
                    == Some(RecruitMission::Guard)
            );
            assert_eq!([1, 4].map(|id| session.unit_rank(id)), [0, 0]);
        }
    }
}

#[test]
fn opening_escorts_do_not_infer_purchases_from_the_roster() {
    use rera21_sim::battle::RecruitMission;
    let mut session = BattleSession::new();
    let mut body = escort_fixture("ra2");
    body.as_object_mut().unwrap().remove("openingEscorts");
    let mut rng = rera21_sim::time::ScenarioRng::new(91);
    let window: Vec<_> = rng.window().collect();
    let check = rng.range(0..=u32::from(u16::MAX));
    for state in [
        None,
        Some(json!({"window": window, "reports": [[1,1],[2,2],[3,3],[4,4],[5,5]], "check": check})),
    ] {
        if let Some(state) = state {
            body["openingState"] = state;
        }
        assert!(matches!(
            handle(&mut session, &body),
            BattleResponse::State { .. }
        ));
        assert_eq!([1, 2, 3, 4, 5].map(|id| session.unit_rank(id)), [0; 5]);
        assert!(
            session.battle.as_ref().unwrap().inventory_mission(4) == Some(RecruitMission::Guard)
        );
    }
}

#[test]
fn opening_escorts_reject_invalid_ids_without_replacing_the_session() {
    let mut session = BattleSession::new();
    let body = escort_fixture("yuri");
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    let original = session.save_stamp().unwrap();
    for ids in [json!([1, 1]), json!([1, 99]), json!([4, 5])] {
        let mut bad = body.clone();
        bad["openingEscorts"] = ids;
        assert_eq!(
            handle(&mut session, &bad),
            BattleResponse::error("invalid_request")
        );
        assert_eq!(session.save_stamp(), Some(original));
    }
    let mut bad = body;
    bad["rules"]["HTK"]
        .as_array_mut()
        .unwrap()
        .push(json!(["AllowedToStartInMultiplayer", "no"]));
    assert_eq!(
        handle(&mut session, &bad),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(session.save_stamp(), Some(original));
}

#[test]
fn opening_native_spots_accept_only_three_same_side_infantry() {
    let mut session = BattleSession::new();
    for profile in ["ra2", "yuri"] {
        let mut body = opening_spot_fixture(profile);
        assert_eq!(
            handle(&mut session, &body),
            BattleResponse::error("invalid_layout")
        );
        let BattleResponse::State { units, .. } = open_spot_fixture(&mut session, &body) else {
            panic!("three infantry in distinct spots should start");
        };
        assert_eq!(units.len(), 4);
        assert_eq!(units[0].hp, 125);
        assert_eq!(units[3].hp, 300);
        let mut spots = [1, 2, 3].map(|id| session.infantry_sub_cell(id).unwrap());
        spots.sort_unstable();
        assert_eq!(spots, [2, 3, 4]);
        assert_eq!(session.infantry_sub_cell(4), None);
        let mut bad = body.clone();
        bad["units"][1]["side"] = json!(1);
        assert_eq!(
            open_spot_fixture(&mut session, &bad),
            BattleResponse::error("invalid_layout")
        );
        bad = body.clone();
        bad["units"][1]["kind"] = json!(1);
        bad["units"][1]["typeId"] = json!("HTK");
        assert_eq!(
            open_spot_fixture(&mut session, &bad),
            BattleResponse::error("invalid_layout")
        );
        let mut fourth = body["units"][0].clone();
        fourth["id"] = json!(5);
        body["units"].as_array_mut().unwrap().push(fourth);
        assert_eq!(
            open_spot_fixture(&mut session, &body),
            BattleResponse::error("invalid_layout")
        );
    }
}

#[test]
fn native_infantry_reserve_three_independent_spots_on_each_bridge_layer() {
    for (profile, campaign) in [("ra2", true), ("yuri", false)] {
        for overlay in [25, 83] {
            let request = || {
                let mut req: StartRequest =
                    serde_json::from_value(opening_spot_fixture(profile)).unwrap();
                req.campaign = campaign;
                if campaign {
                    req.skirmish_seats.clear();
                }
                req.bridge_units = vec![1, 2, 3];
                req.infantry_spots = vec![(1, 4), (2, 2), (3, 3)];
                req
            };
            let mut session = BattleSession::new();
            let start = |session: &mut BattleSession, request| {
                session.start_native(
                    request,
                    NativeOpening {
                        playable: vec![true; 144],
                        ground_levels: vec![0; 144],
                        facings: &HashMap::new(),
                        terrain: Vec::new(),
                        overlays: Vec::new(),
                        smudges: Vec::new(),
                        ramps: Vec::new(),
                        terrain_objects: Vec::new(),
                        bridges: vec![(2, 2, overlay, 100)],
                    },
                )
            };
            let mut req = request();
            let mut fourth = req.units[0].clone();
            fourth.id = 5;
            req.units.push(fourth.clone());
            req.bridge_units.push(5);
            assert_eq!(
                start(&mut session, req),
                BattleResponse::error("invalid_layout")
            );
            let mut req = request();
            if overlay == 25 {
                // A soldier in the underpass can use the same sub-cell.
                req.units.push(fourth);
                req.infantry_spots.push((5, 4));
            }
            let response = start(&mut session, req);
            assert!(
                matches!(response, BattleResponse::State { .. }),
                "{response:?}"
            );
            let battle = session.battle.as_ref().unwrap();
            for (id, spot) in [(1, 4), (2, 2), (3, 3)] {
                assert!(battle.unit_on_bridge(id));
                assert_eq!(session.infantry_sub_cell(id), Some(spot));
            }
            if overlay == 25 {
                assert!(!battle.unit_on_bridge(5));
                assert_eq!(session.infantry_sub_cell(5), Some(4));
            }
        }
    }
}

#[test]
fn opening_planned_spots_are_shared_by_native_and_wire_starts() {
    let mut session = BattleSession::new();
    for profile in ["ra2", "yuri"] {
        let mut planned = opening_spot_fixture(profile);
        planned["infantrySpots"] = json!([[3, 4], [2, 2], [1, 3]]);
        for start in [open_spot_fixture, handle] {
            assert!(matches!(
                start(&mut session, &planned),
                BattleResponse::State { .. }
            ));
            let spots = |s: &BattleSession| [1, 2, 3].map(|id| s.infantry_sub_cell(id).unwrap());
            assert_eq!(spots(&session), [3, 2, 4]);
            for invalid in [
                json!([[1, 2], [2, 2], [3, 4]]),
                json!([[1, 3], [2, 2], [3, 4], [1, 4]]),
                json!([[1, 3], [2, 2], [3, 4], [4, 4]]),
                json!([[1, 3], [2, 2], [3, 4], [99, 4]]),
                json!([[1, 0], [2, 2], [3, 4]]),
                json!([[1, 3], [2, 2], [3, 5]]),
            ] {
                let mut bad = planned.clone();
                bad["infantrySpots"] = invalid;
                assert_eq!(
                    start(&mut session, &bad),
                    BattleResponse::error("invalid_layout")
                );
                assert_eq!(spots(&session), [3, 2, 4]);
            }
            let mut neutral = planned.clone();
            neutral["units"].as_array_mut().unwrap().push(json!({
                "id": 5, "side": SIDE_NEUTRAL, "kind": 0, "x": 5, "y": 4, "hp": 100, "typeId": "E1"
            }));
            neutral["owners"] = json!({"5":"Neutral"});
            neutral["infantrySpots"]
                .as_array_mut()
                .unwrap()
                .push(json!([5, 1]));
            assert!(matches!(
                start(&mut session, &neutral),
                BattleResponse::State { .. }
            ));
            assert_eq!(session.infantry_sub_cell(5), Some(0));
            assert_eq!(spots(&session), [3, 2, 4]);
            let mut bad = planned.clone();
            bad["units"][1]["side"] = json!(1);
            assert_eq!(
                start(&mut session, &bad),
                BattleResponse::error("invalid_layout")
            );
        }
    }
}

#[test]
fn start_native_rejects_bad_masks_without_mutating_session() {
    let mut session = BattleSession::new();
    let prior = handle(&mut session, &start_body());
    assert!(
        matches!(prior, BattleResponse::State { tick: 0, .. }),
        "expected prior start, got {prior:?}"
    );
    let prior_tick = session.battle.as_ref().unwrap().tick_count();

    let req: StartRequest = serde_json::from_value(json!({
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [],
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100}
        ]
    }))
    .expect("typed start");
    let empty_facings = HashMap::new();
    let rejected = session.start_native(
        req,
        NativeOpening {
            playable: vec![true; 47],
            ground_levels: vec![0; 48],
            facings: &empty_facings,
            terrain: Vec::new(),
            overlays: Vec::new(),
            smudges: Vec::new(),
            ramps: Vec::new(),
            terrain_objects: Vec::new(),
            bridges: Vec::new(),
        },
    );
    assert!(
        matches!(rejected, BattleResponse::Error { .. }),
        "wrong playable length must reject, got {rejected:?}"
    );
    assert_eq!(
        session.battle.as_ref().unwrap().tick_count(),
        prior_tick,
        "failed native start must keep the prior session"
    );

    let req: StartRequest = serde_json::from_value(json!({
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [],
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100}
        ]
    }))
    .expect("typed start");
    let rejected_levels = session.start_native(
        req,
        NativeOpening {
            playable: vec![true; 48],
            ground_levels: vec![0; 47],
            facings: &empty_facings,
            terrain: Vec::new(),
            overlays: Vec::new(),
            smudges: Vec::new(),
            ramps: Vec::new(),
            terrain_objects: Vec::new(),
            bridges: Vec::new(),
        },
    );
    assert!(
        matches!(rejected_levels, BattleResponse::Error { .. }),
        "wrong ground length must reject, got {rejected_levels:?}"
    );
    assert_eq!(session.battle.as_ref().unwrap().tick_count(), prior_tick);
}

/// Real native t0: E/W seeds before CreateTeam ForceFacing; ROT0 snap + slow turn.
#[test]
fn native_opening_t0_non_north_force_facing_ew_asymmetric() {
    let body = json!({
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [],
        "campaign": true,
        "shroud": true,
        "rules": {
            "InfantryTypes": [["0", "E1"]],
            "VehicleTypes": [["0", "MTNK"]],
            "E1": [
                ["Strength", "125"],
                ["Sight", "4"],
                ["Primary", "M60"]
            ],
            "MTNK": [
                ["Strength", "300"],
                ["Sight", "4"],
                ["Turret", "yes"],
                ["ROT", "5"],
                ["Primary", "105mm"]
            ],
            "M60": [
                ["Damage", "15"],
                ["Range", "4"],
                ["ROF", "20"],
                ["Projectile", "Bullet"]
            ],
            "105mm": [
                ["Damage", "40"],
                ["Range", "5"],
                ["ROF", "50"],
                ["Projectile", "Bullet"]
            ],
            "Bullet": [["AG", "yes"]]
        },
        "types": { "1": "E1", "2": "MTNK", "3": "MTNK" },
        "owners": { "1": "Greece", "2": "Greece", "3": "Soviets" },
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100, "sight": 3},
            {"id": 2, "side": 0, "kind": 1, "x": 2, "y": 1, "hp": 240, "sight": 3},
            {"id": 3, "side": 1, "kind": 1, "x": 7, "y": 5, "hp": 240}
        ],
        "scenario": {
            "Basic": [["Player", "Greece"]],
            "Greece": [["Country", "Greeks"], ["Allies", "Greece"]],
            "Soviets": [["Country", "Russians"], ["Allies", "Soviets"]],
            "Houses": [["0", "Greece"], ["1", "Soviets"]],
            "ScriptTypes": [["0", "scFace"]],
            "scFace": [["0", "42,2"]],
            "TaskForces": [["0", "tfFace"]],
            "tfFace": [["0", "1,E1"], ["1", "1,MTNK"]],
            "TeamTypes": [["0", "teamFace"]],
            "teamFace": [
                ["House", "Greece"],
                ["TaskForce", "tfFace"],
                ["Script", "scFace"],
                ["Full", "yes"]
            ],
            "Tags": [["tagFace", "0,Face,faceTrig"]],
            "Triggers": [["faceTrig", "Greece,<none>,Face,0,1,1,1,0"]],
            "Events": [["faceTrig", "1,8,0,0"]],
            "Actions": [["faceTrig", "1,4,0,teamFace,0,0,0,0,A"]]
        }
    });
    let req: StartRequest = serde_json::from_value(body.clone()).expect("native campaign start");

    let mut facings = HashMap::new();
    // raw 64 = east, raw 192 = west (map-forward owned in sim).
    facings.insert(1, 64u8);
    facings.insert(2, 192u8);
    facings.insert(3, 64u8);

    let mut session = BattleSession::new();
    let opening = NativeOpening {
        playable: vec![true; 48],
        ground_levels: vec![1; 48],
        facings: &facings,
        terrain: Vec::new(),
        overlays: Vec::new(),
        smudges: Vec::new(),
        ramps: Vec::new(),
        terrain_objects: Vec::new(),
        bridges: Vec::new(),
    };
    let started = session.start_native(req, opening.clone());
    assert!(
        matches!(started, BattleResponse::State { tick: 0, .. }),
        "expected tick-0 state, got {started:?}"
    );

    // Fog enemy: CreateTeam is Greece-only; seed still applied, session withholds yaw.
    assert_eq!(session.turret_yaw32(3), None);
    assert_eq!(
        session.battle.as_ref().unwrap().turret_yaw32(3),
        Some(270 * 32),
        "native opening must seed fog enemy east (raw 64) before scripts"
    );

    // A turret can track independently between recruitment and the first line.
    // Run the same opening without the trigger to isolate that movement.
    let mut control = BattleSession::new();
    let mut baseline = body;
    baseline["scenario"]["Triggers"] = json!([]);
    let baseline = serde_json::from_value(baseline).expect("control opening");
    let result = control.start_native(baseline, opening);
    assert!(matches!(result, BattleResponse::State { tick: 0, .. }));
    control.step(2, &[]);
    assert_eq!(control.scripted_body_yaw32(2), None);

    assert_eq!(session.scripted_body_yaw32(2), None, "just recruited");
    assert_eq!(session.turret_yaw32(2), Some(90 * 32));
    session.step(1, &[]);
    assert_eq!(
        session.scripted_body_yaw32(2),
        None,
        "regroup before ForceFacing"
    );
    session.step(1, &[]);

    // ROT 0 infantry: seed already east → ForceFacing east is same-dir (no scripted overlay).
    // If seeds had run after scripts (or never), ForceFacing from north would set scripted.
    assert_eq!(
        session.scripted_body_yaw32(1),
        None,
        "t0 east seed must land before ForceFacing so same-dir skips scripted"
    );

    // Slow vehicle: seed west (raw 192 → 90°), ForceFacing east → scripted turn at seed yaw.
    assert_eq!(
        session.scripted_body_yaw32(2),
        Some(90 * 32),
        "west-seeded slow vehicle starts the east turn still at west yaw"
    );
    assert!(!session.battle.as_ref().unwrap().body_turn_idle(2));
    assert_eq!(
        session.turret_yaw32(2),
        control.turret_yaw32(2),
        "ForceFacing must not overwrite the independently tracking barrel"
    );

    // JSON start ABI unchanged: dispatch Start still works without NativeOpening.
    let json_started = handle(&mut session, &start_body());
    assert!(
        matches!(json_started, BattleResponse::State { .. }),
        "JSON Start path must remain intact, got {json_started:?}"
    );
}

#[test]
fn set_playable_rejects_before_start_wrong_len_and_after_tick0() {
    let mut session = BattleSession::new();
    assert!(!session.set_playable(vec![true; 48]));

    let started = handle(&mut session, &start_body());
    assert!(
        matches!(started, BattleResponse::State { tick: 0, .. }),
        "expected tick-0 state, got {started:?}"
    );
    // start_body is 8×6 → 48 cells.
    assert!(!session.set_playable(vec![true; 47]));
    assert!(!session.set_playable(vec![true; 49]));
    assert!(!session.set_playable(Vec::new()));
    assert!(session.set_playable(vec![true; 48]));
    assert!(session.set_playable(vec![false; 48]));

    let stepped = handle(&mut session, &json!({"op": "step", "ticks": 1}));
    assert!(
        matches!(stepped, BattleResponse::State { tick: 1, .. }),
        "expected tick 1, got {stepped:?}"
    );
    assert!(!session.set_playable(vec![true; 48]));

    let restarted = handle(&mut session, &start_body());
    assert!(
        matches!(restarted, BattleResponse::State { tick: 0, .. }),
        "expected restart tick 0, got {restarted:?}"
    );
    assert!(session.set_playable(vec![true; 48]));
}

#[test]
fn set_ground_levels_rejects_before_start_and_wrong_len() {
    let mut session = BattleSession::new();
    // No live battle yet.
    assert!(!session.set_ground_levels(vec![0; 48]));

    let started = handle(&mut session, &start_body());
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "expected start state, got {started:?}"
    );
    // start_body is 8×6 → 48 cells; wrong length must be refused.
    assert!(!session.set_ground_levels(vec![0; 47]));
    assert!(!session.set_ground_levels(vec![0; 49]));
    assert!(!session.set_ground_levels(Vec::new()));
    assert!(session.set_ground_levels(vec![2; 48]));
}

#[test]
fn set_map_ore_rejects_before_start_and_illegal_rows() {
    let mut session = BattleSession::new();
    assert!(!session.set_map_ore(&[[0, 0, 0, 1]]));

    let started = handle(&mut session, &start_body());
    assert!(
        matches!(started, BattleResponse::State { tick: 0, .. }),
        "expected tick-0 state, got {started:?}"
    );

    // data=0 is a valid live frame (clear-only stock).
    assert!(session.set_map_ore(&[[0, 0, 0, 1]]));
    // Empty bind is valid and replaces the prior map layer.
    assert!(session.set_map_ore(&[]));
    assert!(session.set_map_ore(&[[1, 1, 0, 1], [2, 2, 255, 65535]]));

    // Illegal rows: whole batch fails with no harvest write.
    assert!(!session.set_map_ore(&[[0, 0, -1, 1]]));
    assert!(!session.set_map_ore(&[[0, 0, 256, 1]]));
    assert!(!session.set_map_ore(&[[0, 0, 0, 0]]));
    assert!(!session.set_map_ore(&[[0, 0, 0, 65536]]));
    assert!(!session.set_map_ore(&[[-1, 0, 0, 1]]));
    assert!(!session.set_map_ore(&[[8, 0, 0, 1]]));
    assert!(!session.set_map_ore(&[[0, 6, 0, 1]]));
    // Duplicate coordinates are ambiguous even when values match.
    assert!(!session.set_map_ore(&[[1, 1, 0, 1], [1, 1, 0, 1]]));
    assert!(!session.set_map_ore(&[[1, 1, 0, 1], [1, 1, 2, 9]]));
    // Mixed good + bad must not apply the good half.
    assert!(!session.set_map_ore(&[[3, 3, 1, 10], [0, 0, 999, 10]]));
    // Prior successful bind still accepts a clean re-bind at tick 0.
    assert!(session.set_map_ore(&[[3, 3, 1, 10]]));
}

#[test]
fn set_map_ore_requires_tick_zero_and_restart_clears_gate() {
    let mut session = BattleSession::new();
    let started = handle(&mut session, &start_body());
    assert!(
        matches!(started, BattleResponse::State { tick: 0, .. }),
        "expected tick-0 state, got {started:?}"
    );
    assert!(session.set_map_ore(&[[4, 4, 2, 20]]));

    let stepped = handle(&mut session, &json!({"op": "step", "ticks": 1}));
    assert!(
        matches!(stepped, BattleResponse::State { tick: 1, .. }),
        "expected tick 1, got {stepped:?}"
    );
    assert!(!session.set_map_ore(&[[4, 4, 2, 20]]));

    let restarted = handle(&mut session, &start_body());
    assert!(
        matches!(restarted, BattleResponse::State { tick: 0, .. }),
        "expected restart tick 0, got {restarted:?}"
    );
    assert!(session.set_map_ore(&[[4, 4, 2, 20]]));
}

#[test]
fn drain_ore_updates_is_empty_until_gather_and_proxies() {
    let mut session = BattleSession::new();
    let mut n = 0;
    session.drain_ore_updates(|_, _, _| n += 1);
    assert_eq!(n, 0);

    let started = handle(&mut session, &start_body());
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "expected start state, got {started:?}"
    );
    assert!(session.set_map_ore(&[[2, 2, 3, 15]]));
    // Binding itself does not publish draw updates.
    session.drain_ore_updates(|_, _, _| n += 1);
    assert_eq!(n, 0);

    // Second drain stays empty (proxy clears the queue).
    session.drain_ore_updates(|_, _, _| n += 1);
    assert_eq!(n, 0);
}

#[test]
fn explored_cell_full_map_edges_and_shroud() {
    let idle = BattleSession::new();
    assert!(!idle.explored_cell(0, 0));
    assert!(!idle.explored_cell(-1, 0));

    // No shroud: every in-map cell is explored; edges true; OOB false.
    let mut clear = BattleSession::new();
    let started = handle(&mut clear, &start_body());
    assert!(
        matches!(started, BattleResponse::State { vision: None, .. }),
        "expected shroud-off start, got {started:?}"
    );
    assert!(clear.explored_cell(0, 0));
    assert!(clear.explored_cell(7, 0));
    assert!(clear.explored_cell(0, 5));
    assert!(clear.explored_cell(7, 5));
    assert!(clear.explored_cell(3, 3));
    assert!(!clear.explored_cell(-1, 0));
    assert!(!clear.explored_cell(0, -1));
    assert!(!clear.explored_cell(8, 0));
    assert!(!clear.explored_cell(0, 6));

    // Shroud on: sight-1 at (2,2) lights the disk; far / edge fog stays dark.
    let mut fog = BattleSession::new();
    let fog_started = handle(
        &mut fog,
        &json!({
            "op": "start",
            "profileId": "ra2",
            "shroud": true,
            "width": 12,
            "height": 10,
            "blocked": [],
            "units": [
                {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100, "sight": 1},
                {"id": 2, "side": 1, "kind": 0, "x": 11, "y": 9, "hp": 100}
            ]
        }),
    );
    assert!(
        matches!(
            fog_started,
            BattleResponse::State {
                vision: Some(_),
                ..
            }
        ),
        "expected shroud start, got {fog_started:?}"
    );
    assert!(fog.explored_cell(2, 2));
    assert!(fog.explored_cell(3, 2));
    assert!(!fog.explored_cell(10, 8));
    assert!(!fog.explored_cell(11, 9));
    assert!(!fog.explored_cell(0, 0));
    assert!(!fog.explored_cell(-1, 2));
    assert!(!fog.explored_cell(12, 2));
}

#[test]
fn place_unexplored_footprint_keeps_ready_and_defers_to_not_ready() {
    let place_start = json!({
        "op": "start",
        "profileId": "ra2",
        "shroud": true,
        "width": 12,
        "height": 10,
        "blocked": [],
        "faction": 0,
        "rules": {
            "BuildingTypes": [["0", "GACNST"], ["1", "GAPOWR"]],
            "GACNST": [
                ["Strength", "1000"],
                ["Cost", "5000"],
                ["Power", "0"],
                ["Factory", "BuildingType"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "-1"],
                ["Sight", "5"]
            ],
            "GAPOWR": [
                ["Strength", "750"],
                ["Cost", "1"],
                ["Power", "200"],
                ["Prerequisite", "GACNST"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "1"],
                ["Sight", "1"],
                ["BuildCat", "Power"],
                ["Foundation", "2x2"]
            ]
        },
        "types": { "1": "GACNST" },
        "units": [
            {"id": 1, "side": 0, "kind": 2, "x": 2, "y": 2, "hp": 800},
            {"id": 2, "side": 1, "kind": 1, "x": 11, "y": 9, "hp": 240}
        ]
    });

    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &place_start),
        BattleResponse::State { .. }
    ));

    // Empty queue still wins over shroud (typed / untyped).
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "place", "x": 10, "y": 8, "typeId": "GAPOWR"})
        ),
        BattleResponse::error("empty_queue")
    );
    assert_eq!(
        handle(&mut session, &json!({"op": "place", "x": 10, "y": 8})),
        BattleResponse::error("empty_queue")
    );

    assert!(matches!(
        handle(&mut session, &json!({"op": "build", "typeId": "GAPOWR"})),
        BattleResponse::State { .. }
    ));
    // In-progress head: not_ready beats shroud cannot_place.
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "place", "x": 10, "y": 8, "typeId": "GAPOWR"})
        ),
        BattleResponse::error("not_ready")
    );
    assert_eq!(
        handle(&mut session, &json!({"op": "place", "x": 10, "y": 8})),
        BattleResponse::error("not_ready")
    );

    // Cost 1 → 15 ticks; two steps of 8 finish the job.
    handle(&mut session, &json!({"op": "step", "ticks": 8}));
    let ready = handle(&mut session, &json!({"op": "step", "ticks": 8}));
    let BattleResponse::State {
        current: Some(current),
        ..
    } = &ready
    else {
        panic!("expected ready current, got {ready:?}");
    };
    assert!(current.ready);
    assert_eq!(current.type_id, "GAPOWR");
    assert_eq!((current.w, current.h), (2, 2));
    assert!(!session.explored_cell(10, 8));
    assert!(!session.explored_cell(11, 9));

    // Typed and untyped place on a shrouded 2×2 pad both reject without consuming.
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "place", "x": 10, "y": 8, "typeId": "GAPOWR"})
        ),
        BattleResponse::error("cannot_place")
    );
    assert_eq!(
        handle(&mut session, &json!({"op": "place", "x": 10, "y": 8})),
        BattleResponse::error("cannot_place")
    );
    let kept = handle(&mut session, &json!({"op": "state"}));
    let BattleResponse::State {
        current: Some(kept_current),
        queues: Some(queues),
        ..
    } = &kept
    else {
        panic!("expected retained ready queue, got {kept:?}");
    };
    assert!(kept_current.ready);
    assert_eq!(kept_current.type_id, "GAPOWR");
    assert_eq!(queues.len(), 1);
    assert_eq!(queues[0].head.type_id, "GAPOWR");
    assert!(queues[0].head.ready);

    // The pad extends five cells from the yard anchor. Both columns are explored.
    assert!(session.explored_cell(6, 2));
    assert!(session.explored_cell(7, 3));
    let placed = handle(
        &mut session,
        &json!({"op": "place", "x": 6, "y": 2, "typeId": "GAPOWR"}),
    );
    let BattleResponse::State { current, .. } = &placed else {
        panic!("expected successful place, got {placed:?}");
    };
    assert!(current.is_none());
}

fn delivery_place_start() -> serde_json::Value {
    json!({
        "op": "start",
        "profileId": "ra2",
        "width": 12,
        "height": 10,
        "blocked": [],
        "faction": 0,
        "rules": {
            "BuildingTypes": [["0", "GACNST"], ["1", "GAPOWR"]],
            "GACNST": [
                ["Strength", "1000"],
                ["Cost", "5000"],
                ["Power", "0"],
                ["Factory", "BuildingType"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "-1"],
                ["Sight", "4"]
            ],
            "GAPOWR": [
                ["Strength", "750"],
                ["Cost", "1"],
                ["Power", "200"],
                ["Prerequisite", "GACNST"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "1"],
                ["Sight", "1"],
                ["BuildCat", "Power"],
                ["Foundation", "2x2"]
            ]
        },
        "types": { "1": "GACNST" },
        "units": [
            {"id": 1, "side": 0, "kind": 2, "x": 2, "y": 2, "hp": 800},
            {"id": 2, "side": 1, "kind": 1, "x": 11, "y": 9, "hp": 240}
        ]
    })
}

#[test]
fn yard_sight_does_not_extend_from_each_cell_of_its_foundation() {
    let mut body = delivery_place_start();
    body["shroud"] = json!(true);
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    // Sight 4 from (2,2) reaches the near edge of a 2x2 pad but not the far one.
    assert!(session.explored_cell(6, 2));
    assert!(!session.explored_cell(7, 3));
    assert!(!session.placement_explored(6, 2, 2, 2));
    assert!(session.placement_explored(0, 2, 2, 2));
}

#[test]
fn satellite_loss_restores_only_the_yard_observer_on_flat_ground() {
    let mut body = delivery_place_start();
    body["shroud"] = json!(true);
    body["width"] = json!(48);
    body["height"] = json!(48);
    body["rules"]["GACNST"][6] = json!(["Sight", "8"]);
    body["units"][0]["x"] = json!(20);
    body["units"][0]["y"] = json!(20);
    body["units"][1]["x"] = json!(43);
    body["units"][1]["y"] = json!(43);
    body["rules"]["GAPOWR"]
        .as_array_mut()
        .unwrap()
        .push(json!(["SpySat", "yes"]));
    body["types"]["3"] = json!("GAPOWR");
    body["units"].as_array_mut().unwrap().push(json!(
        {"id":3, "side":0, "kind":2, "x":4, "y":4, "hp":750}
    ));
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    assert!(session.explored_cell(44, 44));
    let sold = handle(&mut session, &json!({"op":"sell", "id":3}));
    assert!(matches!(sold, BattleResponse::State { .. }));
    for _ in 0..2 {
        for layer in [
            session.vision.as_ref().unwrap(),
            &session.screen_sight.as_ref().unwrap().plane,
        ] {
            for (dy, reach) in [8, 8, 7, 7, 6, 6, 5, 3, 1].into_iter().enumerate() {
                let y = 20 + dy as i32;
                assert!(layer.is_explored(20 + reach, y));
                assert!(!layer.is_explored(21 + reach, y));
            }
            assert!(!layer.is_explored(20, 29));
            assert!(!layer.is_explored(44, 44));
        }
        session.refresh_session_vision();
    }
}

#[test]
fn satellite_build_reveals_both_planes_only_after_buildup_and_sell_resets() {
    let mut session = BattleSession::new();
    let mut body = delivery_place_start();
    body["shroud"] = json!(true);
    body["rules"]["GACNST"][6] = json!(["Sight", "8"]);
    body["rules"]["General"] = json!([["BuildupTime", "0.01"]]);
    let site = body["rules"]["GAPOWR"].as_array_mut().unwrap();
    site[2] = json!(["Power", "-100"]);
    site.extend([
        json!(["SpySat", "yes"]),
        json!(["Radar", "yes"]),
        json!(["Powered", "yes"]),
    ]);
    let verify = |session: &mut BattleSession, revealed: bool| {
        assert_eq!(session.explored_cell(11, 9), revealed);
        assert_eq!(
            session
                .screen_sight
                .as_ref()
                .unwrap()
                .plane
                .is_explored(11, 9),
            revealed
        );
        assert!(session.explored_cell(2, 2));
        assert_eq!(session.local_radar_online(), Some(false));
        let BattleResponse::State { units, .. } = handle(session, &json!({"op":"state"})) else {
            panic!("lost session");
        };
        assert_eq!(units.iter().any(|u| u.id == 2), revealed);
    };
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    verify(&mut session, false);
    let build = json!({"op":"build", "typeId":"GAPOWR"});
    assert!(matches!(
        handle(&mut session, &build),
        BattleResponse::State { .. }
    ));
    for _ in 0..2 {
        handle(&mut session, &json!({"op":"step", "ticks":8}));
    }
    let place = json!({"op":"place", "x":6, "y":2, "typeId":"GAPOWR"});
    assert!(matches!(
        handle(&mut session, &place),
        BattleResponse::State { .. }
    ));
    assert!(session.buildup(3).is_some());
    for _ in 0..16 {
        if session.buildup(3).is_none() {
            break;
        }
        verify(&mut session, false);
        handle(&mut session, &json!({"op":"step", "ticks":1}));
    }
    assert!(session.buildup(3).is_none());
    verify(&mut session, true);
    let revision = session.projected_shroud().unwrap().0;
    handle(&mut session, &json!({"op":"step", "ticks":1}));
    assert_eq!(session.projected_shroud().unwrap().0, revision);
    let sell = json!({"op":"sell", "id":3});
    assert!(matches!(
        handle(&mut session, &sell),
        BattleResponse::State { .. }
    ));
    verify(&mut session, false);
}

#[test]
fn gap_refresh_hides_a_departed_scouts_trail_with_or_without_a_satellite() {
    for profile in ["ra2", "yuri"] {
        for uplink in [false, true] {
            let mut session = BattleSession::new();
            let mut body = delivery_place_start();
            body["profileId"] = json!(profile);
            body["shroud"] = json!(true);
            body["width"] = json!(64);
            body["height"] = json!(48);
            body["units"][1]["x"] = json!(58);
            body["units"][1]["y"] = json!(4);
            if uplink {
                body["rules"]["GACNST"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(["SpySat", "yes"]));
            }
            body["rules"]["BuildingTypes"]
                .as_array_mut()
                .unwrap()
                .push(json!(["2", "FIELD"]));
            body["rules"]["FIELD"] = json!([
                ["Power", "-100"],
                ["Powered", "true"],
                ["GapGenerator", "yes"],
                ["GapRadiusInCells", "10"],
                ["Strength", "500"]
            ]);
            body["rules"]["VehicleTypes"] = json!([["0", "SCOUT"]]);
            body["rules"]["SCOUT"] = json!([["Speed", "10"], ["Sight", "4"], ["Strength", "300"]]);
            for (id, side, kind, x, name, hp) in [
                (3, 1, 2, 35, "FIELD", 500),
                (4, 1, 2, 52, "GAPOWR", 750),
                (5, 0, 1, 20, "SCOUT", 300),
            ] {
                body["types"][id.to_string()] = json!(name);
                body["units"].as_array_mut().unwrap().push(json!(
                    {"id":id,"side":side,"kind":kind,"x":x,"y":21,"hp":hp}
                ));
            }
            assert!(matches!(
                handle(&mut session, &body),
                BattleResponse::State { .. }
            ));
            let check = |s: &BattleSession, expected: bool| {
                assert_eq!(s.satellite_online(), uplink);
                let bank = s.bindings.vision_bank().unwrap().get(0).unwrap();
                let screen = &s.screen_sight.as_ref().unwrap().plane;
                for layer in [s.vision.as_ref().unwrap(), screen, bank] {
                    assert_eq!(layer.is_explored(29, 21), expected, "{profile} {uplink}");
                    assert!(layer.is_explored(20, 21));
                }
            };
            let advance = |s: &mut BattleSession, mut remaining: u32| {
                while remaining > 0 {
                    let ticks = remaining.min(8);
                    assert!(matches!(
                        handle(s, &json!({"op":"step","ticks":ticks})),
                        BattleResponse::State { .. }
                    ));
                    remaining -= ticks;
                }
            };
            advance(&mut session, 1);
            check(&session, false);
            // Hold direct sight across two sweeps. Withdraw, then verify the
            // trail remains visible up to the tick before the next sweep.
            for (x, ticks) in [(28, 239), (20, 119)] {
                assert!(matches!(
                    handle(&mut session, &json!({"op":"move","ids":[5],"x":x,"y":21})),
                    BattleResponse::State { .. }
                ));
                advance(&mut session, ticks);
                let battle = session.battle.as_ref().unwrap();
                assert_eq!(battle.active_gap_sites().count(), 1);
                assert!(battle.gap_pulses().is_empty());
                assert_eq!(battle.units().iter().find(|u| u.id == 5).unwrap().x, x);
                check(&session, true);
            }
            advance(&mut session, 1);
            assert_eq!(session.battle.as_ref().unwrap().tick_count(), 360);
            check(&session, false);

            // An aerial photograph is a one-shot reveal, not a continuing
            // observer. Its projected cell must also close on the next sweep.
            apply_scan(
                session.battle.as_ref().unwrap(),
                support::Scan {
                    side: 0,
                    x: 31,
                    y: 23,
                    radius: 3,
                    height: 416,
                },
                session.observer_rings,
                session.vision.as_mut().unwrap(),
                session.screen_sight.as_mut(),
                session.bindings.vision_bank_mut(),
            );
            check(&session, true);
            advance(&mut session, 116);
            check(&session, true);
            advance(&mut session, 8);
            check(&session, false);
        }
    }
}

#[test]
fn satellite_opening_limits_coverage_to_owner_and_respects_overlapping_hostile_fields() {
    let mut session = BattleSession::new();
    let mut body = delivery_place_start();
    body["shroud"] = json!(true);
    body["width"] = json!(40);
    body["height"] = json!(24);
    body["rules"]["GACNST"]
        .as_array_mut()
        .unwrap()
        .push(json!(["SpySat", "yes"]));
    body["rules"]["BuildingTypes"]
        .as_array_mut()
        .unwrap()
        .push(json!(["2", "FIELD"]));
    body["rules"]["FIELD"] = json!([
        ["Power", "-75"],
        ["Strength", "500"],
        ["Powered", "yes"],
        ["GapGenerator", "yes"],
        ["GapRadiusInCells", "3"]
    ]);
    for (id, x, name, hp) in [
        (3, 20, "FIELD", 500),
        (4, 24, "FIELD", 500),
        (5, 32, "GAPOWR", 750),
    ] {
        body["types"][id.to_string()] = json!(name);
        body["units"].as_array_mut().unwrap().push(json!(
            {"id":id, "side":1, "kind":2, "x":x, "y":16, "hp":hp}
        ));
    }
    let check = |s: &BattleSession, x: i32, visible: bool| {
        assert_eq!(s.explored_cell(x, 16), visible);
        assert_eq!(
            s.screen_sight.as_ref().unwrap().plane.is_explored(x, 16),
            visible
        );
    };
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    check(&session, 16, true);
    check(&session, 19, false);
    check(&session, 22, false);
    assert!(
        !session
            .bindings
            .vision_bank()
            .unwrap()
            .get(0)
            .unwrap()
            .is_explored(16, 16)
    );
    assert!(
        session
            .battle
            .as_mut()
            .unwrap()
            .power_damage(3, 2000, 1, 0, true)
            > 0
    );
    session.refresh_session_vision();
    check(&session, 19, true);
    check(&session, 22, false);
    assert!(
        session
            .battle
            .as_mut()
            .unwrap()
            .power_damage(5, 2000, 1, 0, true)
            > 0
    );
    session.refresh_session_vision();
    check(&session, 22, true);
    // A new session must seed fresh satellite state even if both start online.
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    check(&session, 16, true);
    check(&session, 22, false);
}

fn animated_sale() -> BattleSession {
    sale_fixture(false)
}

fn sale_fixture(with_consumer: bool) -> BattleSession {
    let mut session = BattleSession::new();
    let mut body = delivery_place_start();
    body["rules"]["General"] = json!([["BuildupTime", "0.01"], ["RefundPercent", "50%"]]);
    body["rules"]["GAPOWR"][1] = json!(["Cost", "800"]);
    if with_consumer {
        body["rules"]["VehicleTypes"] = json!([["0", "Drone"]]);
        body["rules"]["Drone"] = json!([["Strength", "120"], ["PoweredUnit", "yes"]]);
        body["rules"]["GAPOWR"]
            .as_array_mut()
            .unwrap()
            .push(json!(["PowersUnit", "Drone"]));
        body["types"]["4"] = json!("Drone");
    }
    body["rules"]["GAPOWR"]
        .as_array_mut()
        .unwrap()
        .push(json!(["BuildupFrames", "4"]));
    body["types"]["3"] = json!("GAPOWR");
    body["units"].as_array_mut().unwrap().push(json!(
        {"id":3,"side":0,"kind":2,"x":6,"y":2,"hp":750}
    ));
    if with_consumer {
        body["units"].as_array_mut().unwrap().push(json!(
            {"id":4,"side":0,"kind":1,"x":9,"y":4,"hp":120}
        ));
    }
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    session.battle.as_mut().unwrap().set_economy(1000);
    if with_consumer {
        handle(&mut session, &json!({"op":"step","ticks":1}));
        assert!(!session.unit_offline(4));
    }
    let sell = json!({"op":"sell","id":3});
    assert!(session.can_sell_structure(3));
    assert!(matches!(
        handle(&mut session, &sell),
        BattleResponse::State { .. }
    ));
    assert!(!session.can_sell_structure(3));
    assert_eq!(
        handle(&mut session, &sell),
        BattleResponse::error("invalid_request")
    );
    session
}

#[test]
fn building_repair_cancels_at_sale_and_cannot_restart_during_reversal() {
    let mut session = BattleSession::new();
    let mut body = delivery_place_start();
    body["rules"]["General"] = json!([["BuildupTime", "0.01"]]);
    body["rules"]["GAPOWR"]
        .as_array_mut()
        .unwrap()
        .push(json!(["BuildupFrames", "4"]));
    body["types"]["3"] = json!("GAPOWR");
    body["units"].as_array_mut().unwrap().push(json!(
        {"id":3, "side":0, "kind":2, "x":6, "y":2, "hp":400}
    ));
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    let repair = json!({"op": "repair", "id": 3});
    assert!(matches!(
        handle(&mut session, &repair),
        BattleResponse::State { .. }
    ));
    assert!(session.repairing_structure(3));
    let sold = handle(&mut session, &json!({"op": "sell", "id": 3}));
    assert!(matches!(sold, BattleResponse::State { .. }));
    assert!(!session.can_repair_structure(3));
    assert!(!session.repairing_structure(3));
    assert_eq!(
        handle(&mut session, &repair),
        BattleResponse::error("invalid_request")
    );
    session.apply_extern_pending(ExternPending {
        repairs: vec![(3, true)],
        ..Default::default()
    });
    assert!(!session.repairing_structure(3));
}

#[test]
fn final_sale_visit_cannot_reactivate_a_powered_vehicle() {
    let mut session = sale_fixture(true);
    for _ in 0..9 {
        handle(&mut session, &json!({"op":"step","ticks":1}));
        let b = session.battle.as_ref().unwrap();
        assert!(b.is_power_offline(4), "tick {}", b.tick_count());
    }
}

#[test]
fn sale_visits_hold_the_site_and_pay_once_at_the_last_reverse_frame() {
    let mut session = animated_sale();
    for tick in 0..=9 {
        if tick != 0 {
            handle(&mut session, &json!({"op":"step","ticks":1}));
        }
        let b = session.battle.as_ref().unwrap();
        assert_eq!(b.tick_count(), tick);
        assert_eq!(b.credits(), if tick < 8 { 1000 } else { 1400 });
        assert_eq!(unit_by_sorted_id(b.units(), 3).is_some(), tick < 8);
        let age = (2..8).contains(&tick).then(|| (9 - tick, 8));
        assert_eq!(session.buildup_animation(3), age);
        assert_eq!(
            session.building_operational(3, false),
            (tick < 8).then_some(false)
        );
        let mut cues = session.drain_sale_cues();
        let expected = match tick {
            2 => Some(SaleCue::Started {
                tick,
                id: 3,
                x: 6,
                y: 2,
            }),
            8 => Some(SaleCue::Completed { tick }),
            _ => None,
        };
        assert_eq!(cues.next(), expected);
        assert_eq!(cues.next(), None);
    }
}

#[test]
fn sale_loss_before_completion_cancels_the_refund_and_announcement() {
    let mut session = animated_sale();
    handle(&mut session, &json!({"op":"step","ticks":3}));
    assert_eq!(session.drain_sale_cues().count(), 1);
    assert!(
        session
            .battle
            .as_mut()
            .unwrap()
            .power_damage(3, 2000, 2, 1, true)
            > 0
    );
    handle(&mut session, &json!({"op":"step","ticks":6}));
    assert_eq!(session.battle.as_ref().unwrap().credits(), 1000);
    assert_eq!(session.drain_sale_cues().count(), 0);
    assert!(session.sales.is_empty());
}

#[test]
fn local_radar_opens_on_placement_and_sell_cuts_it_immediately() {
    let mut session = BattleSession::new();
    let mut body = delivery_place_start();
    body["rules"]["General"] = json!([["BuildupTime", "0.01"]]);
    body["rules"]["GAPOWR"]
        .as_array_mut()
        .unwrap()
        .push(json!(["Radar", "yes"]));
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    assert_eq!(session.local_radar_online(), Some(false));
    let build = json!({"op":"build", "typeId":"GAPOWR"});
    assert!(matches!(
        handle(&mut session, &build),
        BattleResponse::State { .. }
    ));
    for _ in 0..2 {
        handle(&mut session, &json!({"op":"step", "ticks":8}));
    }
    assert_eq!(session.local_radar_online(), Some(false));
    let place = json!({"op":"place", "x":6, "y":2, "typeId":"GAPOWR"});
    assert!(matches!(
        handle(&mut session, &place),
        BattleResponse::State { .. }
    ));
    assert!(session.buildup(3).is_some());
    for _ in 0..16 {
        if session.buildup(3).is_none() {
            break;
        }
        assert_eq!(session.local_radar_online(), Some(true));
        handle(&mut session, &json!({"op":"step", "ticks":1}));
    }
    assert!(session.buildup(3).is_none());
    assert_eq!(session.local_radar_online(), Some(true));
    let sell = json!({"op":"sell", "id":3});
    assert!(matches!(
        handle(&mut session, &sell),
        BattleResponse::State { .. }
    ));
    assert_eq!(session.local_radar_online(), Some(false));
}

#[test]
fn local_radar_preset_loss_power_and_free_map_policy() {
    let mut session = BattleSession::new();
    assert_eq!(session.local_radar_online(), None);
    let mut body = delivery_place_start();
    let open = |session: &mut BattleSession, data: &serde_json::Value| {
        assert!(matches!(
            handle(session, data),
            BattleResponse::State { .. }
        ));
    };
    open(&mut session, &body);
    assert_eq!(session.local_radar_online(), None);
    body["rules"]["GACNST"]
        .as_array_mut()
        .unwrap()
        .push(json!(["Radar", "yes"]));
    body["rules"]["GACNST"][2] = json!(["Power", "-25"]);
    open(&mut session, &body);
    assert_eq!(session.local_radar_online(), Some(false));
    body["types"]["3"] = json!("GAPOWR");
    body["units"].as_array_mut().unwrap().push(json!(
        {"id":3, "side":0, "kind":2, "x":6, "y":2, "hp":800}
    ));
    open(&mut session, &body);
    assert_eq!(session.local_radar_online(), Some(true));
    assert!(
        session
            .battle
            .as_mut()
            .unwrap()
            .power_damage(1, 2000, 2, 1, true)
            > 0
    );
    assert_eq!(session.local_radar_online(), Some(false));
    open(&mut session, &body);
    handle(&mut session, &json!({"op":"sell", "id":3}));
    assert_eq!(session.local_radar_online(), Some(false));
    body["scenario"] = json!({"basic":[["freeradar", "Yes"]]});
    body["units"].as_array_mut().unwrap().pop().unwrap();
    body["rules"]["GACNST"]
        .as_array_mut()
        .unwrap()
        .pop()
        .unwrap();
    open(&mut session, &body);
    assert_eq!(session.local_radar_online(), Some(true));
    assert!(session.battle.as_mut().unwrap().blackout_radar(0, 2));
    assert_eq!(session.local_radar_online(), Some(false));
    handle(&mut session, &json!({"op":"step", "ticks":2}));
    assert_eq!(session.local_radar_online(), Some(true));
    open(&mut session, &delivery_place_start());
    assert_eq!(session.local_radar_online(), None);
}

#[test]
fn building_delivery_elapsed_on_place_success_and_time() {
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &delivery_place_start()),
        BattleResponse::State { .. }
    ));
    assert_eq!(session.building_delivery_elapsed(1), None);
    assert_eq!(session.building_delivery_elapsed(99), None);

    assert!(matches!(
        handle(&mut session, &json!({"op": "build", "typeId": "GAPOWR"})),
        BattleResponse::State { .. }
    ));
    // Queue progress / ready alone must not mark delivery.
    handle(&mut session, &json!({"op": "step", "ticks": 8}));
    let ready = handle(&mut session, &json!({"op": "step", "ticks": 8}));
    let BattleResponse::State {
        current: Some(current),
        ..
    } = &ready
    else {
        panic!("expected ready current, got {ready:?}");
    };
    assert!(current.ready);
    assert_eq!(session.building_delivery_elapsed(1), None);

    let placed = handle(
        &mut session,
        &json!({"op": "place", "x": 6, "y": 2, "typeId": "GAPOWR"}),
    );
    let BattleResponse::State { current, .. } = &placed else {
        panic!("expected successful place, got {placed:?}");
    };
    assert!(current.is_none());
    assert_eq!(session.building_delivery_elapsed(1), Some(0));
    assert_eq!(session.building_delivery_elapsed(2), None);
    assert_eq!(session.building_delivery_elapsed(3), None);

    handle(&mut session, &json!({"op": "step", "ticks": 3}));
    assert_eq!(session.building_delivery_elapsed(1), Some(3));
    handle(&mut session, &json!({"op": "step", "ticks": 5}));
    assert_eq!(session.building_delivery_elapsed(1), Some(8));
}

#[test]
fn building_delivery_elapsed_ignores_illegal_place_and_clears_on_restart() {
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &delivery_place_start()),
        BattleResponse::State { .. }
    ));

    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "place", "x": 6, "y": 2, "typeId": "GAPOWR"})
        ),
        BattleResponse::error("empty_queue")
    );
    assert_eq!(session.building_delivery_elapsed(1), None);

    assert!(matches!(
        handle(&mut session, &json!({"op": "build", "typeId": "GAPOWR"})),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "place", "x": 6, "y": 2, "typeId": "GAPOWR"})
        ),
        BattleResponse::error("not_ready")
    );
    assert_eq!(session.building_delivery_elapsed(1), None);

    handle(&mut session, &json!({"op": "step", "ticks": 8}));
    handle(&mut session, &json!({"op": "step", "ticks": 8}));
    // Far pad fails adjacency; must not mark delivery.
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "place", "x": 10, "y": 8, "typeId": "GAPOWR"})
        ),
        BattleResponse::error("cannot_place")
    );
    assert_eq!(session.building_delivery_elapsed(1), None);

    assert!(matches!(
        handle(
            &mut session,
            &json!({"op": "place", "x": 6, "y": 2, "typeId": "GAPOWR"})
        ),
        BattleResponse::State { .. }
    ));
    assert_eq!(session.building_delivery_elapsed(1), Some(0));

    // Restart clears the mark; prior factory id no longer reports elapsed.
    assert!(matches!(
        handle(&mut session, &delivery_place_start()),
        BattleResponse::State { .. }
    ));
    assert_eq!(session.building_delivery_elapsed(1), None);
    assert_eq!(session.building_delivery_elapsed(99), None);
}

#[test]
fn unit_created_keeps_the_paid_producer_and_skips_the_copy_in_a_batch() {
    let mut start = factory_delivery_start();
    let rules = &mut start["rules"];
    rules["InfantryTypes"] = json!([["0", "TRAINEE"]]);
    rules["TRAINEE"] = json!([
        ["Strength", "100"],
        ["Cost", "1"],
        ["Speed", "4"],
        ["Owner", "Americans"],
        ["TechLevel", "1"],
        ["Prerequisite", "GAPILE"]
    ]);
    rules["BuildingTypes"]
        .as_array_mut()
        .unwrap()
        .push(json!(["5", "COPY"]));
    rules["COPY"] = json!([
        ["Strength", "500"],
        ["Cloning", "yes"],
        ["Foundation", "2x2"]
    ]);
    start["types"]["21"] = json!("COPY");
    start["units"].as_array_mut().unwrap().push(json!(
        {"id":21, "side":0, "kind":2, "x":10, "y":8, "hp":500}
    ));

    let mut live = BattleSession::new();
    let mut restored = BattleSession::new();
    let build = json!({"op":"build", "typeId":"TRAINEE"});
    let cancel = json!({"op":"cancelBuild", "typeId":"TRAINEE"});
    for session in [&mut live, &mut restored] {
        for command in [&start, &build, &cancel, &build] {
            assert!(matches!(
                handle(session, command),
                BattleResponse::State { .. }
            ));
        }
        session.step(8, &[]);
        assert!(session.drain_combat_visuals().next().is_none());
    }
    live.step(8, &[]);
    assert!(restored.advance_saved(8, &[]));
    assert_eq!(
        live.unit_meta
            .values()
            .filter(|m| m.type_id.as_deref() == Some("TRAINEE"))
            .count(),
        2,
        "the paid recruit and its copy were both produced"
    );
    let (made, products): (Vec<_>, Vec<_>) = live
        .drain_combat_effects()
        .filter(|(event, _, _)| {
            matches!(
                event.kind,
                CombatVisualKind::UnitCreated | CombatVisualKind::ProductFinished
            )
        })
        .partition(|(event, _, _)| event.kind == CombatVisualKind::UnitCreated);
    let events: Vec<_> = made
        .into_iter()
        .map(|(event, name, loss)| {
            assert!(loss.is_none());
            (event.target, name.unwrap(), event.x, event.y, event.tick)
        })
        .collect();
    assert_eq!(events, [(11, "GAPILE".to_owned(), 6, 4, 15)]);
    // Only the paid recruit completes the order.
    assert_eq!(products.len(), 1);
    assert_eq!(products[0].0.tick, 15);
    assert_eq!(products[0].1.as_deref(), Some("TRAINEE"));
    assert!(live.drain_combat_visuals().next().is_none());
    assert!(restored.drain_combat_visuals().next().is_none());
    assert_eq!(live.sync_stamp(), restored.sync_stamp());
}

#[test]
fn factory_delivery_none_without_session_and_after_restart() {
    let mut session = BattleSession::new();
    assert_eq!(session.factory_delivery(1), None);
    assert!(matches!(
        handle(&mut session, &factory_delivery_start()),
        BattleResponse::State { .. }
    ));
    // Starting apron registered; idle factory reports no delivery.
    assert_eq!(session.factory_delivery(20), None);

    assert!(matches!(
        handle(&mut session, &json!({"op": "build", "typeId": "MTNK"})),
        BattleResponse::State { .. }
    ));
    // Production ticks until the land vehicle exits the war factory.
    for _ in 0..64 {
        if session.factory_delivery(20).is_some() {
            break;
        }
        handle(&mut session, &json!({"op": "step", "ticks": 8}));
    }
    let (vid, _elapsed) = session
        .factory_delivery(20)
        .expect("war factory delivery active");
    assert!(vid > 0);

    // Restart drops the battle; query must reset.
    assert!(matches!(
        handle(&mut session, &factory_delivery_start()),
        BattleResponse::State { .. }
    ));
    assert_eq!(session.factory_delivery(20), None);
    assert_eq!(session.factory_delivery(vid), None);
}

#[test]
fn rally_markers_follow_manual_factory_orders_only() {
    let mut session = BattleSession::new();
    let start = factory_delivery_start();
    handle(&mut session, &start);
    for id in [11, 20] {
        assert_eq!(
            session.building_ground(id),
            Some(super::BuildingGround::Rally)
        );
        assert_eq!(session.rally_destination(id), None);
        session.apply_building_ground(id, 11, 12);
        assert_eq!(session.rally_destination(id), Some((11, 12, 0)));
        session.apply_building_ground(id, 8, 13);
        assert_eq!(session.rally_destination(id), Some((8, 13, 0)));
        session.factory.reset_rally(id, 8, 13);
        assert_eq!(session.rally_destination(id), None);
    }
    session.apply_building_ground(20, 8, 13);
    handle(&mut session, &start);
    assert_eq!(session.rally_destination(20), None);
}

fn factory_delivery_start() -> serde_json::Value {
    json!({
        "op": "start",
        "profileId": "ra2",
        "width": 16,
        "height": 16,
        "blocked": [],
        "faction": 0,
        "rules": {
            "BuildingTypes": [
                ["0", "GACNST"],
                ["1", "GAPOWR"],
                ["2", "GAPILE"],
                ["3", "GAREFN"],
                ["4", "GAWEAP"]
            ],
            "VehicleTypes": [["0", "MTNK"]],
            "GACNST": [
                ["Strength", "1000"],
                ["Cost", "5000"],
                ["Power", "0"],
                ["Factory", "BuildingType"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "-1"],
                ["Sight", "4"],
                ["Foundation", "4x4"]
            ],
            "GAPOWR": [
                ["Strength", "750"],
                ["Cost", "800"],
                ["Power", "200"],
                ["Prerequisite", "GACNST"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "1"],
                ["Sight", "4"],
                ["BuildCat", "Power"],
                ["Foundation", "2x2"]
            ],
            "GAPILE": [
                ["Strength", "500"],
                ["Cost", "500"],
                ["Power", "-20"],
                ["Prerequisite", "POWER"],
                ["Factory", "InfantryType"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "1"],
                ["Sight", "4"],
                ["Foundation", "3x2"]
            ],
            "GAREFN": [
                ["Strength", "1000"],
                ["Cost", "2000"],
                ["Power", "-50"],
                ["Prerequisite", "POWER"],
                ["Refinery", "yes"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "1"],
                ["Sight", "4"],
                ["Foundation", "4x3"]
            ],
            "GAWEAP": [
                ["Strength", "1000"],
                ["Cost", "2000"],
                ["Power", "-30"],
                ["Prerequisite", "BARRACKS,PROC"],
                ["Factory", "UnitType"],
                ["WeaponsFactory", "yes"],
                ["Bib", "yes"],
                ["ExitCoord", "512,256,0"],
                ["DeployTime", ".044"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "2"],
                ["Sight", "4"],
                ["Foundation", "5x3"]
            ],
            "MTNK": [
                ["Strength", "300"],
                ["Cost", "1"],
                ["Speed", "6"],
                ["Sight", "6"],
                ["Prerequisite", "FACTORY"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "2"]
            ]
        },
        "types": {
            "1": "GACNST",
            "10": "GAPOWR",
            "11": "GAPILE",
            "12": "GAREFN",
            "20": "GAWEAP"
        },
        "units": [
            {"id": 1, "side": 0, "kind": 2, "x": 2, "y": 2, "hp": 800},
            {"id": 10, "side": 0, "kind": 2, "x": 6, "y": 2, "hp": 800},
            {"id": 11, "side": 0, "kind": 2, "x": 6, "y": 4, "hp": 800},
            {"id": 12, "side": 0, "kind": 2, "x": 9, "y": 2, "hp": 800},
            {"id": 20, "side": 0, "kind": 2, "x": 2, "y": 8, "hp": 800},
            {"id": 2, "side": 1, "kind": 1, "x": 14, "y": 14, "hp": 240}
        ]
    })
}

/// Action 127 via real campaign Sections → host chrono phase query.
///
/// Window for duration `d`: ages `[0, 2*d+45)` = source `d` + white 45 + dest `d`.
#[test]
fn chrono_screen_phase_from_campaign_sections_path() {
    assert_eq!(BattleSession::new().chrono_screen_phase(), None);

    let mut skirmish = BattleSession::new();
    assert!(matches!(
        handle(&mut skirmish, &start_body()),
        BattleResponse::State { .. }
    ));
    assert_eq!(skirmish.chrono_screen_phase(), None);

    // d=2 → total 49. Second trigger (ElapsedScenarioTime 4s) restarts at tick 60.
    let mut body = start_body();
    body["campaign"] = json!(true);
    body["scenario"] = json!({
        "Basic": [["Player", "Greece"]],
        "Greece": [["Country", "Greeks"], ["Allies", "Greece"]],
        "Houses": [["0", "Greece"]],
        "Tags": [
            ["t0", "0,Chrono,chrono"],
            ["t1", "0,Again,again"]
        ],
        "Triggers": [
            ["chrono", "Greece,<none>,Chrono,0,1,1,1,0"],
            ["again", "Greece,<none>,Again,0,1,1,1,0"]
        ],
        "Events": [
            ["chrono", "1,8,0,0"],
            ["again", "1,47,0,4"]
        ],
        "Actions": [
            ["chrono", "1,127,0,2,0,0,0,0,A"],
            ["again", "1,127,0,2,0,0,0,0,A"]
        ]
    });

    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { tick: 0, .. }
    ));
    // Opening: source age 0.
    assert_eq!(session.chrono_screen_phase(), Some((0, 0, 2)));

    fn step_to(session: &mut BattleSession, target: u32) {
        loop {
            let tick = session.battle.as_ref().map(Battle::tick_count).unwrap_or(0);
            if tick >= target {
                break;
            }
            let n = (target - tick).min(MAX_TICKS);
            assert!(matches!(
                handle(session, &json!({"op": "step", "ticks": n})),
                BattleResponse::State { .. }
            ));
        }
        assert_eq!(
            session.battle.as_ref().map(Battle::tick_count),
            Some(target)
        );
    }

    // Source phase end: age = d - 1.
    step_to(&mut session, 1);
    assert_eq!(session.chrono_screen_phase(), Some((0, 1, 2)));

    // White hold starts at age d; lasts 45 ticks through age d + 44.
    step_to(&mut session, 2);
    assert_eq!(session.chrono_screen_phase(), Some((0, 2, 2)));
    step_to(&mut session, 46);
    assert_eq!(session.chrono_screen_phase(), Some((0, 46, 2)));

    // Destination phase end: age = 2*d + 44.
    step_to(&mut session, 48);
    assert_eq!(session.chrono_screen_phase(), Some((0, 48, 2)));

    // Expired: age = 2*d + 45.
    step_to(&mut session, 49);
    assert_eq!(session.chrono_screen_phase(), None);

    // Repeat fire takes a fresh start at the scenario-time gate.
    step_to(&mut session, 59);
    assert_eq!(session.chrono_screen_phase(), None);
    step_to(&mut session, 60);
    assert_eq!(session.chrono_screen_phase(), Some((60, 0, 2)));
    step_to(&mut session, 61);
    assert_eq!(session.chrono_screen_phase(), Some((60, 1, 2)));
}

/// Brace GI + AMCV + filler HTK for DeploySelected multi-order coverage.
fn deploy_selected_start() -> serde_json::Value {
    json!({
        "op": "start",
        "profileId": "ra2",
        "width": 14,
        "height": 12,
        "blocked": [],
        "faction": 0,
        "rules": {
            "InfantryTypes": [["0", "GI"]],
            "VehicleTypes": [["0", "AMCV"], ["1", "HTK"]],
            "BuildingTypes": [["0", "GACNST"]],
            "GI": [
                ["Strength", "125"],
                ["Speed", "4"],
                ["Sight", "5"],
                ["Armor", "none"],
                ["Primary", "M60"],
                ["Secondary", "Para"],
                ["Deployer", "yes"],
                ["DeployFire", "yes"]
            ],
            "AMCV": [
                ["Strength", "1000"],
                ["Cost", "5000"],
                ["Speed", "4"],
                ["Sight", "6"],
                ["Armor", "light"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "-1"],
                ["DeploysInto", "GACNST"]
            ],
            "GACNST": [
                ["Strength", "1000"],
                ["Cost", "5000"],
                ["Power", "0"],
                ["Sight", "8"],
                ["Armor", "concrete"],
                ["Factory", "BuildingType"],
                ["ConstructionYard", "yes"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "-1"],
                ["UndeploysInto", "AMCV"]
            ],
            "HTK": [
                ["Strength", "300"],
                ["Speed", "6"],
                ["Sight", "6"],
                ["Armor", "heavy"],
                ["Primary", "105mm"]
            ],
            "M60": [
                ["Damage", "15"],
                ["Range", "4"],
                ["ROF", "20"],
                ["Warhead", "SA"]
            ],
            "Para": [
                ["Damage", "20"],
                ["Range", "5"],
                ["ROF", "40"],
                ["Warhead", "SA"]
            ],
            "105mm": [
                ["Damage", "40"],
                ["Range", "4"],
                ["ROF", "40"],
                ["Warhead", "AP"]
            ],
            "SA": [["Verses", "100%,100%,100%,50%,25%,100%,100%,100%,100%,100%,100%"]],
            "AP": [["Verses", "20%,20%,20%,80%,100%,100%,10%,100%,50%,100%,100%"]]
        },
        "types": {
            "1": "GI",
            "2": "GI",
            "3": "AMCV",
            "4": "HTK",
            "5": "HTK"
        },
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
            {"id": 2, "side": 0, "kind": 0, "x": 3, "y": 2, "hp": 100},
            {"id": 3, "side": 0, "kind": 1, "x": 6, "y": 4, "hp": 240},
            {"id": 4, "side": 0, "kind": 1, "x": 4, "y": 4, "hp": 240},
            {"id": 5, "side": 1, "kind": 1, "x": 12, "y": 10, "hp": 240}
        ]
    })
}

fn deployed_ids(state: &BattleResponse) -> Vec<u32> {
    match state {
        BattleResponse::State {
            deployed: Some(ids),
            ..
        } => ids.to_vec(),
        BattleResponse::State { deployed: None, .. } => Vec::new(),
        other => panic!("expected state, got {other:?}"),
    }
}

fn unit_type(state: &BattleResponse, id: u32) -> Option<String> {
    match state {
        BattleResponse::State { units, .. } => units
            .iter()
            .find(|u| u.id == id)
            .and_then(|u| u.type_id.clone()),
        other => panic!("expected state, got {other:?}"),
    }
}

#[test]
fn deploy_selected_dispatch_multi_mixed_and_guards() {
    let mut session = BattleSession::new();
    let started = handle(&mut session, &deploy_selected_start());
    assert!(matches!(started, BattleResponse::State { .. }));

    assert!(!session.has_deploy_action(&[]));
    assert!(!session.has_deploy_action(&[4, 5, 99]));
    assert!(session.has_deploy_action(&[4, 1]));
    assert!(session.has_deploy_action(&[3]));
    // Real typed dispatch: multi brace + MCV + non-deployable HTK + dup/illegal.
    let mixed = session.dispatch(Request::DeploySelected {
        ids: vec![1, 4, 3, 1, 99, 5, 2],
    });
    assert!(matches!(mixed, BattleResponse::State { .. }), "{mixed:?}");
    let braced = deployed_ids(&mixed);
    assert!(braced.contains(&1), "GI 1 braced: {braced:?}");
    assert!(braced.contains(&2), "GI 2 braced: {braced:?}");
    assert_eq!(unit_type(&mixed, 3).as_deref(), Some("GACNST"));
    assert_eq!(
        unit_type(&mixed, 4).as_deref(),
        Some("HTK"),
        "non-deployable must not morph"
    );
    assert_eq!(
        unit_type(&mixed, 5).as_deref(),
        Some("HTK"),
        "enemy id must not be ordered"
    );

    let mut changes: Vec<_> = session
        .drain_deployment_cues()
        .map(|(cue, name)| (cue.id, cue.change, name.to_owned()))
        .collect();
    changes.sort_unstable_by_key(|item| item.0);
    assert_eq!(
        changes,
        [
            (1, DeploymentChange::Stance(true), "GI".to_owned()),
            (2, DeploymentChange::Stance(true), "GI".to_owned()),
            (3, DeploymentChange::Unfold, "AMCV".to_owned()),
        ]
    );
    assert_eq!(session.drain_deployment_cues().count(), 0);

    // Single Deploy no regression: pack the yard back.
    let packed = session.dispatch(Request::Deploy { id: 3 });
    assert!(matches!(packed, BattleResponse::State { .. }), "{packed:?}");
    assert_eq!(unit_type(&packed, 3).as_deref(), Some("AMCV"));

    assert_eq!(
        session
            .drain_deployment_cues()
            .map(|(cue, name)| (cue.id, cue.change, name))
            .collect::<Vec<_>>(),
        [(3, DeploymentChange::Pack, "GACNST")]
    );
    // Mixed toggle: only undeployed GI toggles; already braced stays up.
    let undeploy_one = session.dispatch(Request::Deploy { id: 1 });
    assert!(
        matches!(undeploy_one, BattleResponse::State { .. }),
        "{undeploy_one:?}"
    );
    // After individual undeploy of 1, 2 still braced. Multi [1,2] → only 1 (undeployed).
    let after_one = handle(&mut session, &json!({"op": "state"}));
    let braced = deployed_ids(&after_one);
    assert!(!braced.contains(&1), "{braced:?}");
    assert!(braced.contains(&2), "{braced:?}");
    let mixed_toggle = session.dispatch(Request::DeploySelected { ids: vec![1, 2] });
    let braced = deployed_ids(&mixed_toggle);
    assert!(braced.contains(&1), "undeployed GI deploys: {braced:?}");
    assert!(braced.contains(&2), "already braced GI stays: {braced:?}");

    // A complete down/up cycle between two paints still has both edges.
    assert_eq!(
        session
            .drain_deployment_cues()
            .map(|(cue, _)| (cue.id, cue.change))
            .collect::<Vec<_>>(),
        [
            (1, DeploymentChange::Stance(false)),
            (1, DeploymentChange::Stance(true))
        ]
    );

    // All expanded → pack both.
    let packed_all = session.dispatch(Request::DeploySelected { ids: vec![2, 1] });
    let braced = deployed_ids(&packed_all);
    assert!(!braced.contains(&1), "{braced:?}");
    assert!(!braced.contains(&2), "{braced:?}");

    // Illegal-only batch errors without a snapshot mutation path succeeding.
    let before = handle(&mut session, &json!({"op": "state"}));
    assert_eq!(
        session.dispatch(Request::DeploySelected {
            ids: vec![99, 5, 4]
        }),
        BattleResponse::error("invalid_request")
    );
    assert_eq!(handle(&mut session, &json!({"op": "state"})), before);
}

/// Shared passenger-mix start. `amcv_x` sets AMCV #3: expand origin is (x-1,y-1)
/// for GACNST 4×4 — x=8 occupies x7..10 (hits HTK #5 at 10,4); x=7 occupies x6..9.
fn deploy_selected_passenger_mix_start(amcv_x: i32) -> serde_json::Value {
    json!({
        "op": "start",
        "profileId": "ra2",
        "width": 16,
        "height": 12,
        "blocked": [],
        "faction": 0,
        "rules": {
            "InfantryTypes": [["0", "GI"], ["1", "INIT"]],
            "VehicleTypes": [["0", "AMCV"], ["1", "APC"], ["2", "HTK"]],
            "BuildingTypes": [["0", "GACNST"]],
            "GI": [
                ["Strength", "125"],
                ["Speed", "4"],
                ["Sight", "5"],
                ["Armor", "none"],
                ["Primary", "M60"],
                ["Secondary", "Para"],
                ["Deployer", "yes"],
                ["DeployFire", "yes"],
                ["Size", "1"]
            ],
            "INIT": [
                ["Strength", "100"],
                ["Speed", "4"],
                ["Sight", "5"],
                ["Armor", "none"],
                ["Primary", "MindControl"],
                ["ImmuneToPsionics", "yes"]
            ],
            "AMCV": [
                ["Strength", "1000"],
                ["Cost", "5000"],
                ["Speed", "4"],
                ["Sight", "6"],
                ["Armor", "light"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "-1"],
                ["DeploysInto", "GACNST"]
            ],
            "GACNST": [
                ["Strength", "1000"],
                ["Cost", "5000"],
                ["Power", "0"],
                ["Sight", "8"],
                ["Armor", "concrete"],
                ["Factory", "BuildingType"],
                ["ConstructionYard", "yes"],
                ["Owner", "British,French,Germans,Americans,Alliance"],
                ["TechLevel", "-1"],
                ["UndeploysInto", "AMCV"]
            ],
            "APC": [
                ["Strength", "200"],
                ["Speed", "6"],
                ["Sight", "5"],
                ["Armor", "heavy"],
                ["Passengers", "5"],
                ["Size", "3"],
                ["SizeLimit", "1"]
            ],
            "HTK": [
                ["Strength", "300"],
                ["Speed", "6"],
                ["Sight", "6"],
                ["Armor", "heavy"],
                ["Primary", "105mm"]
            ],
            "M60": [
                ["Damage", "15"],
                ["Range", "4"],
                ["ROF", "20"],
                ["Warhead", "SA"]
            ],
            "Para": [
                ["Damage", "20"],
                ["Range", "5"],
                ["ROF", "40"],
                ["Warhead", "SA"]
            ],
            "MindControl": [
                ["Damage", "1"],
                ["Range", "5"],
                ["ROF", "10"],
                ["Warhead", "Controller"]
            ],
            "105mm": [
                ["Damage", "40"],
                ["Range", "4"],
                ["ROF", "40"],
                ["Warhead", "AP"]
            ],
            "SA": [["Verses", "100%,100%,100%,50%,25%,100%,100%,100%,100%,100%,100%"]],
            "AP": [["Verses", "20%,20%,20%,80%,100%,100%,10%,100%,50%,100%,100%"]],
            "Controller": [
                ["MindControl", "yes"],
                ["Verses", "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"]
            ]
        },
        "types": {
            "1": "GI",
            "2": "GI",
            "3": "AMCV",
            "4": "APC",
            "5": "HTK",
            "6": "INIT",
            "7": "GI",
            "8": "AMCV"
        },
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
            {"id": 2, "side": 0, "kind": 0, "x": 5, "y": 4, "hp": 100},
            {"id": 3, "side": 0, "kind": 1, "x": amcv_x, "y": 4, "hp": 240},
            {"id": 4, "side": 0, "kind": 1, "x": 4, "y": 4, "hp": 240},
            {"id": 5, "side": 0, "kind": 1, "x": 10, "y": 4, "hp": 240},
            {"id": 6, "side": 0, "kind": 0, "x": 12, "y": 2, "hp": 100},
            {"id": 7, "side": 1, "kind": 0, "x": 13, "y": 2, "hp": 100},
            {"id": 8, "side": 1, "kind": 1, "x": 12, "y": 8, "hp": 240}
        ]
    })
}

#[test]
fn cargo_keeps_boarding_order_without_changing_wire_ids() {
    let row = CargoDto {
        carrier: 1,
        passengers: vec![11, 6, 9],
        used: 3,
    };
    let value = serde_json::to_value(&row).unwrap();
    assert_eq!(value["passengers"], serde_json::json!([6, 9, 11]));
    assert_eq!(row.passengers, [11, 6, 9]);
}

#[test]
fn projected_passengers_reuse_only_storage_when_disclosure_changes() {
    let mut session = BattleSession::new();
    handle(&mut session, &deploy_selected_passenger_mix_start(7));
    let battle = session.battle.as_mut().unwrap();
    battle.set_campaign(true);
    assert!(battle.board(&[(2, 1)], 4, 5, 2));
    let project = |b: &Battle, retired| {
        cargo_snapshot(b, &session.unit_meta, session.rules.as_ref(), None, retired)
    };
    let mut slots = project(battle, None).unwrap();
    let backing = slots[0].passengers.as_ptr();
    slots[0].carrier = 99;
    slots[0].used = u16::MAX;
    slots[0].passengers[0] = 77;
    let visible = project(battle, Some(slots)).unwrap();
    assert_eq!(visible[0].passengers.as_ptr(), backing);
    assert_eq!(visible.as_ref(), project(battle, None).unwrap().as_ref());
    battle.scenario_transfer(&[4], rera21_sim::battle::SIDE_ENEMY);
    assert!(project(battle, Some(visible)).is_none());
}

#[test]
fn visible_vehicle_discloses_its_passengers_only_to_allies() {
    let mut session = BattleSession::new();
    handle(&mut session, &deploy_selected_passenger_mix_start(7));
    let battle = session.battle.as_mut().unwrap();
    battle.set_campaign(true);
    assert!(battle.board(&[(2, 1)], 4, 5, 2));
    let snapshot =
        |b: &Battle| cargo_snapshot(b, &session.unit_meta, session.rules.as_ref(), None, None);
    assert_eq!(snapshot(battle).unwrap()[0].passengers, [2]);
    battle.scenario_transfer(&[4], 1);
    assert_eq!(battle.cargo_count(4), 1);
    assert!(snapshot(battle).is_none());
    battle.scenario_transfer(&[4], SIDE_PLAYER);
    assert_eq!(snapshot(battle).unwrap()[0].passengers, [2]);
}

#[test]
fn deploy_selected_passenger_mix_includes_controlled_infantry_and_filters_foreign_units() {
    let mut session = BattleSession::new();
    let started = handle(&mut session, &deploy_selected_passenger_mix_start(7));
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "{started:?}"
    );

    // Adjacent GI boards APC immediately → loaded carrier for Unload passthrough.
    let boarded = handle(
        &mut session,
        &json!({"op": "board", "ids": [2], "target": 4}),
    );
    let BattleResponse::State { cargo, .. } = &boarded else {
        panic!("expected board state, got {boarded:?}");
    };
    assert!(
        cargo.as_ref().is_some_and(|c| {
            c.iter()
                .any(|e| e.carrier == 4 && e.passengers.contains(&2))
        }),
        "GI 2 must embark APC 4: {cargo:?}"
    );

    let row = cargo
        .as_ref()
        .unwrap()
        .iter()
        .find(|e| e.carrier == 4)
        .unwrap();
    assert!(session.boarded_types(row).eq([("GI", 1, false)]));

    // Mind-control foreign Deployer GI → player-side but is_controlled.
    let attacked = handle(
        &mut session,
        &json!({"op": "attack", "ids": [6], "target": 7}),
    );
    assert!(
        matches!(attacked, BattleResponse::State { .. }),
        "{attacked:?}"
    );
    let mut controlled = false;
    for _ in 0..8 {
        let stepped = handle(&mut session, &json!({"op": "step", "ticks": 1}));
        let BattleResponse::State {
            controls, units, ..
        } = &stepped
        else {
            panic!("expected step state, got {stepped:?}");
        };
        if controls
            .as_ref()
            .is_some_and(|links| links.iter().any(|l| l.controller == 6 && l.target == 7))
            && units.iter().any(|u| u.id == 7 && u.side == 0)
        {
            controlled = true;
            break;
        }
    }
    assert!(controlled, "INIT must mind-control enemy GI within 8 steps");
    assert!(
        session.battle.as_ref().is_some_and(|b| b.is_controlled(7)),
        "victim must remain under temporary control"
    );

    // Mix: brace GI, loaded APC, AMCV, inert HTK, controlled victim, enemy, missing.
    let mixed = session.dispatch(Request::DeploySelected {
        ids: vec![1, 4, 3, 5, 7, 8, 99, 1],
    });
    assert!(matches!(mixed, BattleResponse::State { .. }), "{mixed:?}");
    let braced = deployed_ids(&mixed);
    assert!(braced.contains(&1), "brace GI deploys: {braced:?}");
    assert_eq!(unit_type(&mixed, 3).as_deref(), Some("GACNST"));
    let BattleResponse::State { cargo, units, .. } = &mixed else {
        unreachable!();
    };
    assert!(
        cargo
            .as_ref()
            .map(|c| !c.iter().any(|e| e.carrier == 4))
            .unwrap_or(true),
        "APC unload must clear cargo: {cargo:?}"
    );
    assert!(
        units.iter().any(|u| u.id == 2 && u.hp > 0 && u.side == 0),
        "unloaded passenger must return to the field"
    );
    assert_eq!(
        unit_type(&mixed, 5).as_deref(),
        Some("HTK"),
        "non-deployable must stay inert"
    );
    assert_eq!(
        unit_type(&mixed, 8).as_deref(),
        Some("AMCV"),
        "enemy expandable must not morph"
    );
    assert!(
        units
            .iter()
            .any(|u| u.id == 8 && u.side == 1 && u.x == 12 && u.y == 8 && u.hp > 0),
        "enemy 8 must remain on expandable empty (12,8), not fail via OOB: {units:?}"
    );
    assert!(braced.contains(&7), "controlled GI deploys: {braced:?}");
    assert!(
        session.battle.as_ref().is_some_and(|b| b.is_controlled(7)),
        "control link must survive the mixed batch"
    );
}

/// AMCV #3 at (8,4) → GACNST x7..10 hits HTK #5; morph fails, brace/unload still apply.
#[test]
fn deploy_selected_amcv_blocked_by_adjacent_keeps_others() {
    let mut session = BattleSession::new();
    let started = handle(&mut session, &deploy_selected_passenger_mix_start(8));
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "{started:?}"
    );

    let boarded = handle(
        &mut session,
        &json!({"op": "board", "ids": [2], "target": 4}),
    );
    let BattleResponse::State { cargo, .. } = &boarded else {
        panic!("expected board state, got {boarded:?}");
    };
    assert!(
        cargo.as_ref().is_some_and(|c| {
            c.iter()
                .any(|e| e.carrier == 4 && e.passengers.contains(&2))
        }),
        "GI 2 must embark APC 4: {cargo:?}"
    );

    let mixed = session.dispatch(Request::DeploySelected {
        ids: vec![1, 4, 3, 5],
    });
    assert!(matches!(mixed, BattleResponse::State { .. }), "{mixed:?}");
    assert_eq!(
        unit_type(&mixed, 3).as_deref(),
        Some("AMCV"),
        "blocked AMCV must not morph"
    );
    let braced = deployed_ids(&mixed);
    assert!(braced.contains(&1), "brace GI still deploys: {braced:?}");
    let BattleResponse::State { cargo, units, .. } = &mixed else {
        unreachable!();
    };
    assert!(
        cargo
            .as_ref()
            .map(|c| !c.iter().any(|e| e.carrier == 4))
            .unwrap_or(true),
        "APC unload must clear cargo: {cargo:?}"
    );
    assert!(
        units.iter().any(|u| u.id == 2 && u.hp > 0 && u.side == 0),
        "unloaded passenger must return to the field"
    );
    assert_eq!(
        unit_type(&mixed, 5).as_deref(),
        Some("HTK"),
        "blocker HTK stays inert"
    );
}

/// JSON `deploySelected` entry: mixed batch, empty / overlong guards, input lock.
#[test]
fn deploy_selected_json_mixed_empty_overlong_and_input_lock() {
    let mut session = BattleSession::new();
    let started = handle(&mut session, &deploy_selected_start());
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "{started:?}"
    );

    // Mixed JSON op: brace GIs + morph AMCV; inert / enemy / missing filtered.
    let mixed = handle(
        &mut session,
        &json!({"op": "deploySelected", "ids": [1, 4, 3, 1, 99, 5, 2]}),
    );
    assert!(matches!(mixed, BattleResponse::State { .. }), "{mixed:?}");
    let braced = deployed_ids(&mixed);
    assert!(braced.contains(&1), "GI 1 braced via JSON: {braced:?}");
    assert!(braced.contains(&2), "GI 2 braced via JSON: {braced:?}");
    assert_eq!(unit_type(&mixed, 3).as_deref(), Some("GACNST"));
    assert_eq!(unit_type(&mixed, 4).as_deref(), Some("HTK"));
    assert_eq!(unit_type(&mixed, 5).as_deref(), Some("HTK"));

    // Empty ids → invalid_request (same gate as typed dispatch).
    assert_eq!(
        handle(&mut session, &json!({"op": "deploySelected", "ids": []})),
        BattleResponse::error("invalid_request")
    );

    // Unknown ids do not suppress the last valid member of a large selection.
    let mut ids: Vec<u32> = (100..=4296).collect();
    ids.push(1);
    let one = handle(&mut session, &json!({"op":"deploySelected","ids":ids}));
    assert!(matches!(one, BattleResponse::State { .. }));

    // Campaign LockInput rejects deploySelected on the JSON entry.
    let mut locked = BattleSession::new();
    let mut lock_body = start_body();
    lock_body["campaign"] = json!(true);
    lock_body["rules"] = deploy_selected_start()["rules"].clone();
    lock_body["types"] = json!({ "1": "GI" });
    lock_body["units"] = json!([
        {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100}
    ]);
    lock_body["scenario"] = json!({
        "Basic": [["Player", "Greece"]],
        "Greece": [["Country", "Greeks"], ["Allies", "Greece"]],
        "Houses": [["0", "Greece"]],
        "Tags": [["t", "0,n,trig"]],
        "Triggers": [["trig", "Greece,<none>,n,0,1,1,1,0"]],
        "Events": [["trig", "1,8,0,0"]],
        "Actions": [["trig", "1,46,0,0,0,0,0,0,A"]]
    });
    assert!(matches!(
        handle(&mut locked, &lock_body),
        BattleResponse::State { .. }
    ));
    let locked_state = handle(&mut locked, &json!({"op": "state"}));
    let BattleResponse::State { mission, .. } = &locked_state else {
        panic!("expected state");
    };
    assert!(mission.as_ref().is_some_and(|m| m.input_locked));
    assert_eq!(
        handle(&mut locked, &json!({"op": "deploySelected", "ids": [1]})),
        BattleResponse::error("input_locked")
    );
}

/// A map action replaces the open area for the picture and for orders. The
/// last one of a step counts.
#[test]
fn a_mission_action_opens_another_part_of_the_map() {
    let mut session = BattleSession::new();
    let first = MapView::new((20, 26), [3, 2, 14, 8]);
    let mask = (0..48 * 48)
        .map(|i| first.contains(i % 48, i / 48, 0, 0))
        .collect::<Vec<_>>();
    let started = handle(
        &mut session,
        &json!({
            "op": "start",
            "profileId": "yuri",
            "width": 48,
            "height": 48,
            "blocked": [],
            "campaign": true,
            "rules": {
                "InfantryTypes": [["0", "E1"]],
                "E1": [["Strength", "125"], ["Sight", "4"], ["Speed", "4"], ["TechLevel", "1"]]
            },
            "types": { "1": "E1", "2": "E1" },
            "owners": { "1": "Greece", "2": "Soviets" },
            "units": [
                {"id": 1, "side": 0, "kind": 0, "x": 14, "y": 14, "hp": 125},
                {"id": 2, "side": 1, "kind": 0, "x": 15, "y": 19, "hp": 125}
            ],
            "scenario": {
                "Map": [["Size", "0,0,20,26"], ["LocalSize", "3,2,14,8"]],
                "Basic": [["Player", "Greece"]],
                "Greece": [["Country", "Greeks"], ["Allies", "Greece"]],
                "Soviets": [["Country", "Russians"], ["Allies", "Soviets"]],
                "Houses": [["0", "Greece"], ["1", "Soviets"]],
                "Tags": [["tagOpen", "0,Open,openTrig"]],
                "Triggers": [["openTrig", "Greece,<none>,Open,0,1,1,1,0"]],
                "Events": [["openTrig", "1,13,0,1"]],
                "Actions": [["openTrig", "2,40,0,0,3,2,14,9,A,40,0,0,3,12,20,30,A"]]
            }
        }),
    );
    assert!(
        matches!(started, BattleResponse::State { .. }),
        "{started:?}"
    );
    let rect = |s: &BattleSession| s.map_view().map(|v| (v.x, v.y, v.w, v.h));
    let playable = |s: &BattleSession, x, y| s.battle.as_ref().unwrap().cell_playable(x, y);
    assert!(session.set_playable(mask));
    assert_eq!(rect(&session), Some((3, 2, 14, 8)));
    assert!(playable(&session, 14, 14) && !playable(&session, 26, 26));
    for _ in 0..40 {
        session.step(1, &[]);
    }
    // Width and height end at the usable border of the map.
    assert_eq!(rect(&session), Some((3, 12, 15, 8)));
    assert!(!playable(&session, 14, 14), "the first area is closed");
    assert!(playable(&session, 26, 26), "the second area is open");
}

/// Tick-0 CreateTeam → Deploy must receive live ScriptDeploy and morph AMCV.
#[test]
fn start_tick0_team_deploy_reaches_amcv_morph() {
    let mut session = BattleSession::new();
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 16,
        "height": 16,
        "blocked": [],
        "campaign": true,
        "rules": {
            "InfantryTypes": [["0", "E1"]],
            "VehicleTypes": [["0", "AMCV"]],
            "BuildingTypes": [["0", "GACNST"]],
            "E1": [
                ["Strength", "125"],
                ["Sight", "4"],
                ["TechLevel", "1"]
            ],
            "AMCV": [
                ["Strength", "1000"],
                ["Sight", "6"],
                ["Speed", "4"],
                ["DeploysInto", "GACNST"],
                ["TechLevel", "-1"]
            ],
            "GACNST": [
                ["Strength", "1000"],
                ["Sight", "8"],
                ["Foundation", "4x4"],
                ["UndeploysInto", "AMCV"],
                ["Factory", "BuildingType"]
            ]
        },
        "types": { "1": "AMCV", "2": "E1" },
        "owners": { "1": "Greece", "2": "Soviets" },
        "units": [
            {"id": 1, "side": 0, "kind": 1, "x": 5, "y": 5, "hp": 240},
            {"id": 2, "side": 1, "kind": 0, "x": 14, "y": 14, "hp": 100}
        ],
        "scenario": {
            "Basic": [["Player", "Greece"]],
            "Greece": [["Country", "Greeks"], ["Allies", "Greece"]],
            "Soviets": [["Country", "Russians"], ["Allies", "Soviets"]],
            "Houses": [["0", "Greece"], ["1", "Soviets"]],
            "ScriptTypes": [["0", "scDeploy"]],
            "scDeploy": [["0", "9,0"]],
            "TaskForces": [["0", "tfDeploy"]],
            "tfDeploy": [["0", "1,AMCV"]],
            "TeamTypes": [["0", "teamDeploy"]],
            "teamDeploy": [
                ["House", "Greece"],
                ["TaskForce", "tfDeploy"],
                ["Script", "scDeploy"],
                ["Full", "yes"]
            ],
            "Tags": [["tagDeploy", "0,Deploy,deployTrig"]],
            "Triggers": [["deployTrig", "Greece,<none>,Deploy,0,1,1,1,0"]],
            "Events": [["deployTrig", "1,8,0,0"]],
            "Actions": [["deployTrig", "1,4,0,teamDeploy,0,0,0,0,A"]]
        }
    });
    let started = handle(&mut session, &body);
    let BattleResponse::State { units, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    let mobile = |units: &[UnitDto]| {
        let unit = units.iter().find(|u| u.id == 1).expect("recruited vehicle");
        assert_eq!(unit.kind, 1);
        assert_eq!(unit.type_id.as_deref(), Some("AMCV"));
    };
    mobile(&units);
    let BattleResponse::State { units, tick: 1, .. } = session.step(1, &[]) else {
        panic!("expected regroup visit");
    };
    mobile(&units);
    let BattleResponse::State { units, tick: 2, .. } = session.step(1, &[]) else {
        panic!("expected first script visit");
    };
    let yard = units.iter().find(|u| u.id == 1).expect("amcv id survives");
    assert_eq!(yard.kind, 2, "ScriptDeploy must expand AMCV after assembly");
    assert_eq!(yard.type_id.as_deref(), Some("GACNST"));
    assert_eq!((yard.x, yard.y), (4, 4), "expand origin is live cell − 1");

    // Non-zero tick path must keep the same ScriptDeploy wiring without reverting.
    let stepped = handle(&mut session, &json!({"op": "step", "ticks": 1}));
    let BattleResponse::State { units, tick, .. } = stepped else {
        panic!("expected state after step, got {stepped:?}");
    };
    assert_eq!(tick, 3);
    let yard = units.iter().find(|u| u.id == 1).expect("yard remains");
    assert_eq!(yard.type_id.as_deref(), Some("GACNST"));
    assert_eq!(yard.kind, 2);
}

/// Action 106 (SetObjectTechLevel) params reach mut Rules via start→step apply.
#[test]
fn start_step_action_106_tech_level_reaches_rules() {
    let mut session = BattleSession::new();
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [],
        "campaign": true,
        "rules": {
            "InfantryTypes": [["0", "E1"]],
            "VehicleTypes": [["0", "HTK"]],
            "E1": [
                ["Strength", "125"],
                ["Sight", "4"],
                ["TechLevel", "1"]
            ],
            "HTK": [
                ["Strength", "300"],
                ["Sight", "4"],
                ["Speed", "6"],
                ["TechLevel", "2"]
            ]
        },
        "types": { "1": "E1", "2": "HTK" },
        "owners": { "1": "Greece", "2": "Soviets" },
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
            {"id": 2, "side": 1, "kind": 1, "x": 6, "y": 4, "hp": 240}
        ],
        "scenario": {
            "Basic": [["Player", "Greece"]],
            "Greece": [["Country", "Greeks"], ["Allies", "Greece"]],
            "Soviets": [["Country", "Russians"], ["Allies", "Soviets"]],
            "Houses": [["0", "Greece"], ["1", "Soviets"]],
            "Tags": [["tagTech", "0,Tech,techTrig"]],
            "Triggers": [["techTrig", "Greece,<none>,Tech,0,1,1,1,0"]],
            "Events": [["techTrig", "1,8,0,0"]],
            // P2 = type name, P7 = tech level (auxiliary).
            "Actions": [["techTrig", "1,106,0,E1,0,0,0,0,9"]]
        }
    });
    let started = handle(&mut session, &body);
    assert!(
        matches!(started, BattleResponse::State { tick: 0, .. }),
        "expected tick-0 state, got {started:?}"
    );
    let level = session
        .rules
        .as_ref()
        .and_then(|r| r.get("E1"))
        .map(|t| t.tech_level);
    assert_eq!(
        level,
        Some(9),
        "action 106 must mutate E1 tech level at tick0"
    );

    // Step path re-enters apply with &mut Rules; level must stick.
    let stepped = handle(&mut session, &json!({"op": "step", "ticks": 1}));
    assert!(
        matches!(stepped, BattleResponse::State { tick: 1, .. }),
        "expected tick-1 state, got {stepped:?}"
    );
    let level = session
        .rules
        .as_ref()
        .and_then(|r| r.get("E1"))
        .map(|t| t.tech_level);
    assert_eq!(level, Some(9));
    assert_eq!(
        session
            .rules
            .as_ref()
            .and_then(|r| r.get("HTK"))
            .map(|t| t.tech_level),
        Some(2),
        "unrelated type must keep authored tech level"
    );
}

fn infantry_stock_after_strike(
    owners: &[u32],
    code: u8,
    frames: u16,
    condition: &str,
) -> Vec<Vec<u32>> {
    let mut units = Vec::new();
    let mut types = json!({});
    let mut names = json!({});
    for (i, &side) in owners.iter().enumerate() {
        let id = i + 1;
        units.push(json!({"id":id,"side":side,"kind":0,"hp":100,"x":id,"y":3}));
        types[id.to_string()] = json!(if side == 0 { "Troop" } else { "Scout" });
        names[id.to_string()] = json!(if side == 0 { "Greece" } else { "Soviets" });
    }
    let request = json!({
        "op":"start", "profileId":"ra2", "campaign":true, "width":24, "height":16,
        "blocked":[], "units":units, "types":types, "owners":names,
        "infantryDeployTiming":{"Troop":{"deploy":0,"undeploy":0,"fire":0,"death":[9,frames,9,frames]}},
        "rules":{
            "InfantryTypes":[["0","Scout"],["1","Troop"]],
            "Troop":[["Strength","100"],["Speed","4"]],
            "Scout":[["Strength","100"],["Speed","4"]],
            "CombatDamage":[["C4Warhead","Direct"]],
            "Direct":[["InfDeath",code.to_string()],["Verses","100%"]]
        },
        "scenario":{
            "Basic":[["Player","Greece"]], "Houses":[["0","Greece"],["1","Soviets"]],
            "Greece":[["Country","Greeks"]], "Soviets":[["Country","Russians"]],
            "Tags":[["ta","0,Kill,kill"],["tb","0,Detect,detect"]],
            "Triggers":[["kill","Greece,<none>,Kill,0,1,1,1,0"],["detect","Greece,<none>,Detect,0,1,1,1,0"]],
            "Events":[["kill","1,13,0,1"],["detect",format!("1,{condition}")]],
            "Actions":[["kill","1,119,0,0,0,0,0,0,A"],["detect","1,68,0,0,0,0,0,0,A"]]
        }
    });
    let mut session = BattleSession::new();
    let start = handle(&mut session, &request);
    assert!(
        matches!(start, BattleResponse::State { winner: None, .. }),
        "{start:?}"
    );
    let mut stock = Vec::new();
    for tick in 1..40 {
        let BattleResponse::State { winner, units, .. } = session.step(1, &[]) else {
            panic!("expected battle step");
        };
        if tick >= 15 {
            assert!(units.iter().all(|u| u.side != 0 || u.hp == 0));
            stock.push(
                session
                    .battle
                    .as_ref()
                    .unwrap()
                    .retiring_infantry()
                    .map(|(id, _)| id)
                    .collect(),
            );
        }
        if let Some(side) = winner {
            assert_eq!(side, 1);
            return stock;
        }
    }
    panic!("missing loss after stock cleared: {stock:?}");
}

#[test]
fn campaign_infantry_house_and_type_counts_follow_the_lethal_body_sequence() {
    for condition in ["9,0,0", "11,0,0", "56,0,0", "61,2,0,Troop"] {
        let stock = infantry_stock_after_strike(&[0; 8], 2, 5, condition);
        assert_eq!(stock.len(), 9, "{condition} {stock:?}");
        assert!(stock[..5].iter().all(|units| units.len() == 8));
        assert_eq!(stock[5], [2, 4, 6, 8]);
        assert_eq!(stock[6], [4, 8]);
        assert_eq!(stock[7], [8]);
        assert!(stock[8].is_empty());
    }
}

#[test]
fn campaign_infantry_removal_skips_only_an_adjacent_visit() {
    for (code, frames, deadline) in [(1, 5, 9), (2, 5, 5), (2, 15, 15), (2, 0, 0), (3, 5, 0)] {
        for owners in [&[0][..], &[0, 1, 0][..]] {
            let stock = infantry_stock_after_strike(owners, code, frames, "11,0,0");
            assert_eq!(
                stock.len(),
                deadline + 1,
                "code {code}, {frames}, {owners:?} {stock:?}"
            );
            assert!(stock.last().unwrap().is_empty());
        }
    }
}

#[test]
fn campaign_clear_after_observe_preserves_new_sale_and_player_sold() {
    // Sellable player building + enemy filler so campaign does not auto-end.
    let rules = json!({
        "InfantryTypes": [["0", "E1"]],
        "BuildingTypes": [["0", "PROP"]],
        "E1": [
            ["Strength", "100"],
            ["Speed", "4"],
            ["Sight", "5"]
        ],
        "PROP": [
            ["Strength", "200"],
            ["Cost", "400"],
            ["Sight", "2"]
        ]
    });
    let mut session = BattleSession::new();
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [],
        "campaign": true,
        "rules": rules,
        "types": { "1": "E1", "2": "E1", "3": "PROP", "4": "PROP" },
        "owners": { "3": "Greece", "4": "Soviets" },
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
            {"id": 2, "side": 1, "kind": 0, "x": 6, "y": 4, "hp": 100},
            {"id": 3, "side": 0, "kind": 2, "x": 3, "y": 2, "hp": 200},
            {"id": 4, "side": 1, "kind": 2, "x": 5, "y": 2, "hp": 200}
        ],
        "scenario": {
            "Basic": [["Player", "Greece"]],
            "Greece": [["Country", "Greeks"], ["Allies", "Greece"]],
            "Soviets": [["Country", "Russians"], ["Allies", "Soviets"]],
            "Houses": [["0", "Greece"], ["1", "Soviets"]]
        }
    });
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    // Start observe→advance→clear leaves an empty window before effects/scripts.
    assert!(
        session
            .battle
            .as_ref()
            .expect("battle")
            .campaign_events()
            .is_empty(),
        "tick-0 clear must drop observed events before effects"
    );

    // Failed sell (enemy building) must not record Sold.
    assert_eq!(
        handle(&mut session, &json!({"op": "sell", "id": 4})),
        BattleResponse::error("invalid_target")
    );
    assert!(
        session
            .battle
            .as_ref()
            .expect("battle")
            .campaign_events()
            .is_empty(),
        "failed player sell must not emit Sold"
    );

    // Successful player sell records Sold once and forgets sale tracking.
    assert!(matches!(
        handle(&mut session, &json!({"op": "sell", "id": 3})),
        BattleResponse::State { .. }
    ));
    assert_eq!(
        session.battle.as_ref().expect("battle").campaign_events(),
        &[CampaignEvent::Sold { id: 3 }]
    );

    // Next mission tick observes then clears before effects — Sold must not linger.
    assert!(matches!(
        handle(&mut session, &json!({"op": "step", "ticks": 1})),
        BattleResponse::State { .. }
    ));
    assert!(
        session
            .battle
            .as_ref()
            .expect("battle")
            .campaign_events()
            .is_empty(),
        "apply_mission_tick clear must run after observe, before new effects"
    );
}

#[test]
fn non_campaign_player_sell_does_not_record_sold() {
    let rules = json!({
        "InfantryTypes": [["0", "E1"]],
        "BuildingTypes": [["0", "PROP"]],
        "E1": [["Strength", "100"], ["Speed", "4"], ["Sight", "5"]],
        "PROP": [["Strength", "200"], ["Cost", "400"], ["Sight", "2"]]
    });
    let mut session = BattleSession::new();
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [],
        "campaign": false,
        "rules": rules,
        "types": { "1": "E1", "2": "E1", "3": "PROP" },
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
            {"id": 2, "side": 1, "kind": 0, "x": 6, "y": 4, "hp": 100},
            {"id": 3, "side": 0, "kind": 2, "x": 3, "y": 2, "hp": 200}
        ]
    });
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    assert!(matches!(
        handle(&mut session, &json!({"op": "sell", "id": 3})),
        BattleResponse::State { .. }
    ));
    assert!(
        session
            .battle
            .as_ref()
            .expect("battle")
            .campaign_events()
            .is_empty(),
        "non-campaign sell must stay silent"
    );
}

/// Cross-tick: post-AI support-shaped power wounds clear on the next sim advance
/// (drive_support runs after economy AI reads combat_wounds).
#[test]
fn support_shaped_power_wounds_clear_on_next_step() {
    let rules = json!({
        "InfantryTypes": [["0", "E1"]],
        "E1": [["Strength", "100"], ["Speed", "4"], ["Sight", "5"]]
    });
    let mut session = BattleSession::new();
    let body = json!({
        "op": "start",
        "profileId": "ra2",
        "width": 8,
        "height": 6,
        "blocked": [],
        "campaign": false,
        "rules": rules,
        "types": { "1": "E1", "2": "E1" },
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
            {"id": 2, "side": 1, "kind": 0, "x": 4, "y": 1, "hp": 100}
        ]
    });
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    {
        let battle = session.battle.as_mut().expect("battle");
        // Mimic drive_support splash after AI wound ingest: source-free seat.
        assert!(battle.power_damage(2, 15, 0, 0, true) > 0);
        assert!(
            battle
                .combat_wounds()
                .iter()
                .any(|w| w.0 == 2 && w.3 == 0 && w.5 == 15),
            "support wound present before next step: {:?}",
            battle.combat_wounds()
        );
    }
    assert!(matches!(
        handle(&mut session, &json!({"op": "step", "ticks": 1})),
        BattleResponse::State { .. }
    ));
    let battle = session.battle.as_ref().expect("battle");
    assert!(
        battle
            .combat_wounds()
            .iter()
            .all(|w| !(w.0 == 2 && w.3 == 0 && w.5 == 15)),
        "prior support wound must clear on next advance: {:?}",
        battle.combat_wounds()
    );
}

#[test]
fn campaign_house_discovery_uses_visible_untagged_owners_and_country_indices() {
    for profile in ["ra2", "yuri"] {
        let mut body = start_body();
        body["profileId"] = json!(profile);
        body["campaign"] = json!(true);
        body["shroud"] = json!(true);
        body["width"] = json!(32);
        body["height"] = json!(32);
        body["rules"] = rules_sections();
        body["rules"]["Countries"] = json!([["0", "Home"], ["1", "Unused"]]);
        body["units"][1]["x"] = json!(25);
        body["units"][1]["y"] = json!(25);
        body["types"] = json!({"1":"E1", "2":"HTK", "3":"GACNST"});
        body["owners"] = json!({"1":"West","2":"East","3":"West"});
        body["scenario"] = json!({
            "Basic":[["Player","West"]],
            "Countries":[["0","Away"]],
            "Houses":[["0","West"],["1","East"]],
            "West":[["Country","Home"]],
            "East":[["Country","Away"]],
            "Tags":[["observe","0,Observe,seen"],["reveal","0,Reveal,show"],["wrong","0,Wrong,bad"]],
            "Triggers":[
                ["seen","East,<none>,Seen,0,1,1,1,0"],
                ["bad","East,<none>,Bad,0,1,1,1,0"],
                ["show","West,<none>,Show,0,1,1,1,0"]
            ],
            "Events":[["seen","1,5,0,2"],["bad","1,5,0,1"],["show","1,47,0,1"]],
            "Actions":[
                ["seen","1,11,0,SEEN,0,0,0,0,A"],
                ["bad","1,11,0,BAD,0,0,0,0,A"],
                ["show","2,16,0,0,0,0,0,0,A,51,0,0,0,0,0,0,A"]
            ]
        });
        let mut s = BattleSession::new();
        let started = handle(&mut s, &body);
        assert!(
            matches!(started, BattleResponse::State { tick: 0, .. }),
            "{started:?}"
        );
        s.step(8, &[]);
        s.step(7, &[]);
        assert!(s.mission.as_ref().unwrap().status().texts.is_empty());
        s.step(1, &[]);
        assert_eq!(s.mission.as_ref().unwrap().status().texts, ["SEEN"]);
    }
}

#[test]
fn a_reveal_crate_keeps_the_discoveries_of_the_step_before() {
    // Two tanks of East wait for event 4. A new building opens the cell of one
    // tank just before the crate shows the rest of the map.
    let start = || {
        let mut body = start_body();
        body["campaign"] = json!(true);
        body["shroud"] = json!(true);
        body["width"] = json!(32);
        body["height"] = json!(32);
        body["rules"] = rules_sections();
        body["units"][1]["x"] = json!(25);
        body["units"][1]["y"] = json!(25);
        body["units"].as_array_mut().unwrap().push(json!(
            {"id": 4, "side": 1, "kind": 1, "x": 25, "y": 5, "hp": 240}
        ));
        body["types"] = json!({"1":"E1", "2":"HTK", "3":"GACNST", "4":"HTK"});
        body["owners"] = json!({"1":"West","2":"East","3":"West","4":"East"});
        body["objectTags"] = json!({"2":"near", "4":"far"});
        body["scenario"] = json!({
            "Basic":[["Player","West"]],
            "Houses":[["0","West"],["1","East"]],
            "Tags":[["near","0,Near,near"],["far","0,Far,far"]],
            "Triggers":[["near","East,<none>,Near,0,1,1,1,0"],["far","East,<none>,Far,0,1,1,1,0"]],
            "Events":[["near","1,4,0,0"],["far","1,4,0,0"]],
            "Actions":[["near","1,11,0,NEAR,0,0,0,0,A"],["far","1,11,0,FAR,0,0,0,0,A"]]
        });
        let mut s = BattleSession::new();
        let started = handle(&mut s, &body);
        assert!(
            matches!(started, BattleResponse::State { tick: 0, .. }),
            "{started:?}"
        );
        let battle = s.battle.as_mut().unwrap();
        assert!(battle.field_seed_crate(2, 1, Some(PowerupKind::Reveal), false, None));
        s.dispatch(Request::Move {
            ids: vec![1],
            x: 2,
            y: 1,
        });
        s
    };
    let picked = |s: &BattleSession| s.battle.as_ref().unwrap().field_peek_crate(2, 1).is_none();
    let mut trial = start();
    let steps = (1..60)
        .find(|_| {
            trial.step(1, &[]);
            picked(&trial)
        })
        .expect("the soldier takes the crate");
    let mut s = start();
    for _ in 1..steps {
        s.step(1, &[]);
    }
    assert!(!picked(&s) && !s.explored_cell(25, 5));
    s.reveal_building_to(SIDE_PLAYER, 25, 24, 3);
    s.step(1, &[]);
    assert!(picked(&s) && s.explored_cell(25, 5));
    s.step(3, &[]);
    assert_eq!(s.mission.as_ref().unwrap().status().texts, ["NEAR"]);
}

#[test]
fn campaign_crate_pickup_delivers_tag_now_and_global_next_step() {
    for profile in ["ra2", "yuri"] {
        let mut body = start_body();
        body["profileId"] = json!(profile);
        body["campaign"] = json!(true);
        body["rules"] = rules_sections();
        body["types"] = json!({"1":"E1", "2":"HTK", "3":"GACNST"});
        body["owners"] = json!({"1":"West","2":"East","3":"West"});
        body["objectTags"] = json!({"1":"left", "2":"right"});
        body["scenario"] = json!({
            "Basic":[["Player","West"]],
            "Houses":[["0","West"],["1","East"]],
            "Tags":[["left","2,Left,tag"],["right","0,Right,other"],["any","2,Any,global"]],
            "Triggers":[
                ["tag","West,<none>,Picked,0,1,1,1,0"],
                ["other","East,<none>,Other,0,1,1,1,0"],
                ["global","West,<none>,Any,0,1,1,1,0"]
            ],
            "Events":[["tag","1,49,0,123"],["other","1,49,0,0"],["global","1,50,0,999"]],
            "Actions":[
                ["tag","1,11,0,LOCAL,0,0,0,0,A"],
                ["other","1,11,0,OTHER,0,0,0,0,A"],
                ["global","1,11,0,GLOBAL,0,0,0,0,A"]
            ]
        });
        let mut s = BattleSession::new();
        let started = handle(&mut s, &body);
        assert!(
            matches!(started, BattleResponse::State { tick: 0, .. }),
            "{started:?}"
        );
        let battle = s.battle.as_mut().unwrap();
        assert!(battle.field_seed_crate(2, 1, Some(PowerupKind::Money), false, Some(100)));
        s.dispatch(Request::Move {
            ids: vec![1],
            x: 2,
            y: 1,
        });
        for _ in 0..60 {
            s.step(1, &[]);
            if s.battle.as_ref().unwrap().field_peek_crate(2, 1).is_none() {
                break;
            }
            assert!(s.mission.as_ref().unwrap().status().texts.is_empty());
        }
        assert_eq!(s.mission.as_ref().unwrap().status().texts, ["LOCAL"]);
        s.step(1, &[]);
        assert_eq!(
            s.mission.as_ref().unwrap().status().texts,
            ["LOCAL", "GLOBAL"]
        );
        s.step(2, &[]);
        assert_eq!(
            s.mission.as_ref().unwrap().status().texts,
            ["LOCAL", "GLOBAL"]
        );
    }
}

fn base_operations_setup() -> serde_json::Value {
    json!({
        "op":"start","profileId":"yuri","width":32,"height":16,"blocked":[],"campaign":true,
        "rules": {
            "General":[["BuildupTime",".01"],["SovietCrew","Guard"],["SovietSurvivorDivisor","250"],
                       ["RepairRate",".016"],["RepairStep","8"],["RepairPercent","15%"]],
            "IQ":[["RepairSell","2"]],"AI":[["CreditReserve","100"]],
            "Countries":[["0","North"],["1","South"]],
            "North":[["Side","GDI"]],"South":[["Side","Nod"]],
            "BuildingTypes":[["0","Post"]],"InfantryTypes":[["0","Guard"]],
            "Guard":[["Strength","125"],["Sight","3"],["Speed","4"],["Primary","Rifle"]],
            "Rifle":[["Damage","5"],["Range","3"],["ROF","10"],["Warhead","Rounds"]],
            "Rounds":[["Verses","100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"]],
            "Post":[["Strength","750"],["Cost","600"],["Crewed","yes"],["BuildupFrames","4"],["Repairable","yes"]]
        },
        "types":{"1":"Guard","2":"Guard","3":"Post","4":"Post"},
        "owners":{"1":"Local","2":"Blue","3":"Blue","4":"Gold"},
        "objectTags":{"3":"tag"},
        "units":[
            {"id":1,"side":0,"kind":0,"x":2,"y":2,"hp":100},
            {"id":2,"side":1,"kind":0,"x":24,"y":4,"hp":100},
            {"id":3,"side":1,"kind":2,"x":22,"y":7,"hp":800},
            {"id":4,"side":1,"kind":2,"x":26,"y":7,"hp":800}],
        "scenario":{
            "Basic":[["Player","Local"]],
            "Houses":[["0","Local"],["1","Blue"],["2","Gold"]],
            "Local":[["Country","North"]],
            "Blue":[["Country","South"],["Allies","Blue,Gold"],["Credits","10"],["IQ","2"]],
            "Gold":[["Country","South"],["Allies","Blue,Gold"],["Credits","10"],["IQ","1"]]
        }
    })
}

#[test]
fn scripted_sale_keeps_the_site_then_releases_crew_and_credits_to_the_original_house() {
    for (action, fire) in [("1,60,0,0,0,0,0,0,A", false), ("1,9,0,1,0,0,0,0,A", true)] {
        let mut req = base_operations_setup();
        req["scenario"]["Tags"] = json!([["tag", "0,Sale,sell"]]);
        req["scenario"]["Triggers"] = json!([["sell", "Blue,<none>,Sell,0,1,1,1,0"]]);
        req["scenario"]["Events"] = json!([["sell", "1,8,0,0"]]);
        req["scenario"]["Actions"] = json!([["sell", action]]);
        let mut session = BattleSession::new();
        let result = handle(&mut session, &req);
        assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
        let blue = session.campaign_house_slot("Blue").unwrap();
        let local = session.battle.as_ref().unwrap().credits();
        assert_eq!(session.sale_animation(3), Some(false));
        assert_eq!(session.sale_animation(4), None);
        assert_eq!(session.battle.as_ref().unwrap().units().len(), 4);
        handle(&mut session, &json!({"op":"step","ticks":2}));
        assert_eq!(session.sale_animation(3), Some(true));
        let b = session.battle.as_ref().unwrap();
        assert_eq!(b.units().len(), 6);
        assert_eq!(b.mission_house(5), Some(blue));
        assert_eq!(b.mission_house(6), Some(blue));
        assert_eq!(session.unit_meta[&5].type_id.as_deref(), Some("Guard"));
        assert_eq!(session.mission.as_ref().unwrap().plans[1].credits, 1000);
        handle(&mut session, &json!({"op":"step","ticks":6}));
        let b = session.battle.as_ref().unwrap();
        assert!(unit_by_sorted_id(b.units(), 3).is_none());
        assert!(unit_by_sorted_id(b.units(), 4).is_some());
        assert_eq!(session.mission.as_ref().unwrap().plans[1].credits, 1600);
        assert_eq!(session.mission.as_ref().unwrap().plans[2].credits, 1000);
        assert_eq!(b.credits(), local);
        assert!(session.drain_sale_cues().next().is_none());
        for _ in 0..12 {
            assert!(matches!(
                handle(&mut session, &json!({"op":"step","ticks":8})),
                BattleResponse::State { .. }
            ));
        }
        let b = session.battle.as_ref().unwrap();
        assert_eq!(unit_by_sorted_id(b.units(), 2).unwrap().x < 24, fire);
    }
}

#[test]
fn occupied_refinery_bib_preserves_the_native_site_and_the_vehicle() {
    for profile in ["ra2", "yuri"] {
        // The authored foundation straddles one blocked tile. Only its bib
        // may share ground traffic, and it remains reserved for construction.
        let request: StartRequest = serde_json::from_value(json!({
            "profileId":profile, "width":8, "height":6, "campaign":true, "blocked":[10],
            "rules":{
                "BuildingTypes":[["0","MILL"]],
                "VehicleTypes":[["0","CAR"]],
                "MILL":[["Strength","800"],["Foundation","4x3"],["Bib","yes"],["Refinery","yes"]],
                "CAR":[["Strength","240"],["Speed","6"]]
            },
            "types":{"1":"MILL","2":"CAR"}, "foundations":{"1":[4,3]},
            "units":[
                {"id":1,"side":0,"kind":2,"x":1,"y":1,"hp":800},
                {"id":2,"side":0,"kind":1,"x":4,"y":2,"hp":240}
            ]
        }))
        .unwrap();
        let mut session = BattleSession::new();
        let result = session.start_native(
            request,
            NativeOpening {
                playable: vec![true; 48],
                ground_levels: vec![0; 48],
                facings: &HashMap::new(),
                terrain: Vec::new(),
                overlays: Vec::new(),
                smudges: Vec::new(),
                ramps: Vec::new(),
                terrain_objects: Vec::new(),
                bridges: Vec::new(),
            },
        );
        assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
        let b = session.battle.as_ref().unwrap();
        let vehicle = unit_by_sorted_id(b.units(), 2).unwrap();
        assert_eq!((vehicle.x, vehicle.y), (4, 2));
        assert_eq!(b.structure_size(1), Some((4, 3)));
        assert!(b.has_refinery_dock(1));
        assert!(!b.can_place(4, 1, 1, 1));
    }
}

#[test]
fn an_authored_shipyard_on_a_shore_launches_only_into_open_water() {
    for profile in ["ra2", "yuri"] {
        // A 2 x 2 yard with one land tile and one open berth on its east.
        let request = || -> StartRequest {
            serde_json::from_value(json!({
                "profileId":profile, "width":8, "height":6, "campaign":true, "blocked":[],
                "waterBits":encode_blocked_bits(8,6,&[17,19,25,26]),
                "rules":{
                    "BuildingTypes":[["0","YARD"]],
                    "VehicleTypes":[["0","FERRY"]],
                    "YARD":[["WaterBound","yes"],["Naval","yes"],["Factory","UnitType"],
                            ["Strength","1000"],["Foundation","2x2"]],
                    "FERRY":[["Naval","yes"],["Locomotor","Hover"],["Strength","240"],
                             ["Speed","6"],["Prerequisite","YARD"]]
                },
                "types":{"3":"YARD"}, "foundations":{"3":[2,2]},
                "units":[
                    {"id":1,"side":0,"kind":0,"x":1,"y":1,"hp":100},
                    {"id":2,"side":1,"kind":1,"x":6,"y":4,"hp":240},
                    {"id":3,"side":1,"kind":2,"x":1,"y":2,"hp":200}
                ]
            }))
            .unwrap()
        };
        let start = |session: &mut BattleSession, req| {
            let result = session.start_native(
                req,
                NativeOpening {
                    playable: vec![true; 48],
                    ground_levels: vec![0; 48],
                    facings: &HashMap::new(),
                    terrain: Vec::new(),
                    overlays: Vec::new(),
                    smudges: Vec::new(),
                    ramps: Vec::new(),
                    terrain_objects: Vec::new(),
                    bridges: Vec::new(),
                },
            );
            assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
        };
        let mut session = BattleSession::new();
        let mut skirmish = request();
        skirmish.campaign = false;
        start(&mut session, skirmish);
        assert_eq!(session.battle.as_ref().unwrap().structure_size(3), None);

        // A missing tile or a second ground unit cannot be covered by a yard.
        let mut absent = request();
        absent.void_bits = encode_blocked_bits(8, 6, &[18]);
        start(&mut session, absent);
        assert_eq!(session.battle.as_ref().unwrap().structure_size(3), None);
        let mut occupied = request();
        occupied.units[1].x = 2;
        occupied.units[1].y = 2;
        start(&mut session, occupied);
        assert_eq!(session.battle.as_ref().unwrap().structure_size(3), None);

        start(&mut session, request());
        let b = session.battle.as_mut().unwrap();
        assert_eq!(b.structure_size(3), Some((2, 2)));
        assert!(b.structure_on_cell(2, 2));
        let rules = session.rules.as_ref().unwrap();
        let ferry = rules.get("FERRY").unwrap();
        let lane = factory::campaign_slot(rules, ferry).unwrap();
        assert_eq!(lane, factory::catalog::P_SHIP);
        let mut live = LiveBattle::new(b, rules, &mut session.unit_meta, &mut session.next_id);
        let id = session
            .factory
            .release_campaign_product(&mut live, ferry, 3, lane, None, |_, _| {})
            .expect("open water just outside the foundation");
        let ship = unit_by_sorted_id(live.battle.units(), id).unwrap();
        assert_eq!((ship.x, ship.y, ship.side), (3, 2, 1));
        assert_eq!(
            session
                .factory
                .release_campaign_product(&mut live, ferry, 3, lane, None, |_, _| {}),
            Err(rera21_sim::battle::ExitRefusal::Sealed)
        );
        assert_eq!(b.scenario_sell(&[3]), [3]);
        assert!(b.can_place(2, 2, 1, 1));
        assert!(b.can_place_water(1, 2, 1, 1));
        assert!(!b.can_place_water(1, 2, 2, 2));
    }
}

#[test]
fn maritime_native_sites_use_physical_tiles_and_real_strength_without_changing_construction() {
    for (profile, campaign) in [("ra2", false), ("yuri", true)] {
        let request = || -> StartRequest {
            serde_json::from_value(json!({
                "profileId": profile, "width":8, "height":6, "campaign":campaign,
                "blocked":[4], "waterBits":encode_blocked_bits(8,6,&[17,18,19,25,26,27]),
                "rules":{
                    "BuildingTypes":[["0","PIER"],["1","POST"]],
                    "PIER":[["WaterBound","yes"],["Strength","1000"],["Foundation","2x2"]],
                    "POST":[["Capturable","yes"],["Strength","750"],["Foundation","2x1"]]
                },
                "types":{"3":"PIER","4":"POST"},
                "foundations":{"3":[2,2],"4":[2,1]},
                "units":[
                    {"id":1,"side":0,"kind":0,"x":1,"y":1,"hp":100},
                    {"id":2,"side":1,"kind":1,"x":6,"y":4,"hp":240},
                    {"id":3,"side":3,"kind":2,"x":1,"y":2,"hp":200},
                    {"id":4,"side":3,"kind":2,"x":3,"y":0,"hp":400}
                ]
            }))
            .unwrap()
        };
        let mut req = request();
        req.map_health.extend([(3, 64), (4, 128)]);
        let start = |session: &mut BattleSession, req| {
            session.start_native(
                req,
                NativeOpening {
                    playable: vec![true; 48],
                    ground_levels: vec![0; 48],
                    facings: &HashMap::new(),
                    terrain: Vec::new(),
                    overlays: Vec::new(),
                    smudges: Vec::new(),
                    ramps: Vec::new(),
                    terrain_objects: Vec::new(),
                    bridges: Vec::new(),
                },
            )
        };
        let mut session = BattleSession::new();
        // Occupied campaign structures, like neutral sites, are authored
        // on tiles which may be impassable. A void is never a valid anchor.
        let owned = || {
            let mut req = request();
            req.units[3].side = 0;
            req.blocked = vec![3];
            req
        };
        let result = start(&mut session, owned());
        if campaign {
            assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
            assert_eq!(
                session.battle.as_ref().unwrap().structure_size(4),
                Some((2, 1))
            );
        } else {
            assert_eq!(result, BattleResponse::error("invalid_layout"));
        }
        let mut owned = owned();
        owned.void_bits = encode_blocked_bits(8, 6, &[3]);
        assert_eq!(
            start(&mut session, owned),
            BattleResponse::error("invalid_layout")
        );
        let mut invalid = request();
        invalid.void_bits = encode_blocked_bits(8, 6, &[4]);
        assert_eq!(
            start(&mut session, invalid),
            BattleResponse::error("invalid_layout")
        );
        let mut overlap = request();
        overlap.units[0].y = 3;
        assert_eq!(
            start(&mut session, overlap),
            BattleResponse::error("invalid_layout")
        );
        let parked = || {
            let mut parked = request();
            parked.blocked.push(38);
            parked.types.insert("2".into(), "BOAT".into());
            let rules = parked.rules.as_mut().unwrap();
            rules.insert("VehicleTypes".into(), vec![("0".into(), "BOAT".into())]);
            rules.insert(
                "BOAT".into(),
                vec![
                    ("Strength".into(), "240".into()),
                    ("SpeedType".into(), "Hover".into()),
                    ("Locomotor".into(), "Hover".into()),
                ],
            );
            parked
        };
        let mut empty = parked();
        empty.void_bits = encode_blocked_bits(8, 6, &[38]);
        assert_eq!(
            start(&mut session, empty),
            BattleResponse::error("invalid_layout")
        );
        let result = start(&mut session, parked());
        if campaign {
            assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
        } else {
            assert_eq!(result, BattleResponse::error("invalid_layout"));
        }
        let response = start(&mut session, req);
        assert!(
            matches!(response, BattleResponse::State { .. }),
            "{response:?}"
        );
        let b = session.battle.as_mut().unwrap();
        assert_eq!(b.structure_size(3), Some((2, 2)));
        assert_eq!(b.structure_size(4), Some((2, 1)));
        assert_eq!(unit_by_sorted_id(b.units(), 3).unwrap().hp, 250);
        assert_eq!(unit_by_sorted_id(b.units(), 4).unwrap().hp, 375);
        assert!(b.structure_on_cell(2, 3));
        assert!(b.structure_on_cell(4, 0));
        assert!(!b.can_place_water(2, 3, 1, 1));
        assert!(b.can_place_water(3, 3, 1, 1));
        b.set_campaign(true);
        assert_eq!(b.scenario_sell(&[3, 4]), [3, 4]);
        assert!(b.can_place_water(2, 3, 1, 1));
        assert!(!b.can_place(2, 3, 1, 1));
        assert!(b.can_place(3, 0, 1, 1));
        assert!(!b.can_place(4, 0, 1, 1));
    }
}

#[test]
fn campaign_repairs_charge_only_the_eligible_house_on_the_global_clock() {
    let mut req = base_operations_setup();
    req["units"][2]["hp"] = json!(400);
    req["units"][3]["hp"] = json!(400);
    let mut session = BattleSession::new();
    let result = handle(&mut session, &req);
    assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
    let local = session.battle.as_ref().unwrap().credits();
    for (ticks, hp, credits) in [(1, 383, 999), (8, 383, 999), (5, 383, 999), (1, 391, 998)] {
        handle(&mut session, &json!({"op":"step","ticks":ticks}));
        let b = session.battle.as_ref().unwrap();
        assert_eq!(unit_by_sorted_id(b.units(), 3).unwrap().hp, hp);
        assert_eq!(unit_by_sorted_id(b.units(), 4).unwrap().hp, 375);
        assert!(b.repairing_structure(3));
        assert!(!b.can_repair_structure(3));
        assert!(!b.repairing_structure(4));
        assert_eq!(session.mission.as_ref().unwrap().plans[1].credits, credits);
        assert_eq!(session.mission.as_ref().unwrap().plans[2].credits, 1000);
        assert_eq!(b.credits(), local);
    }
}

#[test]
fn campaign_repair_start_respects_map_flag_control_reserve_and_house_delay() {
    for gate in ["map", "control", "reserve", "delay"] {
        let mut req = base_operations_setup();
        req["units"][2]["hp"] = json!(400);
        match gate {
            "map" => req["mapRepairDisabled"] = json!([3]),
            "control" => req["scenario"]["Blue"]
                .as_array_mut()
                .unwrap()
                .push(json!(["PlayerControl", "yes"])),
            "reserve" => req["scenario"]["Blue"][2][1] = json!("0"),
            _ => {
                req["owners"]["4"] = json!("Blue");
                req["units"][3]["hp"] = json!(400);
                req["rules"]["Normal"] = json!([["RepairDelay", ".1"]]);
            }
        }
        let mut session = BattleSession::new();
        let result = handle(&mut session, &req);
        assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
        for _ in 0..2 {
            handle(&mut session, &json!({"op":"step","ticks":8}));
        }
        let b = session.battle.as_ref().unwrap();
        assert_eq!(b.repairing_structure(3), gate == "delay", "{gate}");
        assert_eq!(
            unit_by_sorted_id(b.units(), 3).unwrap().hp,
            if gate == "delay" { 391 } else { 375 },
            "{gate}"
        );
        assert!(!b.repairing_structure(4), "{gate}");
    }
}

#[test]
fn skirmish_repair_finishes_a_partial_step_with_the_opponent_balance() {
    let mut req = base_operations_setup();
    req["campaign"] = json!(false);
    req["skirmishAi"] = json!(true);
    req.as_object_mut().unwrap().remove("scenario");
    req["units"][2]["hp"] = json!(797);
    let mut session = BattleSession::new();
    let result = handle(&mut session, &req);
    assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
    let local = session.battle.as_ref().unwrap().credits();
    let ai = session.opponents[0].credits();
    handle(&mut session, &json!({"op":"step","ticks":1}));
    let b = session.battle.as_ref().unwrap();
    assert_eq!(unit_by_sorted_id(b.units(), 3).unwrap().hp, 750);
    assert!(!b.repairing_structure(3));
    assert_eq!(session.opponents[0].credits(), ai - 1);
    assert_eq!(b.credits(), local);
}

#[test]
fn campaign_strike_uses_the_granting_houses_own_waypoint() {
    let mut body = para_support_start("0.1");
    body["campaign"] = json!(true);
    body["width"] = json!(40);
    body["height"] = json!(40);
    body["scenario"] = json!({
        "Basic":[["Player","Blue"]],
        "Houses":[["0","Blue"],["1","Amber"],["2","Gold"]],
        "Blue":[["Country","North"]],
        "Amber":[["Country","South"],["IQ","4"]],
        "Gold":[["Country","East"],["IQ","0"]],
        "Waypoints":[["2","12015"],["3","17021"]],
        "Tags":[["a","0,n,first"],["b","0,n,last"]],
        "Triggers":[["first","Amber,<none>,n,0,1,1,1,0"],["last","Gold,<none>,n,0,1,1,1,0"]],
        "Events":[["first","1,13,0,1"],["last","1,13,0,1"]],
        "Actions":[["first","2,135,0,2,0,0,0,0,C,38,0,0,0,0,0,0,A"],["last","1,135,0,3,0,0,0,0,D"]]
    });
    body["rules"]["Countries"] = json!([["0", "North"], ["1", "South"], ["2", "East"]]);
    body["rules"]["North"] = json!([["Side", "GDI"]]);
    body["rules"]["South"] = json!([["Side", "Nod"]]);
    body["rules"]["East"] = json!([["Side", "Nod"]]);
    body["rules"]["IQ"] = json!([["SuperWeapons", "4"], ["MaxIQLevels", "5"]]);
    body["rules"]["ParaDrop"][0][1] = json!("LightningStorm");
    body["rules"]["General"] = json!([
        ["LightningDeferment", "100"],
        ["LightningStormDuration", "50"]
    ]);
    body["types"] = json!({"1":"GACNST","2":"GAPAD","3":"GACNST"});
    body["owners"] = json!({"1":"Blue","2":"Amber","3":"Gold"});
    body["units"] = json!([
        {"id":1,"side":0,"kind":2,"x":5,"y":5,"hp":800},
        {"id":2,"side":1,"kind":2,"x":30,"y":25,"hp":800},
        {"id":3,"side":1,"kind":2,"x":30,"y":30,"hp":800}
    ]);
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    for _ in 0..128 {
        handle(&mut session, &json!({"op":"step","ticks":1}));
        if let Some(views) = session.support.effect_views() {
            let e = &views[0];
            assert_eq!((e.kind, e.x, e.y), ("storm", 15, 12));
            return;
        }
    }
    panic!("No strike launched");
}

#[test]
fn campaign_strike_finds_an_enemy_house_that_joined_the_player() {
    let mut body = para_support_start("0.1");
    body["campaign"] = json!(true);
    body["width"] = json!(40);
    body["height"] = json!(40);
    body["rules"]["Countries"] = json!([["0", "North"], ["1", "South"], ["2", "East"]]);
    body["rules"]["North"] = json!([["Side", "GDI"]]);
    body["rules"]["South"] = json!([["Side", "Nod"]]);
    body["rules"]["East"] = json!([["Side", "Nod"]]);
    body["rules"]["IQ"] = json!([["SuperWeapons", "4"], ["MaxIQLevels", "5"]]);
    body["rules"]["ParaDrop"][0][1] = json!("LightningStorm");
    body["rules"]["General"] = json!([
        ["LightningDeferment", "100"],
        ["LightningStormDuration", "50"]
    ]);
    body["types"] = json!({"1":"GACNST","2":"GAPAD","3":"GACNST"});
    body["owners"] = json!({"1":"Blue","2":"Amber","3":"Gold"});
    body["units"] = json!([
        {"id":1,"side":0,"kind":2,"x":5,"y":5,"hp":800},
        {"id":2,"side":1,"kind":2,"x":30,"y":25,"hp":800},
        {"id":3,"side":1,"kind":2,"x":20,"y":30,"hp":800}
    ]);
    // Amber declares war on Gold. Gold stays neutral or makes a treaty with Blue.
    for gold in ["1,22,0,0,0,0,0,0,A", "1,37,0,0,0,0,0,0,A"] {
        body["scenario"] = json!({
            "Basic":[["Player","Blue"]],
            "Houses":[["0","Blue"],["1","Amber"],["2","Gold"]],
            "Blue":[["Country","North"]],
            "Amber":[["Country","South"],["IQ","4"]],
            "Gold":[["Country","East"],["IQ","0"]],
            "Tags":[["a","0,n,first"],["b","0,n,last"]],
            "Triggers":[["first","Amber,<none>,n,0,1,1,1,0"],["last","Gold,<none>,n,0,1,1,1,0"]],
            "Events":[["first","1,13,0,1"],["last","1,13,0,1"]],
            "Actions":[["first","1,38,0,2,0,0,0,0,A"],["last",gold]]
        });
        let mut session = BattleSession::new();
        let open = handle(&mut session, &body);
        assert!(matches!(open, BattleResponse::State { .. }), "{open:?}");
        let storm = (0..256).find_map(|_| {
            handle(&mut session, &json!({"op":"step","ticks":1}));
            let views = session.support.effect_views()?;
            Some((views[0].kind, views[0].x, views[0].y))
        });
        // The centre of the only building of Gold.
        assert_eq!(storm, Some(("storm", 22, 32)), "{gold}");
        let allied = session
            .mission
            .as_ref()
            .unwrap()
            .houses_allied("Gold", "Blue");
        assert_eq!(allied, gold.starts_with("1,37"));
    }
}

#[test]
fn campaign_building_crew_hunt_after_escaping_without_a_trigger() {
    for profile in ["ra2", "yuri"] {
        let mut req = base_operations_setup();
        req["profileId"] = json!(profile);
        req["foundations"] = json!({"3":[3,3]});
        let mut session = BattleSession::new();
        let result = handle(&mut session, &req);
        assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
        assert!(session.battle.as_mut().unwrap().power_destroy(3, 0));
        session.step(1, &[]);
        let b = session.battle.as_ref().unwrap();
        assert_eq!(b.mission_house(5), session.campaign_house_slot("Blue"));
        assert!(b.inventory_mission(5) == Some(rera21_sim::battle::RecruitMission::Hunt));
        let advanced = (0..24).any(|_| {
            session.step(8, &[]);
            let b = session.battle.as_ref().unwrap();
            unit_by_sorted_id(b.units(), 5).is_some_and(|u| u.x < 20)
        });
        assert!(
            advanced,
            "{profile} {:?}",
            session.battle.as_ref().unwrap().units()
        );
    }
}

#[test]
fn campaign_house_hunt_releases_the_armed_miner_from_harvest() {
    use rera21_sim::battle::RecruitMission;
    for profile in ["ra2", "yuri"] {
        for event in ["1,8,0,0", "1,13,0,2"] {
            let mut req = base_operations_setup();
            req["profileId"] = json!(profile);
            req["rules"]["VehicleTypes"] = json!([["0", "Hauler"], ["1", "Truck"]]);
            req["rules"]["Hauler"] = json!([
                ["Strength", "100"],
                ["Harvester", "yes"],
                ["Speed", "4"],
                ["Locomotor", "Drive"],
                ["Primary", "Rifle"],
                ["OpportunityFire", "yes"]
            ]);
            req["rules"]["Truck"] = json!([
                ["Strength", "100"],
                ["Harvester", "yes"],
                ["Speed", "4"],
                ["Locomotor", "Drive"]
            ]);
            req["units"][1]["kind"] = json!(1);
            req["types"]["2"] = json!("Hauler");
            req["units"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id":5,"side":1,"kind":1,"x":24,"y":10,"hp":100}));
            req["owners"]["5"] = json!("Blue");
            req["types"]["5"] = json!("Truck");
            req["guarding"] = json!([2, 5]);
            req["scenario"]["Tags"] = json!([["tag", "0,Hunt,go"]]);
            req["scenario"]["Triggers"] = json!([["go", "Blue,<none>,Hunt,0,1,1,1,0"]]);
            req["scenario"]["Events"] = json!([["go", event]]);
            req["scenario"]["Actions"] = json!([["go", "1,6,0,1,0,0,0,0,A"]]);
            let mut session = BattleSession::new();
            let result = handle(&mut session, &req);
            assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
            for _ in 0..24 {
                session.step(8, &[]);
            }
            let b = session.battle.as_ref().unwrap();
            assert!(
                b.inventory_mission(2) == Some(RecruitMission::Hunt),
                "{profile} {event}"
            );
            assert!(unit_by_sorted_id(b.units(), 2).unwrap().x < 20);
            assert!(b.inventory_mission(5) != Some(RecruitMission::Hunt));
            assert_eq!(unit_by_sorted_id(b.units(), 5).unwrap().x, 24);
        }
    }
}

#[test]
fn vehicle_crew_has_its_house_before_the_first_object_turn() {
    let mut req = base_operations_setup();
    req["rules"]["General"].as_array_mut().unwrap().extend([
        json!(["CrewEscape", "100%"]),
        json!(["AlliedCrew", "Driver"]),
    ]);
    req["rules"]["InfantryTypes"]
        .as_array_mut()
        .unwrap()
        .push(json!(["1", "Driver"]));
    req["rules"]["Driver"] = json!([["Strength", "80"], ["Speed", "4"]]);
    req["rules"]["VehicleTypes"] = json!([["0", "Transport"]]);
    req["rules"]["Transport"] = json!([["Strength", "240"], ["Crewed", "yes"]]);
    for i in 0..2 {
        req["units"][i]["kind"] = json!(1);
        req["units"][i]["hp"] = json!(240);
        req["types"][(i + 1).to_string()] = json!("Transport");
    }
    let mut session = BattleSession::new();
    let result = handle(&mut session, &req);
    assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
    let b = session.battle.as_mut().unwrap();
    assert!(b.power_destroy(1, 0));
    assert!(b.power_destroy(2, 0));
    handle(&mut session, &json!({"op":"step","ticks":1}));
    let b = session.battle.as_ref().unwrap();
    for (id, kind, owner, limit) in [(5, "Driver", "Local", 40), (6, "Guard", "Blue", 62)] {
        assert_eq!(session.unit_meta[&id].type_id.as_deref(), Some(kind));
        assert_eq!(b.mission_house(id), session.campaign_house_slot(owner));
        assert!((5..=limit).contains(&unit_by_sorted_id(b.units(), id).unwrap().hp));
    }
}
fn engineer_mission(controlled: bool, defender: u8) -> BattleSession {
    let mut s = BattleSession::new();
    let mut body = start_body();
    body["campaign"] = json!(true);
    body["rules"] = capturable_site_rules();
    body["scenario"] = json!({
        "Basic": [["Player","Home"]],
        "Houses": [["0","Home"], ["1","Rescue"], ["2","Depot"]],
        "Home": [["Allies",if controlled { "Rescue,Depot" } else { "Rescue" }]],
        "Rescue": [["Allies","Home"], ["PlayerControl", if controlled { "yes" } else { "no" }]],
        "Depot": [["Allies","Depot"]]
    });
    body["types"] = json!({"1":"ENG","2":"HTK","3":"GAGAP"});
    body["owners"] = json!({"1":"Rescue","2":"Home","3":"Depot"});
    body["foundations"] = json!({"3":[1,1]});
    body["units"] = json!([
        {"id":1,"side":if controlled { 2 } else { 1 },"kind":0,"x":2,"y":2,"hp":100},
        {"id":2,"side":0,"kind":1,"x":7,"y":5,"hp":240},
        {"id":3,"side":defender,"kind":2,"x":3,"y":2,"hp":800}
    ]);
    let result = handle(&mut s, &body);
    assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
    s
}

#[test]
fn controlled_engineer_can_claim_a_site_allied_only_to_the_viewer() {
    let mut s = engineer_mission(true, 2);
    assert!(matches!(
        s.contextual_order(&[1], 3),
        Some(Request::Capture { id: 1, target: 3 })
    ));
    assert!(matches!(
        s.dispatch(Request::Capture { id: 1, target: 3 }),
        BattleResponse::State { .. }
    ));
    s.step(8, &[]);
    let m = s.mission.as_ref().unwrap();
    assert!(m.owns(3, "Rescue"));
    assert!(!m.owns(3, "Home"));
    assert!(!m.owns(3, "Depot"));
}

#[test]
fn scripted_engineer_updates_campaign_owner_before_house_actions() {
    for defender in [1, 3] {
        let mut s = engineer_mission(false, defender);
        assert!(s.contextual_order(&[1], 3).is_none());
        let house = s.campaign_house_slot("Rescue").unwrap();
        assert!(s.mission.as_ref().unwrap().owns(3, "Depot"));
        assert!(
            s.battle
                .as_mut()
                .unwrap()
                .script_engage_structure(1, &[1], 3)
        );
        for _ in 0..12 {
            s.step(8, &[]);
            if s.campaign_unit_house(3) == Some(house) {
                break;
            }
        }
        assert_eq!(s.campaign_unit_house(3), Some(house));
        let m = s.mission.as_ref().unwrap();
        assert!(m.owns(3, "Rescue"));
        assert!(!m.owns(3, "Depot"));
        assert!(!m.owns(3, "Home"));
    }
}

#[test]
fn campaign_uniform_respects_the_current_controller_on_a_shared_side() {
    use rera21_sim::battle::DisguiseKind;
    let mut req = start_body();
    req["rules"] = rules_sections();
    req["rules"]["InfantryTypes"] = json!([["0", "E1"], ["1", "Scout"]]);
    req["rules"]["Scout"] = json!([
        ["Strength", "100"],
        ["Speed", "4"],
        ["CanDisguise", "yes"],
        ["Primary", "none"]
    ]);
    req["campaign"] = json!(true);
    req["units"][0]["side"] = json!(2);
    req["types"] = json!({"1":"Scout", "2":"HTK", "3":"GACNST"});
    let mut s = BattleSession::new();
    let result = handle(&mut s, &req);
    assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
    let uniform = s.rules.as_ref().unwrap().get("E1").unwrap().index + 1;
    let b = s.battle.as_mut().unwrap();
    b.configure_mission_houses(Some(1), []);
    b.assign_mission_house(1, 7);
    assert!(b.abilities_disguise_as(1, DisguiseKind::Infantry, uniform));
    assert_eq!(s.infantry_uniform(1, 2).unwrap().type_id, "E1");
    s.battle
        .as_mut()
        .unwrap()
        .set_mission_controlled_houses([7]);
    assert_eq!(s.infantry_uniform(1, 2).unwrap().type_id, "Scout");
    s.battle.as_mut().unwrap().assign_mission_house(1, 8);
    assert_eq!(s.infantry_uniform(1, 2).unwrap().type_id, "E1");
}

#[test]
fn outpost_weapon_waits_for_commissioning_and_tracks_the_new_enemy() {
    for profile in ["ra2", "yuri"] {
        for needs_engineer in [false, true] {
            let mut req = base_operations_setup();
            req["profileId"] = json!(profile);
            req["rules"]["General"] = json!([["NormalTargetingDelay", "27"]]);
            req["rules"]["Guard"] = json!([["Strength", "125"], ["Speed", "4"]]);
            req["rules"]["Post"] = json!([
                ["Strength", "800"],
                ["Sight", "5"],
                ["Capturable", "yes"],
                ["NeedsEngineer", if needs_engineer { "yes" } else { "no" }],
                ["Primary", "Rifle"]
            ]);
            req["units"][0]["x"] = json!(20);
            req["units"][0]["y"] = json!(7);
            req["units"][1]["x"] = json!(22);
            req["units"][1]["y"] = json!(5);
            let mut session = BattleSession::new();
            let result = handle(&mut session, &req);
            assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
            let b = session.battle.as_mut().unwrap();
            let shoots = |b: &mut Battle, target| {
                (0..160).any(|_| {
                    b.tick();
                    b.shots().iter().any(|s| s.from == 3 && s.to == target)
                })
            };
            assert_eq!(shoots(b, 1), !needs_engineer, "{profile}");
            assert_eq!(b.scenario_transfer(&[3], SIDE_PLAYER), [3]);
            assert!(shoots(b, 2), "{profile} {needs_engineer}");
        }
    }
}

#[test]
fn armed_civilian_guard_and_retaliation_follow_the_mission_target_flag() {
    for (insignificant, distance, expected) in [
        ("yes", 4, &[][..]),
        ("yes", 1, &[(2, 1), (1, 2)][..]),
        ("no", 4, &[(1, 2)][..]),
    ] {
        let mut req = base_operations_setup();
        req["profileId"] = json!("ra2");
        req["rules"]["General"] = json!([["NormalTargetingDelay", "27"]]);
        req["rules"]["InfantryTypes"] = json!([["0", "Sentry"], ["1", "Civilian"]]);
        req["rules"]["Guard"] = json!([["Rate", ".03"]]);
        req["rules"]["Sentry"] = json!([
            ["Strength", "125"],
            ["Sight", "5"],
            ["Speed", "4"],
            ["Primary", "Rifle"]
        ]);
        req["rules"]["Civilian"] = json!([
            ["Strength", "50"],
            ["Sight", "2"],
            ["Speed", "4"],
            ["Primary", "Pistol"],
            ["Civilian", "yes"],
            ["Fraidycat", "yes"],
            ["ThreatPosed", "0"],
            ["Insignificant", insignificant]
        ]);
        req["rules"]["Pistol"] = json!([
            ["Damage", "2"],
            ["Range", "3"],
            ["ROF", "20"],
            ["Warhead", "Rounds"]
        ]);
        req["rules"]["Rifle"][1][1] = json!("5");
        req["types"]["1"] = json!("Sentry");
        req["units"][1]["x"] = json!(2 + distance);
        req["units"][1]["y"] = json!(2);
        req["types"]["2"] = json!("Civilian");
        req["guarding"] = json!([1, 2]);
        let mut session = BattleSession::new();
        let result = handle(&mut session, &req);
        assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
        let b = session.battle.as_mut().unwrap();
        let mut fired = Vec::new();
        for _ in 0..150 {
            b.tick();
            fired.extend(b.shots().iter().map(|s| (s.from, s.to)));
            if !expected.is_empty() && fired.len() >= expected.len() {
                break;
            }
        }
        assert_eq!(
            fired,
            expected,
            "{insignificant} {distance} {:?}",
            b.units()
        );
    }
}

#[test]
fn a_spy_takes_the_map_share_from_the_refinery_house_only() {
    for profile in ["ra2", "yuri"] {
        let mut body = start_body();
        body["blocked"] = json!([]);
        body["profileId"] = json!(profile);
        body["campaign"] = json!(true);
        body["scenario"] = json!({
            "Basic":[["Player","Blue"]],
            "Houses":[["0","Blue"],["1","Amber"],["2","Gold"]],
            "Blue":[["Country","North"]],
            "Amber":[["Country","South"],["Credits","500"]],
            "Gold":[["Country","South"],["Credits","250"]]
        });
        body["rules"] = json!({
            "Countries":[["0","North"],["1","South"]],
            "North":[["Side","GDI"]],
            "South":[["Side","Nod"]],
            "General":[["SpyMoneyStealPercent",".05"]],
            "BuildingTypes":[["0","STORE"]],
            "InfantryTypes":[["0","AGENT"]],
            "STORE":[["Strength","800"],["Storage","200"],["Spyable","yes"]],
            "AGENT":[["Strength","100"],["Infiltrate","yes"],["Speed","4"]]
        });
        body["types"] = json!({"1":"STORE","2":"STORE","3":"STORE","4":"AGENT"});
        body["owners"] = json!({"1":"Blue","2":"Amber","3":"Gold","4":"Blue"});
        body["units"] = json!([
            {"id":1,"side":0,"kind":2,"x":1,"y":1,"hp":800},
            {"id":2,"side":1,"kind":2,"x":4,"y":3,"hp":800},
            {"id":3,"side":1,"kind":2,"x":7,"y":1,"hp":800},
            {"id":4,"side":0,"kind":0,"x":3,"y":3,"hp":100}
        ]);
        let mut session = BattleSession::new();
        let open = handle(&mut session, &body);
        assert!(matches!(open, BattleResponse::State { .. }), "{open:?}");
        let amber = session.campaign_house_slot("Amber").unwrap();
        let gold = session.campaign_house_slot("Gold").unwrap();
        session.step(1, &[]);
        let balance = session.battle.as_ref().unwrap().credits();
        let order = session.contextual_order(&[4], 2).unwrap();
        session.dispatch(order);
        session.step(1, &[]);
        assert_eq!(session.battle.as_ref().unwrap().credits(), balance + 2500);
        let mission = session.mission.as_mut().unwrap();
        assert_eq!(*mission.house_balance_mut(amber).unwrap(), 47500);
        assert_eq!(*mission.house_balance_mut(gold).unwrap(), 25000);

        // A scripted visit between rival houses on the same tactical side
        // must still settle after the visiting unit leaves the roster.
        body["owners"]["4"] = json!("Gold");
        body["units"][3]["side"] = json!(1);
        let mut session = BattleSession::new();
        assert!(matches!(
            handle(&mut session, &body),
            BattleResponse::State { .. }
        ));
        session.step(1, &[]);
        let battle = session.battle.as_mut().unwrap();
        let player = battle.credits();
        assert!(battle.script_engage_structure(1, &[4], 2));
        session.step(1, &[]);
        let battle = session.battle.as_ref().unwrap();
        assert!(battle.units().iter().all(|unit| unit.id != 4));
        assert_eq!(battle.credits(), player);
        let mission = session.mission.as_mut().unwrap();
        assert_eq!(*mission.house_balance_mut(amber).unwrap(), 47500);
        assert_eq!(*mission.house_balance_mut(gold).unwrap(), 27500);
    }
}
