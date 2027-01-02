//! Where a miner looks for ore when its field is used up.
use super::*;

const MINER: u32 = 2;
/// First column of the second field.
const FAR: i32 = 34;

#[derive(Clone, Copy)]
struct Scene {
    campaign: bool,
    /// 0 is the player, 1 is a computer house.
    side: u8,
    /// Cell of a soldier of the player.
    scout: [i32; 2],
}

const MISSION: Scene = Scene {
    campaign: true,
    side: 0,
    scout: [2, 14],
};

/// A refinery and a miner next to a small field. The other field is 24 cells
/// away.
fn start(scene: Scene) -> BattleSession {
    let house = if scene.side == 0 { "West" } else { "Red" };
    let body = json!({
        "op": "start", "profileId": "ra2", "campaign": scene.campaign, "shroud": true,
        "width": 48, "height": 16, "blocked": [],
        "ore": [[11,6,2],[11,7,2],[FAR,6,500],[FAR,7,500]],
        "units": [
            {"id":1, "side":scene.side, "kind":2, "x":3, "y":5, "hp":900},
            {"id":MINER, "side":scene.side, "kind":1, "x":13, "y":6, "hp":240},
            {"id":3, "side":0, "kind":0, "x":scene.scout[0], "y":scene.scout[1], "hp":100},
            {"id":4, "side":1, "kind":0, "x":46, "y":14, "hp":100}
        ],
        "types": {"1":"Mill","2":"Hauler","3":"Scout","4":"Scout"},
        "owners": {"1":house,"2":house,"3":"West","4":"Red"},
        "foundations": {"1":[4,3]},
        "rules": {
            "InfantryTypes": [["0","Scout"]], "VehicleTypes": [["0","Hauler"]],
            "BuildingTypes": [["0","Mill"]],
            "Scout": [["Strength","100"],["Sight","3"],["Speed","4"]],
            "Mill": [["Strength","900"],["Sight","4"],["Refinery","yes"],["Foundation","4x3"]],
            "Hauler": [["Strength","600"],["Sight","4"],["Speed","8"],["Harvester","yes"],
                       ["Storage","4"],["Dock","Mill"],
                       ["Locomotor","{4A582741-9839-11d1-B709-00A024DDAFD1}"]]
        },
        "scenario": {
            "Basic": [["Player","West"]],
            "Houses": [["0","West"],["1","Red"]],
            "West": [["Country","Americans"],["PlayerControl","yes"]],
            "Red": [["Country","Russians"]]
        }
    });
    let mut session = BattleSession::new();
    let state = handle(&mut session, &body);
    assert!(matches!(state, BattleResponse::State { .. }), "{state:?}");
    session
}

/// Whether the miner comes to the second field within the next steps.
fn reaches_far_field(session: &mut BattleSession) -> bool {
    (0..1500).any(|_| {
        session.step(1, &[]);
        let units = session.battle.as_ref().unwrap().units();
        unit_by_sorted_id(units, MINER).unwrap().x >= FAR
    })
}

#[test]
fn a_miner_of_the_player_only_finds_ore_that_has_been_explored_in_a_mission() {
    let cases = [
        (MISSION, false),
        (
            Scene {
                scout: [FAR, 9],
                ..MISSION
            },
            true,
        ),
        (Scene { side: 1, ..MISSION }, true),
        (
            Scene {
                campaign: false,
                ..MISSION
            },
            true,
        ),
    ];
    for (i, (scene, found)) in cases.into_iter().enumerate() {
        assert_eq!(reaches_far_field(&mut start(scene)), found, "case {i}");
    }
}

#[test]
fn an_order_sends_a_miner_to_ore_in_the_shroud() {
    let mut session = start(MISSION);
    assert!(!reaches_far_field(&mut session));
    let credits = session.battle.as_ref().unwrap().credits();
    assert!(credits > 0, "the first field is delivered");
    assert!(!session.explored_cell(FAR, 6));
    session.dispatch(Request::Move {
        ids: vec![MINER],
        x: FAR,
        y: 6,
    });
    assert!(reaches_far_field(&mut session));
    for _ in 0..1500 {
        session.step(1, &[]);
    }
    assert!(session.battle.as_ref().unwrap().credits() > credits);
}
