//! Attacks on an occupied tank bunker. A computer team drives its tank into
//! the bunker, and the player attacks with ordinary commands and guards.
use super::*;

const TANK: u32 = 1;
const BUNKER: u32 = 2;
const FIRST: u32 = 3;

/// One bunker of the computer and the player's attackers. A team drives its
/// tank into the bunker at once. `extra` holds the sections of the attacking
/// type and its weapons.
fn arena(attackers: &[(&str, u8, i32, i32)], extra: serde_json::Value) -> BattleSession {
    field(1, attackers, extra)
}

/// `side` owns the bunker and the tank. The attackers belong to the other side.
/// Against the player, the team consists of one `Gun`. It leaves after 12
/// seconds and stands guard at cell (12, 10).
fn field(side: u8, attackers: &[(&str, u8, i32, i32)], extra: serde_json::Value) -> BattleSession {
    let house = |side: u8| ["Blues", "Reds"][usize::from(side)];
    let mut units = vec![
        json!({"id": TANK, "side": side, "kind": 1, "x": 5, "y": 7, "hp": 240}),
        json!({"id": BUNKER, "side": side, "kind": 2, "x": 8, "y": 6, "hp": 800}),
    ];
    let mut types = json!({"1": "Lodger", "2": "Berth"});
    let mut owners = json!({"1": house(side), "2": house(side)});
    for (id, &(name, kind, x, y)) in (FIRST..).zip(attackers) {
        units.push(json!({"id": id, "side": 1 - side, "kind": kind, "x": x, "y": y, "hp": 240}));
        types[id.to_string()] = json!(name);
        owners[id.to_string()] = json!(house(1 - side));
    }
    let mut rules = json!({
        "BuildingTypes": [["0", "Berth"]],
        "VehicleTypes": [["0", "Lodger"], ["1", "Hull"]],
        "InfantryTypes": [["0", "Walker"]],
        "General": [["GuardAreaTargetingDelay", "15"]],
        "Berth": [["Strength", "1000"], ["Armor", "concrete"], ["Bunker", "yes"],
                  ["NumberImpassableRows", "0"], ["ThreatPosed", "0"]],
        "Lodger": [["Strength", "300"], ["Armor", "heavy"], ["Speed", "6"], ["Turret", "yes"],
                   ["Primary", "Popgun"], ["ROT", "5"]],
        "Popgun": [["Damage", "1"], ["Range", "5"], ["ROF", "200"], ["Projectile", "Ray"],
                   ["Warhead", "Plain"]],
        "Hull": [["Strength", "400"], ["Armor", "heavy"], ["Speed", "6"], ["Turret", "yes"],
                 ["ROT", "5"]],
        "Walker": [["Strength", "400"], ["Armor", "none"], ["Speed", "4"]],
        "Ray": [["Inviso", "yes"]],
        "Shell": [["Arcing", "true"], ["Image", "120MM"]],
        "Rocket": [["ROT", "60"], ["Image", "DRAGON"], ["Arm", "2"]],
        "Plain": [["Verses", "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"]],
        "Blast": [["Verses", "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"],
                  ["CellSpread", ".3"], ["PercentAtMax", "1"]],
        "Piercing": [["Verses", "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"],
                     ["PenetratesBunker", "yes"]],
        "PiercingBlast": [["Verses", "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"],
                          ["CellSpread", ".4"], ["PercentAtMax", "1"], ["PenetratesBunker", "yes"]]
    });
    for (section, rows) in extra.as_object().unwrap() {
        match rules.get_mut(section) {
            Some(known) => {
                let known = known.as_array_mut().unwrap();
                known.extend(rows.as_array().unwrap().iter().cloned());
            }
            None => rules[section] = rows.clone(),
        }
    }
    let (member, script, start) = if side == 1 {
        ("1,Lodger", ["61,0", "5,900"], "1,8,0,0")
    } else {
        ("1,Gun", ["3,0", "5,900"], "1,13,0,12")
    };
    let body = json!({
        "op": "start", "profileId": "yuri", "width": 24, "height": 16, "blocked": [],
        "campaign": true, "units": units, "types": types, "owners": owners, "rules": rules,
        "foundations": {"2": [2, 2]},
        "scenario": {
            "Basic": [["Player", "Blues"]],
            "Blues": [["Country", "Greeks"], ["Allies", "Blues"]],
            "Reds": [["Country", "Russians"], ["Allies", "Reds"]],
            "Houses": [["0", "Blues"], ["1", "Reds"]],
            "Waypoints": [["0", "10012"]],
            "ScriptTypes": [["0", "script"]],
            "script": [["0", script[0]], ["1", script[1]]],
            "TaskForces": [["0", "force"]],
            "force": [["0", member]],
            "TeamTypes": [["0", "team"]],
            "team": [["House", "Reds"], ["TaskForce", "force"], ["Script", "script"], ["Full", "yes"]],
            "Tags": [["tag", "0,Start,trigger"]],
            "Triggers": [["trigger", "Reds,<none>,Start,0,1,1,1,0"]],
            "Events": [["trigger", start]],
            "Actions": [["trigger", "1,4,0,team,0,0,0,0,A"]]
        }
    });
    let mut session = BattleSession::new();
    let response = handle(&mut session, &body);
    assert!(
        matches!(response, BattleResponse::State { .. }),
        "{response:?}"
    );
    session
}

