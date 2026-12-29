use super::*;
use rera21_sim::battle::{KIND_INFANTRY, KIND_TANK, SIDE_ENEMY, SIDE_PLAYER, Unit, default_hp};

fn sections(rows: &[(&str, &[(&str, &str)])]) -> Sections {
    let mut map = Sections::new();
    for (name, entries) in rows {
        map.insert(
            (*name).to_string(),
            entries
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        );
    }
    map
}

/// Missing `(type_idx, count)` of the last pass, without the house slots.
fn needs(rec: &Recruiter) -> Vec<(u32, u16)> {
    let rows = rec.production_rows();
    rows.iter().map(|&(_, kind, count)| (kind, count)).collect()
}

#[test]
fn shared_country_keeps_declared_names_and_first_registered_action_owner() {
    let rules = sections(&[("Countries", &[("0", "Common")])]);
    let map = sections(&[
        ("Houses", &[("0", "Zulu"), ("1", "North")]),
        ("Zulu", &[("Country", "Common")]),
        ("North", &[("Country", "Common")]),
    ]);
    let by_country = super::super::countries::resolve(&map, Some(&rules)).unwrap();
    assert_eq!(by_country[&0], "ZULU");
    for alias_slot in [0, 1] {
        let mut recruiter = Recruiter::with_rules(&map, Some(&rules));
        let mut population = HashMap::from([
            ("COMMON".to_owned(), alias_slot),
            ("NORTH".to_owned(), 0),
            ("ZULU".to_owned(), 1),
        ]);
        recruiter.refresh_house_order(&population);
        assert_eq!(recruiter.house_order_keys(), ["NORTH", "ZULU"]);
        assert_eq!(recruiter.house_order_slots(), [0, 1]);
        assert_eq!(recruiter.house_order_keys()[1], by_country[&0]);
        population.insert("LATE".to_owned(), 2);
        recruiter.refresh_house_order(&population);
        assert_eq!(recruiter.house_order_keys(), ["NORTH", "ZULU", "LATE"]);
        assert_eq!(recruiter.house_order_slots(), [0, 1, 2]);
    }
}

fn unit(id: u32, side: u8, kind: u8, x: i32, y: i32) -> Unit {
    Unit {
        id,
        side,
        x,
        y,
        hp: default_hp(kind),
        kind,
    }
}

fn campaign_battle(units: Vec<Unit>) -> Battle {
    let mut b = Battle::new(40, 40, units, vec![false; 40 * 40]);
    b.set_campaign(true);
    b
}

fn catalog_two_houses(full: bool, max: i32) -> Sections {
    let full_s = if full { "yes" } else { "no" };
    let max_s = max.to_string();
    let mut map = sections(&[
        ("Waypoints", &[("0", "1001")]),
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "3,0")]),
        ("TaskForces", &[("0", "tf")]),
        ("tf", &[("0", "2,E1")]),
        ("TeamTypes", &[("0", "allyTeam"), ("1", "enemyTeam")]),
    ]);
    map.insert(
        "allyTeam".into(),
        vec![
            ("House".into(), "Greece".into()),
            ("TaskForce".into(), "tf".into()),
            ("Script".into(), "sc".into()),
            ("Full".into(), full_s.into()),
            ("Max".into(), max_s.clone()),
        ],
    );
    map.insert(
        "enemyTeam".into(),
        vec![
            ("House".into(), "Russians".into()),
            ("TaskForce".into(), "tf".into()),
            ("Script".into(), "sc".into()),
            ("Full".into(), full_s.into()),
            ("Max".into(), max_s),
        ],
    );
    map
}

fn owners_two_houses() -> (HashMap<u32, usize>, HashMap<String, usize>) {
    let mut house_pop_index = HashMap::new();
    house_pop_index.insert("GREECE".into(), 0);
    house_pop_index.insert("GREEKS".into(), 0);
    house_pop_index.insert("RUSSIANS".into(), 1);
    let mut owner_by_unit = HashMap::new();
    owner_by_unit.insert(1, 0);
    owner_by_unit.insert(2, 0);
    owner_by_unit.insert(10, 1);
    owner_by_unit.insert(11, 1);
    (owner_by_unit, house_pop_index)
}

