//! A Floating Disc drains a building from above its middle until it leaves.
use super::*;

const SAUCER: u32 = 1;
const SECOND: u32 = 2;
const PLANT: u32 = 3;
const MILL: u32 = 4;
const SITE: (i32, i32) = (20, 10);

fn start() -> BattleSession {
    configure(|_| {})
}

fn configure(edit: impl FnOnce(&mut serde_json::Value)) -> BattleSession {
    let mut body = json!({
        "op": "start", "profileId": "yuri", "campaign": true,
        "width": 40, "height": 24, "blocked": [],
        "units": [
            {"id":1, "side":0, "kind":1, "x":11, "y":6, "hp":400},
            {"id":2, "side":0, "kind":1, "x":30, "y":16, "hp":400},
            {"id":3, "side":1, "kind":2, "x":4, "y":16, "hp":1000},
            {"id":4, "side":1, "kind":2, "x":SITE.0, "y":SITE.1, "hp":1000}
        ],
        "owners":{"1":"Blue","2":"Blue","3":"Red","4":"Red"},
        "scenario":{
            "Basic":[["Player","Blue"]], "Houses":[["0","Blue"],["1","Red"]],
            "Blue":[["Country","Greeks"]], "Red":[["Country","Russians"],["Credits","3"]]
        },
        "types": {"1":"Saucer","2":"Saucer","3":"Plant","4":"Mill"},
        "foundations": {"3":[2,2],"4":[4,3]},
        "rules": {
            "CombatDamage": [["DrainMoneyFrameDelay","30"],["DrainMoneyAmount","20"]],
            "BuildingTypes": [["0","Plant"],["1","Mill"]],
            "VehicleTypes": [["0","Saucer"]],
            "Plant": [["Strength","1000"],["Power","200"],["Drainable","yes"]],
            "Mill": [["Strength","1000"],["Refinery","yes"],["Drainable","yes"]],
            "Saucer": [["Strength","400"],["Speed","15"],["ROT","100"],["Sight","9"],
                       ["Primary","Heat"],["Secondary","Siphon"],
                       ["Locomotor","Jumpjet"],["MovementZone","Fly"],["BalloonHover","yes"],
                       ["HoverAttack","yes"],["JumpjetHeight","750"],["JumpjetSpeed","16"],
                       ["JumpjetClimb","8"],["JumpjetCrash","15"],["JumpjetTurnRate","100"]],
            "Heat": [["Damage","10"],["Range","4"],["ROF","20"],["Projectile","Shot"],
                     ["Warhead","Round"],["OmniFire","yes"]],
            "Siphon": [["Damage","1"],["Range","1.5"],["ROF","50"],["Projectile","Shot"],
                       ["Warhead","Round"],["CellRangefinding","yes"],["OmniFire","yes"],
                       ["FireOnce","yes"],["DrainWeapon","yes"],["FireWhileMoving","no"]],
            "Shot": [["Inviso","yes"]],
            "Round": [["Verses","100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"]]
        }
    });
    edit(&mut body);
    let mut session = BattleSession::new();
    let state = handle(&mut session, &body);
    assert!(matches!(state, BattleResponse::State { .. }), "{state:?}");
    session
}

fn order(session: &mut BattleSession, request: Request) {
    let state = session.dispatch(request);
    assert!(matches!(state, BattleResponse::State { .. }), "{state:?}");
}

fn attack(session: &mut BattleSession, id: u32, target: u32) {
    let ids = vec![id];
    order(session, Request::Attack { ids, target });
}

fn rays(session: &BattleSession) -> Vec<(u32, u32)> {
    session.visible_drains().collect()
}

fn money(session: &BattleSession) -> u32 {
    session.battle.as_ref().unwrap().credits()
}

fn place(session: &BattleSession, id: u32) -> (i32, i32) {
    let units = session.battle.as_ref().unwrap().units();
    unit_by_sorted_id(units, id)
        .map(|unit| (unit.x, unit.y))
        .unwrap()
}

fn run(session: &mut BattleSession, steps: usize) {
    for _ in 0..steps {
        session.step(1, &[]);
    }
}

/// Steps until the first ray appears.
fn until_ray(session: &mut BattleSession) {
    for _ in 0..600 {
        session.step(1, &[]);
        if !rays(session).is_empty() {
            return;
        }
    }
    panic!("no ray, the Disc is at {:?}", place(session, SAUCER))
}