fn hp(session: &BattleSession, id: u32) -> i32 {
    unit_by_sorted_id(session.battle.as_ref().unwrap().units(), id).map_or(0, |u| u.hp)
}

fn sheltered(session: &BattleSession) -> bool {
    session.battle.as_ref().unwrap().bunker_host(TANK) == Some(BUNKER)
}

fn run(session: &mut BattleSession, steps: u32) {
    for _ in 0..steps {
        session.step(1, &[]);
    }
}

fn park(session: &mut BattleSession) {
    for _ in 0..600 {
        if sheltered(session) {
            return;
        }
        session.step(1, &[]);
    }
    panic!("the tank did not enter the bunker");
}

/// The attackers wait far away while the tank parks.
const FAR: &[(&str, u8, i32, i32)] = &[("Gun", 1, 18, 7), ("Gun", 1, 18, 9)];

fn gun(projectile: &str, warhead: &str) -> serde_json::Value {
    json!({
        "VehicleTypes": [["2", "Gun"]],
        "Gun": [["Strength", "400"], ["Armor", "heavy"], ["Speed", "6"], ["Turret", "yes"],
                ["ROT", "5"], ["Primary", "Cannon"]],
        "Cannon": [["Damage", "60"], ["Range", "5"], ["ROF", "20"], ["Speed", "40"],
                   ["Projectile", projectile], ["Warhead", warhead]]
    })
}

fn attack(session: &mut BattleSession, target: u32) {
    assert!(session.can_attack(&[FIRST, FIRST + 1], target));
    let response = session.dispatch(Request::Attack {
        ids: vec![FIRST, FIRST + 1],
        target,
    });
    assert!(
        matches!(response, BattleResponse::State { .. }),
        "{response:?}"
    );
}

/// Step until both the tank and the bunker are gone, and return the health of
/// the tank when the bunker fell and that of the bunker when the tank fell.
fn siege(session: &mut BattleSession) -> (Option<i32>, Option<i32>) {
    let (mut tank, mut bunker) = (None, None);
    for _ in 0..3000 {
        session.step(1, &[]);
        let now = (hp(session, TANK), hp(session, BUNKER));
        if now.1 <= 0 {
            tank.get_or_insert(now.0);
        }
        if now.0 <= 0 {
            bunker.get_or_insert(now.1);
        }
        if now.0 <= 0 && (now.1 <= 0 || bunker.is_some()) {
            break;
        }
    }
    (tank, bunker)
}

#[test]
fn an_attack_order_on_the_tank_destroys_its_bunker_first() {
    for (projectile, warhead) in [
        ("Ray", "Plain"),
        ("Ray", "Blast"),
        ("Shell", "Blast"),
        ("Rocket", "Blast"),
    ] {
        let mut session = arena(FAR, gun(projectile, warhead));
        park(&mut session);
        assert_eq!(
            session.group_pointer(&[FIRST, FIRST + 1], TANK),
            Some(MemberAction::Fire)
        );
        attack(&mut session, TANK);
        for id in [FIRST, FIRST + 1] {
            let battle = session.battle.as_ref().unwrap();
            assert_eq!(
                battle.player_order_target(id),
                Some(rera21_sim::battle::OrderTarget::Attack { target: TANK })
            );
        }
        // The same order continues against the tank once the bunker is lost.
        let (tank, _) = siege(&mut session);
        assert_eq!(tank, Some(300), "{projectile} {warhead}");
        assert_eq!(hp(&session, TANK), 0, "{projectile} {warhead}");
    }
}

#[test]
fn a_shell_at_the_bunker_spares_the_tank() {
    for projectile in ["Shell", "Rocket"] {
        let mut session = arena(FAR, gun(projectile, "Blast"));
        park(&mut session);
        attack(&mut session, BUNKER);
        assert_eq!(siege(&mut session).0, Some(300), "{projectile}");
    }
}