fn resolve_map<'a>(
    names: &'a HashMap<u32, &'a str>,
) -> impl Fn(u32) -> Option<(&'a str, bool)> + 'a {
    move |id| names.get(&id).map(|n| (*n, false))
}

#[test]
fn reinforce_fills_a_guarding_team_and_rejoins_its_survivors() {
    for enabled in [false, true] {
        let mut secs = catalog_two_houses(true, 1);
        secs.get_mut("enemyTeam").unwrap().push((
            "Reinforce".into(),
            if enabled { "yes" } else { "no" }.into(),
        ));
        secs.insert("sc".into(), vec![("0".into(), "5,500".into())]);
        secs.insert("tf".into(), vec![("0".into(), "3,Tank".into())]);
        let mut rec = Recruiter::new(&secs);
        let mut teams = Teams::new(&secs);
        let (mut owners, houses) = owners_two_houses();
        owners.insert(12, 1);
        owners.insert(13, 1);
        let mut b = campaign_battle(vec![
            unit(1, SIDE_PLAYER, KIND_TANK, 19, 8),
            unit(10, SIDE_ENEMY, KIND_TANK, 20, 8),
            unit(11, SIDE_ENEMY, KIND_TANK, 20, 9),
            unit(12, SIDE_ENEMY, KIND_TANK, 20, 10),
            unit(13, SIDE_ENEMY, KIND_TANK, 2, 8),
        ]);
        let group = teams.start("enemyTeam", SIDE_ENEMY);
        for id in 10..=12 {
            teams.attach(group, id);
        }
        teams.tick(&mut b, &mut HashMap::new());
        b.scenario_destroy(&[12]);
        rec.observe(&b, |_| Some(("Tank", false)));
        rec.run(&mut b, &mut teams, &owners, &houses, &[]);
        teams.tick(&mut b, &mut HashMap::new());
        assert_eq!(teams.busy(13), enabled);
        assert_eq!(b.order_idle(13), !enabled);
        assert!(!teams.busy(1));
        assert_eq!(teams.active_count("enemyTeam"), 1);
        assert!(rec.requests.is_empty());
    }
}

#[test]
fn reinforce_stops_a_depleted_team_and_requests_only_its_missing_type() {
    let mut secs = catalog_two_houses(true, 1);
    secs.get_mut("enemyTeam")
        .unwrap()
        .push(("Reinforce".into(), "yes".into()));
    secs.insert(
        "tf".into(),
        vec![("0".into(), "1,E1".into()), ("1".into(), "1,Tank".into())],
    );
    let mut rec = Recruiter::new(&secs);
    let mut teams = Teams::new(&secs);
    let (mut owners, houses) = owners_two_houses();
    let mut b = campaign_battle(vec![
        unit(10, SIDE_ENEMY, KIND_INFANTRY, 20, 8),
        unit(11, SIDE_ENEMY, KIND_TANK, 20, 9),
        unit(12, SIDE_ENEMY, KIND_TANK, 21, 9),
    ]);
    let group = teams.start("enemyTeam", SIDE_ENEMY);
    teams.attach(group, 10);
    teams.attach(group, 11);
    teams.tick(&mut b, &mut HashMap::new());
    assert!(!b.order_idle(10));
    rec.set_production("Russians", true);
    b.scenario_destroy(&[11]);
    rec.observe(&b, |id| Some((if id == 10 { "E1" } else { "Tank" }, false)));
    for _ in 0..3 {
        rec.run(&mut b, &mut teams, &owners, &houses, &[]);
        teams.tick(&mut b, &mut HashMap::new());
        assert!(b.order_idle(10));
        assert_eq!(rec.production_rows(), &[(1, rec.type_index["TANK"], 1)]);
    }
    owners.insert(12, 1);
    rec.run(&mut b, &mut teams, &owners, &houses, &[]);
    teams.tick(&mut b, &mut HashMap::new());
    assert_eq!(teams.forming_members(group), &[10, 12]);
    assert!(rec.production_rows().is_empty());
    assert!(!b.order_idle(10));
}

#[test]
fn depleted_campaign_force_regroups_until_full_even_after_crossing_the_threshold() {
    let mut secs = catalog_two_houses(true, 1);
    secs.get_mut("enemyTeam")
        .unwrap()
        .push(("Reinforce".into(), "yes".into()));
    secs.insert("tf".into(), vec![("0".into(), "4,Tank".into())]);
    let mut rec = Recruiter::new(&secs);
    let mut teams = Teams::new(&secs);
    let (mut owners, houses) = owners_two_houses();
    let mut b = campaign_battle(
        (10..=16)
            .map(|id| unit(id, SIDE_ENEMY, KIND_TANK, 20, id as i32))
            .collect(),
    );
    let group = teams.start("enemyTeam", SIDE_ENEMY);
    for id in 10..=13 {
        teams.attach(group, id);
        owners.insert(id, 1);
    }
    rec.set_production("Russians", true);
    rec.observe(&b, |_| Some(("Tank", false)));
    teams.tick(&mut b, &mut HashMap::new());

    b.scenario_destroy(&[12, 13]);
    rec.run(&mut b, &mut teams, &owners, &houses, &[]);
    teams.tick(&mut b, &mut HashMap::new());
    assert!(!b.order_idle(10));
    b.scenario_destroy(&[11]);
    rec.run(&mut b, &mut teams, &owners, &houses, &[]);
    teams.tick(&mut b, &mut HashMap::new());
    assert!(b.order_idle(10));
    for id in 14..=16 {
        owners.insert(id, 1);
        rec.run(&mut b, &mut teams, &owners, &houses, &[]);
        teams.tick(&mut b, &mut HashMap::new());
        assert!(teams.busy(id));
        assert_eq!(b.order_idle(10), id != 16);
        if id == 16 {
            assert!(rec.production_rows().is_empty());
        } else {
            assert_eq!(
                needs(&rec),
                vec![(rec.type_index["TANK"], (16 - id) as u16)]
            );
        }
    }
}

#[test]
fn automatic_teams_keep_fifo_order_and_reject_duplicate_polls() {
    let mut secs = catalog_two_houses(false, 1);
    for i in 0..129 {
        let team = format!("T{i}");
        let def = secs["allyTeam"].clone();
        secs.insert(team.clone(), def);
        secs.get_mut("TeamTypes")
            .unwrap()
            .push(((i + 2).to_string(), team));
    }
    let mut recruiter = Recruiter::new(&secs);
    let scripted = Teams::new(&secs);
    for i in 0..129 {
        recruiter.queue_automatic(format!("T{i}"), &scripted);
    }
    recruiter.queue_automatic("T12".into(), &scripted);
    assert_eq!(recruiter.waiting.len(), 129);
    assert_eq!(
        recruiter.waiting.back().map(|q| q.key.as_str()),
        Some("T128")
    );
}

#[test]
fn repeated_creates_transfer_and_flash_distinct_members_then_recruit_again() {
    use super::super::{flashes::Flashes, scripts::ScriptFx};
    let mut secs = catalog_two_houses(false, 3);
    secs.insert("tf".into(), vec![("0".into(), "1,E1".into())]);
    secs.insert(
        "sc".into(),
        vec![("0".into(), "20,2".into()), ("1".into(), "50,9".into())],
    );
    let mut rec = Recruiter::new(&secs);
    let mut teams = Teams::new(&secs);
    let (mut owners, houses) = owners_two_houses();
    owners.insert(3, 0);
    owners.insert(4, 0);
    let mut battle = campaign_battle(
        (1..=4)
            .map(|id| unit(id, SIDE_PLAYER, KIND_INFANTRY, id as i32, 3))
            .collect(),
    );
    rec.observe(&battle, |_| Some(("E1", false)));
    for name in ["allyTeam", "ALLYTEAM", "allyTeam"] {
        rec.queue(ACT_CREATE_TEAM, name);
    }
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    assert_eq!(teams.active_count("allyTeam"), 3);
    assert_eq!(teams.members_for_flash("allyTeam"), [1, 2, 3]);
    assert!(rec.reserved.is_empty() && rec.requests.is_empty());

    let mut flashes = Flashes::new();
    for _ in 0..2 {
        teams.tick(&mut battle, &mut HashMap::new());
        assert_eq!(teams.members_for_flash("allyTeam"), [1, 2, 3]);
        assert!((1..=3).all(|id| battle.units()[(id - 1) as usize].side == SIDE_PLAYER));
    }
    let tick = battle.tick_count();
    teams.tick_with_targets(
        &mut battle,
        &mut HashMap::new(),
        &HashMap::new(),
        &mut ScriptFx {
            owner_by_unit: &mut owners,
            flashes: &mut flashes,
            cues: &mut Vec::new(),
            cue_seq: &mut 0,
            tick,
            house_by_id: &HashMap::from([(2, "RUSSIANS".into())]),
            house_pop_index: &houses,
            player_keys: &HashSet::new(),
            ally_keys: &HashSet::new(),
            deploy: None,
            support: None,
        },
    );
    for id in 1..=3 {
        assert_eq!(owners[&id], 1);
        assert_eq!(flashes.flash_until(id), tick + 9);
    }
    assert_eq!(owners[&4], 0);
    assert_eq!(flashes.flash_until(4), 0);

    rec.queue(ACT_DESTROY_TEAM, "allyTeam");
    for _ in 0..3 {
        rec.queue(ACT_CREATE_TEAM, "enemyTeam");
    }
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    assert_eq!(teams.active_count("allyTeam"), 0);
    assert_eq!(teams.active_count("enemyTeam"), 3);
    assert_eq!(teams.members_for_flash("enemyTeam"), [1, 2, 3]);
    assert!(!teams.busy(4));
}

#[test]
fn candidate_buckets_preserve_roster_order_across_types_and_repeated_slots() {
    let mut secs = catalog_two_houses(true, 1);
    secs.insert(
        "tf".into(),
        vec![
            ("0".into(), "1,E2".into()),
            ("1".into(), "1,E1".into()),
            ("2".into(), "1,E2".into()),
        ],
    );
    let mut rec = Recruiter::new(&secs);
    let mut teams = Teams::new(&secs);
    let (mut owners, houses) = owners_two_houses();
    owners.insert(3, 0);
    owners.insert(4, 0);
    let mut battle = campaign_battle(
        (1..=4)
            .map(|id| unit(id, SIDE_PLAYER, KIND_INFANTRY, id as i32, 3))
            .collect(),
    );
    rec.observe(&battle, |id| {
        Some((if id == 1 { "E1" } else { "E2" }, false))
    });
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    assert_eq!(teams.members_for_flash("allyTeam"), [1, 2, 3]);
    assert!(!teams.busy(4));
}

fn pick_for_test(
    rows: &[(&str, &str)],
    fields: &[(u32, super::super::Recruitment)],
    coords: &[(i32, i32)],
    force: &[(&str, &str)],
) -> Vec<u32> {
    let mut secs = catalog_two_houses(false, 1);
    for (name, values) in [("allyTeam", rows), ("tf", force)] {
        let entries = secs.get_mut(name).unwrap();
        for &(field, value) in values {
            entries.retain(|(key, _)| key != field);
            entries.push((field.into(), value.into()));
        }
    }
    let mut rec = Recruiter::new(&secs);
    let mut teams = Teams::new(&secs);
    teams.seed_recruitment(fields);
    let (mut owners, houses) = owners_two_houses();
    let mut battle = campaign_battle(
        coords
            .iter()
            .enumerate()
            .map(|(i, &(x, y))| {
                let id = i as u32 + 1;
                owners.insert(id, 0);
                unit(id, SIDE_PLAYER, KIND_INFANTRY, x, y)
            })
            .collect(),
    );
    rec.observe(&battle, |_| Some(("E1", false)));
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    teams.members_for_flash("allyTeam")
}

#[test]
fn group_inheritance_wildcard_and_recruiter_use_distance_after_admission() {
    use super::super::Recruitment;
    let rows = [(
        1,
        Recruitment {
            group: 7,
            ..Default::default()
        },
    )];
    let coords = [(1, 1), (8, 1)];
    let tf = [("0", "1,E1"), ("Group", "7")];
    let select = |config: &[(&str, &str)]| pick_for_test(config, &rows, &coords, &tf);
    assert_eq!(select(&[("Group", "-1")]), [1]);
    assert!(select(&[("Group", "8")]).is_empty());
    assert_eq!(select(&[("Group", "-2")]), [1]);
    assert_eq!(select(&[("Group", "8"), ("Recruiter", "yes")]), [1]);
    let cfg = [("Group", "7"), ("Recruiter", "yes"), ("Waypoint", "A")];
    assert_eq!(pick_for_test(&cfg, &rows, &[(2, 1), (1, 1)], &tf), [2]);
    assert_eq!(pick_for_test(&cfg, &rows, &[(2, 1), (1, 2)], &tf), [1]);
}

#[test]
fn team_type_selects_its_own_admission_flag_even_for_explicit_requests() {
    use super::super::Recruitment;
    let fields = [
        (
            1,
            Recruitment {
                scripted: false,
                ..Default::default()
            },
        ),
        (
            2,
            Recruitment {
                automatic: false,
                ..Default::default()
            },
        ),
    ];
    let coords = [(2, 1), (3, 1), (4, 1)];
    assert_eq!(pick_for_test(&[], &fields, &coords, &[]), [2, 3]);
    assert_eq!(
        pick_for_test(&[("Autocreate", "yes")], &fields, &coords, &[]),
        [1, 3]
    );
}

#[test]
fn no_waypoint_uses_world_origin_then_the_first_member() {
    let coords = [(19, 20), (1, 9), (3, 9), (9, 2)];
    for fields in [&[][..], &[("Waypoint", "<none>")], &[("Waypoint", "B")]] {
        assert_eq!(pick_for_test(fields, &[], &coords, &[]), [2, 3]);
    }
}

#[test]
fn mission_policy_uses_live_orders_and_map_overrides() {
    let rules = sections(&[
        ("Sleep", &[("Recruitable", "no")]),
        ("Guard", &[("Recruitable", "no")]),
    ]);
    let mut secs = catalog_two_houses(true, 1);
    secs.insert("Guard".into(), vec![("Recruitable".into(), "yes".into())]);
    let mut rec = Recruiter::with_rules(&secs, Some(&rules));
    let mut teams = Teams::new(&secs);
    let (owners, houses) = owners_two_houses();
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 2),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
    ]);
    battle.scenario_sleep(&[1]);
    rec.observe(&battle, |_| Some(("E1", false)));
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    assert_eq!(rec.requests[0].pending, [2]);
    battle.scenario_wake(&[1]);
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    assert_eq!(teams.members_for_flash("allyTeam"), [1, 2]);
}