#[test]
fn a_ray_of_the_player_stays_and_pays_every_thirty_steps() {
    let mut session = start();
    attack(&mut session, SAUCER, MILL);
    until_ray(&mut session);
    let before = money(&session);
    for step in 1..=300 {
        session.step(1, &[]);
        assert_eq!(rays(&session), [(SAUCER, MILL)], "step {step}");
        // The middle of a building of 4 by 3 cells.
        assert_eq!(place(&session, SAUCER), (SITE.0 + 2, SITE.1 + 1));
    }
    assert_eq!(money(&session) - before, 200);
}

#[test]
fn a_ray_ends_when_the_disc_leaves_or_stops() {
    let away = Request::Move {
        ids: vec![SAUCER],
        x: 30,
        y: 6,
    };
    let stop = Request::Stop { ids: vec![SAUCER] };
    for request in [away, stop] {
        let mut session = start();
        attack(&mut session, SAUCER, MILL);
        until_ray(&mut session);
        run(&mut session, 40);
        order(&mut session, request);
        run(&mut session, 90);
        assert_eq!(rays(&session), []);
        assert!(!on_mill(&session, SAUCER));
        let before = money(&session);
        run(&mut session, 90);
        assert_eq!(money(&session), before);
    }
}

#[test]
fn a_second_disc_gets_nothing_from_the_same_building() {
    let mut session = start();
    attack(&mut session, SAUCER, MILL);
    attack(&mut session, SECOND, MILL);
    until_ray(&mut session);
    let first = rays(&session);
    for _ in 0..300 {
        session.step(1, &[]);
        assert_eq!(rays(&session), first);
    }
    let other = if first[0].0 == SAUCER { SECOND } else { SAUCER };
    assert!(!on_mill(&session, other));
    assert_ne!(place(&session, SAUCER), place(&session, SECOND));
    let world = session.battle.as_mut().unwrap();
    assert!(!world.script_can_attack(0, &[SAUCER, SECOND], MILL));
    assert!(world.script_can_attack(0, &[SAUCER, SECOND], PLANT));
    world.script_attack(0, &[SAUCER, SECOND], PLANT);
    run(&mut session, 500);
    session
        .battle
        .as_mut()
        .unwrap()
        .script_guard(0, &[SAUCER, SECOND]);
    run(&mut session, 100);
    let links = rays(&session);
    assert!(links.contains(&first[0]), "{links:?}");
    assert!(links.contains(&(other, PLANT)), "{links:?}");
}

#[test]
fn a_drained_power_plant_cuts_the_power_of_its_owner() {
    let mut session = start();
    let cut = |s: &BattleSession| s.battle.as_ref().unwrap().grid_drained(1);
    attack(&mut session, SAUCER, PLANT);
    assert!(!cut(&session));
    until_ray(&mut session);
    for _ in 0..200 {
        session.step(1, &[]);
        assert!(cut(&session));
    }
}

fn on_mill(s: &BattleSession, id: u32) -> bool {
    let (x, y) = place(s, id);
    (SITE.0..SITE.0 + 4).contains(&x) && (SITE.1..SITE.1 + 3).contains(&y)
}

fn bank<'a>(session: &'a mut BattleSession, house: &str) -> &'a mut u32 {
    let slot = session.campaign_house_slot(house).unwrap();
    session
        .mission
        .as_mut()
        .unwrap()
        .house_balance_mut(slot)
        .unwrap()
}

#[test]
fn reissuing_an_attached_attack_vacates_the_station_and_allows_a_new_link() {
    let mut session = start();
    attack(&mut session, SAUCER, MILL);
    until_ray(&mut session);
    attack(&mut session, SAUCER, MILL);
    assert_eq!(rays(&session), [(SAUCER, MILL)]);
    run(&mut session, 120);
    assert!(rays(&session).is_empty());
    assert!(!on_mill(&session, SAUCER));
    attack(&mut session, SECOND, MILL);
    until_ray(&mut session);
    assert_eq!(rays(&session), [(SECOND, MILL)]);
}

#[test]
fn a_refinery_pays_on_scenario_steps_and_resumes_when_new_funds_arrive() {
    let mut session = start();
    *bank(&mut session, "Red") = 0;
    let before = money(&session);
    attack(&mut session, SAUCER, MILL);
    until_ray(&mut session);
    run(&mut session, 100);
    assert_eq!(money(&session), before);
    assert_eq!(rays(&session), [(SAUCER, MILL)]);
    *bank(&mut session, "Red") = 27;
    let mut remaining = 27u32;
    for _ in 0..90 {
        session.step(1, &[]);
        if session
            .battle
            .as_ref()
            .unwrap()
            .tick_count()
            .is_multiple_of(30)
        {
            remaining = remaining.saturating_sub(20u32);
        }
        assert_eq!(*bank(&mut session, "Red"), remaining);
        assert_eq!(money(&session), before + 27 - remaining);
    }
}