#[test]
fn a_piercing_warhead_reaches_only_the_tank_while_it_lives() {
    for target in [TANK, BUNKER] {
        for (projectile, warhead) in [
            ("Ray", "Piercing"),
            ("Ray", "PiercingBlast"),
            ("Shell", "PiercingBlast"),
            ("Rocket", "PiercingBlast"),
        ] {
            let mut session = arena(FAR, gun(projectile, warhead));
            park(&mut session);
            attack(&mut session, target);
            let mut wounds = 0;
            for _ in 0..600 {
                let before = hp(&session, TANK);
                session.step(1, &[]);
                let after = hp(&session, TANK);
                if after <= 0 {
                    break;
                }
                wounds += i32::from(after < before);
                assert_eq!(hp(&session, BUNKER), 1000, "{target} {projectile}");
            }
            assert!(wounds > 1, "{target} {projectile} {warhead}");
            assert_eq!(hp(&session, TANK), 0, "{target} {projectile} {warhead}");
        }
    }
}

/// From cell (12, 7) this weapon reaches the tank only between the walls.
fn sentry() -> serde_json::Value {
    let mut extra = gun("Shell", "Blast");
    extra["Cannon"] = json!([
        ["Damage", "10"],
        ["Range", "3.7"],
        ["ROF", "20"],
        ["Speed", "40"],
        ["Projectile", "Shell"],
        ["Warhead", "Blast"]
    ]);
    extra
}

#[test]
fn guards_and_defences_fire_at_the_tank_without_an_order() {
    let mut extra = sentry();
    extra["BuildingTypes"] = json!([["1", "Turret"]]);
    extra["Turret"] = json!([
        ["Strength", "400"],
        ["Armor", "steel"],
        ["Turret", "yes"],
        ["ROT", "5"],
        ["Primary", "Cannon"]
    ]);
    for (name, kind) in [("Gun", 1), ("Turret", 2)] {
        let mut session = arena(&[(name, kind, 12, 7)], extra.clone());
        park(&mut session);
        let start = (hp(&session, TANK), hp(&session, BUNKER));
        assert!(start.0 > 0);
        for _ in 0..200 {
            session.step(1, &[]);
            assert_eq!(hp(&session, TANK), start.0, "{name}");
        }
        assert!(hp(&session, BUNKER) < start.1, "{name} did not fire");
    }
}

#[test]
fn beams_and_markers_take_the_bunker_instead_of_the_tank() {
    for flag in ["Temporal", "IsLocomotor", "Airstrike"] {
        let mut extra = gun("Ray", "Beam");
        extra["Beam"] = json!([
            [
                "Verses",
                "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"
            ],
            [flag, "yes"]
        ]);
        let mut session = arena(FAR, extra);
        park(&mut session);
        attack(&mut session, TANK);
        let battle = session.battle.as_ref().unwrap();
        assert_eq!(
            battle.player_order_target(FIRST),
            Some(rera21_sim::battle::OrderTarget::Attack { target: BUNKER }),
            "{flag}"
        );
    }
}

#[test]
fn close_combat_gas_control_and_parasites_cannot_be_aimed_at_the_tank() {
    let weapon = |range: &str, flag: &str, limbo: &str| {
        let mut extra = gun("Ray", "Special");
        extra["Special"] = json!([
            [
                "Verses",
                "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"
            ],
            ["CellSpread", "1"],
            [flag, "yes"]
        ]);
        extra["Cannon"] = json!([
            ["Damage", "60"],
            ["Range", range],
            ["ROF", "20"],
            ["Projectile", "Ray"],
            ["Warhead", "Special"],
            ["LimboLaunch", limbo]
        ]);
        extra
    };
    for (range, flag, limbo) in [
        ("1.4", "Wood", "no"),
        ("5", "Psychedelic", "no"),
        ("5", "MindControl", "no"),
        ("1.8", "Parasite", "yes"),
    ] {
        let mut session = arena(FAR, weapon(range, flag, limbo));
        assert!(session.can_attack(&[FIRST], TANK), "{flag} in the open");
        park(&mut session);
        assert!(!session.can_attack(&[FIRST], TANK), "{flag}");
        assert_eq!(
            session.group_pointer(&[FIRST], TANK),
            Some(MemberAction::NoFire),
            "{flag}"
        );
    }
    // Half a cell more is enough for an ordinary weapon.
    let mut session = arena(FAR, weapon("1.5", "Wood", "no"));
    park(&mut session);
    assert!(session.can_attack(&[FIRST], TANK));
}

#[test]
fn both_halves_are_hurt_until_the_tank_has_parked() {
    let mut session = arena(&[("Gun", 1, 12, 7)], sentry());
    // The guard fires while the walls rise around the tank.
    let mut both = false;
    for _ in 0..600 {
        if sheltered(&session) {
            break;
        }
        session.step(1, &[]);
        both |= hp(&session, TANK) < 300 && hp(&session, BUNKER) < 1000;
    }
    assert!(both, "the tank was protected before it had parked");
    let parked = hp(&session, TANK);
    assert!(parked > 0);
    run(&mut session, 100);
    assert_eq!(hp(&session, TANK), parked);
}