#[test]
fn a_member_on_its_way_into_a_building_stays_out_of_other_teams() {
    use rera21_sim::battle::Quarters;
    let rules = sections(&[("Capture", &[("Recruitable", "no")])]);
    let secs = catalog_two_houses(true, 1);
    for (blocked, expected) in [(true, vec![2]), (false, vec![1, 2])] {
        let mut rec = Recruiter::with_rules(&secs, blocked.then_some(&rules));
        let mut teams = Teams::new(&secs);
        let (owners, houses) = owners_two_houses();
        let mut battle = campaign_battle(vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 2),
            unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            unit(3, rera21_sim::battle::SIDE_NEUTRAL, KIND_BASE, 8, 2),
        ]);
        let occupier = Quarters {
            occupier: true,
            ..Quarters::default()
        };
        let shelter = Quarters {
            capacity: 5,
            ..Quarters::default()
        };
        assert!(battle.configure_quarters(1, occupier));
        assert!(battle.configure_quarters(3, shelter));
        assert!(battle.script_enter_shelter(1, 3));
        rec.observe(&battle, |_| Some(("E1", false)));
        rec.queue(ACT_CREATE_TEAM, "allyTeam");
        // Each visit adds one member.
        for _ in 0..2 {
            rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
        }
        let taken = if blocked {
            rec.requests[0].pending.clone()
        } else {
            teams.members_for_flash("allyTeam").to_vec()
        };
        assert_eq!(taken, expected);
    }
}

#[test]
fn team_priority_and_persistent_group_survive_release() {
    let mut secs = catalog_two_houses(false, 1);
    secs.get_mut("allyTeam").unwrap().extend([
        ("Group".into(), "4".into()),
        ("Priority".into(), "8".into()),
        ("AreTeamMembersRecruitable".into(), "no".into()),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("allyTeam", SIDE_PLAYER);
    teams.attach(group, 1);
    assert!(teams.recruit_state(1, 8).is_none());
    assert!(teams.recruit_state(1, 9).is_some());
    teams.detach(&[1]);
    let state = teams.recruit_state(1, 1).unwrap();
    assert_eq!(state.group, 4);
    assert!(state.scripted && !state.automatic);
}

#[test]
fn incomplete_team_waits_for_eligible_replacement_before_running_line_zero() {
    let mut secs = catalog_two_houses(false, 1);
    secs.insert("sc".into(), vec![("0".into(), "39,6".into())]);
    let mut rec = Recruiter::new(&secs);
    let mut teams = Teams::new(&secs);
    let (owners, houses) = owners_two_houses();
    let mut locals = HashMap::new();
    let mut battle = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 3, 2)]);
    rec.observe(&battle, |_| Some(("E1", false)));
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    for _ in 0..3 {
        rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
        teams.tick(&mut battle, &mut locals);
        assert!(teams.busy(1));
        assert!(!locals.contains_key(&6));
    }
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 3, 2),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 4, 2),
    ]);
    rec.observe(&battle, |_| Some(("E1", false)));
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    teams.tick(&mut battle, &mut locals);
    assert!(!locals.contains_key(&6), "membership changed");
    teams.tick(&mut battle, &mut locals);
    assert!(!locals.contains_key(&6), "regrouping");
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&6), Some(&true));
}