#[test]
fn computer_rays_credit_the_actual_house_even_across_a_shared_side() {
    for player_pays in [true, false] {
        let mut session = configure(|body| {
            body["scenario"]["Blue"] = json!([["Country", "Greeks"], ["Credits", "10"]]);
            body["scenario"]["Houses"] = json!([["0", "Blue"], ["1", "Red"], ["2", "Gold"]]);
            body["scenario"]["Gold"] = json!([["Country", "British"], ["Credits", "1"]]);
            body["owners"]["1"] = json!("Gold");
            body["units"][0]["side"] = json!(1);
            if player_pays {
                body["owners"]["4"] = json!("Blue");
                body["units"][3]["side"] = json!(0);
            }
        });
        let initial = money(&session);
        *bank(&mut session, "Gold") = u32::MAX - 37;
        *bank(&mut session, "Red") = 53;
        session
            .battle
            .as_mut()
            .unwrap()
            .script_attack(1, &[SAUCER], MILL);
        until_ray(&mut session);
        run(&mut session, 120);
        assert_eq!(
            *bank(&mut session, "Gold"),
            u32::MAX,
            "initial={initial}, player_pays={player_pays}"
        );
        assert_eq!(
            *bank(&mut session, "Red"),
            if player_pays { 53 } else { 16 }
        );
        assert_eq!(
            money(&session),
            if player_pays { initial - 37 } else { initial }
        );
    }
}

#[test]
fn a_late_arrival_approaches_the_occupied_roof_without_sharing_its_station() {
    let mut session = start();
    attack(&mut session, SAUCER, MILL);
    until_ray(&mut session);
    let origin = place(&session, SECOND);
    attack(&mut session, SECOND, MILL);
    for _ in 0..400 {
        run(&mut session, 1);
        assert_ne!(place(&session, SAUCER), place(&session, SECOND));
        assert_eq!(rays(&session), [(SAUCER, MILL)]);
    }
    assert_ne!(place(&session, SECOND), origin);
    assert!(!on_mill(&session, SECOND));
}

#[test]
fn absent_payment_interval_uses_the_default_but_zero_disables_transfers() {
    for (timing, expected) in [(None, 7), (Some("0"), 0)] {
        let mut session = configure(|body| {
            body["rules"]["CombatDamage"] = json!([["DrainMoneyAmount", "7"]]);
            if let Some(delay) = timing {
                body["rules"]["CombatDamage"] =
                    json!([["DrainMoneyAmount", "7"], ["DrainMoneyFrameDelay", delay]]);
            }
        });
        attack(&mut session, SAUCER, MILL);
        until_ray(&mut session);
        let before = money(&session);
        run(&mut session, 100);
        assert_eq!(money(&session) - before, expected);
    }
}

#[test]
fn a_sustained_ray_does_not_block_primary_fire_at_another_building() {
    let mut session = configure(|body| {
        body["rules"]["Heat"] = json!([
            ["Damage", "90"],
            ["Range", "7"],
            ["ROF", "80"],
            ["Projectile", "Shot"],
            ["Speed", "40"],
            ["DiskLaser", "yes"],
            ["Warhead", "Round"],
            ["OmniFire", "yes"]
        ]);
        body["units"][2]["x"] = json!(SITE.0 + 4);
        body["units"][2]["y"] = json!(SITE.1);
    });
    attack(&mut session, SAUCER, MILL);
    until_ray(&mut session);
    attack(&mut session, SAUCER, PLANT);
    assert_eq!(
        session
            .battle
            .as_ref()
            .unwrap()
            .current_weapon_range_256(SAUCER),
        Some(7 * 256)
    );
    let plant_hp = |s: &BattleSession| {
        unit_by_sorted_id(s.battle.as_ref().unwrap().units(), PLANT)
            .unwrap()
            .hp
    };
    let before = plant_hp(&session);
    run(&mut session, 200);
    assert_eq!(rays(&session), [(SAUCER, MILL)]);
    assert!(plant_hp(&session) < before);
}