#[test]
fn a_planter_inspects_the_sheltered_tank() {
    let mut extra = gun("Ray", "Plain");
    extra["Walker"] = json!([["Primary", "Charge"]]);
    extra["Charge"] = json!([
        ["Damage", "2500"],
        ["Range", "1.5"],
        ["ROF", "20"],
        ["Projectile", "Ray"],
        ["Warhead", "Plain"],
        ["SabotageCursor", "yes"]
    ]);
    let mut session = arena(&[("Walker", 0, 18, 7)], extra);
    assert_eq!(
        session.group_pointer(&[FIRST], TANK),
        Some(MemberAction::Sabotage)
    );
    park(&mut session);
    assert_eq!(session.group_pointer(&[FIRST], TANK), None);
    assert!(!session.can_attack(&[FIRST], TANK));
    assert!(session.can_attack(&[FIRST], BUNKER));
}

#[test]
fn a_parasite_that_attacks_on_the_pad_comes_along_and_does_no_harm() {
    let mut extra = gun("Ray", "Leech");
    extra["Leech"] = json!([
        [
            "Verses",
            "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"
        ],
        ["Parasite", "yes"]
    ]);
    extra["Cannon"] = json!([
        ["Damage", "20"],
        ["Range", "1.8"],
        ["ROF", "15"],
        ["Speed", "40"],
        ["Projectile", "Ray"],
        ["Warhead", "Leech"],
        ["LimboLaunch", "yes"]
    ]);
    let mut session = arena(&[("Gun", 1, 11, 9)], extra);
    let pad = |s: &BattleSession| {
        unit_by_sorted_id(s.battle.as_ref().unwrap().units(), TANK).is_some_and(|u| u.x == 8)
    };
    while !pad(&session) {
        session.step(1, &[]);
    }
    session.dispatch(Request::Attack {
        ids: vec![FIRST],
        target: TANK,
    });
    park(&mut session);
    let battle = session.battle.as_ref().unwrap();
    assert!(battle.is_infested(TANK));
    let arrived = hp(&session, TANK);
    assert!(
        arrived < 300,
        "the parasite did not bite before the walls rose"
    );
    run(&mut session, 200);
    assert!(sheltered(&session));
    assert_eq!(hp(&session, TANK), arrived);
}

#[test]
fn a_lifting_beam_that_arrives_late_leaves_the_tank_in_place() {
    let mut extra = gun("Ray", "Beam");
    extra["Beam"] = json!([
        [
            "Verses",
            "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%"
        ],
        ["IsLocomotor", "yes"]
    ]);
    extra["Cannon"] = json!([
        ["Damage", "5000"],
        ["Range", "3"],
        ["ROF", "20"],
        ["Projectile", "Ray"],
        ["Warhead", "Beam"]
    ]);
    extra["Gun"] = json!([
        ["Strength", "400"],
        ["Armor", "heavy"],
        ["Speed", "3"],
        ["Turret", "yes"],
        ["ROT", "5"],
        ["Primary", "Cannon"]
    ]);
    let mut session = arena(&[("Gun", 1, 22, 13)], extra);
    session.dispatch(Request::Attack {
        ids: vec![FIRST],
        target: TANK,
    });
    park(&mut session);
    let at = |s: &BattleSession, id| {
        unit_by_sorted_id(s.battle.as_ref().unwrap().units(), id).map(|u| (u.x, u.y))
    };
    let start = at(&session, FIRST);
    for _ in 0..600 {
        session.step(1, &[]);
        assert!(sheltered(&session));
        assert_eq!(at(&session, TANK), Some((8, 7)));
    }
    assert_ne!(at(&session, FIRST), start, "the emitter did not approach");
}

#[test]
fn a_computer_team_attacks_the_bunker_when_only_that_is_in_range() {
    let mut extra = gun("Ray", "Plain");
    extra["Cannon"] = json!([
        ["Damage", "10"],
        ["Range", "4"],
        ["ROF", "20"],
        ["Projectile", "Ray"],
        ["Warhead", "Plain"]
    ]);
    let mut session = field(0, &[("Gun", 1, 21, 14)], extra);
    let response = session.dispatch(Request::EnterFacility {
        ids: vec![TANK],
        target: BUNKER,
    });
    assert!(
        matches!(response, BattleResponse::State { .. }),
        "{response:?}"
    );
    park(&mut session);
    assert_eq!(hp(&session, BUNKER), 1000);
    // The team stops at its waypoint. From there the foundation is in range,
    // because it adds one cell. The tank in the middle is not.
    run(&mut session, 600);
    let units = session.battle.as_ref().unwrap().units();
    let attacker = unit_by_sorted_id(units, FIRST).unwrap();
    assert_eq!((attacker.x, attacker.y), (12, 10));
    assert!(hp(&session, BUNKER) < 1000);
    assert_eq!(hp(&session, TANK), 300);
}