#[test]
fn two_rally_points_release_their_own_rosters_in_sequence() {
    let mut secs = catalog_two_houses(false, 1);
    secs.get_mut("Waypoints")
        .unwrap()
        .push(("1".into(), "1016".into()));
    let a = secs.get_mut("allyTeam").unwrap();
    a.push(("Waypoint".into(), "B".into()));
    let b = secs.get_mut("enemyTeam").unwrap();
    b.retain(|(k, _)| k != "House");
    b.extend([
        ("House".into(), "Greece".into()),
        ("Waypoint".into(), "A".into()),
    ]);
    let mut rec = Recruiter::new(&secs);
    let mut teams = Teams::new(&secs);
    let (mut owners, houses) = owners_two_houses();
    owners.extend([(3, 0), (4, 0)]);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
        unit(3, SIDE_PLAYER, KIND_INFANTRY, 15, 1),
        unit(4, SIDE_PLAYER, KIND_INFANTRY, 16, 1),
    ]);
    rec.observe(&battle, |_| Some(("E1", false)));
    for (team, ids) in [("allyTeam", [3, 4]), ("enemyTeam", [1, 2])] {
        rec.queue(ACT_CREATE_TEAM, team);
        rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
        assert_eq!(teams.members_for_flash(team).len(), 1);
        rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
        assert_eq!(teams.members_for_flash(team), ids);
        rec.queue(ACT_DESTROY_TEAM, team);
        rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
        assert!(teams.members_for_flash(team).is_empty());
    }
}

/// An opening team made by CreateTeam must take the members standing at its
/// waypoint. Taking the lowest ids instead scripts units elsewhere on the map,
/// so the guards at the gate never deploy.
#[test]
fn waypoint_teams_recruit_the_nearest_members_and_keep_roster_order_on_ties() {
    let mut secs = catalog_two_houses(false, 1);
    secs.insert("Waypoints".into(), vec![("1".into(), "3010".into())]);
    secs.get_mut("allyTeam")
        .unwrap()
        .push(("Waypoint".into(), "B".into()));
    let mut rec = Recruiter::new(&secs);
    let mut teams = Teams::new(&secs);
    let (mut owners, houses) = owners_two_houses();
    for id in 3..=5 {
        owners.insert(id, 0);
    }
    // Waypoint B is cell (10, 3). Ids 1 and 2 are far away; 3 and 5 are
    // equally close (one cell west / east), and 4 is the closest.
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 3),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 3),
        unit(3, SIDE_PLAYER, KIND_INFANTRY, 9, 3),
        unit(4, SIDE_PLAYER, KIND_INFANTRY, 10, 3),
        unit(5, SIDE_PLAYER, KIND_INFANTRY, 11, 3),
    ]);
    rec.observe(&battle, |_| Some(("E1", false)));
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    assert_eq!(teams.members_for_flash("allyTeam"), [4]);
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    assert_eq!(teams.members_for_flash("allyTeam"), [3, 4]);
    for id in [1, 2, 5] {
        assert!(!teams.busy(id), "unit {id} should stay out of the team");
    }
}

#[test]
fn explicit_instances_reserve_independently_and_cancel_only_earlier_work() {
    let secs = catalog_two_houses(true, 1);
    let mut rec = Recruiter::new(&secs);
    let mut teams = Teams::new(&secs);
    let (mut owners, houses) = owners_two_houses();
    owners.insert(3, 0);
    owners.insert(4, 0);
    rec.set_production("Greece", true);
    let mut battle = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1)]);
    rec.observe(&battle, |_| Some(("E1", false)));
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    assert_eq!(rec.requests.len(), 2);
    assert_eq!(rec.reserved.get(&1), Some(&0));
    assert_eq!(needs(&rec), [(rec.type_index["E1"], 3)]);
    rec.queue_automatic("ALLYTEAM".into(), &teams);
    assert!(rec.waiting.is_empty());

    // Lost reservations return their slot. Both instances claim one replacement per visit.
    // The first finishes on its next visit while the second keeps its member.
    let mut battle = campaign_battle(vec![
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
        unit(3, SIDE_PLAYER, KIND_INFANTRY, 3, 1),
        unit(4, SIDE_PLAYER, KIND_INFANTRY, 4, 1),
    ]);
    rec.observe(&battle, |_| Some(("E1", false)));
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    assert_eq!(teams.active_count("allyTeam"), 0);
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    assert_eq!(teams.active_count("allyTeam"), 1);
    assert_eq!(teams.members_for_flash("allyTeam"), [2, 4]);
    assert_eq!(rec.reserved, HashMap::from([(3, 0)]));
    assert_eq!(needs(&rec), [(rec.type_index["E1"], 1)]);

    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.queue(ACT_DESTROY_TEAM, "allyTeam");
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.queue_automatic("ALLYTEAM".into(), &teams);
    assert_eq!(rec.waiting.len(), 1);
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    assert_eq!(teams.active_count("allyTeam"), 0);
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    assert_eq!(teams.active_count("allyTeam"), 1);
    assert_eq!(teams.members_for_flash("allyTeam"), [2, 3]);
    assert!(rec.reserved.is_empty() && rec.requests.is_empty());
    assert!(needs(&rec).is_empty());
    assert!(!teams.busy(4));
}

#[test]
fn destroy_team_respects_the_order_of_same_step_reinforcements() {
    // Action 7 opens a script immediately, while action 5 releases members
    // during the recruit pass. A later action 5 must move the cutoff forward.
    for (actions, survives) in [("57", true), ("75", false), ("575", false)] {
        let secs = catalog_two_houses(false, 3);
        let mut rec = Recruiter::new(&secs);
        let mut teams = Teams::new(&secs);
        let (owners, houses) = owners_two_houses();
        let mut battle = campaign_battle(vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
            unit(10, SIDE_ENEMY, KIND_INFANTRY, 10, 1),
        ]);
        let old = teams.start_arrival("allyTeam", SIDE_PLAYER);
        teams.attach(old, 1);
        let other = teams.start_arrival("enemyTeam", SIDE_ENEMY);
        teams.attach(other, 10);
        let mut arrival = 0;
        for action in actions.bytes() {
            match action {
                b'5' => rec.queue_through(ACT_DESTROY_TEAM, "ALLYTEAM", teams.last_group_id()),
                b'7' => {
                    arrival = teams.start_arrival("allyTeam", SIDE_PLAYER);
                    teams.attach(arrival, 2);
                }
                _ => unreachable!(),
            }
        }
        assert!(teams.group_alive(old) && teams.group_alive(arrival) && teams.group_alive(other));
        rec.observe(&battle, |_| Some(("E1", false)));
        rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
        assert!(!teams.group_alive(old) && !teams.busy(1), "{actions}");
        assert_eq!(teams.group_alive(arrival), survives, "{actions}");
        assert_eq!(teams.busy(2), survives, "{actions}");
        assert_eq!(
            teams.active_count("allyTeam"),
            usize::from(survives),
            "{actions}"
        );
        assert!(teams.group_alive(other) && teams.busy(10), "{actions}");
    }
}

#[test]
fn destroy_without_a_live_group_does_not_cancel_future_arrivals() {
    let secs = catalog_two_houses(false, 3);
    let mut rec = Recruiter::new(&secs);
    let mut teams = Teams::new(&secs);
    let (owners, houses) = owners_two_houses();
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
    ]);
    rec.queue_through(ACT_DESTROY_TEAM, "allyTeam", teams.last_group_id());
    let first = teams.start_arrival("allyTeam", SIDE_PLAYER);
    teams.attach(first, 1);
    rec.observe(&battle, |_| Some(("E1", false)));
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    assert!(teams.group_alive(first) && teams.busy(1));

    battle.tick();
    rec.queue_through(ACT_DESTROY_TEAM, "allyTeam", teams.last_group_id());
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    assert!(!teams.group_alive(first) && !teams.busy(1));

    battle.tick();
    let next = teams.start_arrival("allyTeam", SIDE_PLAYER);
    teams.attach(next, 2);
    rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    assert!(teams.group_alive(next) && teams.busy(2));
    assert_eq!(teams.active_count("allyTeam"), 1);
}

#[test]
fn automatic_quota_counts_a_partial_live_team_only_once() {
    for (max, expected) in [(0, 0), (1, 0), (2, 1), (-1, 1)] {
        let mut secs = catalog_two_houses(false, max);
        let team = secs.get_mut("allyTeam").unwrap();
        team.push(("Recruiter".into(), "yes".into()));
        team.push(("Autocreate".into(), "yes".into()));
        let mut rec = Recruiter::new(&secs);
        let mut teams = Teams::new(&secs);
        let (owners, houses) = owners_two_houses();
        let mut battle = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1)]);
        rec.observe(&battle, |_| Some(("E1", false)));
        rec.queue(ACT_CREATE_TEAM, "allyTeam");
        rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
        assert_eq!(teams.active_count("allyTeam"), 1);
        assert!(matches!(rec.requests[0].mode, Mode::Augment { .. }));
        rec.set_autocreate("Greece", true);
        rec.run_autocreate(90, &teams);
        rec.queue_automatic("ALLYTEAM".into(), &teams);
        assert_eq!(rec.waiting.len(), expected, "Max={max}");
        rec.queue(ACT_DESTROY_TEAM, "allyTeam");
        rec.run_autocreate(180, &teams);
        assert!(rec.waiting.is_empty());
        rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
        assert_eq!(teams.active_count("allyTeam"), 0);
        assert!(rec.requests.is_empty() && !teams.busy(1));
    }
}

#[test]
fn team_airlift_reservations_survive_request_rebuild_and_command_takeover() {
    let secs = catalog_two_houses(true, 1);
    let mut rec = Recruiter::new(&secs);
    let mut scripted = Teams::new(&secs);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
    ]);
    let names = [(1, "E1"), (2, "E1")].into_iter().collect();
    let (owners, houses) = owners_two_houses();
    rec.observe(&battle, resolve_map(&names));
    rec.claim_air_member(1);
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.run(&mut battle, &mut scripted, &owners, &houses, &[]);
    assert!(!scripted.busy(1));
    assert!(!rec.reserved.contains_key(&1));
    assert!(rec.reserved.contains_key(&2));
    rec.detach(&[1]);
    rec.run(&mut battle, &mut scripted, &owners, &houses, &[]);
    assert!(!scripted.busy(1));
    assert!(!rec.take_air_member(1));
    assert!(rec.air_claims.is_empty());
    // This unit can participate in later recruitment under the ordinary rules.
    rec.run(&mut battle, &mut scripted, &owners, &houses, &[]);
    assert!(scripted.busy(1) && scripted.busy(2));
}

#[test]
fn cross_house_same_type_is_not_stolen() {
    let secs = catalog_two_houses(true, 1);
    let mut rec = Recruiter::new(&secs);
    let mut scripted = Teams::new(&secs);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(10, SIDE_ENEMY, KIND_INFANTRY, 5, 5),
        unit(11, SIDE_ENEMY, KIND_INFANTRY, 6, 6),
    ]);
    let names: HashMap<u32, &str> = [(1, "E1"), (10, "E1"), (11, "E1")].into_iter().collect();
    rec.observe(&battle, resolve_map(&names));
    let (owners, houses) = owners_two_houses();

    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.run(&mut battle, &mut scripted, &owners, &houses, &[]);
    assert_eq!(scripted.active_count("allyTeam"), 0);
    assert!(!scripted.busy(10));
    assert!(!scripted.busy(11));
    assert!(rec.reserved.contains_key(&1) || rec.requests.iter().any(|r| r.pending.contains(&1)));
    assert!(!rec.reserved.contains_key(&10));
    assert!(!rec.reserved.contains_key(&11));
}

#[test]
fn full_waits_then_starts_when_complete() {
    let secs = catalog_two_houses(true, 1);
    let mut rec = Recruiter::new(&secs);
    let mut scripted = Teams::new(&secs);
    let names: HashMap<u32, &str> = [(1, "E1"), (2, "E1")].into_iter().collect();
    let (owners, houses) = owners_two_houses();

    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    let mut battle_one = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1)]);
    rec.observe(&battle_one, resolve_map(&names));
    rec.run(&mut battle_one, &mut scripted, &owners, &houses, &[]);
    assert_eq!(scripted.active_count("allyTeam"), 0);

    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
    ]);
    rec.observe(&battle, resolve_map(&names));
    rec.run(&mut battle, &mut scripted, &owners, &houses, &[]);
    assert_eq!(scripted.active_count("allyTeam"), 1);
    assert!(scripted.busy(1));
    assert!(scripted.busy(2));
}

#[test]
fn destroy_cancels_pending_without_killing() {
    let secs = catalog_two_houses(true, 1);
    let mut rec = Recruiter::new(&secs);
    let mut scripted = Teams::new(&secs);
    let mut battle = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1)]);
    let names: HashMap<u32, &str> = [(1, "E1")].into_iter().collect();
    rec.observe(&battle, resolve_map(&names));
    let (owners, houses) = owners_two_houses();

    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.run(&mut battle, &mut scripted, &owners, &houses, &[]);

    rec.queue(ACT_DESTROY_TEAM, "allyTeam");
    rec.run(&mut battle, &mut scripted, &owners, &houses, &[]);
    assert!(rec.requests.iter().all(|r| r.team_key != "ALLYTEAM"));
    assert!(rec.waiting.iter().all(|q| q.key != "ALLYTEAM"));
    assert_eq!(
        battle.units().iter().find(|u| u.id == 1).unwrap().hp,
        default_hp(KIND_INFANTRY)
    );
    assert_eq!(scripted.active_count("allyTeam"), 0);
}

#[test]
fn never_fabricates_missing_types_or_buildings() {
    let secs = catalog_two_houses(false, 1);
    let mut rec = Recruiter::new(&secs);
    let mut scripted = Teams::new(&secs);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_BASE, 1, 1),
        unit(2, SIDE_PLAYER, KIND_TANK, 2, 2),
    ]);
    let names: HashMap<u32, &str> = [(1, "GAPILE"), (2, "MTNK")].into_iter().collect();
    rec.observe(&battle, resolve_map(&names));
    let (mut owners, houses) = owners_two_houses();
    owners.insert(1, 0);
    owners.insert(2, 0);

    let before = battle.units().len();
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.run(&mut battle, &mut scripted, &owners, &houses, &[]);
    assert_eq!(battle.units().len(), before);
    assert_eq!(scripted.active_count("allyTeam"), 0);
    assert!(!scripted.busy(1));
    assert!(!scripted.busy(2));
}

#[test]
fn busy_unit_is_not_stolen() {
    let secs = catalog_two_houses(false, 1);
    let mut rec = Recruiter::new(&secs);
    let mut scripted = Teams::new(&secs);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
    ]);
    let names: HashMap<u32, &str> = [(1, "E1"), (2, "E1")].into_iter().collect();
    rec.observe(&battle, resolve_map(&names));
    let (owners, houses) = owners_two_houses();

    let other = scripted.start("enemyTeam", SIDE_ENEMY);
    assert_ne!(other, 0);
    scripted.attach(other, 1);
    assert!(scripted.busy(1));

    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.run(&mut battle, &mut scripted, &owners, &houses, &[]);
    assert!(scripted.busy(1));
    assert_eq!(scripted.active_count("allyTeam"), 1);
    assert!(scripted.busy(2));
}

#[test]
fn production_rows_list_remaining_when_latched() {
    let secs = catalog_two_houses(true, 1);
    let mut rec = Recruiter::new(&secs);
    let mut scripted = Teams::new(&secs);
    let names: HashMap<u32, &str> = [(1, "E1")].into_iter().collect();
    let (owners, houses) = owners_two_houses();
    rec.set_production("Greece", true);
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    let mut battle = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1)]);
    rec.observe(&battle, resolve_map(&names));
    rec.run(&mut battle, &mut scripted, &owners, &houses, &[]);
    // Full=yes with only 1 of 2 E1 → Forming request keeps one remaining slot.
    assert!(
        !needs(&rec).is_empty(),
        "production latch should surface missing TaskForce slots"
    );
    let (idx, count) = needs(&rec)[0];
    assert!(count >= 1);
    assert_eq!(rec.type_name(idx), Some("E1"));
}

#[test]
fn under_construction_deducts_from_production_rows() {
    let secs = catalog_two_houses(true, 1);
    let mut rec = Recruiter::new(&secs);
    let mut scripted = Teams::new(&secs);
    let names: HashMap<u32, &str> = [(1, "E1")].into_iter().collect();
    let (owners, houses) = owners_two_houses();
    rec.set_production("Greece", true);
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    let mut battle = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1)]);
    rec.observe(&battle, resolve_map(&names));
    // One vacancy remains (Full=yes wants 2); covering it via under-construction
    // must clear the factory need list without inventing units.
    rec.run(&mut battle, &mut scripted, &owners, &houses, &[]);
    let (idx, count) = needs(&rec)[0];
    assert!(count >= 1);
    rec.run(
        &mut battle,
        &mut scripted,
        &owners,
        &houses,
        &[(1, idx, count)],
    );
    assert_eq!(
        needs(&rec)[0],
        (idx, count),
        "another house has its own queue"
    );
    rec.run(
        &mut battle,
        &mut scripted,
        &owners,
        &houses,
        &[(0, idx, count)],
    );
    assert!(
        needs(&rec).is_empty(),
        "under-construction must cover the remaining vacancy"
    );
}

#[test]
fn cross_faction_production_rows_keep_house_order() {
    let secs = catalog_two_houses(true, 1);
    let mut rec = Recruiter::new(&secs);
    let mut scripted = Teams::new(&secs);
    let names: HashMap<u32, &str> = [(1, "E1"), (10, "E1")].into_iter().collect();
    let (owners, houses) = owners_two_houses();
    // Both houses latched; each has a Forming request with remaining E1.
    rec.set_production("Greece", true);
    rec.set_production("Russians", true);
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.queue(ACT_CREATE_TEAM, "enemyTeam");
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(10, SIDE_ENEMY, KIND_INFANTRY, 5, 5),
    ]);
    rec.observe(&battle, resolve_map(&names));
    rec.run(&mut battle, &mut scripted, &owners, &houses, &[]);
    let rows = rec.production_rows();
    assert!(
        !rows.is_empty(),
        "each latched house should surface its own vacancy"
    );
    // House order is by pop slot (Greece=0 before Russians=1).
    let mut last_slot = 0u32;
    for &(slot, _, count) in rows {
        assert!(count >= 1);
        assert!(slot >= last_slot, "rows must follow house_order slots");
        last_slot = slot;
    }
    // Foreign house units must not satisfy the other house's remaining.
    assert!(
        rows.iter().any(|&(s, _, _)| s == 0),
        "Greece vacancy must remain"
    );
    assert!(
        rows.iter().any(|&(s, _, _)| s == 1),
        "Russians vacancy must remain independently"
    );
}

#[test]
fn detach_returns_slot_for_reselect() {
    let secs = catalog_two_houses(true, 1);
    let mut rec = Recruiter::new(&secs);
    let mut scripted = Teams::new(&secs);
    let names: HashMap<u32, &str> = [(1, "E1"), (2, "E1")].into_iter().collect();
    let (owners, houses) = owners_two_houses();

    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    let mut battle_one = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1)]);
    rec.observe(&battle_one, resolve_map(&names));
    rec.run(&mut battle_one, &mut scripted, &owners, &houses, &[]);
    assert!(rec.reserved.contains_key(&1));

    rec.detach(&[1]);
    assert!(!rec.reserved.contains_key(&1));

    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
    ]);
    rec.observe(&battle, resolve_map(&names));
    rec.run(&mut battle, &mut scripted, &owners, &houses, &[]);
    assert_eq!(rec.reserved.len(), 1);
    rec.run(&mut battle, &mut scripted, &owners, &houses, &[]);
    assert_eq!(scripted.active_count("allyTeam"), 1);
    assert!(scripted.busy(1));
    assert!(scripted.busy(2));
}

fn factory_recruitment() -> (Battle, Recruiter, Teams) {
    use rera21_sim::battle::MOBILITY_LAND;
    let mut secs = catalog_two_houses(true, 2);
    secs.insert("tf".into(), vec![("0".into(), "1,Tank".into())]);
    let mut rec = Recruiter::new(&secs);
    rec.set_production("Russians", true);
    rec.queue(ACT_CREATE_TEAM, "enemyTeam");
    let mut b = campaign_battle(vec![unit(10, SIDE_ENEMY, KIND_BASE, 12, 8)]);
    assert!(b.reserve_structure(10, 5, 3));
    assert!(b.set_factory_apron(10));
    assert!(b.spawn_factory_vehicle(
        unit(11, SIDE_ENEMY, KIND_TANK, 14, 9),
        MOBILITY_LAND,
        10,
        16,
        4,
        None,
    ));
    rec.observe(&b, |id| (id == 11).then_some(("Tank", false)));
    (b, rec, Teams::new(&secs))
}

#[test]
fn factory_recruit_only_joins_after_release_without_duplicate_production() {
    let (mut b, mut rec, mut teams) = factory_recruitment();
    let (owners, houses) = owners_two_houses();
    assert!(b.awaiting_factory_exit(11));
    for _ in 0..200 {
        let waiting = b.awaiting_factory_exit(11);
        rec.run(&mut b, &mut teams, &owners, &houses, &[]);
        assert!(rec.production_rows().is_empty());
        assert_eq!(teams.busy(11), !waiting);
        if !waiting {
            assert_eq!(teams.active_count("enemyTeam"), 1);
            return;
        }
        b.tick();
    }
    panic!("factory failed to release product");
}

#[test]
fn factory_recruit_loss_reopens_exactly_one_slot_in_its_house() {
    let (mut b, mut rec, mut teams) = factory_recruitment();
    let (owners, houses) = owners_two_houses();
    rec.queue(ACT_CREATE_TEAM, "enemyTeam");
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.set_production("Greece", true);
    let tank = rec.type_index["TANK"];
    rec.run(&mut b, &mut teams, &owners, &houses, &[(1, tank, 1)]);
    assert_eq!(rec.production_rows(), &[(0, tank, 1)]);
    assert!(!teams.busy(11));
    b.scenario_destroy(&[11]);
    rec.run(&mut b, &mut teams, &owners, &houses, &[(1, tank, 1)]);
    assert_eq!(rec.production_rows(), &[(0, tank, 1), (1, tank, 1)]);
    rec.queue(ACT_DESTROY_TEAM, "enemyTeam");
    rec.run(&mut b, &mut teams, &owners, &houses, &[]);
    assert_eq!(rec.production_rows(), &[(0, tank, 1)]);
}

#[test]
fn only_members_in_the_open_area_anchor_recruitment() {
    for (entered, second) in [(false, 3), (true, 2)] {
        let secs = catalog_two_houses(false, 1);
        let mut rec = Recruiter::new(&secs);
        let mut teams = Teams::new(&secs);
        let (mut owners, houses) = owners_two_houses();
        owners.insert(3, 0);
        let mut battle = campaign_battle(vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 9),
            unit(2, SIDE_PLAYER, KIND_INFANTRY, 3, 9),
            unit(3, SIDE_PLAYER, KIND_INFANTRY, 9, 2),
        ]);
        let mut mask = vec![true; 40 * 40];
        mask[9 * 40 + 1] = entered;
        assert!(battle.set_playable(mask));
        rec.observe(&battle, |_| Some(("E1", false)));
        rec.queue(ACT_CREATE_TEAM, "allyTeam");
        rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
        assert_eq!(teams.members_for_flash("allyTeam"), [1]);
        rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
        assert_eq!(teams.members_for_flash("allyTeam"), [1, second]);
    }
}

#[test]
fn unattached_inventory_offsets_production_before_the_next_team_visit() {
    use super::super::Recruitment;
    for (scripted, automatic, asleep, need) in [
        (true, false, false, 0),
        (false, true, false, 1),
        (true, true, true, 1),
    ] {
        let mut secs = catalog_two_houses(true, 1);
        secs.insert("Sleep".into(), vec![("Recruitable".into(), "no".into())]);
        let mut rec = Recruiter::new(&secs);
        let mut teams = Teams::new(&secs);
        teams.seed_recruitment(&[(
            2,
            Recruitment {
                scripted,
                automatic,
                ..Default::default()
            },
        )]);
        let (owners, houses) = owners_two_houses();
        let mut battle = campaign_battle(vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
            unit(10, SIDE_ENEMY, KIND_INFANTRY, 3, 1),
        ]);
        if asleep {
            battle.scenario_sleep(&[2]);
        }
        rec.observe(&battle, |_| Some(("E1", false)));
        rec.set_production("Greece", true);
        rec.queue(ACT_CREATE_TEAM, "allyTeam");
        rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
        assert_eq!(rec.requests[0].pending, [1]);
        assert_eq!(needs(&rec).len(), need);
        battle.scenario_wake(&[2]);
        rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
        assert_eq!(needs(&rec).len(), usize::from(!scripted));
        assert_eq!(teams.busy(2), scripted);
    }
}

#[test]
fn partial_supply_preserves_the_first_request_for_each_type() {
    let mut secs = catalog_two_houses(true, 2);
    let other = secs.get_mut("enemyTeam").unwrap();
    for (key, value) in other {
        match key.as_str() {
            "House" => *value = "Greece".into(),
            "TaskForce" => *value = "second".into(),
            _ => {}
        }
    }
    secs.get_mut("TaskForces")
        .unwrap()
        .push(("1".into(), "second".into()));
    secs.insert("second".into(), vec![("0".into(), "1,E2".into())]);
    let mut rec = Recruiter::new(&secs);
    let mut teams = Teams::new(&secs);
    let (owners, houses) = owners_two_houses();
    let mut battle = campaign_battle(Vec::new());
    rec.set_production("Greece", true);
    for name in ["allyTeam", "enemyTeam", "allyTeam"] {
        rec.queue(ACT_CREATE_TEAM, name);
        rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
    }
    let (a, b) = (rec.type_index["E1"], rec.type_index["E2"]);
    assert_eq!(needs(&rec), [(a, 2), (b, 1), (a, 2)]);
    rec.run(&mut battle, &mut teams, &owners, &houses, &[(0, a, 3)]);
    assert_eq!(needs(&rec), [(a, 1), (b, 1)]);
    rec.run(&mut battle, &mut teams, &owners, &houses, &[(0, a, 4)]);
    assert_eq!(needs(&rec), [(b, 1)]);
}

fn shared_defense_catalog() -> Sections {
    let mut map = catalog_two_houses(true, 1);
    map.get_mut("allyTeam").unwrap().extend([
        ("IsBaseDefense".into(), "yes".into()),
        ("Reinforce".into(), "yes".into()),
    ]);
    map.insert("sc".into(), vec![("0".into(), "5,500".into())]);
    let csv = format!(
        "Shared,allyTeam,<all>,0,-1,<none>,{},50,0,100,0,0,0,0,<none>,1,1,1",
        "00".repeat(32)
    );
    map.insert("AITriggerTypes".into(), vec![("Shared".into(), csv)]);
    map.insert(
        "AITriggerTypesEnable".into(),
        vec![("Shared".into(), "yes".into())],
    );
    map
}

#[test]
fn automatic_team_and_explicit_creation_use_separate_owners_through_assembly() {
    let map = shared_defense_catalog();
    let mut rec = Recruiter::new(&map);
    let mut teams = Teams::new(&map);
    let (owners, houses) = owners_two_houses();
    let mut b = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(10, SIDE_ENEMY, KIND_INFANTRY, 18, 10),
    ]);
    rec.set_ai_triggers("Russians", true);
    rec.set_production("Russians", true);
    rec.set_production("Greece", true);
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.observe(&b, |_| Some(("E1", false)));
    rec.run(&mut b, &mut teams, &owners, &houses, &[]);
    let kind = rec.type_index["E1"];
    assert_eq!(rec.production_rows(), &[(0, kind, 1), (1, kind, 1)]);
    assert_eq!(rec.reserved.get(&1), Some(&0));
    assert_eq!(rec.reserved.get(&10), Some(&1));
    let mut b = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
        unit(10, SIDE_ENEMY, KIND_INFANTRY, 18, 10),
        unit(11, SIDE_ENEMY, KIND_INFANTRY, 19, 10),
    ]);
    rec.observe(&b, |_| Some(("E1", false)));
    rec.run(&mut b, &mut teams, &owners, &houses, &[]);
    assert_eq!(teams.active_count("allyTeam"), 2);
    assert_eq!(teams.members_for_flash("allyTeam"), [1, 2, 10, 11]);
    assert!(rec.production_rows().is_empty());
    rec.run(&mut b, &mut teams, &owners, &houses, &[]);
    assert_eq!(rec.team_total_scratch, [1, 1]);
    assert_eq!(rec.team_defense_scratch, [1, 1]);
    assert!(rec.remove_oldest_defense_team("RUSSIANS", &mut teams, &mut b));
    assert_eq!(teams.members_for_flash("allyTeam"), [1, 2]);
    assert_eq!(rec.ai.reserved("ALLYTEAM", 0), 1);
    assert_eq!(rec.ai.reserved("ALLYTEAM", 1), 0);
}

#[test]
fn shared_ai_team_replaces_casualties_only_from_its_own_house() {
    let map = shared_defense_catalog();
    let mut rec = Recruiter::new(&map);
    let mut teams = Teams::new(&map);
    let (mut owners, houses) = owners_two_houses();
    owners.insert(12, 1);
    let mut b = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 19, 9),
        unit(10, SIDE_ENEMY, KIND_INFANTRY, 20, 8),
        unit(11, SIDE_ENEMY, KIND_INFANTRY, 20, 9),
        unit(12, SIDE_ENEMY, KIND_INFANTRY, 30, 9),
    ]);
    rec.set_ai_triggers("Russians", true);
    rec.observe(&b, |_| Some(("E1", false)));
    for _ in 0..2 {
        rec.run(&mut b, &mut teams, &owners, &houses, &[]);
    }
    let members = teams.members_for_flash("allyTeam");
    assert_eq!(members.len(), 2);
    assert!(!teams.busy(1));
    teams.tick(&mut b, &mut HashMap::new());
    b.scenario_destroy(&[members[0]]);
    rec.observe(&b, |_| Some(("E1", false)));
    rec.run(&mut b, &mut teams, &owners, &houses, &[]);
    assert_eq!(teams.members_for_flash("allyTeam").len(), 2);
    assert!(!teams.busy(1));
    assert_eq!(rec.team_total_scratch, [0, 1]);
    assert!(rec.requests.is_empty());
}

#[test]
fn destroy_team_releases_all_owners_of_that_type_and_allows_later_creation() {
    for complete in [false, true] {
        let map = shared_defense_catalog();
        let mut rec = Recruiter::new(&map);
        let mut teams = Teams::new(&map);
        let (owners, houses) = owners_two_houses();
        let mut units = vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
            unit(10, SIDE_ENEMY, KIND_INFANTRY, 18, 10),
        ];
        if complete {
            units.push(unit(11, SIDE_ENEMY, KIND_INFANTRY, 19, 10));
        }
        let mut b = campaign_battle(units);
        rec.set_ai_triggers("Russians", true);
        rec.set_production("Russians", true);
        rec.queue(ACT_CREATE_TEAM, "allyTeam");
        rec.observe(&b, |_| Some(("E1", false)));
        for _ in 0..2 {
            rec.run(&mut b, &mut teams, &owners, &houses, &[]);
        }
        assert!(teams.busy(1));
        assert_eq!(teams.busy(10), complete);
        assert_eq!(rec.reserved.contains_key(&10), !complete);
        rec.queue_through(ACT_DESTROY_TEAM, "allyTeam", teams.last_group_id());
        rec.run(&mut b, &mut teams, &owners, &houses, &[]);
        assert!(teams.members_for_flash("allyTeam").is_empty());
        assert!(rec.reserved.is_empty());
        assert!(rec.production_rows().is_empty());
        rec.queue(ACT_CREATE_TEAM, "allyTeam");
        for _ in 0..2 {
            rec.run(&mut b, &mut teams, &owners, &houses, &[]);
        }
        assert_eq!(teams.members_for_flash("allyTeam"), [1, 2]);
    }
}

#[test]
fn blocked_centre_uses_task_slot_order_without_overwriting_the_approach() {
    use rera21_sim::battle::OrderTarget::Move;
    for (first, second, anchor, other, x, y) in [
        ("1,SCOUT", "1,TANK", 2, 1, 8, 4),
        ("1,TANK", "1,SCOUT", 1, 2, 5, 5),
    ] {
        let mut secs = catalog_two_houses(false, 1);
        secs.insert(
            "tf".into(),
            vec![("0".into(), first.into()), ("1".into(), second.into())],
        );
        secs.insert("sc".into(), vec![("0".into(), "16,0".into())]);
        let mut rec = Recruiter::new(&secs);
        let mut teams = Teams::new(&secs);
        let (owners, houses) = owners_two_houses();
        let mut battle = campaign_battle(vec![
            unit(1, SIDE_PLAYER, KIND_TANK, 4, 4),
            unit(2, SIDE_PLAYER, KIND_TANK, 9, 5),
            unit(3, SIDE_PLAYER, KIND_TANK, 7, 5),
        ]);
        rec.observe(&battle, |id| {
            (id != 3).then_some((if id == 1 { "TANK" } else { "SCOUT" }, false))
        });
        rec.queue(ACT_CREATE_TEAM, "allyTeam");
        let mut locals = HashMap::new();
        for _ in 0..4 {
            rec.run(&mut battle, &mut teams, &owners, &houses, &[]);
            teams.tick(&mut battle, &mut locals);
        }
        assert_eq!(
            battle.player_order_target(anchor),
            Some(Move { x: 1, y: 1 })
        );
        assert_eq!(battle.player_order_target(other), Some(Move { x, y }));
        battle.script_stop(SIDE_PLAYER, &[other]);
        teams.tick(&mut battle, &mut locals);
        assert_eq!(battle.player_order_target(other), Some(Move { x: 1, y: 1 }));
    }
}

#[test]
fn current_controller_supersedes_the_census_until_release() {
    let secs = catalog_two_houses(true, 1);
    let mut rec = Recruiter::new(&secs);
    let mut scripted = Teams::new(&secs);
    let mut b = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2)]);
    let (permanent, houses) = owners_two_houses();
    b.configure_mission_houses(Some(0), []);
    b.assign_mission_house(1, 0);
    rec.observe(&b, |_| Some(("E1", false)));
    rec.queue(ACT_CREATE_TEAM, "allyTeam");
    rec.run(&mut b, &mut scripted, &permanent, &houses, &[]);
    assert!(rec.reserved.contains_key(&1));
    b.assign_mission_house(1, 1);
    rec.run(&mut b, &mut scripted, &permanent, &houses, &[]);
    assert!(!rec.reserved.contains_key(&1));
    b.assign_mission_house(1, 0);
    rec.run(&mut b, &mut scripted, &permanent, &houses, &[]);
    assert!(rec.reserved.contains_key(&1));
}
