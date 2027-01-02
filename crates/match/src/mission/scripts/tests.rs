use super::*;
use rera21_sim::battle::SIDE_NEUTRAL;
use rera21_sim::battle::{Unit, default_hp};

const TEST_STEP_BUDGET: u32 = TICKS_PER_SECOND * 120;

/// Test-only stand-in for independent script start after ChangeScript Reset.
/// Baseline uses a separate runScript / Advance path; that upper layer is not
/// wired into this interpreter (`start_arrival` / `attach` are not resume signals).
fn activate_held_script(teams: &mut Teams, group: u32) -> bool {
    let Some(g) = teams.groups.get_mut(&group) else {
        return false;
    };
    if g.done || g.phase != Phase::ScriptHold {
        return false;
    }
    g.index = 0;
    g.phase = Phase::Ready;
    true
}

fn sections(rows: &[(&str, &[(&str, &str)])]) -> super::super::Sections {
    let mut map = super::super::Sections::new();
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

#[test]
fn controller_directive_follows_active_team_membership() {
    let mut teams = Teams::new(&sections(&[
        ("ScriptTypes", &[("0", "Hold")]),
        ("Hold", &[("0", "5,10")]),
        ("TeamTypes", &[("0", "Guard")]),
        ("Guard", &[("Script", "Hold"), ("MindControlDecision", "3")]),
    ]));
    let group = teams.start("Guard", SIDE_ENEMY);
    assert_ne!(group, 0);
    teams.attach(group, 1);
    assert_eq!(teams.capture_decision(1), 3);
    teams.detach(&[1]);
    assert_eq!(teams.capture_decision(1), 0);
}

fn campaign_battle(units: Vec<Unit>) -> Battle {
    let mut b = Battle::new(40, 40, units, vec![false; 40 * 40]);
    b.set_campaign(true);
    b
}

#[test]
fn draining_members_do_not_hold_up_free_attackers() {
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 5, 5),
        unit(2, SIDE_ENEMY, KIND_TANK, 6, 6),
        unit(3, SIDE_PLAYER, KIND_BASE, 5, 6),
        unit(4, SIDE_PLAYER, KIND_BASE, 8, 6),
    ]);
    battle.script_attack(SIDE_ENEMY, &[1], 4);
    assert!(!attackers_idle(&battle, &[1, 2]));
    assert!(battle.drain_attach(1, 3, 2));
    assert!(attackers_idle(&battle, &[1, 2]));
    assert!(!team_all_idle(&battle, &[1, 2]));
    assert!(!attackers_idle(&battle, &[1]));
    battle.script_attack(SIDE_ENEMY, &[1, 2], 4);
    assert!(!attackers_idle(&battle, &[1, 2]));
    assert!(battle.drain_attach(2, 4, 2));
    assert!(!attackers_idle(&battle, &[1, 2]));
}

fn catalog_move_patrol_jump() -> super::super::Sections {
    sections(&[
        ("Waypoints", &[("0", "1002"), ("417", "5008")]), // (2,1) and (8,5)
        ("ScriptTypes", &[("0", "scMove")]),
        (
            "scMove",
            &[
                ("0", "3,417"), // move large waypoint
                ("1", "16,0"),  // patrol wp0
                ("2", "6,1"),   // jump to line 1 → index 0
            ],
        ),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "scMove")]),
    ])
}

#[test]
fn start_returns_zero_without_script_and_group_zero_attach_is_noop() {
    let secs = sections(&[
        ("TeamTypes", &[("0", "bare")]),
        ("bare", &[("House", "Soviets")]),
        ("ScriptTypes", &[("0", "empty")]),
        ("empty", &[]),
    ]);
    let mut teams = Teams::new(&secs);
    assert_eq!(teams.start("missing", SIDE_ENEMY), 0);
    assert_eq!(teams.start("bare", SIDE_ENEMY), 0);
    teams.attach(0, 9);
    assert!(teams.unit_group.is_empty());
}

#[test]
fn retained_rider_steps_clear_before_the_next_guard_order() {
    let mut teams = Teams::new(&sections(&[
        ("ScriptTypes", &[("0", "route")]),
        ("route", &[("0", "8,0"), ("1", "5,2")]),
        ("TeamTypes", &[("0", "lift")]),
        ("lift", &[("Script", "route")]),
    ]));
    let group = teams.start("lift", SIDE_PLAYER);
    let mut b = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 11, 10),
        unit(2, SIDE_PLAYER, KIND_TANK, 10, 10),
    ]);
    for id in [1, 2] {
        teams.attach(group, id);
        assert!(b.configure_lift(id, u8::from(id == 2), 1, 1));
    }
    assert!(b.configure_motion(2, 100));
    assert!(b.configure_body_turn(2, 180));
    assert!(b.script_load(SIDE_PLAYER, &[1, 2], true));
    assert!(b.is_carried(1));

    let mut locals = HashMap::new();
    for _ in 0..TEST_STEP_BUDGET {
        teams.tick(&mut b, &mut locals);
        if !b.is_carried(1) {
            assert!(!b.order_idle(1), "the exit order must reach the mover");
            b.tick();
            teams.tick(&mut b, &mut locals);
            assert!(matches!(teams.groups[&group].phase, Phase::Guarding { .. }));
            let rider = b.units().iter().find(|u| u.id == 1).unwrap();
            assert_eq!((rider.x - 10).abs().max((rider.y - 10).abs()), 2);
            return;
        }
        b.tick();
    }
    panic!("passenger never disembarked");
}

#[test]
fn script_transport_lands_unloads_detaches_and_flies_back() {
    use rera21_sim::battle::{CampaignEvent, JumpjetProfile};
    let mut teams = Teams::new(&sections(&[
        ("Waypoints", &[("0", "10015"), ("1", "10012")]),
        ("ScriptTypes", &[("0", "route")]),
        (
            "route",
            &[("0", "3,0"), ("1", "8,1"), ("2", "3,1"), ("3", "39,7")],
        ),
        ("TeamTypes", &[("0", "lift")]),
        ("lift", &[("Script", "route")]),
    ]));
    let mut b = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 11, 9),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 12, 9),
        unit(3, SIDE_PLAYER, KIND_TANK, 12, 10),
    ]);
    let group = teams.start("lift", SIDE_PLAYER);
    for id in [1, 2, 3] {
        teams.attach(group, id);
        assert!(b.configure_lift(id, if id == 3 { 2 } else { 0 }, 1, 1));
    }
    assert!(b.configure_motion(3, 100));
    assert!(b.configure_body_turn(3, 180));
    assert!(b.configure_jumpjet(
        3,
        JumpjetProfile {
            height: 500,
            climb: 10,
            crash: None,
            speed: 30,
            acceleration: 2,
            turn_rate: 4,
            guard_ticks: 27,
            ground_fire_up: 2,
            fire_frames: 6,
            hover_frames: 6,
            balloon_hover: false,
            deploy_to_land: false,
            deploy_frames: 0,
            deploy_frame_ticks: 0,
            walk_rate: 1,
            idle_rate: 0,
            hover_attack: true,
            turn_to_fire: false,
        }
    ));
    b.set_unload_ticks(7);
    assert!(b.script_load(SIDE_PLAYER, &[1, 2, 3], true));
    assert_eq!(b.cargo_count(3), 2);
    let mut locals = HashMap::new();
    let mut descending = false;
    let mut first_exit = None;
    let mut landed = None;
    let mut returning = false;
    for _ in 0..TEST_STEP_BUDGET {
        teams.tick(&mut b, &mut locals);
        if b.campaign_events().is_empty() {
            if b.air_height(3) != 0 && b.order_idle(3) {
                descending = true;
                assert!(matches!(teams.groups[&group].phase, Phase::Moving { .. }));
            }
            assert_eq!(b.cargo_count(3), 2);
        } else if b.cargo_count(3) != 0 {
            assert_eq!(b.air_height(3), 0);
            if landed.is_none() {
                landed = Some(b.tick_count());
                assert_eq!(teams.groups[&group].phase, Phase::Ready);
                assert_eq!(b.cargo_count(3), 2);
            } else {
                assert!(matches!(
                    teams.groups[&group].phase,
                    Phase::Unloading { .. }
                ));
            }
            if b.cargo_count(3) == 1 {
                first_exit.get_or_insert(b.tick_count());
                assert!(!b.is_carried(2));
                assert!(teams.unit_group.contains_key(&2));
            }
        } else if !returning {
            assert!(b.tick_count() - first_exit.expect("one passenger per visit") >= 7);
            assert!(!teams.unit_group.contains_key(&1));
            assert!(!teams.unit_group.contains_key(&2));
            assert!(!b.order_idle(3));
            returning = true;
        }
        if locals.get(&7) == Some(&true) {
            break;
        }
        b.tick();
    }
    assert!(descending && returning);
    assert_eq!(locals.get(&7), Some(&true));
    assert_eq!(
        b.campaign_events(),
        &[
            CampaignEvent::Touchdown {
                id: 3,
                x: 15,
                y: 10
            },
            CampaignEvent::Touchdown {
                id: 3,
                x: 12,
                y: 10
            },
        ]
    );
}

#[test]
fn hunt_refresh_keeps_an_attached_member_until_it_returns() {
    use rera21_sim::battle::{RecruitMission, WarheadEffects};

    let mut teams = Teams::new(&sections(&[
        ("ScriptTypes", &[("0", "hunt")]),
        ("hunt", &[("0", "11,15")]),
        ("TeamTypes", &[("0", "team")]),
        ("team", &[("Script", "hunt")]),
    ]));
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 1, 1),
        unit(2, SIDE_PLAYER, KIND_TANK, 1, 2),
        unit(3, SIDE_ENEMY, KIND_TANK, 3, 2),
        unit(4, SIDE_PLAYER, KIND_TANK, 4, 2),
    ]);
    let group = teams.start("team", SIDE_ENEMY);
    teams.attach(group, 1);
    teams.attach(group, 3);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(matches!(
        battle.inventory_mission(1),
        Some(RecruitMission::Hunt)
    ));
    battle.warhead_hit(
        0,
        1,
        1,
        0,
        Some(WarheadEffects {
            parasite: true,
            paralyzes: 1,
            ..Default::default()
        }),
    );
    assert!(battle.is_infested(2));
    battle.script_stop(SIDE_ENEMY, &[3]);
    for _ in 0..ASSIGN_REFRESH_TICKS {
        teams.tick(&mut battle, &mut locals);
    }
    assert!(battle.order_idle(1));
    assert_eq!(teams.unit_group.get(&1), Some(&group));
    assert!(matches!(
        battle.inventory_mission(3),
        Some(RecruitMission::Hunt)
    ));
    assert_eq!(team_leader(&battle, &[1, 3]), Some((3, 3, 2)));
    assert_eq!(team_leader(&battle, &[1]), None);

    battle.warhead_hit(
        3,
        1,
        0,
        0,
        Some(WarheadEffects {
            sonic: true,
            ..Default::default()
        }),
    );
    assert!(!battle.is_infested(2));
    for _ in 1..ASSIGN_REFRESH_TICKS {
        teams.tick(&mut battle, &mut locals);
    }
    assert!(!matches!(
        battle.inventory_mission(1),
        Some(RecruitMission::Hunt)
    ));
    teams.tick(&mut battle, &mut locals);
    assert!(matches!(
        battle.inventory_mission(1),
        Some(RecruitMission::Hunt)
    ));
}

#[test]
fn interrupted_waypoint_resumes_after_release_instead_of_advancing() {
    use rera21_sim::battle::WarheadEffects;
    for (line, already_moving) in [
        ("3,0", false),
        ("3,0", true),
        ("16,0", false),
        ("16,0", true),
    ] {
        let mut teams = Teams::new(&sections(&[
            ("Waypoints", &[("0", "1010")]),
            ("ScriptTypes", &[("0", "route")]),
            ("route", &[("0", line), ("1", "39,2")]),
            ("TeamTypes", &[("0", "team")]),
            ("team", &[("Script", "route")]),
        ]));
        let mut b = campaign_battle(vec![
            unit(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            unit(2, SIDE_ENEMY, KIND_TANK, 1, 2),
            unit(3, SIDE_PLAYER, KIND_TANK, 1, 3),
        ]);
        let group = teams.start("team", SIDE_PLAYER);
        teams.attach(group, 1);
        let mut locals = HashMap::new();
        // Between patrol scans, the route is the only active objective.
        b.tick();
        if already_moving {
            teams.tick(&mut b, &mut locals);
            assert!(!b.order_idle(1));
        }
        b.warhead_hit(
            1,
            0,
            1,
            0,
            Some(WarheadEffects {
                parasite: true,
                paralyzes: 1,
                ..Default::default()
            }),
        );
        assert!(b.script_move_suspended(1));
        for _ in 0..5 {
            teams.tick(&mut b, &mut locals);
            b.tick();
        }
        assert!(locals.is_empty());
        b.warhead_hit(
            2,
            0,
            0,
            0,
            Some(WarheadEffects {
                sonic: true,
                ..Default::default()
            }),
        );
        assert!(!b.script_move_suspended(1));
        teams.tick(&mut b, &mut locals);
        assert!(!b.order_idle(1));
        assert!(locals.is_empty());
    }
}

#[test]
fn an_outgoing_team_exits_before_the_next_script_line() {
    for (start, goal, should_finish) in [(1, 7, false), (1, 5, true), (7, 3, true)] {
        let dest = (1000 + goal).to_string();
        let mut teams = Teams::new(&sections(&[
            ("Waypoints", &[("0", &dest)]),
            ("ScriptTypes", &[("0", "route")]),
            ("route", &[("0", "3,0"), ("1", "39,2")]),
            ("TeamTypes", &[("0", "team")]),
            ("team", &[("Script", "route")]),
        ]));
        let mut battle = campaign_battle(vec![unit(1, SIDE_ALLY, KIND_TANK, start, 1)]);
        assert!(battle.set_playable((0..1600).map(|i| i % 40 <= 5).collect()));
        let group = teams.start("team", SIDE_ALLY);
        teams.attach(group, 1);
        let mut locals = HashMap::new();
        for _ in 0..128 {
            teams.tick(&mut battle, &mut locals);
            battle.tick();
        }
        assert_eq!(battle.units().is_empty(), !should_finish);
        assert_eq!(locals.contains_key(&2), should_finish);
    }
}

#[test]
fn naval_waypoint_stays_pending_until_the_waterway_opens() {
    use rera21_sim::battle::MOBILITY_WATER;
    let mut teams = Teams::new(&sections(&[
        ("Waypoints", &[("0", "1024")]),
        ("ScriptTypes", &[("0", "cross")]),
        ("cross", &[("0", "3,0"), ("1", "39,2")]),
        ("TeamTypes", &[("0", "fleet")]),
        ("fleet", &[("Script", "cross")]),
    ]));
    let mut b = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_TANK, 2, 1)]);
    b.set_surfaces(vec![true; 1600], vec![]);
    assert!(b.set_mobility(1, MOBILITY_WATER));
    assert!(b.set_playable((0..1600).map(|i| i % 40 != 12).collect()));
    let group = teams.start("fleet", SIDE_PLAYER);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    for _ in 0..TEST_STEP_BUDGET + 10 {
        teams.tick(&mut b, &mut locals);
        b.tick();
    }
    assert_eq!(b.units()[0].x, 2);
    assert!(!locals.contains_key(&2));
    assert!(b.reopen_playable(vec![true; 1600]));
    for _ in 0..200 {
        teams.tick(&mut b, &mut locals);
        b.tick();
    }
    assert_eq!(b.units()[0].x, 24);
    assert!(locals.contains_key(&2));
}

#[test]
fn a_slow_walk_does_not_release_the_arrival_order_in_transit() {
    let mut teams = Teams::new(&sections(&[
        ("Waypoints", &[("0", "3028")]),
        ("ScriptTypes", &[("0", "route")]),
        ("route", &[("0", "3,0"), ("1", "39,7")]),
        ("TeamTypes", &[("0", "squad")]),
        ("squad", &[("Script", "route")]),
    ]));
    let group = teams.start("squad", SIDE_ENEMY);
    teams.attach(group, 1);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 3)]);
    assert!(battle.configure(1, mobile_spec(1)));
    assert!(battle.configure_motion(1, 100));
    let mut locals = HashMap::new();
    for _ in 0..TEST_STEP_BUDGET + 10 {
        teams.tick(&mut battle, &mut locals);
        battle.tick();
    }
    assert!((2..26).contains(&battle.units()[0].x));
    assert!(!locals.contains_key(&7));
    assert!(matches!(teams.groups[&group].phase, Phase::Moving { .. }));
    wait_local(&mut teams, &mut battle, &mut locals, 7);
    assert_eq!(battle.units()[0].x, 28);
}

#[test]
fn a_long_boarding_approach_waits_for_entry_or_loss_of_the_carrier() {
    for lose_carrier in [false, true] {
        let mut teams = Teams::new(&sections(&[
            ("ScriptTypes", &[("0", "route")]),
            ("route", &[("0", "14,0"), ("1", "39,7")]),
            ("TeamTypes", &[("0", "lift")]),
            ("lift", &[("Script", "route")]),
        ]));
        let group = teams.start("lift", SIDE_PLAYER);
        let mut battle = campaign_battle(vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 3),
            unit(2, SIDE_PLAYER, KIND_TANK, 12, 3),
        ]);
        for id in [1, 2] {
            teams.attach(group, id);
            assert!(battle.configure_lift(id, u8::from(id == 2), 1, 1));
        }
        assert!(battle.configure(1, mobile_spec(1)));
        assert!(battle.configure_motion(1, 100));
        let mut locals = HashMap::new();
        for _ in 0..TICKS_PER_SECOND * 31 {
            teams.tick(&mut battle, &mut locals);
            battle.tick();
        }
        assert!(!locals.contains_key(&7));
        assert!(matches!(teams.groups[&group].phase, Phase::Loading));
        assert!(!battle.order_idle(1));
        if lose_carrier {
            battle.scenario_destroy(&[2]);
        }
        wait_local(&mut teams, &mut battle, &mut locals, 7);
        assert_eq!(battle.is_carried(1), !lose_carrier);
        assert_eq!(battle.cargo_count(2), usize::from(!lose_carrier));
    }
}

#[test]
fn move_large_waypoint_issues_once_then_advances_when_idle() {
    let secs = catalog_move_patrol_jump();
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    assert_ne!(group, 0);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 0, 0)]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    // Ready → Moving(issued=false) → issues move once this tick.
    teams.tick(&mut battle, &mut locals);
    assert!(!battle.order_idle(1));
    // Without battle.tick, a second script tick must not leave the unit idle
    // at the start cell (would mean a cancelled / re-targeted order).
    teams.tick(&mut battle, &mut locals);
    assert!(!battle.order_idle(1));
    // Completing a waypoint and issuing its successor are separate visits.
    for _ in 0..TEST_STEP_BUDGET {
        battle.tick();
        let u = battle.units().iter().find(|u| u.id == 1).unwrap();
        if (u.x, u.y) == (8, 5) {
            assert!(
                battle.order_idle(1),
                "first waypoint must be idle before the next script order"
            );
            teams.tick(&mut battle, &mut locals);
            assert!(battle.order_idle(1));
            battle.tick();
            teams.tick(&mut battle, &mut locals);
            assert!(
                !battle.order_idle(1),
                "after first waypoint, script must move toward the second"
            );
            let u = battle.units().iter().find(|u| u.id == 1).unwrap();
            assert_eq!((u.x, u.y), (8, 5));
            return;
        }
        teams.tick(&mut battle, &mut locals);
    }
    panic!("must visit first waypoint (8,5)");
}

#[test]
fn jump_is_one_based_and_deferred_one_tick() {
    let secs = sections(&[
        ("Waypoints", &[("0", "1001")]),
        ("ScriptTypes", &[("0", "sc")]),
        (
            "sc",
            &[
                ("0", "39,7"), // set local 7
                ("1", "6,1"),  // jump to line 1 → index 0 (deferred)
                ("2", "40,7"), // clear — should not run in a tight same-tick loop forever
            ],
        ),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1)]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&7), Some(&true));
    // Jump pending: local must still be true; clear line not reached this tick.
    assert_eq!(locals.get(&7), Some(&true));
    // Next tick resumes at index 0 → set local again (still true), then jump pending.
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&7), Some(&true));
    // Bounded steps: never drained into clear via same-frame jump.
    assert_ne!(locals.get(&7), Some(&false));
}

#[test]
fn guard_waits_seconds_times_fifteen() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "5,2"), ("1", "39,1")]), // guard 2s, then set local
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1)]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    // Dispatch at tick 0 → end_tick = 0 + 2×15; advance when tick_count >= end.
    teams.tick(&mut battle, &mut locals);
    assert!(!locals.contains_key(&1));
    for _ in 0..(2 * TICKS_PER_SECOND - 1) {
        battle.tick();
        teams.tick(&mut battle, &mut locals);
        assert!(!locals.contains_key(&1));
    }
    battle.tick(); // tick_count reaches end_tick
    teams.tick(&mut battle, &mut locals);
    assert!(!locals.contains_key(&1));
    assert_eq!(teams.groups[&group].phase, Phase::JumpPending { index: 1 });
    assert_eq!(teams.groups[&group].index, 0);
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&1), Some(&true));
}

#[test]
fn team_airlift_guard_clock_and_ground_readiness_are_independent() {
    let data = sections(&[
        ("Waypoints", &[("3", "4004")]),
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "5,1"), ("1", "3,3")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc"), ("Full", "yes")]),
    ]);
    for landing in [1, TICKS_PER_SECOND, TICKS_PER_SECOND + 7] {
        let mut teams = Teams::new(&data);
        let group = teams.start_airlift("tm", SIDE_ENEMY);
        assert!(teams.group_alive(group));
        assert!(!teams.groups[&group].preload);
        let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1)]);
        let mut locals = HashMap::new();
        let issued = landing.max(TICKS_PER_SECOND + 1);
        for tick in 0..=issued {
            if tick == landing {
                teams.land_airlift_member(group, 1, &mut battle);
                assert!(teams.finish_airlift(group));
                assert!(!teams.finish_airlift(group));
            }
            teams.tick(&mut battle, &mut locals);
            assert!(teams.group_alive(group));
            if tick < TICKS_PER_SECOND {
                assert_eq!(
                    teams.groups[&group].phase,
                    Phase::Guarding {
                        end_tick: TICKS_PER_SECOND
                    }
                );
            }
            if tick > TICKS_PER_SECOND && tick < landing {
                assert_eq!(teams.groups[&group].phase, Phase::AwaitingLanding);
            }
            if tick < issued {
                assert!(battle.order_idle(1));
                battle.tick();
            }
        }
        assert!(matches!(
            teams.groups[&group].phase,
            Phase::Moving {
                x: 4,
                y: 4,
                issued: true,
                ..
            }
        ));
        assert!(!battle.order_idle(1));
    }
}

#[test]
fn airborne_team_reserves_each_post_at_release_and_preserves_individual_orders() {
    use rera21_sim::battle::MOBILITY_LAND;

    for (line, stray, expected) in [
        ("11,13", 512, true),
        ("11,5", 512, true),
        ("5,10", 512, true),
        ("11,13", 2048, false),
        ("3,1", 512, false),
    ] {
        let mut teams = Teams::new(&sections(&[
            ("Waypoints", &[("1", "10010")]),
            ("ScriptTypes", &[("0", "sc")]),
            ("sc", &[("0", line)]),
            ("TeamTypes", &[("0", "tm")]),
            ("tm", &[("Script", "sc")]),
        ]));
        teams.stray = stray;
        let group = teams.start_airlift("tm", SIDE_PLAYER);
        let mut b = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 25, 25)]);
        let mut reports = b.board_airlift(3);
        let mut released = Vec::new();
        for (id, x) in [(2, 4), (3, 6), (4, 11)] {
            assert!(
                b.release_paratrooper(
                    unit(id, SIDE_PLAYER, KIND_INFANTRY, x, 4),
                    MOBILITY_LAND,
                    0,
                    1024,
                    false,
                    &mut reports,
                )
                .is_some()
            );
            assert!(b.configure(id, mobile_spec(6)));
            b.assign_drop_mission(id, true);
            released.push(id);
            teams.bind_air_member(group, "TM", &released, &mut b);
            assert_eq!(b.drop_rally_pending(id), expected, "{line} {stray}");
        }
        for _ in 0..10 {
            b.tick();
        }
        assert_eq!(b.units()[2].x, 6);
        for id in [2, 3] {
            assert!(!b.advance_paratrooper(id, 0));
            teams.land_airlift_member(group, id, &mut b);
        }
        teams.release_team_through("tm", group, &mut b);
        assert_eq!(b.drop_rally_pending(3), expected);
        assert_eq!(b.drop_rally_pending(4), expected);
        assert_eq!(b.order_move(&[4], 13, 4, false), 1);
        assert!(!b.drop_rally_pending(4));
        assert!(!b.advance_paratrooper(4, 0));
        for _ in 0..50 {
            b.tick();
        }
        assert_eq!(b.units()[2].x, if expected { 5 } else { 6 });
        assert_eq!(b.units()[3].x, 13);
    }
}

#[test]
fn timed_drop_guard_rechecks_the_first_landing_against_its_released_team() {
    use rera21_sim::battle::{MOBILITY_LAND, OrderTarget};

    let mut teams = Teams::new(&sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "5,10")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]));
    teams.stray = 2 * 256;
    let group = teams.start_airlift("tm", SIDE_PLAYER);
    let mut b = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 30, 30)]);
    let mut locals = HashMap::new();
    teams.tick(&mut b, &mut locals);
    let deadline = teams.groups[&group].phase;
    let mut reports = b.board_airlift(3);
    let mut released = Vec::new();
    for (id, x) in [(2, 4), (3, 10), (4, 21)] {
        assert!(
            b.release_paratrooper(
                unit(id, SIDE_PLAYER, KIND_INFANTRY, x, 4),
                MOBILITY_LAND,
                0,
                1024,
                false,
                &mut reports,
            )
            .is_some()
        );
        assert!(b.configure(id, mobile_spec(6)));
        b.assign_drop_mission(id, true);
        released.push(id);
        teams.bind_air_member(group, "TM", &released, &mut b);
    }
    let landing = b.player_order_target(3);
    assert!(b.drop_rally_pending(2) && b.drop_rally_pending(3));
    // A player taking over a descending passenger also removes its influence
    // on the guard's centre. The other descending passenger still counts.
    assert_eq!(b.order_move(&[4], 24, 4, false), 1);
    teams.detach(&[4]);
    assert!(!b.advance_paratrooper(2, 0));
    teams.land_airlift_member(group, 2, &mut b);
    b.tick();
    assert!(b.order_idle(2));
    teams.tick(&mut b, &mut locals);
    assert_eq!(
        b.player_order_target(2),
        Some(OrderTarget::Move { x: 7, y: 4 })
    );
    assert_eq!(b.player_order_target(3), landing);
    assert!(b.drop_rally_pending(3));
    assert_eq!(
        b.player_order_target(4),
        Some(OrderTarget::Move { x: 24, y: 4 })
    );
    assert_eq!(teams.groups[&group].phase, deadline);

    // Expiry must not reissue a move just before the next script line.
    b.stop(&[2]);
    teams.groups.get_mut(&group).unwrap().phase = Phase::Guarding {
        end_tick: b.tick_count() + 1,
    };
    b.tick();
    teams.tick(&mut b, &mut locals);
    assert!(b.order_idle(2));
    assert!(teams.groups[&group].guard_drops.is_empty());
    assert_eq!(teams.groups[&group].phase, Phase::JumpPending { index: 1 });

    teams.detach(&[2]);
    b.stop(&[2]);
    b.tick();
    teams.tick(&mut b, &mut locals);
    assert!(b.order_idle(2));
    teams.release_team_through("TM", group, &mut b);
    assert!(b.drop_rally_pending(3));
}

#[test]
fn team_airlift_guard_takes_over_a_late_drop_without_resetting_the_clock() {
    use rera21_sim::battle::{MOBILITY_LAND, TARGETS_GROUND, UnitSpec};
    let mut teams = Teams::new(&sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "5,1"), ("1", "39,1")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]));
    let group = teams.start_airlift("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 30, 30),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
    ]);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    battle.tick();
    let mut reports = battle.board_airlift(2);
    for id in [3, 4] {
        assert!(
            battle
                .release_paratrooper(
                    unit(id, SIDE_ENEMY, KIND_INFANTRY, id as i32, 4),
                    MOBILITY_LAND,
                    0,
                    256,
                    false,
                    &mut reports
                )
                .is_some()
        );
        assert!(battle.configure(
            id,
            UnitSpec {
                targets: TARGETS_GROUND,
                range_256: 3 * 256,
                damage: 10,
                rof: 8,
                verses: [1000; 11],
                ..mobile_spec(6)
            }
        ));
        battle.assign_drop_mission(id, id == 3);
        assert!(!battle.advance_paratrooper(id, 0));
    }
    teams.land_airlift_member(group, 3, &mut battle);
    assert!(teams.finish_airlift(group));
    teams.tick(&mut battle, &mut locals);
    battle.tick();
    assert!(battle.order_idle(3));
    assert!(!battle.order_idle(4));
    assert_eq!(
        teams.groups[&group].phase,
        Phase::Guarding {
            end_tick: TICKS_PER_SECOND
        }
    );
}

#[test]
fn team_airlift_distant_guard_arrival_joins_without_moving_the_guard() {
    let mut teams = Teams::new(&sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "5,2")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]));
    let group = teams.start_airlift("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 5, 5),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 5, 6),
        unit(3, SIDE_ENEMY, KIND_INFANTRY, 20, 20),
    ]);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    for id in [1, 2, 3] {
        teams.land_airlift_member(group, id, &mut battle);
        battle.tick();
        teams.tick(&mut battle, &mut locals);
    }
    assert!(battle.order_idle(1) && battle.order_idle(2));
    assert!(!battle.order_idle(3));
    assert_eq!(
        teams.groups[&group].phase,
        Phase::Guarding {
            end_tick: 2 * TICKS_PER_SECOND
        }
    );
}

#[test]
fn team_airlift_staggered_landings_join_the_active_waypoint_individually() {
    let mut teams = Teams::new(&sections(&[
        ("Waypoints", &[("3", "4004")]),
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "3,3"), ("1", "39,1")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]));
    let group = teams.start_airlift("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 2, 1),
    ]);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(teams.groups[&group].phase, Phase::AwaitingLanding);
    assert!(battle.order_idle(1) && battle.order_idle(2));

    battle.tick();
    teams.land_airlift_member(group, 1, &mut battle);
    teams.tick(&mut battle, &mut locals);
    assert!(teams.busy(1) && !teams.busy(2));
    assert!(!battle.order_idle(1) && battle.order_idle(2));

    // The first member comes to rest before its teammate reaches the ground.
    battle.script_stop(SIDE_ENEMY, &[1]);
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert!(battle.order_idle(1) && battle.order_idle(2));
    assert!(!locals.contains_key(&1));
    let active = teams.groups[&group].phase;
    teams.land_airlift_member(group, 2, &mut battle);
    assert!(teams.finish_airlift(group));
    assert!(battle.order_idle(1) && !battle.order_idle(2));
    assert_eq!(teams.groups[&group].phase, active);
    battle.script_stop(SIDE_ENEMY, &[2]);
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert!(!locals.contains_key(&1));
    assert_eq!(teams.groups[&group].phase, Phase::Ready);
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&1), Some(&true));
    assert!(!teams.busy(1) && !teams.busy(2));
}

#[test]
fn team_airlift_without_survivors_or_released_script_cannot_resume() {
    let data = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "5,1"), ("1", "39,8")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&data);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1)]);
    let mut locals = HashMap::new();
    let lost = teams.start_airlift("tm", SIDE_ENEMY);
    teams.tick(&mut battle, &mut locals);
    assert!(teams.finish_airlift(lost));
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert!(!teams.group_alive(lost));
    let cancelled = teams.start_airlift("tm", SIDE_ENEMY);
    teams.release_team("tm", &mut battle);
    assert!(!teams.finish_airlift(cancelled));
    assert!(!teams.group_alive(cancelled));
    assert!(!locals.contains_key(&8));
}

#[test]
fn guard_zero_completes_on_entry_and_next_line_runs_on_next_visit() {
    let mut teams = Teams::new(&sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "5,0"), ("1", "39,8")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]));
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1)]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(teams.groups[&group].phase, Phase::JumpPending { index: 1 });
    assert!(!locals.contains_key(&8));
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&8), Some(&true));
}

#[test]
fn attack_quarry_keeps_the_line_until_the_last_eligible_target() {
    let mut teams = Teams::new(&sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "0,2"), ("1", "39,7")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]));
    let group = teams.start("tm", SIDE_ENEMY);
    let mut b = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 0, 0),
        unit(2, SIDE_PLAYER, KIND_BASE, 5, 0),
        unit(3, SIDE_PLAYER, KIND_BASE, 10, 0),
        unit(4, SIDE_PLAYER, KIND_BASE, 15, 0),
        unit(5, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
    ]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    for target in 2..=4 {
        teams.tick(&mut b, &mut locals);
        assert!(matches!(teams.groups.get(&group).map(|g|g.phase),
            Some(Phase::Attacking {target:Some(t),issued:true,..}) if t == target));
        assert!(locals.is_empty());
        b.scenario_destroy(&[target]);
    }
    for _ in 0..3 {
        teams.tick(&mut b, &mut locals);
    }
    assert_eq!(locals.get(&7), Some(&true));
}

#[test]
fn boarding_does_not_exhaust_the_last_member_of_an_attack_line() {
    use rera21_sim::battle::WarheadEffects;

    let mut teams = Teams::new(&sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "0,5"), ("1", "39,7")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]));
    let group = teams.start("tm", SIDE_ENEMY);
    let mut b = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 1, 1),
        unit(2, SIDE_PLAYER, KIND_TANK, 1, 2),
    ]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut b, &mut locals);
    assert!(matches!(
        teams.groups[&group].phase,
        Phase::Attacking {
            target: Some(2),
            issued: true,
            ..
        }
    ));

    b.warhead_hit(
        0,
        1,
        1,
        0,
        Some(WarheadEffects {
            parasite: true,
            paralyzes: 1,
            ..Default::default()
        }),
    );
    assert!(b.is_infested(2));
    teams.tick(&mut b, &mut locals);
    assert!(locals.is_empty());
    assert_eq!(teams.groups[&group].index, 0);
}

#[test]
fn attack_quarry_has_no_movement_timeout() {
    let mut teams = Teams::new(&sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "0,1"), ("1", "39,7")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]));
    let group = teams.start("tm", SIDE_ENEMY);
    let mut b = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 0, 0),
        unit(2, SIDE_PLAYER, KIND_BASE, 5, 0),
    ]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    for _ in 0..TEST_STEP_BUDGET + 3 {
        teams.tick(&mut b, &mut locals);
    }
    assert!(locals.is_empty());
    assert_eq!(teams.groups[&group].index, 0);
}

#[test]
fn vehicle_quarry_attacks_the_wing_host_and_skips_the_aircraft() {
    let secs = sections(&[
        ("VehicleTypes", &[("0", "Host")]),
        ("AircraftTypes", &[("0", "Plane")]),
        (
            "Host",
            &[
                ("Primary", "Launch"),
                ("Spawns", "Plane"),
                ("SpawnsNumber", "1"),
            ],
        ),
        (
            "Launch",
            &[("Spawner", "yes"), ("Range", "8"), ("Damage", "1")],
        ),
        ("Plane", &[("Spawned", "yes"), ("Primary", "Gun")]),
        ("Gun", &[("Damage", "20"), ("Range", "5")]),
        ("ScriptTypes", &[("0", "route")]),
        ("route", &[("0", "0,5"), ("1", "39,7")]),
        ("TeamTypes", &[("0", "squad")]),
        ("squad", &[("Script", "route")]),
    ]);
    let rules = crate::rules::Rules::new(&secs);
    assert!(rules.get("Host").unwrap().wing.is_some());
    let mut teams = Teams::new(&secs);
    teams.bind_patrol(&secs, &rules);
    let group = teams.start("squad", SIDE_ENEMY);
    teams.attach(group, 1);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 6, 10),
        unit(2, SIDE_PLAYER, KIND_TANK, 14, 10),
        unit(3, SIDE_PLAYER, KIND_TANK, 26, 10),
    ]);
    for (id, name) in [(2, "Plane"), (3, "Host")] {
        let index = rules.get(name).unwrap().index;
        assert!(battle.configure_catalog_unit(id, Some(index), mobile_spec(5)));
    }
    fighter(&mut battle, 2);
    assert!(!battle.aircraft_airborne(2));
    // The same aircraft qualifies while parked and leaves the vehicle
    // roster on takeoff. Its host remains a surface target.
    assert_eq!(
        teams.pick_quarry_target(&mut battle, SIDE_ENEMY, &[1], 5),
        Some(2)
    );
    battle.script_move(SIDE_PLAYER, &[2], 32, 20);
    assert!((0..120).any(|_| {
        battle.tick();
        battle.air_height(2) >= rera21_sim::battle::AIR_TARGET_HEIGHT
    }));
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(matches!(
        teams.groups[&group].phase,
        Phase::Attacking {
            target: Some(3),
            issued: true,
            ..
        }
    ));
    assert!(locals.is_empty());
    battle.scenario_destroy(&[3]);
    assert_eq!(
        teams.pick_quarry_target(&mut battle, SIDE_ENEMY, &[1], 1),
        Some(2)
    );
    wait_local(&mut teams, &mut battle, &mut locals, 7);
}

#[test]
fn quarry_ranks_eligible_targets_by_the_configured_threat() {
    use rera21_sim::battle::UnitAbilityBind;
    let teams = Teams::new(&sections(&[]));
    let mut b = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 0, 0),
        unit(2, SIDE_PLAYER, KIND_BASE, 3, 0),
        unit(3, SIDE_PLAYER, KIND_BASE, 15, 0),
    ]);
    assert_eq!(
        teams.pick_quarry_target(&mut b, SIDE_ENEMY, &[1], 2),
        Some(2)
    );
    let mut globals = *b.ability_globals();
    globals.threat.target_special_threat_q16 = 200 * 65536;
    b.set_ability_globals(globals);
    assert!(b.configure_abilities(
        3,
        UnitAbilityBind {
            special_threat_q16: 65536,
            ..Default::default()
        }
    ));
    assert_eq!(
        teams.pick_quarry_target(&mut b, SIDE_ENEMY, &[1], 2),
        Some(3)
    );
}

#[test]
fn quarry_checks_directed_house_ties_even_for_shared_display_sides() {
    let teams = Teams::new(&sections(&[]));
    let mut b = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
        unit(3, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
    ]);
    b.configure_mission_houses(Some(3), [(1, 3), (2, 1)]);
    for id in 1..=3 {
        b.assign_mission_house(id, id);
    }
    assert_eq!(
        teams.pick_quarry_target(&mut b, SIDE_ENEMY, &[1], 4),
        Some(2)
    );
    b.set_house_alliance(1, 2, true);
    assert_eq!(teams.pick_quarry_target(&mut b, SIDE_ENEMY, &[1], 4), None);
    b.set_house_alliance(1, 3, false);
    assert_eq!(
        teams.pick_quarry_target(&mut b, SIDE_ENEMY, &[1], 4),
        Some(3)
    );
}

#[test]
fn attack_quarry_prefers_matching_kind_and_waypoint_picks_cell() {
    let secs = sections(&[
        ("Waypoints", &[("3", "4004")]), // (4,4)
        ("ScriptTypes", &[("0", "scA"), ("1", "scB")]),
        ("scA", &[("0", "0,4")]), // attack infantry quarry only
        ("scB", &[("0", "1,3")]), // attack waypoint 3
        ("TeamTypes", &[("0", "tmA"), ("1", "tmB")]),
        ("tmA", &[("Script", "scA")]),
        ("tmB", &[("Script", "scB")]),
    ]);
    let mut teams = Teams::new(&secs);
    let g_inf = teams.start("tmA", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 3, 0),
        unit(3, SIDE_PLAYER, KIND_TANK, 1, 0),
    ]);
    teams.attach(g_inf, 1);
    let mut locals = HashMap::new();
    assert_eq!(
        teams.pick_quarry_target(&mut battle, SIDE_ENEMY, &[1], 4),
        Some(2)
    );
    teams.tick(&mut battle, &mut locals);
    teams.tick(&mut battle, &mut locals);
    assert!(!battle.order_idle(1));

    let g_wp = teams.start("tmB", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(10, SIDE_ENEMY, KIND_INFANTRY, 0, 0),
        unit(11, SIDE_PLAYER, KIND_BASE, 4, 4),
        unit(12, SIDE_PLAYER, KIND_INFANTRY, 5, 5),
    ]);
    teams.attach(g_wp, 10);
    assert_eq!(
        battle.script_waypoint_target(SIDE_ENEMY, &[10], 4, 4),
        Some(11)
    );
    teams.tick(&mut battle, &mut locals);
    teams.tick(&mut battle, &mut locals);
    assert!(!battle.order_idle(10));
}

#[test]
fn patrol_chooses_the_ranked_leader_and_uses_global_scan_ticks() {
    use rera21_sim::battle::UnitSpec;
    let secs = sections(&[
        ("AI", &[("PatrolScan", ".01"), ("PatrolScan", ".02")]),
        ("VehicleTypes", &[("0", "Scout"), ("1", "Leader")]),
        ("Scout", &[("Strength", "80")]),
        ("Leader", &[("Strength", "100"), ("LeadershipRating", "9")]),
        ("Waypoints", &[("0", "8020")]),
        ("ScriptTypes", &[("0", "route")]),
        ("route", &[("0", "16,0"), ("1", "39,3")]),
        ("TeamTypes", &[("0", "squad")]),
        ("squad", &[("Script", "route")]),
    ]);
    let rules = crate::rules::Rules::new(&secs);
    let mut teams = Teams::new(&secs);
    assert_eq!(teams.patrol_scan, 14);
    teams.bind_patrol(&secs, &rules);
    assert_eq!(teams.patrol_scan, 18);
    let group = teams.start("squad", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 2, 8),
        unit(2, SIDE_ENEMY, KIND_TANK, 14, 8),
        unit(3, SIDE_ALLY, KIND_BASE, 14, 10),
    ]);
    battle.configure_mission_houses(Some(0), []);
    battle.assign_mission_house(3, 2);
    let gun = UnitSpec {
        max_hp: 100,
        targets: 1,
        range_256: 4 * 256,
        damage: 25,
        rof: 10,
        speed: 5,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    };
    // The older member outranks the most recent arrival.
    for (id, name) in [(2, "Leader"), (1, "Scout")] {
        teams.attach(group, id);
        let index = rules.get(name).unwrap().index;
        assert!(battle.configure_catalog_unit(id, Some(index), gun));
        battle.assign_mission_house(id, 1);
    }
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(matches!(
        teams.groups[&group].phase,
        Phase::Patrolling {
            contact: Some(3),
            ..
        }
    ));
    battle.set_house_alliance(1, 2, true);
    for _ in 1..teams.patrol_scan {
        battle.tick();
        teams.tick(&mut battle, &mut locals);
    }
    assert!(!locals.contains_key(&3));
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert!(matches!(
        teams.groups[&group].phase,
        Phase::Patrolling { contact: None, .. }
    ));
}

#[test]
fn patrol_rating_ties_use_attachment_order_without_reordering_commands() {
    for (arrivals, near_leads) in [([1, 2], false), ([2, 1], true)] {
        let mut teams = Teams::new(&sections(&[
            ("Waypoints", &[("0", "8020")]),
            ("ScriptTypes", &[("0", "route")]),
            ("route", &[("0", "16,0"), ("1", "39,3")]),
            ("TeamTypes", &[("0", "squad")]),
            ("squad", &[("Script", "route")]),
        ]));
        let group = teams.start("squad", SIDE_ENEMY);
        for id in arrivals {
            teams.attach(group, id);
        }
        teams.attach(group, arrivals[0]);
        assert_eq!(teams.groups[&group].arrivals(), arrivals);
        assert_eq!(teams.groups[&group].members, [1, 2]);
        let mut b = campaign_battle(vec![
            unit(1, SIDE_ENEMY, KIND_TANK, 3, 8),
            unit(2, SIDE_ENEMY, KIND_TANK, 3, 24),
            unit(3, SIDE_ALLY, KIND_BASE, 3, 7),
        ]);
        b.configure_mission_houses(Some(0), []);
        for (id, house) in [(1, 1), (2, 1), (3, 2)] {
            b.assign_mission_house(id, house);
        }
        teams.tick(&mut b, &mut HashMap::new());
        let Phase::Patrolling { contact, .. } = teams.groups[&group].phase else {
            panic!("patrol ended before reaching the waypoint");
        };
        assert_eq!(contact, near_leads.then_some(3));
        teams.detach(&[arrivals[0]]);
        assert_eq!(teams.groups[&group].arrivals(), &[arrivals[1]]);
        teams.attach(group, arrivals[0]);
        assert_eq!(teams.groups[&group].arrivals(), [arrivals[1], arrivals[0]]);
        assert_eq!(teams.groups[&group].members, [1, 2]);
    }
}

#[test]
fn patrol_releases_a_lost_contact_at_the_waypoint_before_the_next_scan() {
    for (stray, x, arrived) in [("2", 18, true), ("1.5", 18, false), ("3", 17, true)] {
        let secs = sections(&[
            ("General", &[("Stray", stray)]),
            ("Waypoints", &[("0", "8020")]),
            ("ScriptTypes", &[("0", "route")]),
            ("route", &[("0", "16,0"), ("1", "39,3")]),
            ("TeamTypes", &[("0", "squad")]),
            ("squad", &[("Script", "route")]),
        ]);
        let mut teams = Teams::new(&secs);
        teams.bind_patrol(&secs, &crate::rules::Rules::new(&secs));
        let group = teams.start("squad", SIDE_ENEMY);
        teams.attach(group, 1);
        let mut battle = campaign_battle(vec![
            unit(1, SIDE_ENEMY, KIND_TANK, x, 8),
            unit(2, SIDE_ALLY, KIND_BASE, x, 9),
            unit(3, SIDE_ALLY, KIND_BASE, x, 11),
        ]);
        battle.configure_mission_houses(Some(0), []);
        battle.assign_mission_house(1, 1);
        battle.assign_mission_house(2, 2);
        battle.assign_mission_house(3, 2);
        let mut locals = HashMap::new();
        teams.tick(&mut battle, &mut locals);
        let Phase::Patrolling {
            contact: Some(target),
            ..
        } = teams.groups[&group].phase
        else {
            panic!("the leader must acquire a contact on the initial scan");
        };
        battle.scenario_destroy(&[target]);
        battle.tick();
        teams.tick(&mut battle, &mut locals);
        assert_eq!(teams.groups[&group].index, usize::from(arrived));
        assert!(
            !locals.contains_key(&3),
            "the successor needs its own visit"
        );
        battle.tick();
        teams.tick(&mut battle, &mut locals);
        assert_eq!(locals.contains_key(&3), arrived);
        if !arrived {
            assert!(!battle.order_idle(1));
        }
    }
}

#[test]
fn patrol_members_acquire_their_own_contacts_after_losing_the_shared_target() {
    for (aggressive, suicide, both, first) in [
        ("yes", "no", true, true),
        ("yes", "no", false, true),
        ("no", "no", true, false),
        ("yes", "yes", true, false),
    ] {
        let secs = sections(&[
            ("Waypoints", &[("0", "8020")]),
            ("ScriptTypes", &[("0", "route")]),
            ("route", &[("0", "16,0"), ("1", "39,3")]),
            ("TeamTypes", &[("0", "squad")]),
            (
                "squad",
                &[
                    ("Script", "route"),
                    ("Aggressive", aggressive),
                    ("Suicide", suicide),
                ],
            ),
        ]);
        let mut teams = Teams::new(&secs);
        teams.bind_patrol(&secs, &crate::rules::Rules::new(&secs));
        let group = teams.start("squad", SIDE_ENEMY);
        // The near member leads even when the other one cannot see either base.
        teams.attach(group, 2);
        teams.attach(group, 1);
        let mut b = campaign_battle(vec![
            unit(1, SIDE_ENEMY, KIND_TANK, 3, 8),
            unit(2, SIDE_ENEMY, KIND_TANK, 3, if both { 9 } else { 24 }),
            unit(3, SIDE_ALLY, KIND_BASE, 3, 7),
            unit(4, SIDE_ALLY, KIND_BASE, 4, 7),
        ]);
        b.configure_mission_houses(Some(0), []);
        for (id, house) in [(1, 1), (2, 1), (3, 2), (4, 3)] {
            b.assign_mission_house(id, house);
        }
        // Keep both targets friendly while the initial deadline elapses.
        // Only the first one is hostile when the leader scans.
        b.set_house_alliance(1, 2, true);
        b.set_house_alliance(1, 3, true);
        for _ in 0..teams.patrol_scan * 5 {
            b.tick();
        }
        b.set_house_alliance(1, 2, false);
        let mut locals = HashMap::new();
        teams.tick(&mut b, &mut locals);
        let Phase::Patrolling {
            contact: Some(target),
            ..
        } = teams.groups[&group].phase
        else {
            panic!("the patrol leader never acquired a shared target");
        };
        b.scenario_destroy(&[target]);
        b.tick();
        teams.tick(&mut b, &mut locals);
        assert!(matches!(
            teams.groups[&group].phase,
            Phase::Patrolling { contact: None, .. }
        ));
        for id in [1, 2] {
            assert!(!b.order_idle(id));
            assert!(!b.script_waypoint_contact(SIDE_ENEMY, id, false));
        }
        // Expose the second contact only after both moves have been issued.
        b.set_house_alliance(1, 3, false);
        b.tick();
        assert_eq!(b.script_waypoint_contact(SIDE_ENEMY, 1, false), first);
        assert_eq!(
            b.script_waypoint_contact(SIDE_ENEMY, 2, false),
            both && first
        );
        teams.tick(&mut b, &mut locals);
        assert_eq!(teams.groups[&group].index, usize::from(both && first));
        assert!(!locals.contains_key(&3));
        b.tick();
        teams.tick(&mut b, &mut locals);
        assert_eq!(locals.contains_key(&3), both && first);
    }
}

#[test]
fn a_patrol_rescan_releases_only_the_former_shared_contact() {
    for independent in [false, true] {
        let mut teams = Teams::new(&sections(&[
            ("Waypoints", &[("0", "6006")]),
            ("ScriptTypes", &[("0", "route")]),
            ("route", &[("0", "16,0"), ("1", "39,3")]),
            ("TeamTypes", &[("0", "squad")]),
            ("squad", &[("Script", "route"), ("Aggressive", "yes")]),
        ]));
        let group = teams.start("squad", SIDE_ENEMY);
        teams.attach(group, 2);
        teams.attach(group, 1);
        let mut b = campaign_battle(vec![
            unit(1, SIDE_ENEMY, KIND_TANK, 6, 6),
            unit(2, SIDE_ENEMY, KIND_TANK, 26, 6),
            unit(3, SIDE_PLAYER, KIND_BASE, 26, 7),
            unit(4, SIDE_PLAYER, KIND_BASE, 27, 7),
        ]);
        // The new leader is at the waypoint and cannot acquire either
        // target. Its wingman still sees both of them.
        b.script_attack(SIDE_ENEMY, &[2], if independent { 4 } else { 3 });
        assert!(b.script_waypoint_contact(SIDE_ENEMY, 2, false));
        teams.groups.get_mut(&group).unwrap().phase = Phase::Patrolling {
            x: 6,
            y: 6,
            issued: true,
            contact: Some(3),
        };
        teams.tick(&mut b, &mut HashMap::new());
        assert_eq!(teams.groups[&group].index, usize::from(independent));
        assert_eq!(b.script_waypoint_contact(SIDE_ENEMY, 2, false), independent);
    }
}

#[test]
fn a_patrol_restores_a_missing_shared_order_while_the_leader_is_busy() {
    let mut teams = Teams::new(&sections(&[
        ("Waypoints", &[("0", "8020")]),
        ("ScriptTypes", &[("0", "route")]),
        ("route", &[("0", "16,0")]),
        ("TeamTypes", &[("0", "squad")]),
        ("squad", &[("Script", "route")]),
    ]));
    let group = teams.start("squad", SIDE_ENEMY);
    teams.attach(group, 1);
    teams.attach(group, 2);
    let mut b = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 3, 8),
        unit(2, SIDE_ENEMY, KIND_TANK, 3, 9),
        unit(3, SIDE_PLAYER, KIND_BASE, 3, 7),
    ]);
    let mut locals = HashMap::new();
    teams.tick(&mut b, &mut locals);
    assert!(b.ai_team_attacking(SIDE_ENEMY, 1, 3));
    assert!(b.ai_team_attacking(SIDE_ENEMY, 2, 3));
    b.tick();
    b.script_stop(SIDE_ENEMY, &[1]);
    assert!(b.order_idle(1));
    teams.tick(&mut b, &mut locals);
    assert!(b.ai_team_attacking(SIDE_ENEMY, 1, 3));
    assert!(b.ai_team_attacking(SIDE_ENEMY, 2, 3));
}

#[test]
fn depleted_patrol_restarts_its_route_after_replacements_arrive() {
    let mut teams = Teams::new(&catalog_move_patrol_jump());
    let group = teams.start("tm", SIDE_ENEMY);
    teams.attach(group, 1);
    let mut b = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 3, 8),
        unit(2, SIDE_ENEMY, KIND_TANK, 3, 9),
    ]);
    let g = teams.groups.get_mut(&group).unwrap();
    g.index = 1;
    g.phase = Phase::Patrolling {
        x: 2,
        y: 1,
        issued: true,
        contact: None,
    };
    teams.hold_for_replacements(group, &mut b, true, false);
    teams.tick(&mut b, &mut HashMap::new());
    assert!(b.order_idle(1));
    teams.join_line(group, 2, &mut b, true);
    teams.hold_for_replacements(group, &mut b, false, true);
    teams.tick(&mut b, &mut HashMap::new());
    assert_eq!(teams.groups[&group].index, 0);
    assert!(matches!(
        teams.groups[&group].phase,
        Phase::Moving { x: 8, y: 5, .. }
    ));
}

#[test]
fn patrol_interrupts_for_combat_then_rejoins_the_waypoint_before_advancing() {
    let mut teams = Teams::new(&sections(&[
        ("Waypoints", &[("0", "8020")]),
        ("ScriptTypes", &[("0", "route")]),
        ("route", &[("0", "16,0"), ("1", "39,3")]),
        ("TeamTypes", &[("0", "squad")]),
        ("squad", &[("Script", "route")]),
    ]));
    let group = teams.start("squad", SIDE_ENEMY);
    teams.attach(group, 1);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 2, 8),
        Unit {
            hp: 1,
            ..unit(2, SIDE_ALLY, KIND_BASE, 12, 9)
        },
    ]);
    battle.configure_mission_houses(Some(0), []);
    battle.assign_mission_house(1, 1);
    battle.assign_mission_house(2, 2);
    let mut locals = HashMap::new();
    let mut interrupted = false;
    let mut fired = false;
    for _ in 0..TEST_STEP_BUDGET {
        teams.tick(&mut battle, &mut locals);
        if locals.get(&3) == Some(&true) {
            assert!(interrupted && fired);
            assert_eq!((battle.units()[0].x, battle.units()[0].y), (20, 8));
            return;
        }
        interrupted |= matches!(
            teams.groups[&group].phase,
            Phase::Patrolling {
                contact: Some(2),
                ..
            }
        );
        battle.tick();
        fired |= battle.shots().iter().any(|s| s.from == 1 && s.to == 2);
    }
    panic!("patrol did not return to its waypoint");
}

#[test]
fn waypoint_salvo_hits_a_hostile_house_through_a_non_anchor_foundation_cell() {
    waypoint_salvo("2012", true);
}

#[test]
fn empty_attack_waypoint_keeps_bombarding_without_player_control() {
    waypoint_salvo("2013", false);
}

fn waypoint_salvo(cell: &str, occupied: bool) {
    use rera21_sim::battle::{Ballistics, RocketRules, UnitSpec};

    let mut teams = Teams::new(&sections(&[
        ("Waypoints", &[("0", cell)]),
        ("ScriptTypes", &[("0", "fire")]),
        ("fire", &[("0", "1,0"), ("1", "39,2")]),
        ("TeamTypes", &[("0", "squad")]),
        ("squad", &[("Script", "fire")]),
    ]));
    let group = teams.start("squad", SIDE_ENEMY);
    teams.attach(group, 1);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 1, 1),
        unit(2, SIDE_ALLY, KIND_BASE, 10, 1),
    ]);
    battle.configure_mission_houses(Some(0), [(1, 2)]);
    battle.assign_mission_house(1, 1);
    battle.assign_mission_house(2, 2);
    assert!(battle.reserve_structure(2, 3, 2));
    assert_eq!(battle.script_waypoint_target(SIDE_ENEMY, &[1], 12, 2), None);
    battle.set_house_alliance(1, 2, false);
    assert_eq!(battle.script_waypoint_target(SIDE_ENEMY, &[1], 13, 2), None);
    assert_eq!(
        battle.script_waypoint_target(SIDE_ENEMY, &[1], 12, 2),
        Some(2)
    );

    let structure = UnitSpec {
        max_hp: default_hp(KIND_BASE),
        targets: 0,
        range_256: 0,
        damage: 0,
        rof: 0,
        speed: 0,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    };
    assert!(battle.configure(2, structure));
    assert!(battle.configure(
        1,
        UnitSpec {
            max_hp: default_hp(KIND_TANK),
            targets: 1,
            range_256: 14 * 256,
            damage: 20,
            rof: 10,
            speed: 4,
            ..structure
        }
    ));
    assert!(battle.configure_guard(1, 0, true));
    let shot = Ballistics {
        style: 1,
        speed_256: 38,
        acceleration_q8: 102,
        launch_ticks: 60,
        spread_256: 256,
        edge_1000: 250,
        rocket: Some(RocketRules {
            count: 1,
            tilt: 60,
            initial: 430,
            final_pitch: 1024,
            turn: 65,
            altitude: 768,
            body: 256,
            lazy: true,
            regen: 40,
            release: 60,
            strength: 50,
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(battle.configure_ballistics(1, shot, Ballistics::default()));
    assert_eq!(battle.ground_attack_reach(&[1], 13, 2), None);
    assert_eq!(battle.ground_attack_slot(1, 13, 2), None);
    assert!(!battle.script_attack_ground(SIDE_ALLY, &[1], 13, 2));
    let mut next = 3;
    battle.sync_flight_ids(&mut next);
    let mut locals = HashMap::new();
    let mut airborne = false;
    let mut hit = false;
    for _ in 0..400 {
        teams.tick(&mut battle, &mut locals);
        battle.tick();
        airborne |= battle.missile_samples().next().is_some();
        hit |= battle
            .combat_wounds()
            .iter()
            .any(|w| w.0 == 2 && w.3 == 1 && w.5 > 0);
        if hit {
            break;
        }
    }
    assert!(airborne);
    if occupied {
        assert!(hit);
        assert!(battle.units()[1].hp < structure.max_hp);
    } else {
        assert_eq!(
            teams.groups[&group].phase,
            Phase::Bombarding {
                x: 13,
                y: 2,
                issued: true
            }
        );
    }
    assert!(!locals.contains_key(&2));
}

#[test]
fn unknown_action_skips_and_dead_members_are_pruned() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "99,0"), ("1", "39,4")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
    ]);
    teams.attach(group, 1);
    teams.attach(group, 2);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&4), Some(&true));
    teams.detach(&[1]);
    assert!(!teams.unit_group.contains_key(&1));
    // Simulate death: rebuild battle without unit 2.
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1)]);
    teams.tick(&mut battle, &mut locals);
    assert!(!teams.unit_group.contains_key(&2));
    // Empty group cleaned.
    assert!(!teams.groups.contains_key(&group));
}

#[test]
fn set_and_clear_local_are_team_wide_and_ordered() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "39,2"), ("1", "40,2")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_PLAYER);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
    ]);
    teams.attach(group, 1);
    teams.attach(group, 2);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&2), Some(&true));
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&2), Some(&false));
}

#[test]
fn script_slots_cap_at_fifty_in_order() {
    let mut slots: Vec<(String, String)> = Vec::new();
    for i in 0..60 {
        slots.push((i.to_string(), format!("39,{i}")));
    }
    let slot_refs: Vec<(&str, &str)> = slots
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &slot_refs),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let teams = Teams::new(&secs);
    let actions = &teams.scripts[0].actions;
    assert_eq!(actions.len(), 50);
    assert_eq!(actions[0].param, 0);
    assert_eq!(actions[49].param, 49);
}

#[test]
fn scripted_groups_and_outcomes_follow_actual_instance_count() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "5,1")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    for id in 1..=1025 {
        assert_eq!(teams.start("tm", SIDE_PLAYER), id);
        teams.push_team_outcome("TM".into(), true);
    }
    let mut outcomes = Vec::new();
    teams.drain_team_outcomes(&mut outcomes);
    assert_eq!(outcomes.len(), 1025);
    teams.next_group = u32::MAX;
    assert_eq!(teams.start("tm", SIDE_PLAYER), u32::MAX);
    assert_eq!(teams.start("tm", SIDE_PLAYER), 0);
    assert_eq!(teams.groups.len(), 1026);
}

#[test]
fn group_alive_survives_sibling_detach_same_team_type() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "5,1")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let g1 = teams.start("tm", SIDE_ENEMY);
    let g2 = teams.start("tm", SIDE_ENEMY);
    assert_ne!(g1, 0);
    assert_ne!(g2, 0);
    assert_ne!(g1, g2);
    teams.attach(g1, 1);
    teams.attach(g2, 2);
    assert!(teams.group_alive(g1));
    assert!(teams.group_alive(g2));
    assert!(!teams.group_alive(0));
    assert!(!teams.group_alive(99));

    teams.detach(&[1]);
    assert!(!teams.group_alive(g1));
    assert!(teams.group_alive(g2));
}

#[test]
fn waypoint_radius_is_inclusive_per_member_and_respects_playable_edges() {
    for (dx, dy, radius, edge, moves) in [
        (1, 0, 2, false, false),
        (2, 0, 2, false, false),
        (3, 0, 2, false, true),
        (2, 0, 1, false, true),
        (2, 1, 2, false, true),
        (2, 0, 2, true, true),
    ] {
        let mut teams = Teams::new(&sections(&[
            ("Waypoints", &[("0", "5005")]),
            ("ScriptTypes", &[("0", "route")]),
            ("route", &[("0", "3,0"), ("1", "39,2")]),
            ("TeamTypes", &[("0", "group")]),
            ("group", &[("Script", "route")]),
        ]));
        teams.stray = radius * 256;
        let mut b = campaign_battle(vec![
            unit(1, SIDE_ENEMY, KIND_TANK, 5, 6),
            unit(2, SIDE_ENEMY, KIND_TANK, 5 + dx, 5 + dy),
        ]);
        if edge {
            assert!(b.set_playable((0..1600).map(|i| i % 40 <= 6).collect()));
        }
        let group = teams.start_arrival("group", SIDE_ENEMY);
        teams.attach(group, 1);
        teams.attach(group, 2);
        let mut locals = HashMap::new();
        teams.tick(&mut b, &mut locals);
        b.tick();
        teams.tick(&mut b, &mut locals);
        assert!(locals.is_empty());
        assert_eq!(!b.order_idle(2), moves, "{dx} {dy} {radius} {edge}");
        if !edge {
            assert!(b.order_idle(1));
        }
        b.tick();
        teams.tick(&mut b, &mut locals);
        assert_eq!(locals.contains_key(&2), !moves);
    }
}

/// An airship ends the line on its way, 2.7 cells before the waypoint at this
/// height. A helicopter has to land there first.
#[test]
fn a_craft_that_never_lands_takes_the_next_line_in_flight() {
    use rera21_sim::battle::JumpjetProfile;
    for (line, balloon_hover) in [("3,0", true), ("16,0", true), ("3,0", false)] {
        let mut teams = Teams::new(&sections(&[
            ("Waypoints", &[("0", "10020"), ("1", "24020")]),
            ("ScriptTypes", &[("0", "route")]),
            ("route", &[("0", line), ("1", "39,1"), ("2", "3,1")]),
            ("TeamTypes", &[("0", "wing")]),
            ("wing", &[("Script", "route")]),
        ]));
        let mut b = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_TANK, 6, 10)]);
        assert!(b.configure_motion(1, 100));
        assert!(b.configure_body_turn(1, 180));
        assert!(b.configure_jumpjet(
            1,
            JumpjetProfile {
                height: 750,
                climb: 10,
                crash: None,
                speed: 25,
                acceleration: 2,
                turn_rate: 4,
                guard_ticks: 27,
                ground_fire_up: 2,
                fire_frames: 6,
                hover_frames: 6,
                balloon_hover,
                deploy_to_land: false,
                deploy_frames: 0,
                deploy_frame_ticks: 0,
                walk_rate: 1,
                idle_rate: 0,
                hover_attack: true,
                turn_to_fire: false,
            }
        ));
        let group = teams.start("wing", SIDE_ENEMY);
        teams.attach(group, 1);
        let mut locals = HashMap::new();
        let mut nearest = i32::MAX;
        for _ in 0..900 {
            b.tick();
            teams.tick(&mut b, &mut locals);
            let ([x, y, _], _) = b.surface_position(1).unwrap();
            let distance = (x - 20 * 256).pow(2) + (y - 10 * 256).pow(2);
            if !locals.contains_key(&1) {
                assert!(!balloon_hover || distance > 672 * 672, "{line} {x} {y}");
            }
            nearest = nearest.min(distance);
        }
        assert!(locals.contains_key(&1));
        if balloon_hover {
            assert!(nearest > 256 * 256, "the flight turns before the waypoint");
        } else {
            assert_eq!(nearest, 0);
        }
        assert_eq!((b.units()[0].x, b.units()[0].y), (20, 24));
    }
}

/// A fighter that belongs to an airfield, at the start of a flight.
fn fighter(b: &mut Battle, id: u32) {
    use rera21_sim::battle::{FixedWingProfile, MOBILITY_FLY};
    assert!(b.set_mobility(id, MOBILITY_FLY));
    assert!(b.configure_craft(id, 1, 1, true));
    assert!(b.configure_fixed_wing(
        id,
        FixedWingProfile {
            speed: 14,
            turn_step32: 135,
            flight_level: 1500,
            ammo: 1,
            initial_ammo: 1,
            reload_ticks: 6,
            attack_rate_ticks: 14,
            slowdown_distance: 500,
            attitude: Default::default(),
            landing: Default::default(),
        },
        None
    ));
    assert!(b.deliver_aircraft(id, 128, true));
}

/// A fighter goes home from the waypoint, which does not complete the line.
/// The team sends it out again as soon as it has landed.
#[test]
fn a_fighter_flies_between_its_airfield_and_the_waypoint() {
    for line in ["3,0", "16,0"] {
        let mut teams = Teams::new(&sections(&[
            ("Waypoints", &[("0", "10030")]),
            ("ScriptTypes", &[("0", "route")]),
            ("route", &[("0", line), ("1", "39,1")]),
            ("TeamTypes", &[("0", "wing")]),
            ("wing", &[("Script", "route")]),
        ]));
        let mut b = campaign_battle(vec![
            unit(1, SIDE_ENEMY, KIND_BASE, 8, 20),
            unit(2, SIDE_ENEMY, KIND_TANK, 14, 12),
        ]);
        assert!(b.reserve_structure(1, 3, 2));
        b.configure_airfield(1, 7, true, &[None]);
        fighter(&mut b, 2);
        let group = teams.start_arrival("wing", SIDE_ENEMY);
        teams.attach(group, 2);
        let mut locals = HashMap::new();
        let (mut landings, mut visits) = (0, 0);
        let (mut airborne, mut near) = (false, false);
        for _ in 0..1_400 {
            b.tick();
            teams.tick(&mut b, &mut locals);
            let ([x, y, _], _) = b.surface_position(2).unwrap();
            let close = (x - 30 * 256).pow(2) + (y - 10 * 256).pow(2) < 90 * 90;
            visits += u32::from(close && !near);
            near = close;
            landings += u32::from(airborne && !b.aircraft_airborne(2));
            airborne = b.aircraft_airborne(2);
        }
        assert!(landings >= 2 && visits >= 2, "{line} {landings} {visits}");
        assert!(locals.is_empty());
    }
}

/// Outside the play area a fighter waits for the orders of its team. When the
/// team is over it looks for an airfield.
#[test]
fn a_waiting_fighter_is_lost_with_the_end_of_its_team() {
    let mut teams = Teams::new(&sections(&[
        ("ScriptTypes", &[("0", "stay")]),
        ("stay", &[("0", "5,10")]),
        ("TeamTypes", &[("0", "wing")]),
        ("wing", &[("Script", "stay")]),
    ]));
    let mut b = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_TANK, 30, 30),
        unit(2, SIDE_ENEMY, KIND_TANK, 2, 12),
    ]);
    assert!(b.set_playable((0..1600).map(|i| i % 40 >= 6).collect()));
    fighter(&mut b, 2);
    let group = teams.start_arrival("wing", SIDE_ENEMY);
    teams.attach(group, 2);
    let mut locals = HashMap::new();
    let mut end = None;
    for tick in 0..400 {
        b.tick();
        teams.tick(&mut b, &mut locals);
        let alive = b.units().iter().any(|u| u.id == 2);
        assert!(alive || !teams.group_alive(group));
        if !alive {
            end.get_or_insert(tick);
        }
    }
    assert!((100..250).contains(&end.unwrap()));
}

#[test]
fn arrival_waypoint_success_and_local_use_separate_visits() {
    let mut teams = Teams::new(&sections(&[
        ("Waypoints", &[("0", "3004")]),
        ("ScriptTypes", &[("0", "route")]),
        ("route", &[("0", "3,0"), ("1", "49,0"), ("2", "39,2")]),
        ("TeamTypes", &[("0", "team")]),
        ("team", &[("Script", "route")]),
    ]));
    let mut b = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_TANK, 4, 3)]);
    let group = teams.start_arrival("team", SIDE_PLAYER);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    for visit in 0..4 {
        teams.tick(&mut b, &mut locals);
        assert_eq!(locals.contains_key(&2), visit == 3);
        if visit < 3 {
            assert_eq!(teams.groups[&group].succeeded, visit == 2);
        }
        assert!(b.order_idle(1));
        b.tick();
    }
}

#[test]
fn start_arrival_marks_full_preload_recruit_start_does_not() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "5,1")]),
        ("TeamTypes", &[("0", "tmFull"), ("1", "tmEmpty")]),
        ("tmFull", &[("Script", "sc"), ("Full", "yes")]),
        ("tmEmpty", &[("Script", "sc"), ("Full", "no")]),
    ]);
    let mut teams = Teams::new(&secs);
    let g_full = teams.start_arrival("tmFull", SIDE_ENEMY);
    let g_empty = teams.start_arrival("tmEmpty", SIDE_ENEMY);
    let g_recruit = teams.start("tmFull", SIDE_ENEMY);
    assert_ne!(g_full, 0);
    assert!(teams.groups.get(&g_full).unwrap().preload);
    assert!(!teams.groups.get(&g_empty).unwrap().preload);
    assert!(!teams.groups.get(&g_recruit).unwrap().preload);
}

#[test]
fn prune_keeps_carried_and_idle_ignores_cabin() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "5,8")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_PLAYER);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_PLAYER, KIND_TANK, 1, 2),
        unit(3, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
    ]);
    assert!(battle.board(&[(1, 1)], 2, 5, 1));
    assert!(battle.is_carried(1));
    teams.attach(group, 1);
    teams.attach(group, 2);
    teams.attach(group, 3);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(
        teams.unit_group.contains_key(&1),
        "cabin passenger must survive prune"
    );
    assert!(team_all_idle(&battle, &[1, 2, 3]));
    battle.script_move(SIDE_PLAYER, &[2], 5, 5);
    assert!(!team_all_idle(&battle, &[1, 2, 3]));
    assert!(
        team_all_idle(&battle, &[1]),
        "only-cabin roster is not treated as busy"
    );
}

#[test]
fn busy_active_count_and_release_keep_shared_script_team_types_apart() {
    let secs = sections(&[
        ("Waypoints", &[("0", "5005")]),
        ("ScriptTypes", &[("0", "scShared")]),
        ("scShared", &[("0", "3,0")]),
        ("TeamTypes", &[("0", "tmA"), ("1", "tmB")]),
        ("tmA", &[("Script", "scShared")]),
        ("tmB", &[("Script", "scShared")]),
    ]);
    let mut teams = Teams::new(&secs);
    let ga = teams.start("tmA", SIDE_ENEMY);
    let gb = teams.start("tmB", SIDE_ENEMY);
    assert_ne!(ga, 0);
    assert_ne!(gb, 0);
    assert_eq!(teams.active_count("tmA"), 1);
    assert_eq!(teams.active_count("TMB"), 1);
    assert_eq!(teams.active_count("missing"), 0);

    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        unit(3, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
    ]);
    teams.attach(ga, 1);
    teams.attach(ga, 3);
    teams.attach(gb, 2);
    assert!(teams.busy(1));
    assert!(teams.busy(2));
    assert!(teams.busy(3));
    assert!(!teams.busy(99));

    // Player takeover: detach before release — must not be stopped by release.
    teams.detach(&[3]);
    assert!(!teams.busy(3));

    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(!battle.order_idle(1));
    assert!(!battle.order_idle(2));

    teams.release_team("tmA", &mut battle);
    assert!(!teams.busy(1));
    assert!(teams.busy(2));
    assert_eq!(teams.active_count("tmA"), 0);
    assert_eq!(teams.active_count("tmB"), 1);
    assert!(!teams.groups.contains_key(&ga));
    assert!(teams.groups.contains_key(&gb));
    assert!(battle.order_idle(1));
    assert!(!battle.order_idle(2));
    // Living units stay on the map (including the released member).
    assert!(battle.units().iter().any(|u| u.id == 1 && u.hp > 0));
    assert!(battle.units().iter().any(|u| u.id == 2 && u.hp > 0));
    assert!(battle.units().iter().any(|u| u.id == 3 && u.hp > 0));
}

#[test]
fn members_for_flash_dedups_current_groups_and_skips_done_or_unknown() {
    let secs = sections(&[
        ("Waypoints", &[("0", "5005")]),
        ("ScriptTypes", &[("0", "scShared")]),
        ("scShared", &[("0", "3,0")]),
        ("TeamTypes", &[("0", "tmA"), ("1", "tmB")]),
        ("tmA", &[("Script", "scShared")]),
        ("tmB", &[("Script", "scShared")]),
    ]);
    let mut teams = Teams::new(&secs);
    assert!(teams.members_for_flash("missing").is_empty());
    assert!(teams.members_for_flash("none").is_empty());
    assert!(teams.members_for_flash("").is_empty());

    let ga1 = teams.start("tmA", SIDE_ENEMY);
    let ga2 = teams.start("tmA", SIDE_ENEMY);
    let gb = teams.start("tmB", SIDE_ENEMY);
    assert_ne!(ga1, 0);
    assert_ne!(ga2, 0);
    assert_ne!(gb, 0);

    // Attach out of order across two tmA groups; flash list must sort uniquely.
    teams.attach(ga1, 30);
    teams.attach(ga1, 10);
    teams.attach(ga2, 20);
    teams.attach(ga2, 10); // moves 10 onto ga2; both groups still contribute
    teams.attach(gb, 99);
    // Stale list noise: duplicate self-id collapses; foreign-group id is ignored.
    if let Some(g) = teams.groups.get_mut(&ga1) {
        g.members.push(30);
        g.members.push(20); // bound to ga2, not counted via ga1
    }
    assert_eq!(teams.members_for_flash("tmA"), vec![10, 20, 30]);
    assert_eq!(teams.members_for_flash("TMA"), vec![10, 20, 30]);
    assert_eq!(teams.members_for_flash("tmB"), vec![99]);

    // Detach removes from current membership.
    teams.detach(&[20]);
    assert_eq!(teams.members_for_flash("tmA"), vec![10, 30]);

    // Mark one group done: only the other current group remains.
    if let Some(g) = teams.groups.get_mut(&ga1) {
        g.done = true;
    }
    assert_eq!(teams.members_for_flash("tmA"), vec![10]);
    assert_eq!(teams.members_for_flash("tmB"), vec![99]);
}

fn catalog_change_script_team() -> super::super::Sections {
    // Sparse ScriptTypes / TeamTypes keys: index is list order, not the key number.
    sections(&[
        (
            "ScriptTypes",
            &[("0", "scOld"), ("7", "scNew"), ("20", "scOther")],
        ),
        (
            "scOld",
            &[
                ("0", "39,1"), // set local 1
                ("1", "17,1"), // ChangeScript → scNew (list index 1)
                ("2", "39,9"), // must not run after 17 without resume
            ],
        ),
        ("scNew", &[("0", "39,2"), ("1", "40,2")]),
        ("scOther", &[("0", "39,3")]),
        (
            "TeamTypes",
            &[("0", "tmOld"), ("4", "tmNew"), ("9", "tmSpare")],
        ),
        ("tmOld", &[("Script", "scOld")]),
        ("tmNew", &[("Script", "scNew")]),
        ("tmSpare", &[("Script", "scOther")]),
    ])
}

#[test]
fn change_script_uses_script_types_list_index_and_holds() {
    let secs = catalog_change_script_team();
    let mut teams = Teams::new(&secs);
    assert_eq!(teams.scripts.len(), 3);
    let group = teams.start("tmOld", SIDE_ENEMY);
    assert_ne!(group, 0);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1)]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();

    // The local change and ChangeScript consume separate visits.
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&1), Some(&true));
    assert!(!locals.contains_key(&2));
    assert!(!locals.contains_key(&9));
    assert_eq!(teams.groups[&group].phase, Phase::Ready);
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(teams.groups.get(&group).unwrap().phase, Phase::ScriptHold);
    assert_eq!(teams.groups.get(&group).unwrap().script, 1);

    // Further ticks must not auto-consume replacement line 0.
    teams.tick(&mut battle, &mut locals);
    teams.tick(&mut battle, &mut locals);
    assert!(!locals.contains_key(&2));
    assert_eq!(teams.groups.get(&group).unwrap().phase, Phase::ScriptHold);

    // Independent activation (upper Advance / runScript not wired) starts line 0.
    assert!(activate_held_script(&mut teams, group));
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&2), Some(&true));
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&2), Some(&false));
}

#[test]
fn change_script_illegal_index_holds_without_retrigger() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        (
            "sc",
            &[
                ("0", "17,99"), // illegal ScriptTypes index
                ("1", "39,5"),
            ],
        ),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1)]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(teams.groups.get(&group).unwrap().phase, Phase::LineHold);
    assert_eq!(teams.groups.get(&group).unwrap().index, 0);
    assert_eq!(teams.groups.get(&group).unwrap().script, 0);
    for _ in 0..4 {
        teams.tick(&mut battle, &mut locals);
    }
    assert!(!locals.contains_key(&5));
    // LineHold is not ScriptHold; independent activation must refuse.
    assert!(!activate_held_script(&mut teams, group));
}

#[test]
fn change_script_batch_step_does_not_enter_replacement() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "scA"), ("1", "scB")]),
        (
            "scA",
            &[("0", "39,1"), ("1", "39,2"), ("2", "17,1"), ("3", "39,8")],
        ),
        ("scB", &[("0", "39,7")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "scA")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1)]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&1), Some(&true));
    assert!(!locals.contains_key(&2));
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&2), Some(&true));
    assert_eq!(teams.groups[&group].phase, Phase::Ready);
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert!(
        !locals.contains_key(&7),
        "replacement must not run same tick"
    );
    assert!(!locals.contains_key(&8));
    assert_eq!(teams.groups.get(&group).unwrap().phase, Phase::ScriptHold);
}

#[test]
fn change_team_sparse_index_transfers_members_and_defers_start() {
    let order_probe = Teams::new(&catalog_change_script_team());
    assert_eq!(order_probe.team_order, vec!["TMOLD", "TMNEW", "TMSPARE"]);
    let secs_ct = sections(&[
        ("ScriptTypes", &[("0", "scSwitch"), ("1", "scNew")]),
        ("scSwitch", &[("0", "18,1")]), // ChangeTeam → tmNew (list index 1)
        // set local 4 then multi-tick guard(5) so the new team stays active.
        ("scNew", &[("0", "39,4"), ("1", "5,5")]),
        ("TeamTypes", &[("0", "tmOld"), ("4", "tmNew")]),
        ("tmOld", &[("Script", "scSwitch")]),
        ("tmNew", &[("Script", "scNew")]),
    ]);
    let mut teams = Teams::new(&secs_ct);
    let old = teams.start_recruited("tmOld", SIDE_ENEMY, 1, 7);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
        unit(3, SIDE_PLAYER, KIND_INFANTRY, 3, 3), // wrong side — excluded
    ]);
    teams.attach(old, 2);
    teams.attach(old, 1);
    teams.attach(old, 3);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);

    // Old instance released; new identity owns the same living same-side roster.
    assert!(!teams.groups.contains_key(&old));
    assert!(
        !locals.contains_key(&4),
        "ResumePending must not run line 0 same tick"
    );
    let new_id = *teams.unit_group.get(&1).expect("member 1 rebound");
    assert_eq!(teams.unit_group.get(&2), Some(&new_id));
    assert_ne!(teams.unit_group.get(&3), Some(&new_id));
    let g = teams.groups.get(&new_id).unwrap();
    assert_eq!(g.team, "TMNEW");
    assert_eq!(g.recruit_owner, Some(7));
    assert_eq!(g.phase, Phase::ResumePending);
    assert_eq!(g.members, vec![1, 2]);
    assert_eq!(g.arrivals(), &[2, 1]);

    // Resume sets the local. Guard begins on the following visit.
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&4), Some(&true));
    assert!(teams.busy(1));
    assert!(teams.busy(2));
    assert_eq!(teams.members_for_flash("tmNew"), vec![1, 2]);
    assert_eq!(teams.groups[&new_id].phase, Phase::Ready);
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert!(matches!(
        teams.groups.get(&new_id).unwrap().phase,
        Phase::Guarding { .. }
    ));
    // Guard remains active across further ticks (5s × 15).
    for _ in 0..3 {
        battle.tick();
        teams.tick(&mut battle, &mut locals);
        assert!(teams.busy(1));
        assert!(teams.busy(2));
        assert_eq!(teams.members_for_flash("tmNew"), vec![1, 2]);
    }
}

#[test]
fn change_team_single_line_script_ends_and_releases() {
    // Only set local as the last (sole) line: tick_with_targets cleans done and releases.
    let secs = sections(&[
        ("ScriptTypes", &[("0", "scSwitch"), ("1", "scDone")]),
        ("scSwitch", &[("0", "18,1")]),
        ("scDone", &[("0", "39,4")]),
        ("TeamTypes", &[("0", "tmOld"), ("1", "tmDone")]),
        ("tmOld", &[("Script", "scSwitch")]),
        ("tmDone", &[("Script", "scDone")]),
    ]);
    let mut teams = Teams::new(&secs);
    let old = teams.start("tmOld", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
    ]);
    teams.attach(old, 1);
    teams.attach(old, 2);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(!teams.groups.contains_key(&old));
    assert!(!locals.contains_key(&4), "one-tick defer before line 0");
    let new_id = *teams.unit_group.get(&1).expect("member rebound");
    assert_eq!(
        teams.groups.get(&new_id).unwrap().phase,
        Phase::ResumePending
    );

    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&4), Some(&true));
    assert!(!teams.busy(1), "single-line end releases members");
    assert!(!teams.busy(2));
    assert!(teams.members_for_flash("tmDone").is_empty());
    assert!(!teams.groups.contains_key(&new_id));
}

#[test]
fn change_team_illegal_index_retains_team_without_retrigger() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "18,-1"), ("1", "39,6")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_PLAYER);
    let mut battle = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1)]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(teams.groups.contains_key(&group));
    assert_eq!(teams.groups.get(&group).unwrap().phase, Phase::LineHold);
    assert_eq!(teams.groups.get(&group).unwrap().team, "TM");
    for _ in 0..3 {
        teams.tick(&mut battle, &mut locals);
    }
    assert!(!locals.contains_key(&6));
    assert_eq!(teams.unit_group.get(&1), Some(&group));
}

#[test]
fn change_script_clears_pending_orders_while_held() {
    let secs = sections(&[
        ("Waypoints", &[("0", "5005")]),
        ("ScriptTypes", &[("0", "scA"), ("1", "scB")]),
        (
            "scA",
            &[
                ("0", "3,0"),  // move
                ("1", "17,1"), // change after move completes
            ],
        ),
        ("scB", &[("0", "39,11")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "scA")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 0, 0)]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    // Issue move.
    teams.tick(&mut battle, &mut locals);
    assert!(!battle.order_idle(1));
    // Drive to waypoint then ChangeScript.
    for _ in 0..TEST_STEP_BUDGET {
        battle.tick();
        teams.tick(&mut battle, &mut locals);
        if teams.groups.get(&group).map(|g| g.phase) == Some(Phase::ScriptHold) {
            break;
        }
    }
    assert_eq!(teams.groups.get(&group).unwrap().phase, Phase::ScriptHold);
    assert!(
        battle.order_idle(1),
        "ChangeScript must clear pending move before hold"
    );
    teams.tick(&mut battle, &mut locals);
    assert!(
        !locals.contains_key(&11),
        "held replacement must not auto-fire"
    );
    // Upper-layer Advance / runScript not wired; test-only independent activation.
    assert!(activate_held_script(&mut teams, group));
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&11), Some(&true));
}

fn run_fx(
    teams: &mut Teams,
    battle: &mut Battle,
    locals: &mut HashMap<u32, bool>,
    fx: &mut ScriptFx<'_>,
) {
    let empty = HashMap::new();
    fx.tick = battle.tick_count();
    teams.tick_with_targets(battle, locals, &empty, fx);
}

#[test]
fn change_house_transfers_same_side_different_house_and_continues() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        // ChangeHouse → Cuba, set local, then Guard keeps binding past same-tick release.
        ("sc", &[("0", "20,2"), ("1", "39,7"), ("2", "5,1")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let mut house_by_id = HashMap::new();
    house_by_id.insert(1, "SOVIETS".into());
    house_by_id.insert(2, "CUBA".into());
    let mut house_pop_index = HashMap::new();
    house_pop_index.insert("SOVIETS".into(), 0);
    house_pop_index.insert("CUBA".into(), 1);
    let player_keys = HashSet::new();
    let ally_keys = HashSet::new();

    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 4, 4),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 5, 5),
    ]);
    teams.attach(group, 1);
    teams.attach(group, 2);

    let mut owner_by_unit = HashMap::new();
    owner_by_unit.insert(1, 0);
    owner_by_unit.insert(2, 0);
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut locals = HashMap::new();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &house_by_id,
            house_pop_index: &house_pop_index,
            player_keys: &player_keys,
            ally_keys: &ally_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    };

    assert_eq!(battle.units()[0].side, SIDE_ENEMY);
    assert_eq!(owner_by_unit.get(&1), Some(&1));
    assert_eq!(owner_by_unit.get(&2), Some(&1));
    assert_eq!(locals.get(&7), Some(&true), "must continue to next line");
    assert!(teams.busy(1));
    assert_eq!(teams.groups.get(&group).unwrap().side, SIDE_ENEMY);

    // The visit after the local change starts Guard, then a full second elapses.
    assert_eq!(teams.groups[&group].phase, Phase::Ready);
    for _ in 0..=TICKS_PER_SECOND {
        battle.tick();
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &house_by_id,
            house_pop_index: &house_pop_index,
            player_keys: &player_keys,
            ally_keys: &ally_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
        assert!(teams.busy(1));
    }
    assert!(matches!(
        teams.groups[&group].phase,
        Phase::JumpPending { .. }
    ));
    battle.tick();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &house_by_id,
            house_pop_index: &house_pop_index,
            player_keys: &player_keys,
            ally_keys: &ally_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    };
    assert!(!teams.busy(1), "guard end must release binding");
    assert!(!teams.groups.contains_key(&group));
}

#[test]
fn change_house_same_owner_or_invalid_still_advances_without_detach() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        (
            "sc",
            &[
                ("0", "20,1"),  // already Soviets
                ("1", "20,99"), // invalid house id
                ("2", "39,3"),
                ("3", "5,1"), // Guard keeps binding past same-tick release
            ],
        ),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let mut house_by_id = HashMap::new();
    house_by_id.insert(1, "SOVIETS".into());
    let mut house_pop_index = HashMap::new();
    house_pop_index.insert("SOVIETS".into(), 0);
    let player_keys = HashSet::new();
    let ally_keys = HashSet::new();

    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1)]);
    teams.attach(group, 1);

    let mut owner_by_unit = HashMap::new();
    owner_by_unit.insert(1, 0);
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut locals = HashMap::new();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &house_by_id,
            house_pop_index: &house_pop_index,
            player_keys: &player_keys,
            ally_keys: &ally_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    };
    assert_eq!(owner_by_unit.get(&1), Some(&0));
    assert_eq!(locals.get(&3), Some(&true));
    assert!(teams.busy(1), "script must stay bound");

    // The visit after the local change starts Guard, then a full second elapses.
    assert_eq!(teams.groups[&group].phase, Phase::Ready);
    for _ in 0..=TICKS_PER_SECOND {
        battle.tick();
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &house_by_id,
            house_pop_index: &house_pop_index,
            player_keys: &player_keys,
            ally_keys: &ally_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
        assert!(teams.busy(1), "script must stay bound");
    }
    assert!(matches!(
        teams.groups[&group].phase,
        Phase::JumpPending { .. }
    ));
    battle.tick();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &house_by_id,
            house_pop_index: &house_pop_index,
            player_keys: &player_keys,
            ally_keys: &ally_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    };
    assert!(!teams.busy(1), "guard end must release binding");
    assert!(!teams.groups.contains_key(&group));
    assert_eq!(owner_by_unit.get(&1), Some(&0));
}

#[test]
fn change_house_owner_changed_only_for_known_different_house() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        // ChangeHouse → Cuba, then set local so the line advances.
        ("sc", &[("0", "20,2"), ("1", "39,4")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let mut house_by_id = HashMap::new();
    house_by_id.insert(1, "SOVIETS".into());
    house_by_id.insert(2, "CUBA".into());
    let mut house_pop_index = HashMap::new();
    house_pop_index.insert("SOVIETS".into(), 0);
    house_pop_index.insert("CUBA".into(), 1);
    let player_keys = HashSet::new();
    let ally_keys = HashSet::new();

    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 4, 4),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 5, 5),
        unit(3, SIDE_ENEMY, KIND_INFANTRY, 6, 6),
    ]);
    teams.attach(group, 1);
    teams.attach(group, 2);
    teams.attach(group, 3);

    let mut owner_by_unit = HashMap::new();
    // 1 Soviets→Cuba emits; 2 already Cuba skips; 3 unregistered transfers without event.
    owner_by_unit.insert(1, 0);
    owner_by_unit.insert(2, 1);
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut locals = HashMap::new();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &house_by_id,
            house_pop_index: &house_pop_index,
            player_keys: &player_keys,
            ally_keys: &ally_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    };

    assert_eq!(owner_by_unit.get(&1), Some(&1));
    assert_eq!(owner_by_unit.get(&2), Some(&1));
    assert_eq!(owner_by_unit.get(&3), Some(&1));
    assert_eq!(
        battle.campaign_events(),
        &[CampaignEvent::OwnerChanged { id: 1 }],
        "only prior different House emits OwnerChanged"
    );
    assert_eq!(locals.get(&4), Some(&true));

    // Same-owner / invalid house paths must stay silent.
    battle.clear_campaign_events();
    let secs2 = sections(&[
        ("ScriptTypes", &[("0", "sc2")]),
        ("sc2", &[("0", "20,2"), ("1", "20,99"), ("2", "39,8")]),
        ("TeamTypes", &[("0", "tm2")]),
        ("tm2", &[("Script", "sc2")]),
    ]);
    let mut teams2 = Teams::new(&secs2);
    let g2 = teams2.start("tm2", SIDE_ENEMY);
    teams2.attach(g2, 1);
    let mut locals2 = HashMap::new();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &house_by_id,
            house_pop_index: &house_pop_index,
            player_keys: &player_keys,
            ally_keys: &ally_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams2, &mut battle, &mut locals2, &mut fx);
    };
    assert!(
        battle.campaign_events().is_empty(),
        "same house and invalid resolve must not emit OwnerChanged"
    );
    assert_eq!(locals2.get(&8), Some(&true));
}

#[test]
fn change_house_owner_changed_absent_when_campaign_off() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "20,2"), ("1", "39,1")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let mut house_by_id = HashMap::new();
    house_by_id.insert(2, "CUBA".into());
    let mut house_pop_index = HashMap::new();
    house_pop_index.insert("SOVIETS".into(), 0);
    house_pop_index.insert("CUBA".into(), 1);
    let player_keys = HashSet::new();
    let ally_keys = HashSet::new();

    let group = teams.start("tm", SIDE_ENEMY);
    // Campaign flag off: scenario_transfer no-ops; no OwnerChanged.
    let mut battle = Battle::new(
        40,
        40,
        vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 4, 4)],
        vec![false; 40 * 40],
    );
    teams.attach(group, 1);
    let mut owner_by_unit = HashMap::new();
    owner_by_unit.insert(1, 0);
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut locals = HashMap::new();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &house_by_id,
            house_pop_index: &house_pop_index,
            player_keys: &player_keys,
            ally_keys: &ally_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    };
    assert!(battle.campaign_events().is_empty());
    // Transfer failed → owner table unchanged; script still advanced.
    assert_eq!(owner_by_unit.get(&1), Some(&0));
    assert_eq!(locals.get(&1), Some(&true));
}

#[test]
fn change_house_final_line_releases_for_replacement() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "20,0")]), // sole line → player house
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let mut house_by_id = HashMap::new();
    house_by_id.insert(0, "GREECE".into());
    let mut house_pop_index = HashMap::new();
    house_pop_index.insert("GREECE".into(), 0);
    let mut player_keys = HashSet::new();
    player_keys.insert("GREECE".into());
    let ally_keys = HashSet::new();

    let first = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 2, 2)]);
    teams.attach(first, 1);

    let mut owner_by_unit = HashMap::new();
    owner_by_unit.insert(1, 1);
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut locals = HashMap::new();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &house_by_id,
            house_pop_index: &house_pop_index,
            player_keys: &player_keys,
            ally_keys: &ally_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    };
    assert!(!teams.busy(1), "final ChangeHouse must free TeamType.Max");
    assert!(!teams.groups.contains_key(&first));
    assert_eq!(battle.units()[0].side, SIDE_PLAYER);
    assert_eq!(owner_by_unit.get(&1), Some(&0));

    // Continuous replacement: a new instance can occupy the freed slot path.
    let again = teams.start("tm", SIDE_ENEMY);
    assert_ne!(again, 0);
    battle = campaign_battle(vec![unit(9, SIDE_ENEMY, KIND_INFANTRY, 3, 3)]);
    teams.attach(again, 9);
    owner_by_unit.insert(9, 1);
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &house_by_id,
            house_pop_index: &house_pop_index,
            player_keys: &player_keys,
            ally_keys: &ally_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    };
    assert!(!teams.busy(9));
    assert_eq!(battle.units()[0].side, SIDE_PLAYER);
}

#[test]
fn center_view_emits_camera_cue_from_first_living_member() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "34,5"), ("1", "39,1")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 8, 7),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
    ]);
    teams.attach(group, 1);
    teams.attach(group, 2);
    // Leader must be alive before fatal scenario_damage; kill_scenario_ids removes the dead.
    assert!(
        battle
            .units()
            .iter()
            .find(|u| u.id == 1)
            .is_some_and(|u| u.hp > 0),
        "lead member must be alive before removal"
    );
    for _ in 0..20 {
        battle.scenario_damage(8, 7, 100);
    }
    assert!(
        battle.units().iter().find(|u| u.id == 1).is_none(),
        "fatal scenario_damage must remove the lead member"
    );
    assert_eq!(battle.units().len(), 1, "only the second member remains");
    assert_eq!(battle.units()[0].id, 2);
    assert_eq!((battle.units()[0].x, battle.units()[0].y), (1, 1));
    assert!(battle.configure(2, mobile_spec(10)));
    assert!(battle.configure_motion(2, 100));
    battle.seed_infantry_spots(&[(2, 2)]);

    let empty_by_id = HashMap::new();
    let empty_pop = HashMap::new();
    let empty_keys = HashSet::new();
    let mut owner_by_unit = HashMap::new();
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut locals = HashMap::new();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &empty_by_id,
            house_pop_index: &empty_pop,
            player_keys: &empty_keys,
            ally_keys: &empty_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    };
    assert_eq!(cues.len(), 1);
    assert_eq!(cues[0].kind, 48);
    assert_eq!(cues[0].value, "5");
    assert_eq!(cues[0].x, Some(1));
    assert_eq!(cues[0].y, Some(1));
    assert_eq!(cues[0].camera_offset, (64, -64));
    assert_eq!(locals.get(&1), Some(&true));
}

#[test]
fn flash_only_current_instance_members_not_sibling_teamtype() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "scFlash"), ("1", "scIdle")]),
        ("scFlash", &[("0", "50,12"), ("1", "5,5")]),
        ("scIdle", &[("0", "5,5")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "scFlash")]),
    ]);
    // Two instances share TeamType id "tm"; only the flashing group's members light up.
    let mut teams = Teams::new(&secs);
    let flash_g = teams.start("tm", SIDE_ENEMY);
    let other_g = {
        let g = teams.start("tm", SIDE_ENEMY);
        if let Some(group) = teams.groups.get_mut(&g) {
            group.script = 1;
        }
        g
    };
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 3, 3),
        unit(3, SIDE_ENEMY, KIND_INFANTRY, 4, 4),
    ]);
    teams.attach(flash_g, 1);
    teams.attach(flash_g, 2);
    teams.attach(other_g, 3);

    let empty_by_id = HashMap::new();
    let empty_pop = HashMap::new();
    let empty_keys = HashSet::new();
    let mut owner_by_unit = HashMap::new();
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut locals = HashMap::new();
    let tick = battle.tick_count();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &empty_by_id,
            house_pop_index: &empty_pop,
            player_keys: &empty_keys,
            ally_keys: &empty_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    };
    assert_eq!(flashes.flash_until(1), tick.saturating_add(12));
    assert_eq!(flashes.flash_until(2), tick.saturating_add(12));
    assert_eq!(
        flashes.flash_until(3),
        0,
        "sibling TeamType group must stay dark"
    );
    assert!(cues.is_empty(), "flash must not emit coordinate cues");
    assert!(teams.busy(1));
    assert!(teams.busy(3));
}

#[test]
fn player_detach_drops_member_while_flash_and_house_stay_consistent() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "50,8"), ("1", "20,0"), ("2", "5,2")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let mut house_by_id = HashMap::new();
    house_by_id.insert(0, "GREECE".into());
    let mut house_pop_index = HashMap::new();
    house_pop_index.insert("GREECE".into(), 0);
    let mut player_keys = HashSet::new();
    player_keys.insert("GREECE".into());
    let ally_keys = HashSet::new();

    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 3, 3),
    ]);
    teams.attach(group, 1);
    teams.attach(group, 2);
    teams.detach(&[2]);

    let mut owner_by_unit = HashMap::new();
    owner_by_unit.insert(1, 1);
    owner_by_unit.insert(2, 1);
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut locals = HashMap::new();
    let tick = battle.tick_count();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &house_by_id,
            house_pop_index: &house_pop_index,
            player_keys: &player_keys,
            ally_keys: &ally_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    };
    assert_eq!(flashes.flash_until(1), tick.saturating_add(8));
    assert_eq!(flashes.flash_until(2), 0, "detached member must not flash");
    assert_eq!(owner_by_unit.get(&1), Some(&0));
    assert_eq!(
        owner_by_unit.get(&2),
        Some(&1),
        "detached keeps prior house"
    );
    assert_eq!(
        battle.units().iter().find(|u| u.id == 1).unwrap().side,
        SIDE_PLAYER
    );
    assert_eq!(
        battle.units().iter().find(|u| u.id == 2).unwrap().side,
        SIDE_ENEMY
    );
    assert!(teams.busy(1));
    assert!(!teams.busy(2));
}

fn quarters_building(cap: u8) -> rera21_sim::battle::Quarters {
    rera21_sim::battle::Quarters {
        capacity: cap,
        can_fire: false,
        red_percent: 25,
        map_garrison: true,
        ..rera21_sim::battle::Quarters::default()
    }
}

fn quarters_occupier() -> rera21_sim::battle::Quarters {
    rera21_sim::battle::Quarters {
        occupier: true,
        ..rera21_sim::battle::Quarters::default()
    }
}

/// Building 10 belongs to the civilian house 7, on the neutral side.
fn named_building(side: u8, kind: u8, members: u32) -> (Teams, u32, Battle) {
    let mut teams = Teams::new(&sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "46,131072"), ("1", "39,2")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]));
    let group = teams.start("tm", side);
    let mut units: Vec<_> = (1..=members)
        .map(|id| unit(id, side, kind, 1 + id as i32, 8))
        .collect();
    units.push(unit(10, SIDE_NEUTRAL, KIND_BASE, 4, 4));
    units.push(unit(20, SIDE_PLAYER, KIND_INFANTRY, 30, 30));
    let mut battle = campaign_battle(units);
    battle.configure_mission_houses(Some(0), [(7, 7), (7, 5)]);
    battle.configure_mission_sight(false, [7]);
    battle.assign_mission_house(10, 7);
    assert!(battle.configure_quarters(10, quarters_building(2)));
    // Civilian buildings are authored with Insignificant=yes.
    assert!(battle.configure_search(
        10,
        rera21_sim::battle::SearchTraits {
            insignificant: true,
            ..Default::default()
        }
    ));
    for id in 1..=members {
        teams.attach(group, id);
    }
    (teams, group, battle)
}

fn step_named(teams: &mut Teams, battle: &mut Battle, locals: &mut HashMap<u32, bool>) {
    let (by_id, pop, keys) = (HashMap::new(), HashMap::new(), HashSet::new());
    let (mut owners, mut cues, mut cue_seq) = (HashMap::new(), Vec::new(), 0);
    let mut flashes = super::super::flashes::Flashes::new();
    let mut fx = ScriptFx {
        owner_by_unit: &mut owners,
        flashes: &mut flashes,
        cues: &mut cues,
        cue_seq: &mut cue_seq,
        tick: battle.tick_count(),
        house_by_id: &by_id,
        house_pop_index: &pop,
        player_keys: &keys,
        ally_keys: &keys,
        deploy: None,
        support: None,
    };
    teams.tick_with_targets(battle, locals, &HashMap::from([(10, 0)]), &mut fx);
    battle.tick();
}

#[test]
fn named_city_building_changes_house_only_while_occupied() {
    for (side, owner) in [(SIDE_ALLY, 7), (SIDE_ENEMY, 6), (SIDE_PLAYER, 0)] {
        let (mut teams, _, _) = named_building(SIDE_ENEMY, KIND_INFANTRY, 2);
        let mut battle = campaign_battle(vec![
            unit(1, SIDE_ENEMY, KIND_INFANTRY, 2, 8),
            unit(2, SIDE_ENEMY, KIND_INFANTRY, 3, 8),
            unit(10, side, KIND_BASE, 4, 4),
            unit(20, SIDE_PLAYER, KIND_BASE, 30, 30),
        ]);
        battle.configure_mission_houses(Some(0), [(5, 7), (5, 6)]);
        battle.configure_mission_sight(false, [7]);
        battle.set_mission_civilian(Some(7));
        battle.assign_mission_house(10, owner);
        assert!(battle.configure_quarters(10, quarters_building(2)));
        for id in [1, 2] {
            battle.assign_mission_house(id, 5);
            assert!(battle.configure_quarters(id, quarters_occupier()));
        }
        battle.tick();
        assert_eq!(battle.mission_house(10), Some(7));
        let mut locals = HashMap::new();
        for _ in 0..150 {
            step_named(&mut teams, &mut battle, &mut locals);
        }
        assert_eq!(battle.passengers().filter(|p| p.0 == 10).count(), 2);
        assert_eq!(battle.mission_house(10), Some(5));
        assert_eq!(battle.scenario_evict(&[10]), [10]);
        for _ in 0..100 {
            battle.tick();
        }
        assert_eq!(battle.mission_house(10), Some(7));
        assert!(battle.passengers().all(|p| p.0 != 10));
    }
}

#[test]
fn approaching_infantry_rechecks_the_house_when_a_teammate_takes_the_fort() {
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 2, 8),
        unit(10, SIDE_ENEMY, KIND_BASE, 4, 4),
        unit(20, SIDE_PLAYER, KIND_BASE, 30, 30),
    ]);
    battle.configure_mission_houses(Some(0), [(5, 6)]);
    battle.assign_mission_house(1, 5);
    battle.assign_mission_house(10, 5);
    let mut fort = quarters_building(2);
    fort.map_garrison = false;
    assert!(battle.configure_quarters(10, fort));
    assert!(battle.configure_quarters(1, quarters_occupier()));
    assert!(battle.script_enter_shelter(1, 10));
    battle.assign_mission_house(10, 6);
    battle.tick();
    assert_eq!(battle.garrison_target_of(1), None);
    assert!(!battle.script_enter_shelter(1, 10));
    assert_eq!(battle.mission_house(10), Some(6));
    battle.assign_mission_house(10, 5);
    assert!(battle.script_enter_shelter(1, 10));
}

#[test]
fn empty_faction_fort_is_not_a_civilian_shelter() {
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 2, 8),
        unit(10, SIDE_PLAYER, KIND_BASE, 4, 4),
    ]);
    battle.configure_mission_houses(Some(0), []);
    battle.configure_mission_sight(false, [7]);
    battle.set_mission_civilian(Some(7));
    battle.assign_mission_house(10, 0);
    battle.assign_mission_house(1, 5);
    let mut fort = quarters_building(2);
    fort.map_garrison = false;
    assert!(battle.configure_quarters(10, fort));
    assert!(battle.configure_quarters(1, quarters_occupier()));
    battle.tick();
    assert_eq!(battle.mission_house(10), Some(0));
    assert!(!battle.script_enter_shelter(1, 10));
}

#[test]
fn a_house_seats_its_own_people_in_the_building_its_script_names() {
    // The civilians are declared allies of the player and stand on that
    // side. Their building does not.
    let (mut teams, group, mut battle) = named_building(SIDE_ALLY, KIND_INFANTRY, 3);
    for id in 1..=3 {
        battle.assign_mission_house(id, 7);
        assert!(battle.configure_quarters(id, quarters_occupier()));
    }
    let mut locals = HashMap::new();
    for _ in 0..200 {
        step_named(&mut teams, &mut battle, &mut locals);
    }
    // Two seats, so one member waits outside with the line still open.
    assert_eq!(battle.passengers().filter(|p| p.0 == 10).count(), 2);
    assert!(teams.group_alive(group) && !locals.contains_key(&2));
    let building = battle.units().iter().find(|u| u.id == 10).unwrap();
    assert_eq!(building.side, SIDE_NEUTRAL);
    assert_eq!(battle.mission_house(10), Some(7));

    // Losing the building ends the line for whoever is left.
    battle.scenario_damage(4, 4, i32::MAX);
    for _ in 0..4 {
        step_named(&mut teams, &mut battle, &mut locals);
    }
    assert_eq!(locals.get(&2), Some(&true));
    assert!(!teams.groups.contains_key(&group));
}

#[test]
fn an_attack_waypoint_on_a_building_names_that_building() {
    use rera21_sim::battle::Special;
    for engineers in [false, true] {
        let mut teams = Teams::new(&sections(&[
            ("Waypoints", &[("0", "4004")]),
            ("ScriptTypes", &[("0", "sc")]),
            ("sc", &[("0", "1,0"), ("1", "39,2")]),
            ("TeamTypes", &[("0", "tm")]),
            ("tm", &[("Script", "sc")]),
        ]));
        let group = teams.start("tm", SIDE_ENEMY);
        let (_, _, mut battle) = named_building(SIDE_ENEMY, KIND_INFANTRY, 2);
        for id in 1..=2 {
            teams.attach(group, id);
            battle.assign_mission_house(id, 5);
            if engineers {
                let engineer = Special {
                    engineer: true,
                    ..Special::default()
                };
                assert!(battle.configure_special(id, engineer));
            } else {
                assert!(battle.configure_quarters(id, quarters_occupier()));
            }
        }
        battle.scenario_damage(4, 4, 100);
        let hp = |b: &Battle| b.units().iter().find(|u| u.id == 10).map_or(0, |u| u.hp);
        let hurt = hp(&battle);
        let mut locals = HashMap::new();
        for _ in 0..200 {
            step_named(&mut teams, &mut battle, &mut locals);
        }
        let seated = battle.passengers().filter(|p| p.0 == 10).count();
        assert_eq!(seated, if engineers { 0 } else { 2 });
        assert_eq!(hp(&battle) > hurt, engineers);
        // Repairing it changes no owner, so the line stays with the second engineer.
        assert_eq!(locals.get(&2), (!engineers).then_some(&true));
    }
}

#[test]
fn members_without_a_seat_walk_up_to_the_building_and_do_not_attack_it() {
    // Two seats for four members.
    let (mut teams, _, mut battle) = named_building(SIDE_ENEMY, KIND_INFANTRY, 4);
    for id in 1..=4 {
        battle.assign_mission_house(id, 5);
        assert!(battle.configure_quarters(id, quarters_occupier()));
    }
    let hp = |b: &Battle| b.units().iter().find(|u| u.id == 10).map(|u| u.hp);
    let full = hp(&battle);
    let mut locals = HashMap::new();
    step_named(&mut teams, &mut battle, &mut locals);
    assert!((1..=4).all(|id| battle.garrison_target_of(id) == Some(10)));
    for _ in 0..200 {
        step_named(&mut teams, &mut battle, &mut locals);
    }
    assert_eq!(battle.passengers().filter(|p| p.0 == 10).count(), 2);
    assert_eq!(battle.units().iter().filter(|u| u.id <= 4).count(), 2);
    assert!((1..=4).all(|id| battle.garrison_target_of(id).is_none()));
    assert_eq!(hp(&battle), full);
}

#[test]
fn an_interrupted_member_goes_back_to_the_named_building() {
    let (mut teams, _, mut battle) = named_building(SIDE_ALLY, KIND_INFANTRY, 1);
    battle.assign_mission_house(1, 7);
    assert!(battle.configure_quarters(1, quarters_occupier()));
    let mut locals = HashMap::new();
    step_named(&mut teams, &mut battle, &mut locals);
    assert_eq!(battle.garrison_target_of(1), Some(10));
    battle.script_stop(SIDE_ALLY, &[1]);
    assert_eq!(battle.garrison_target_of(1), None);
    for _ in 0..200 {
        step_named(&mut teams, &mut battle, &mut locals);
    }
    assert!(battle.is_carried(1));
    assert_eq!(locals.get(&2), Some(&true));
}

#[test]
fn a_building_that_changes_hands_ends_the_line_that_named_it() {
    use rera21_sim::battle::{Quarters, Special};
    let holder = |b: &Battle| b.units().iter().find(|u| u.id == 10).map(|u| u.side);
    // One member claims the building. The others have the next line to do.
    let (mut teams, _, mut battle) = named_building(SIDE_ENEMY, KIND_INFANTRY, 3);
    assert!(battle.configure_quarters(10, Quarters::default()));
    let (mut site, mut engineer) = (Special::default(), Special::default());
    site.capturable = true;
    engineer.engineer = true;
    assert!(battle.configure_special(10, site) && battle.configure_special(1, engineer));
    for id in 1..=3 {
        battle.assign_mission_house(id, 5);
    }
    let mut locals = HashMap::new();
    let mut steps = 0;
    while holder(&battle) == Some(SIDE_NEUTRAL) {
        assert!(steps < 200 && locals.is_empty());
        step_named(&mut teams, &mut battle, &mut locals);
        steps += 1;
    }
    assert_eq!(holder(&battle), Some(SIDE_ENEMY));
    for _ in 0..2 {
        step_named(&mut teams, &mut battle, &mut locals);
    }
    assert_eq!(locals.get(&2), Some(&true));

    // Passing to another civilian house also ends it, and the attackers stop.
    // The building is unarmed, so nobody has a reason to shoot back.
    let (mut teams, _, mut battle) = named_building(SIDE_ENEMY, KIND_TANK, 2);
    let mut unarmed = mobile_spec(0);
    unarmed.max_hp = default_hp(KIND_BASE);
    assert!(battle.configure(10, unarmed));
    for id in 1..=2 {
        battle.assign_mission_house(id, 5);
    }
    let mut locals = HashMap::new();
    let full = battle.units().iter().find(|u| u.id == 10).unwrap().hp;
    let hp = |b: &Battle| b.units().iter().find(|u| u.id == 10).map_or(0, |u| u.hp);
    while hp(&battle) == full {
        step_named(&mut teams, &mut battle, &mut locals);
    }
    assert!(locals.is_empty());
    battle.assign_mission_house(10, 8);
    for _ in 0..2 {
        step_named(&mut teams, &mut battle, &mut locals);
    }
    assert_eq!(locals.get(&2), Some(&true));
    // Shots under way may still land.
    for _ in 0..30 {
        battle.tick();
    }
    let left = hp(&battle);
    for _ in 0..100 {
        battle.tick();
    }
    assert_eq!(hp(&battle), left);
}

#[test]
fn the_first_guest_ends_the_line_and_the_others_still_walk_in() {
    let (mut teams, _, mut battle) = named_building(SIDE_ENEMY, KIND_INFANTRY, 2);
    for id in 1..=2 {
        battle.assign_mission_house(id, 5);
        assert!(battle.configure_quarters(id, quarters_occupier()));
    }
    let seated = |b: &Battle| b.passengers().filter(|p| p.0 == 10).count();
    let mut locals = HashMap::new();
    let mut line_ended_at = None;
    for _ in 0..200 {
        step_named(&mut teams, &mut battle, &mut locals);
        if locals.contains_key(&2) {
            line_ended_at.get_or_insert(seated(&battle));
        }
    }
    assert_eq!((line_ended_at, seated(&battle)), (Some(1), 2));
    // The building now belongs to the house of its guests.
    assert_eq!(battle.mission_house(10), Some(5));
}

#[test]
fn a_hostile_team_attacks_the_civilian_building_its_script_names() {
    let (mut teams, _, mut battle) = named_building(SIDE_ENEMY, KIND_TANK, 2);
    for id in 1..=2 {
        battle.assign_mission_house(id, 5);
    }
    let full = battle.units().iter().find(|u| u.id == 10).unwrap().hp;
    let mut locals = HashMap::new();
    for _ in 0..200 {
        battle.tick();
    }
    let hp = |b: &Battle| b.units().iter().find(|u| u.id == 10).map_or(0, |u| u.hp);
    assert_eq!(hp(&battle), full, "no unit picks a civilian target");
    for _ in 0..200 {
        step_named(&mut teams, &mut battle, &mut locals);
    }
    assert!(hp(&battle) < full);
    // An alliance declared by the attackers ends it.
    battle.set_house_alliance(5, 7, true);
    for _ in 0..5 {
        step_named(&mut teams, &mut battle, &mut locals);
    }
    let held = hp(&battle);
    for _ in 0..100 {
        step_named(&mut teams, &mut battle, &mut locals);
    }
    assert_eq!(hp(&battle), held);
}

#[test]
fn enter_nearest_non_player_detaches_walks_in_and_releases_instance() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "64,0")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(10, SIDE_NEUTRAL, KIND_BASE, 4, 4),
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 3, 4),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 0, 0), // keep campaign roster non-empty
    ]);
    assert!(battle.configure_quarters(10, quarters_building(3)));
    assert!(battle.configure_quarters(1, quarters_occupier()));
    teams.attach(group, 1);

    let mut owner_by_unit = HashMap::new();
    owner_by_unit.insert(1, 1);
    // Neutral shelter: no building owner required.
    let empty_by_id = HashMap::new();
    let empty_pop = HashMap::new();
    let empty_keys = HashSet::new();
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut locals = HashMap::new();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &empty_by_id,
            house_pop_index: &empty_pop,
            player_keys: &empty_keys,
            ally_keys: &empty_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    }
    assert_eq!(battle.garrison_target_of(1), Some(10));
    assert!(!teams.busy(1), "success detaches and frees TeamType.Max");
    assert!(!teams.groups.contains_key(&group));
    // Player APIs stay gated.
    assert!(!battle.can_garrison(&[1], 10));
    battle.tick();
    assert!(battle.is_carried(1));
    assert_eq!(
        battle.units().iter().find(|u| u.id == 10).unwrap().side,
        SIDE_ENEMY
    );
}

#[test]
fn enter_nearest_same_side_different_house_rejected_no_guess() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "64,0"), ("1", "39,4")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(20, SIDE_ENEMY, KIND_BASE, 4, 4),
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 3, 4),
    ]);
    assert!(battle.configure_quarters(20, quarters_building(3)));
    assert!(battle.configure_quarters(1, quarters_occupier()));
    teams.attach(group, 1);

    let mut owner_by_unit = HashMap::new();
    battle.assign_mission_house(1, 0); // House A
    battle.assign_mission_house(20, 1); // House B — same side, different House
    let empty_by_id = HashMap::new();
    let empty_pop = HashMap::new();
    let empty_keys = HashSet::new();
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut locals = HashMap::new();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &empty_by_id,
            house_pop_index: &empty_pop,
            player_keys: &empty_keys,
            ally_keys: &empty_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    }
    assert!(battle.garrison_target_of(1).is_none());
    assert!(teams.busy(1), "no target keeps member for wait");
    // Wait one tick then continue.
    battle.tick();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &empty_by_id,
            house_pop_index: &empty_pop,
            player_keys: &empty_keys,
            ally_keys: &empty_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    }
    assert_eq!(locals.get(&4), Some(&true));
}

#[test]
fn enter_nearest_center_tie_breaks_to_larger_id() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "64,0")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    // Equal foundation-center distance from (4,4): buildings at (2,4) and (6,4).
    let mut battle = campaign_battle(vec![
        unit(5, SIDE_NEUTRAL, KIND_BASE, 2, 4),
        unit(9, SIDE_NEUTRAL, KIND_BASE, 6, 4),
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 4, 4),
    ]);
    assert!(battle.configure_quarters(5, quarters_building(2)));
    assert!(battle.configure_quarters(9, quarters_building(2)));
    assert!(battle.configure_quarters(1, quarters_occupier()));
    teams.attach(group, 1);
    let mut owner_by_unit = HashMap::new();
    owner_by_unit.insert(1, 0);
    let empty_by_id = HashMap::new();
    let empty_pop = HashMap::new();
    let empty_keys = HashSet::new();
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut locals = HashMap::new();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &empty_by_id,
            house_pop_index: &empty_pop,
            player_keys: &empty_keys,
            ally_keys: &empty_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    }
    assert_eq!(
        battle.garrison_target_of(1),
        Some(9),
        "equal distance prefers larger building id"
    );
}

#[test]
fn enter_nearest_half_cell_center_prefers_closer_not_larger_id() {
    // Occupier at (4,4); id=9 is 2×1 at (1,4) → 2.5 cells left; id=5 is 1×1 at
    // (6,4) → 2 cells right. Floor ((x+w/2)*256) ties and wrongly picks id=9.
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "64,0")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(9, SIDE_NEUTRAL, KIND_BASE, 1, 4),
        unit(5, SIDE_NEUTRAL, KIND_BASE, 6, 4),
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 4, 4),
    ]);
    assert!(
        battle.reserve_structure(9, 2, 1),
        "bind real 2×1 foundation for id=9"
    );
    assert!(
        battle.reserve_structure(5, 1, 1),
        "bind real 1×1 foundation for id=5"
    );
    assert_eq!(battle.structure_size(9), Some((2, 1)));
    assert_eq!(battle.structure_size(5), Some((1, 1)));
    assert!(battle.configure_quarters(9, quarters_building(2)));
    assert!(battle.configure_quarters(5, quarters_building(2)));
    assert!(battle.configure_quarters(1, quarters_occupier()));
    teams.attach(group, 1);
    let mut owner_by_unit = HashMap::new();
    owner_by_unit.insert(1, 0);
    let empty_by_id = HashMap::new();
    let empty_pop = HashMap::new();
    let empty_keys = HashSet::new();
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut locals = HashMap::new();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &empty_by_id,
            house_pop_index: &empty_pop,
            player_keys: &empty_keys,
            ally_keys: &empty_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    }
    assert_eq!(
        battle.garrison_target_of(1),
        Some(5),
        "half-cell centers: closer 1×1 (id=5) beats farther 2×1 (id=9)"
    );
}

#[test]
fn flash_param_zero_leaves_members_dark() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "scFlash"), ("1", "scIdle")]),
        ("scFlash", &[("0", "50,0"), ("1", "5,5")]),
        ("scIdle", &[("0", "5,5")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "scFlash")]),
    ]);
    let mut teams = Teams::new(&secs);
    let flash_g = teams.start("tm", SIDE_ENEMY);
    let other_g = {
        let g = teams.start("tm", SIDE_ENEMY);
        if let Some(group) = teams.groups.get_mut(&g) {
            group.script = 1;
        }
        g
    };
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 3, 3),
        unit(3, SIDE_ENEMY, KIND_INFANTRY, 4, 4),
    ]);
    teams.attach(flash_g, 1);
    teams.attach(flash_g, 2);
    teams.attach(other_g, 3);

    let empty_by_id = HashMap::new();
    let empty_pop = HashMap::new();
    let empty_keys = HashSet::new();
    let mut owner_by_unit = HashMap::new();
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut locals = HashMap::new();
    flashes.flash_ids(&[1, 2, 3], battle.tick_count(), 60);
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &empty_by_id,
            house_pop_index: &empty_pop,
            player_keys: &empty_keys,
            ally_keys: &empty_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    };
    assert_eq!(flashes.flash_until(1), 0);
    assert_eq!(flashes.flash_until(2), 0);
    assert_eq!(
        flashes.flash_until(3),
        battle.tick_count() + 60,
        "other instances keep their own countdown"
    );
    assert!(cues.is_empty(), "flash must not emit coordinate cues");
}

#[test]
fn enter_nearest_mixed_members_capacity_and_no_target() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "64,0"), ("1", "39,8")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(10, SIDE_NEUTRAL, KIND_BASE, 5, 5),
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 4, 5),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 6, 5),
        unit(3, SIDE_ENEMY, KIND_TANK, 3, 5), // cannot garrison
    ]);
    assert!(battle.configure_quarters(10, quarters_building(1)));
    assert!(battle.configure_quarters(1, quarters_occupier()));
    assert!(battle.configure_quarters(2, quarters_occupier()));
    teams.attach(group, 1);
    teams.attach(group, 2);
    teams.attach(group, 3);

    let mut owner_by_unit = HashMap::new();
    owner_by_unit.insert(1, 0);
    owner_by_unit.insert(2, 0);
    owner_by_unit.insert(3, 0);
    let empty_by_id = HashMap::new();
    let empty_pop = HashMap::new();
    let empty_keys = HashSet::new();
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut locals = HashMap::new();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &empty_by_id,
            house_pop_index: &empty_pop,
            player_keys: &empty_keys,
            ally_keys: &empty_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    }
    // Both occupiers go for the only seat and leave the team. The tank stays.
    assert_eq!(battle.garrison_target_of(1), Some(10));
    assert_eq!(battle.garrison_target_of(2), Some(10));
    assert!(battle.garrison_target_of(3).is_none());
    assert!(teams.busy(3));
    assert!(!teams.busy(1) && !teams.busy(2));

    battle.tick();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &empty_by_id,
            house_pop_index: &empty_pop,
            player_keys: &empty_keys,
            ally_keys: &empty_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    }
    assert_eq!(
        locals.get(&8),
        Some(&true),
        "remainders continue after wait"
    );

    // Pure no-target: 60–63 must not be treated as 64.
    // Miss waits one tick (facility enter / enter-nearest contract), then advances.
    let secs2 = sections(&[
        ("ScriptTypes", &[("0", "sc2")]),
        ("sc2", &[("0", "60,0"), ("1", "39,2")]),
        ("TeamTypes", &[("0", "tm2")]),
        ("tm2", &[("Script", "sc2")]),
    ]);
    let mut teams2 = Teams::new(&secs2);
    let g2 = teams2.start("tm2", SIDE_ENEMY);
    let mut b2 = campaign_battle(vec![unit(7, SIDE_ENEMY, KIND_INFANTRY, 1, 1)]);
    teams2.attach(g2, 7);
    let mut owners2 = HashMap::new();
    let mut flashes2 = super::super::flashes::Flashes::new();
    let mut cues2 = Vec::new();
    let mut cue_seq2 = 0u32;
    let mut locals2 = HashMap::new();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owners2,
            flashes: &mut flashes2,
            cues: &mut cues2,
            cue_seq: &mut cue_seq2,
            tick: b2.tick_count(),
            house_by_id: &empty_by_id,
            house_pop_index: &empty_pop,
            player_keys: &empty_keys,
            ally_keys: &empty_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams2, &mut b2, &mut locals2, &mut fx);
    }
    assert!(
        b2.garrison_target_of(7).is_none(),
        "action 60 must not enter nearest"
    );
    assert!(teams2.busy(7), "no grinder target keeps member for wait");
    assert!(!locals2.contains_key(&2));
    b2.tick();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owners2,
            flashes: &mut flashes2,
            cues: &mut cues2,
            cue_seq: &mut cue_seq2,
            tick: b2.tick_count(),
            house_by_id: &empty_by_id,
            house_pop_index: &empty_pop,
            player_keys: &empty_keys,
            ally_keys: &empty_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams2, &mut b2, &mut locals2, &mut fx);
    }
    assert_eq!(locals2.get(&2), Some(&true));
}

#[test]
fn enter_nearest_player_rejects_enemy_shelter() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "64,0"), ("1", "39,1")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_PLAYER);
    let mut battle = campaign_battle(vec![
        unit(10, SIDE_ENEMY, KIND_BASE, 4, 4),
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 3, 4),
    ]);
    assert!(battle.configure_quarters(10, quarters_building(3)));
    assert!(battle.configure_quarters(1, quarters_occupier()));
    teams.attach(group, 1);
    let mut owner_by_unit = HashMap::new();
    owner_by_unit.insert(1, 0);
    owner_by_unit.insert(10, 1);
    let empty_by_id = HashMap::new();
    let empty_pop = HashMap::new();
    let empty_keys = HashSet::new();
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut locals = HashMap::new();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &empty_by_id,
            house_pop_index: &empty_pop,
            player_keys: &empty_keys,
            ally_keys: &empty_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    }
    assert!(battle.garrison_target_of(1).is_none());
    assert!(!battle.can_garrison(&[1], 10));
    battle.tick();
    {
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &empty_by_id,
            house_pop_index: &empty_pop,
            player_keys: &empty_keys,
            ally_keys: &empty_keys,
            deploy: None,
            support: None,
        };
        run_fx(&mut teams, &mut battle, &mut locals, &mut fx);
    }
    assert_eq!(locals.get(&1), Some(&true));
}

#[test]
fn force_facing_zero_step_infantry_then_move_not_blocked() {
    let secs = sections(&[
        ("Waypoints", &[("0", "2002")]), // (2,2)
        ("ScriptTypes", &[("0", "sc")]),
        (
            "sc",
            &[
                ("0", "42,2"), // ForceFacing east octant
                ("1", "3,0"),  // MoveToWaypoint
                ("2", "39,1"), // set local when move line advances
            ],
        ),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 0, 0)]);
    assert!(battle.configure_body_turn(1, 0));
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    // Snap facing and advance to move in the same script step.
    teams.tick(&mut battle, &mut locals);
    assert!(battle.body_turn_idle(1));
    assert_eq!(battle.scripted_body_yaw32(1), Some(270 * 32));
    assert!(
        !battle.order_idle(1),
        "move must issue after zero-ROT facing"
    );
    for _ in 0..TEST_STEP_BUDGET {
        battle.tick();
        teams.tick(&mut battle, &mut locals);
        if locals.get(&1) == Some(&true) {
            return;
        }
    }
    panic!("zero-step ForceFacing must not block the following move");
}

#[test]
fn force_facing_slow_vehicle_waits_without_redispatch() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        (
            "sc",
            &[
                ("0", "42,4"), // face south
                ("1", "39,9"),
            ],
        ),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 1, 1),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 8, 8),
    ]);
    // Keep the match open (two sides) while the tank turns.
    const STEP: u16 = 8 * 45;
    assert!(battle.configure_body_turn(1, STEP));
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(!battle.body_turn_idle(1));
    assert!(!locals.contains_key(&9), "must wait for the turn");
    let yaw_after_issue = battle.scripted_body_yaw32(1);
    // Second script tick without battle.tick must not re-apply / snap.
    teams.tick(&mut battle, &mut locals);
    assert_eq!(
        battle.scripted_body_yaw32(1),
        yaw_after_issue,
        "completed members must not be re-turned without a sim step"
    );
    for _ in 0..32 {
        battle.tick();
        teams.tick(&mut battle, &mut locals);
        if locals.get(&9) == Some(&true) {
            assert!(battle.body_turn_idle(1));
            assert_eq!(battle.scripted_body_yaw32(1), Some(180 * 32));
            return;
        }
    }
    panic!("slow ForceFacing must complete and advance");
}

#[test]
fn force_facing_member_detach_does_not_stuck_team() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "42,4"), ("1", "39,3")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 1, 1),
        unit(2, SIDE_ENEMY, KIND_TANK, 2, 1),
        unit(3, SIDE_PLAYER, KIND_INFANTRY, 9, 9),
    ]);
    const STEP: u16 = 45; // slow so the line is still Turning when we detach
    assert!(battle.configure_body_turn(1, STEP));
    assert!(battle.configure_body_turn(2, STEP));
    teams.attach(group, 1);
    teams.attach(group, 2);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(!battle.body_turn_idle(1));
    teams.detach(&[1]);
    // Remaining member continues; detached must not block the group.
    for _ in 0..200 {
        battle.tick();
        teams.tick(&mut battle, &mut locals);
        if locals.get(&3) == Some(&true) {
            assert!(!teams.busy(1), "detached member leaves the group");
            assert!(battle.body_turn_idle(2));
            return;
        }
    }
    panic!("member detach must not stuck ForceFacing");
}

#[test]
fn force_facing_preserves_independent_turret_and_old_idle_path() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "42,2"), ("1", "5,1")]), // face then guard
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 1, 1),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 1, 5),
    ]);
    const STEP: u16 = 8 * 45;
    assert!(battle.configure_turret(1, STEP, [false, false], [false, false]));
    assert!(battle.configure_body_turn(1, 0));
    assert!(battle.seed_turret(1, 0));
    let barrel0 = battle.turret_yaw32(1).unwrap();
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(battle.scripted_body_yaw32(1), Some(270 * 32));
    assert_eq!(
        battle.turret_yaw32(1),
        Some(barrel0),
        "ForceFacing must not force-sync the barrel"
    );
    // Guard line entered; turret idle return-to-body still uses hull.
    assert!(matches!(
        teams.groups.get(&group).map(|g| g.phase),
        Some(Phase::Guarding { .. })
    ));
}

#[test]
fn force_facing_non_campaign_does_not_stuck() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "42,4"), ("1", "39,5")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = Battle::new(
        40,
        40,
        vec![
            unit(1, SIDE_ENEMY, KIND_TANK, 1, 1),
            unit(2, SIDE_PLAYER, KIND_INFANTRY, 5, 5),
        ],
        vec![false; 40 * 40],
    );
    // Deliberately not campaign: script_force_facing is a no-op.
    assert!(battle.configure_body_turn(1, 8 * 45));
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(
        locals.get(&5),
        Some(&true),
        "non-campaign facing must advance without sticking"
    );
    assert_eq!(battle.scripted_body_yaw32(1), None);
}

fn mobile_spec(speed: u16) -> rera21_sim::battle::UnitSpec {
    rera21_sim::battle::UnitSpec {
        max_hp: 100,
        targets: 0,
        range_256: 0,
        damage: 0,
        rof: 0,
        speed,
        armor: 0,
        verses: [0; 11],
        secondary: None,
    }
}

fn wait_local(teams: &mut Teams, battle: &mut Battle, locals: &mut HashMap<u32, bool>, key: u32) {
    for _ in 0..TEST_STEP_BUDGET {
        battle.tick();
        teams.tick(battle, locals);
        if locals.get(&key) == Some(&true) {
            return;
        }
    }
    panic!("script local {key} must advance");
}

#[test]
fn panic_scatter_unpanic_multi_member_from_script_entry() {
    // 19 Panic → 21 Scatter → 41 Unpanic → set local via real TeamTypes entry.
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        (
            "sc",
            &[("0", "19,0"), ("1", "21,0"), ("2", "41,0"), ("3", "39,7")],
        ),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    teams.set_script_seed(11);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 4, 4),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 5, 4),
        unit(3, SIDE_ENEMY, KIND_TANK, 6, 4),
        unit(9, SIDE_PLAYER, KIND_BASE, 20, 20),
    ]);
    assert!(battle.configure(1, mobile_spec(12)));
    assert!(battle.configure(2, mobile_spec(12)));
    assert!(battle.configure(3, mobile_spec(12)));
    teams.attach(group, 1);
    teams.attach(group, 2);
    teams.attach(group, 3);
    let mut locals = HashMap::new();

    teams.tick(&mut battle, &mut locals);
    assert!(battle.unit_panicked(1) && battle.unit_panicked(2));
    assert!(!battle.unit_panicked(3));
    assert!((1..=3).all(|id| battle.order_idle(id)));

    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert!((1..=3).all(|id| battle.script_scatter_pending(id)));
    assert!(battle.unit_panicked(1));
    assert!(!battle.unit_panicked(3));
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert!((1..=3).all(|id| !battle.unit_panicked(id)));
    assert!(!locals.contains_key(&7));
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&7), Some(&true));
}

#[test]
fn scatter_completes_then_advances_without_forced_delay() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "21,0"), ("1", "39,3")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    teams.set_script_seed(3);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 5, 5),
        unit(9, SIDE_PLAYER, KIND_BASE, 20, 20),
    ]);
    assert!(battle.configure(1, mobile_spec(8)));
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(!battle.order_idle(1));
    assert!(!locals.contains_key(&3));
    let start = battle
        .units()
        .iter()
        .find(|u| u.id == 1)
        .map(|u| (u.x, u.y));
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&3), Some(&true));
    for _ in 0..TEST_STEP_BUDGET {
        if battle.order_idle(1) {
            break;
        }
        battle.tick();
    }
    let end = battle
        .units()
        .iter()
        .find(|u| u.id == 1)
        .map(|u| (u.x, u.y));
    assert_ne!(start, end, "scatter must move off the start cell");
    assert!(battle.order_idle(1));
}

#[test]
fn panic_alone_does_not_double_stride_speed() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "19,0"), ("1", "39,1")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    teams.set_script_seed(0);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
        unit(2, SIDE_ENEMY, KIND_TANK, 6, 2),
        unit(9, SIDE_PLAYER, KIND_BASE, 20, 20),
    ]);
    assert!(battle.configure(1, mobile_spec(12)));
    assert!(battle.configure(2, mobile_spec(12)));
    assert!(battle.configure_motion(1, 100));
    assert!(battle.configure_motion(2, 100));
    teams.attach(group, 1);
    teams.attach(group, 2);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(battle.unit_panicked(1));
    assert!(!battle.unit_panicked(2));
    // Panic itself does not issue a movement order.
    assert!(battle.order_idle(1) && battle.order_idle(2));
    battle.script_move(SIDE_ENEMY, &[1], 3, 2);
    battle.script_move(SIDE_ENEMY, &[2], 7, 2);
    battle.tick();
    let inf_pos = battle
        .units()
        .iter()
        .find(|u| u.id == 1)
        .map(|u| (u.x, u.y));
    let tank_pos = battle
        .units()
        .iter()
        .find(|u| u.id == 2)
        .map(|u| (u.x, u.y));
    assert_eq!(inf_pos, Some((3, 2)));
    assert_eq!(tank_pos, Some((7, 2)));
    let inf_stride = battle.stride_ticks(1);
    let tank_stride = battle.stride_ticks(2);
    assert_eq!(tank_stride, 9);
    assert_eq!(inf_stride, tank_stride);
    assert!(
        !battle.unit_panicked(2),
        "vehicles must not take script panic"
    );
    wait_local(&mut teams, &mut battle, &mut locals, 1);
    assert!(!battle.unit_panicked(2));
}

#[test]
fn scatter_no_cell_or_fly_advances_without_stuck() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "21,0"), ("1", "39,4")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
        unit(9, SIDE_PLAYER, KIND_BASE, 8, 8),
    ]);
    assert!(battle.configure(1, mobile_spec(8)));
    assert!(battle.set_mobility(1, rera21_sim::battle::MOBILITY_FLY));
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(!locals.contains_key(&4));
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&4), Some(&true));
    assert!(battle.order_idle(1));
}

#[test]
fn scatter_member_detach_does_not_stuck_team() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "21,0"), ("1", "39,8")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    teams.set_script_seed(2);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 3, 3),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 4, 3),
        unit(9, SIDE_PLAYER, KIND_BASE, 20, 20),
    ]);
    assert!(battle.configure(1, mobile_spec(4)));
    assert!(battle.configure(2, mobile_spec(4)));
    teams.attach(group, 1);
    teams.attach(group, 2);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(battle.script_scatter_pending(1));
    assert!(battle.script_scatter_pending(2));
    teams.detach(&[1]);
    wait_local(&mut teams, &mut battle, &mut locals, 8);
    assert!(!teams.busy(1));
    assert!(teams.busy(2) || locals.get(&8) == Some(&true));
}

#[test]
fn same_script_seed_replays_scatter_trajectory() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "21,0"), ("1", "39,2")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let run = |seed: u32| -> Vec<(i32, i32)> {
        let mut teams = Teams::new(&secs);
        teams.set_script_seed(seed);
        let group = teams.start("tm", SIDE_ENEMY);
        let mut battle = campaign_battle(vec![
            unit(1, SIDE_ENEMY, KIND_INFANTRY, 5, 5),
            unit(9, SIDE_PLAYER, KIND_BASE, 20, 20),
        ]);
        assert!(battle.configure(1, mobile_spec(8)));
        teams.attach(group, 1);
        let mut locals = HashMap::new();
        let mut path = Vec::new();
        path.push(
            battle
                .units()
                .iter()
                .find(|u| u.id == 1)
                .map(|u| (u.x, u.y))
                .unwrap(),
        );
        teams.tick(&mut battle, &mut locals);
        for _ in 0..TEST_STEP_BUDGET {
            battle.tick();
            let pos = battle
                .units()
                .iter()
                .find(|u| u.id == 1)
                .map(|u| (u.x, u.y))
                .unwrap();
            if path.last() != Some(&pos) {
                path.push(pos);
            }
            teams.tick(&mut battle, &mut locals);
            if locals.get(&2) == Some(&true) {
                break;
            }
        }
        assert_eq!(locals.get(&2), Some(&true));
        path
    };
    let a = run(77);
    let b = run(77);
    assert_eq!(a, b, "identical seeds must replay the same scatter path");
    let _other = run(78); // different seed consumes its own stream; no path claim
}

#[test]
fn unpanic_recovers_without_issuing_move() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "19,0"), ("1", "41,0"), ("2", "39,6")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    teams.set_script_seed(9);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 4, 4),
        unit(9, SIDE_PLAYER, KIND_BASE, 20, 20),
    ]);
    assert!(battle.configure(1, mobile_spec(8)));
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(battle.unit_panicked(1));
    wait_local(&mut teams, &mut battle, &mut locals, 6);
    assert!(!battle.unit_panicked(1), "41 must clear infantry panic");
    let pos = battle
        .units()
        .iter()
        .find(|u| u.id == 1)
        .map(|u| (u.x, u.y));
    // Unpanic itself issues no further move after recovery.
    teams.tick(&mut battle, &mut locals);
    assert_eq!(
        battle
            .units()
            .iter()
            .find(|u| u.id == 1)
            .map(|u| (u.x, u.y)),
        pos
    );
    assert!(battle.order_idle(1));
}

#[test]
fn panic_and_recovery_preserve_an_existing_route() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "19,0"), ("1", "41,0"), ("2", "39,11")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    teams.set_script_seed(0);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 4, 4),
        unit(9, SIDE_PLAYER, KIND_BASE, 20, 20),
    ]);
    assert!(battle.configure(1, mobile_spec(10)));
    assert!(battle.configure_motion(1, 100));
    battle.seed_infantry_spots(&[(1, 2)]);
    assert_eq!(battle.unit_sub_cell(1), Some(2));
    teams.attach(group, 1);
    let mut locals = HashMap::new();

    battle.script_move(SIDE_ENEMY, &[1], 10, 4);
    teams.tick(&mut battle, &mut locals);
    assert!(battle.unit_panicked(1));
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert!(!battle.unit_panicked(1));
    assert!(!locals.contains_key(&11));
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&11), Some(&true));
    assert!(battle.script_scatter_pending(1));
    for _ in 0..TEST_STEP_BUDGET {
        if battle.order_idle(1) {
            break;
        }
        battle.tick();
    }
    let u = battle.units().iter().find(|u| u.id == 1).unwrap();
    assert_eq!((u.x, u.y), (10, 4));
}

#[test]
fn scatter_height_blocked_ground_advances_without_stuck() {
    // Ground member with every neighbour height-blocked: no cell, but the next visit advances.
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "21,0"), ("1", "39,12")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
        unit(9, SIDE_PLAYER, KIND_BASE, 20, 20),
    ]);
    assert!(battle.configure(1, mobile_spec(8)));
    let mut levels = vec![0u8; 40 * 40];
    levels[2 * 40 + 2] = 2;
    for dy in -1i32..=1 {
        for dx in -1i32..=1 {
            if dx == 0 && dy == 0 {
                continue;
            }
            let x = (2 + dx) as usize;
            let y = (2 + dy) as usize;
            levels[y * 40 + x] = 4; // abs delta 2 → ineligible
        }
    }
    assert!(battle.set_ground_levels(levels));
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    let start = battle
        .units()
        .iter()
        .find(|u| u.id == 1)
        .map(|u| (u.x, u.y));
    teams.tick(&mut battle, &mut locals);
    assert!(!locals.contains_key(&12));
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&12), Some(&true));
    assert!(battle.order_idle(1));
    assert_eq!(
        battle
            .units()
            .iter()
            .find(|u| u.id == 1)
            .map(|u| (u.x, u.y)),
        start,
        "no destination must leave the unit unmoved"
    );
}

#[test]
fn scatter_finished_member_guard_does_not_block_peers() {
    // Faster mover settles first; a follow-up Attack (auto Guard path) without
    // in-transit stride must not hold the shared Scatter line for the peer.
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "21,0"), ("1", "39,13")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    teams.set_script_seed(3);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 3, 3),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 8, 3),
        unit(9, SIDE_PLAYER, KIND_BASE, 20, 20),
    ]);
    // Armed so a post-settle Attack can stick (unarmed configure rejects engage).
    assert!(battle.configure(
        1,
        rera21_sim::battle::UnitSpec {
            max_hp: 100,
            targets: rera21_sim::battle::TARGETS_GROUND,
            range_256: 40 * 256,
            damage: 10,
            rof: 15,
            speed: 20,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        },
    ));
    assert!(battle.configure(2, mobile_spec(4)));
    assert!(battle.configure_motion(1, 100));
    assert!(battle.configure_motion(2, 100));
    teams.attach(group, 1);
    teams.attach(group, 2);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(!locals.contains_key(&13));
    assert!(battle.script_scatter_pending(2));

    // Drain the fast mover; leave the slow one still pending.
    let mut fast_settled = false;
    for _ in 0..64 {
        battle.tick();
        if !battle.script_scatter_pending(1) && battle.script_scatter_pending(2) {
            fast_settled = true;
            break;
        }
    }
    assert!(
        fast_settled,
        "fast mover must settle while slow peer is still pending"
    );
    // Finished member acquires a non-Move order with no last-stride cool.
    battle.script_attack(SIDE_ENEMY, &[1], 9);
    assert!(
        !battle.order_idle(1),
        "finished member must be busy on a non-scatter order"
    );
    assert!(
        !battle.script_scatter_pending(1),
        "Attack without stride cool must not count as scatter-pending"
    );
    assert!(battle.script_scatter_pending(2));

    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&13), Some(&true));
    assert!(battle.script_scatter_pending(2));
    assert!(!battle.order_idle(1));
}

fn brace_spec() -> rera21_sim::battle::UnitSpec {
    rera21_sim::battle::UnitSpec {
        max_hp: 100,
        targets: rera21_sim::battle::TARGETS_GROUND,
        range_256: 3 * 256,
        damage: 10,
        rof: 8,
        speed: 4,
        armor: 0,
        verses: [1000; 11],
        secondary: Some(rera21_sim::battle::WeaponSpec {
            targets: rera21_sim::battle::TARGETS_GROUND,
            range_256: 5 * 256,
            damage: 25,
            rof: 14,
            verses: [1000; 11],
        }),
    }
}

fn ready_script_brace(battle: &mut Battle, id: u32) {
    assert!(battle.configure(id, brace_spec()));
    assert!(battle.configure_ballistics(
        id,
        rera21_sim::battle::Ballistics {
            style: 0,
            speed_256: 0,
            spread_256: 0,
            edge_1000: 1000,
            affects_allies: false,
            anim: *b"PRIMARY\0\0\0\0\0\0\0\0\0",
            ..Default::default()
        },
        rera21_sim::battle::Ballistics {
            style: 1,
            speed_256: 256,
            spread_256: 0,
            edge_1000: 1000,
            affects_allies: false,
            anim: *b"SECOND\0\0\0\0\0\0\0\0\0\0",
            ..Default::default()
        },
    ));
    assert!(battle.configure_stance(id, true));
}

#[test]
fn deploy_two_lines_toggle_back_then_continue() {
    // Opcode 9 is a toggle: ALL08 depends on a second Deploy undeploying.
    // Guard(1s) separates the lines so the braced state is observable.
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        (
            "sc",
            &[("0", "9,0"), ("1", "5,1"), ("2", "9,0"), ("3", "39,21")],
        ),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 2, 2)]);
    ready_script_brace(&mut battle, 1);
    teams.attach(group, 1);
    let mut locals = HashMap::new();

    teams.tick(&mut battle, &mut locals);
    assert!(battle.is_deployed(1), "first Deploy braces infantry");
    assert!(!locals.contains_key(&21));
    assert!(
        matches!(
            teams.groups.get(&group).map(|g| g.phase),
            Some(Phase::Guarding { .. })
        ),
        "must wait on Guard before the second Deploy"
    );

    for _ in 0..TICKS_PER_SECOND {
        battle.tick();
        teams.tick(&mut battle, &mut locals);
    }
    assert!(battle.is_deployed(1));
    assert_eq!(teams.groups[&group].phase, Phase::JumpPending { index: 2 });
    assert!(!locals.contains_key(&21));
    battle.tick();
    teams.tick(&mut battle, &mut locals);
    assert!(!battle.is_deployed(1), "second Deploy packs infantry");
    assert_eq!(
        locals.get(&21),
        Some(&true),
        "must continue past both Deploy lines"
    );
    assert!(!teams.busy(1), "script end releases binding");
}

#[test]
fn deploy_side_detach_and_death_keep_survivors_actionable() {
    // Guard keeps the instance alive so binding assertions stay meaningful.
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "9,0"), ("1", "39,8"), ("2", "5,2")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 2, 1),
        unit(3, SIDE_ENEMY, KIND_INFANTRY, 3, 1),
        unit(4, SIDE_PLAYER, KIND_INFANTRY, 4, 1), // wrong side — skipped
    ]);
    ready_script_brace(&mut battle, 1);
    ready_script_brace(&mut battle, 2);
    ready_script_brace(&mut battle, 3);
    ready_script_brace(&mut battle, 4);
    teams.attach(group, 1);
    teams.attach(group, 2);
    teams.attach(group, 3);
    teams.attach(group, 4);

    // Player takeover: selected member leaves the team before Deploy issues.
    teams.detach(&[2]);
    assert!(!teams.busy(2));

    // Death before the Deploy tick: prune must drop the corpse cleanly.
    for _ in 0..20 {
        battle.scenario_damage(3, 1, 100);
    }
    assert!(
        battle.units().iter().find(|u| u.id == 3).is_none(),
        "member 3 must be removed before Deploy"
    );

    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);

    assert!(
        battle.is_deployed(1),
        "surviving same-side bound member must Deploy"
    );
    assert!(
        !battle.is_deployed(2),
        "player-taken member must not receive script Deploy"
    );
    assert!(
        !battle.is_deployed(4),
        "wrong-side roster entry must not Deploy under enemy group"
    );
    assert_eq!(locals.get(&8), Some(&true));
    assert!(teams.busy(1), "survivor stays bound through Guard");
    assert!(!teams.busy(2));
    assert!(!teams.busy(3), "dead member must leave binding");
    assert!(
        teams
            .groups
            .get(&group)
            .is_some_and(|g| g.deploy_retry.is_empty()),
        "death/detach must leave retry set empty without context"
    );
}

#[test]
fn deploy_without_context_skips_vehicle_infantry_still_continues() {
    // No ScriptDeploy mock: vehicles without context must not block the line.
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "9,0"), ("1", "39,5")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ALLY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ALLY, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_ALLY, KIND_TANK, 2, 1),
    ]);
    ready_script_brace(&mut battle, 1);
    teams.attach(group, 1);
    teams.attach(group, 2);
    let mut locals = HashMap::new();

    teams.tick(&mut battle, &mut locals);
    assert!(
        battle.is_deployed(1),
        "ally infantry Deploy uses script_toggle_stance"
    );
    assert_eq!(
        locals.get(&5),
        Some(&true),
        "vehicle without deploy context must not hold the line"
    );
    assert!(
        matches!(
            teams.groups.get(&group).map(|g| g.phase),
            None | Some(Phase::Ready)
        ) || !teams.groups.contains_key(&group),
        "no Deploying wait without vehicle refusal"
    );
    assert!(
        teams
            .groups
            .get(&group)
            .is_none_or(|g| g.deploy_retry.is_empty())
    );
}

#[test]
fn follow_moves_to_peer_and_advances_when_none() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "10,0"), ("1", "39,7")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_PLAYER);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 5, 0),
    ]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(
        matches!(
            teams.groups.get(&group).map(|g| &g.phase),
            Some(Phase::Moving { x: 5, y: 0, .. })
        ),
        "FollowFriendlies must target the living same-side peer cell"
    );
    // No-target: lone member advances past follow without inventing a cell.
    let secs2 = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "10,0"), ("1", "39,8")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams2 = Teams::new(&secs2);
    let g2 = teams2.start("tm", SIDE_PLAYER);
    let mut battle2 = campaign_battle(vec![unit(9, SIDE_PLAYER, KIND_INFANTRY, 1, 1)]);
    teams2.attach(g2, 9);
    let mut locals2 = HashMap::new();
    teams2.tick(&mut battle2, &mut locals2);
    assert_eq!(
        locals2.get(&8),
        Some(&true),
        "missing follow peer must advance, not empty-spin"
    );
}

#[test]
fn wait_until_full_holds_then_continues_and_vanished_ends() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "43,0"), ("1", "39,3")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_PLAYER);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
        unit(10, SIDE_PLAYER, KIND_TANK, 3, 0),
    ]);
    assert!(battle.configure_lift(1, 0, 1, 1));
    assert!(battle.configure_lift(2, 0, 1, 1));
    assert!(battle.configure_lift(10, 2, 1, 1));
    teams.attach(group, 1);
    teams.attach(group, 2);
    teams.attach(group, 10);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(
        matches!(
            teams.groups.get(&group).map(|g| g.phase),
            Some(Phase::WaitingFull)
        ),
        "vacancies must hold WaitUntilFullyLoaded"
    );
    assert!(
        !locals.contains_key(&3),
        "must not advance while seats remain"
    );
    // Fill the carrier; next tick must continue.
    assert!(battle.script_load(SIDE_PLAYER, &[1, 2, 10], true));
    teams.tick(&mut battle, &mut locals);
    assert_eq!(
        locals.get(&3),
        Some(&true),
        "full load must release the wait and continue"
    );

    // Vanished members while waiting: team ends, no empty spin.
    let mut teams2 = Teams::new(&secs);
    let g2 = teams2.start("tm", SIDE_PLAYER);
    let mut battle2 = campaign_battle(vec![unit(10, SIDE_PLAYER, KIND_TANK, 0, 0)]);
    assert!(battle2.configure_lift(10, 1, 1, 1));
    teams2.attach(g2, 10);
    let mut locals2 = HashMap::new();
    teams2.tick(&mut battle2, &mut locals2);
    assert!(matches!(
        teams2.groups.get(&g2).map(|g| g.phase),
        Some(Phase::WaitingFull)
    ));
    // Kill the only member → prune ends the group.
    battle2.scenario_destroy(&[10]);
    teams2.tick(&mut battle2, &mut locals2);
    assert!(
        !teams2.groups.contains_key(&g2),
        "member disappearance must end WaitingFull, not spin"
    );
    assert!(!locals2.contains_key(&3));
}

#[test]
fn truck_load_and_unload_advance_in_the_same_step() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "45,0"), ("1", "44,0"), ("2", "39,9")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_PLAYER);
    let mut battle = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_TANK, 0, 0)]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert_eq!(locals.get(&9), Some(&true));
}

#[test]
fn scout_moves_to_enemy_building_or_skips_when_missing() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "48,0"), ("1", "39,6")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_PLAYER);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(20, SIDE_ENEMY, KIND_BASE, 6, 2),
        unit(21, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
    ]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(
        matches!(
            teams.groups.get(&group).map(|g| &g.phase),
            Some(Phase::Moving { x: 6, y: 2, .. })
        ),
        "Scout must move toward the nearest enemy building"
    );

    let mut teams2 = Teams::new(&secs);
    let g2 = teams2.start("tm", SIDE_PLAYER);
    let mut battle2 = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    teams2.attach(g2, 1);
    let mut locals2 = HashMap::new();
    teams2.tick(&mut battle2, &mut locals2);
    assert_eq!(
        locals2.get(&6),
        Some(&true),
        "Scout with no enemy building advances without inventing a target"
    );
}

#[test]
fn begin_production_registers_house_and_advances() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "29,0"), ("1", "39,1")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 0, 0)]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    let empty = HashMap::new();
    let empty_by_id = HashMap::new();
    let empty_pop = HashMap::new();
    let empty_keys = HashSet::new();
    let mut owner = HashMap::new();
    owner.insert(1, 3usize);
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut fx = ScriptFx {
        owner_by_unit: &mut owner,
        flashes: &mut flashes,
        cues: &mut cues,
        cue_seq: &mut cue_seq,
        tick: 0,
        house_by_id: &empty_by_id,
        house_pop_index: &empty_pop,
        player_keys: &empty_keys,
        ally_keys: &empty_keys,
        deploy: None,
        support: None,
    };
    teams.tick_with_targets(&mut battle, &mut locals, &empty, &mut fx);
    assert!(teams.production_houses.contains(&3));
    assert_eq!(locals.get(&1), Some(&true));
}

#[test]
fn iron_curtain_fires_when_gate_ready_and_pulses() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "55,0"), ("1", "39,2")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    teams.iron_frames = 30;
    teams.set_iron_gate(
        1,
        super::powers::SuperGate {
            present: true,
            ready: true,
            nearly: false,
        },
    );
    let group = teams.start("tm", SIDE_PLAYER);
    let mut battle = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    let empty = HashMap::new();
    let empty_by_id = HashMap::new();
    let empty_pop = HashMap::new();
    let empty_keys = HashSet::new();
    let mut owner = HashMap::new();
    owner.insert(1, 1usize);
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut fx = ScriptFx {
        owner_by_unit: &mut owner,
        flashes: &mut flashes,
        cues: &mut cues,
        cue_seq: &mut cue_seq,
        tick: 0,
        house_by_id: &empty_by_id,
        house_pop_index: &empty_pop,
        player_keys: &empty_keys,
        ally_keys: &empty_keys,
        deploy: None,
        support: None,
    };
    teams.tick_with_targets(&mut battle, &mut locals, &empty, &mut fx);
    assert!(battle.status_invulnerable(1));
    assert_eq!(
        locals.get(&2),
        Some(&true),
        "iron curtain advances after fire"
    );
    // Missing gate skips.
    let mut teams2 = Teams::new(&secs);
    let g2 = teams2.start("tm", SIDE_PLAYER);
    let mut battle2 = campaign_battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    teams2.attach(g2, 1);
    let mut locals2 = HashMap::new();
    teams2.tick(&mut battle2, &mut locals2);
    assert_eq!(locals2.get(&2), Some(&true), "missing iron gate skips");
}

#[test]
fn chrono_attack_without_support_refuses_teleport_substitute() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "57,4"), ("1", "39,3")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    teams.set_chrono_gate(
        0,
        super::powers::SuperGate {
            present: true,
            ready: true,
            nearly: false,
        },
    );
    let group = teams.start("tm", SIDE_PLAYER);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(9, SIDE_ENEMY, KIND_INFANTRY, 20, 20),
    ]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    let empty = HashMap::new();
    let empty_by_id = HashMap::new();
    let empty_pop = HashMap::new();
    let empty_keys = HashSet::new();
    let mut owner = HashMap::new();
    owner.insert(1, 0usize);
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut fx = ScriptFx {
        owner_by_unit: &mut owner,
        flashes: &mut flashes,
        cues: &mut cues,
        cue_seq: &mut cue_seq,
        tick: 0,
        house_by_id: &empty_by_id,
        house_pop_index: &empty_pop,
        player_keys: &empty_keys,
        ally_keys: &empty_keys,
        deploy: None,
        support: None,
    };
    teams.tick_with_targets(&mut battle, &mut locals, &empty, &mut fx);
    assert_eq!(
        locals.get(&3),
        Some(&true),
        "without Support chrono must advance without inventing a teleport"
    );
    let u = battle.units().iter().find(|u| u.id == 1).unwrap();
    assert_eq!((u.x, u.y), (0, 0), "must not single-teleport members");
    let _ = group;
}

#[test]
fn undistributed_idle_shroud_speech_sound_firesale_anim() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        (
            "sc",
            &[
                ("0", "13,0"),
                ("1", "22,0"),
                ("2", "24,3"),
                ("3", "25,4"),
                ("4", "30,0"),
                ("5", "51,7"),
                ("6", "39,9"),
            ],
        ),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 2, 2)]);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    let empty = HashMap::new();
    let empty_by_id: HashMap<i64, String> = HashMap::new();
    let mut empty_pop = HashMap::new();
    empty_pop.insert("Soviets".to_string(), 1usize);
    let empty_keys = HashSet::new();
    let mut owner = HashMap::new();
    owner.insert(1, 1usize);
    let mut flashes = super::super::flashes::Flashes::new();
    let mut cues = Vec::new();
    let mut cue_seq = 0u32;
    let mut fx = ScriptFx {
        owner_by_unit: &mut owner,
        flashes: &mut flashes,
        cues: &mut cues,
        cue_seq: &mut cue_seq,
        tick: 0,
        house_by_id: &empty_by_id,
        house_pop_index: &empty_pop,
        player_keys: &empty_keys,
        ally_keys: &empty_keys,
        deploy: None,
        support: None,
    };
    // Idle + speech/sound/firesale/anim may advance same tick; shroud starts Moving.
    teams.tick_with_targets(&mut battle, &mut locals, &empty, &mut fx);
    // Force idle so shroud wait completes on later ticks.
    for _ in 0..8 {
        if locals.contains_key(&9) {
            break;
        }
        battle.script_stop(SIDE_ENEMY, &[1]);
        fx.tick = battle.tick_count();
        teams.tick_with_targets(&mut battle, &mut locals, &empty, &mut fx);
        battle.tick();
    }
    assert!(
        cues.iter().any(|c| c.kind == 19 && c.value == "3"),
        "PlaySpeech must emit indexed speech cue"
    );
    assert!(
        cues.iter().any(|c| c.kind == 99 && c.value == "4"),
        "PlaySound must emit indexed sound cue"
    );
    assert!(
        cues.iter().any(|c| c.kind == 41 && c.value == "7"),
        "PlayAnimation must emit indexed anim cue"
    );
    assert_eq!(teams.take_fire_sales(), vec!["Soviets".to_string()]);
    assert_eq!(
        locals.get(&9),
        Some(&true),
        "script 13/22/24/25/30/51 must complete"
    );
}

#[test]
fn tank_bunker_line_reserves_a_live_berth_without_passengers() {
    use rera21_sim::battle::Quarters;

    let mut teams = Teams::new(&sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "61,0"), ("1", "39,8")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]));
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 1, 3),
        // Separate approach lanes so the stopped member does not block
        // the winner's path on the unscaled test grid.
        unit(2, SIDE_ENEMY, KIND_TANK, 2, 2),
        unit(3, SIDE_ENEMY, KIND_TANK, 2, 9),
        unit(10, SIDE_ENEMY, KIND_BASE, 7, 3),
        unit(11, SIDE_ENEMY, KIND_BASE, 5, 5),
        unit(20, SIDE_PLAYER, KIND_BASE, 30, 30),
    ]);
    for id in [10, 11] {
        battle.assign_mission_house(id, if id == 10 { 5 } else { 6 });
        battle.configure_driveway(id, Some(0), None, 0);
        assert!(battle.configure_quarters(
            id,
            Quarters {
                bunker: true,
                ..Default::default()
            }
        ));
        teams.mark_facility(
            id,
            super::orders::FacilityMark {
                bunker: true,
                ..Default::default()
            },
        );
    }
    for id in [1, 2, 3] {
        battle.assign_mission_house(id, 5);
        assert!(battle.configure_quarters(
            id,
            Quarters {
                bunkerable: id != 3,
                ..Default::default()
            }
        ));
        teams.attach(group, id);
    }
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    assert!(teams.facility_seeks.is_empty());
    let assigned: Vec<_> = [1, 2, 3]
        .into_iter()
        .filter(|id| !teams.unit_group.contains_key(id))
        .collect();
    assert_eq!(assigned.len(), 1);
    assert_ne!(assigned[0], 3);
    for _ in 0..220 {
        battle.tick();
        teams.tick(&mut battle, &mut locals);
    }
    assert_eq!(battle.bunker_vehicle(10).unwrap().vehicle, assigned[0]);
    assert_eq!(battle.bunker_host(assigned[0]), Some(10));
    assert!(!battle.is_carried(assigned[0]));
    assert!(battle.bunker_vehicle(11).is_none());
    assert_eq!(locals.get(&8), Some(&true));
}

#[test]
fn ground_arrivals_reserve_entry_before_the_first_walk_only_for_facility_orders() {
    use rera21_sim::battle::{BarracksExit, LocomotorKind, MOBILITY_LAND, Quarters, UnitSpec};

    for (line, doorway, first) in [
        ("62,0", true, (11, 11)),
        ("62,0", false, (10, 11)),
        ("39,1", true, (9, 11)),
    ] {
        let enter = line == "62,0";
        let mut teams = Teams::new(&sections(&[
            ("ScriptTypes", &[("0", "entry")]),
            ("entry", &[("0", line)]),
            ("TeamTypes", &[("0", "detail")]),
            ("detail", &[("Script", "entry")]),
        ]));
        let mut b = campaign_battle(vec![
            unit(1, SIDE_PLAYER, KIND_BASE, 2, 2),
            unit(2, SIDE_ENEMY, KIND_BASE, 10, 10),
        ]);
        assert!(b.reserve_structure(2, 2, 2));
        assert!(b.configure_quarters(
            2,
            Quarters {
                infantry_absorb: true,
                ..Default::default()
            }
        ));
        assert!(b.configure_lift(2, 2, 1, 1));
        teams.mark_facility(
            2,
            orders::FacilityMark {
                infantry_absorb: true,
                ..Default::default()
            },
        );
        let way = BarracksExit {
            doorway: (10, 11),
            outside: (9, 11),
            spot: 0,
        };
        b.start_object_visits(&[(1, 0), (2, 0)]);
        let recruit = unit(3, SIDE_ENEMY, KIND_INFANTRY, 9, 11);
        if doorway {
            assert!(b.spawn_reinforcement_infantry(recruit, MOBILITY_LAND, 2, way));
        } else {
            assert!(b.reinforce_as(recruit, MOBILITY_LAND));
        }
        assert!(b.configure(
            3,
            UnitSpec {
                max_hp: recruit.hp,
                targets: 0,
                range_256: 0,
                damage: 0,
                rof: 0,
                speed: 4,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        assert!(b.configure_locomotor(3, LocomotorKind::Foot));
        assert!(b.configure_motion(3, 100));
        if doorway {
            b.send_recruit(3, 2, Some(way.outside));
        }
        let group = teams.start_arrival("detail", SIDE_ENEMY);
        teams.attach(group, 3);
        let mut locals = HashMap::new();
        teams.tick(&mut b, &mut locals);
        assert!(locals.is_empty());
        assert_eq!(b.entry_pending_unit(3), enter);
        b.tick();
        let walker = b.units().iter().find(|u| u.id == 3).unwrap();
        assert_eq!((walker.x, walker.y), first, "{line}, doorway={doorway}");
        teams.tick(&mut b, &mut locals);
        assert_eq!(locals.contains_key(&1), !enter);
        for _ in 0..TICKS_PER_SECOND * 4 {
            b.tick();
        }
        assert_eq!(
            b.is_carried(3),
            enter,
            "{line}, doorway={doorway}, pending={}, roster={:?}",
            b.entry_pending_unit(3),
            b.units()
        );
    }
}

#[test]
fn enter_grinder_via_script_line_consumes_adjacent() {
    let secs = sections(&[
        ("ScriptTypes", &[("0", "sc")]),
        ("sc", &[("0", "60,0")]),
        ("TeamTypes", &[("0", "tm")]),
        ("tm", &[("Script", "sc")]),
    ]);
    let mut teams = Teams::new(&secs);
    teams.mark_facility(
        10,
        super::orders::FacilityMark {
            grinding: true,
            ..super::orders::FacilityMark::default()
        },
    );
    let group = teams.start("tm", SIDE_ENEMY);
    let mut battle = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        unit(10, SIDE_ENEMY, KIND_BASE, 2, 0),
    ]);
    assert!(battle.reserve_structure(10, 1, 1));
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut battle, &mut locals);
    teams.tick_facility_seeks(&mut battle);
    assert!(
        !battle.units().iter().any(|u| u.id == 1 && u.hp > 0)
            || teams.facility_seeks.iter().any(|s| s.unit == 1),
        "grinder must consume adjacent infantry or retain a seek"
    );
}

#[test]
fn team_airlift_quarry_finishes_in_transit_and_never_restarts_at_touchdown() {
    let data = sections(&[
        ("ScriptTypes", &[("0", "attack")]),
        ("attack", &[("0", "0,5")]),
        ("TeamTypes", &[("0", "drop")]),
        ("drop", &[("Script", "attack")]),
    ]);
    let mut teams = Teams::new(&data);
    let mut locals = HashMap::new();
    let group = teams.start_airlift("drop", SIDE_PLAYER);
    let mut b = campaign_battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_ENEMY, KIND_TANK, 7, 1),
    ]);
    teams.tick(&mut b, &mut locals);
    assert_eq!(teams.groups[&group].phase, Phase::JumpPending { index: 1 });
    b.tick();
    teams.tick(&mut b, &mut locals);
    assert!(!teams.group_alive(group));
    teams.land_airlift_member(group, 1, &mut b);
    assert!(!teams.finish_airlift(group));
    assert!(!teams.busy(1));
    assert!(b.order_idle(1));
    // Same script, but a member is on the ground at the time of acquisition.
    let ground = teams.start_airlift("drop", SIDE_PLAYER);
    teams.land_airlift_member(ground, 1, &mut b);
    teams.tick(&mut b, &mut locals);
    assert!(matches!(
        teams.groups[&ground].phase,
        Phase::Attacking {
            target: Some(2),
            ..
        }
    ));
}

#[test]
fn team_airlift_empty_quarry_preserves_following_ground_line() {
    let data = sections(&[
        ("Waypoints", &[("3", "4004")]),
        ("ScriptTypes", &[("0", "route")]),
        ("route", &[("0", "0,4"), ("1", "3,3")]),
        ("TeamTypes", &[("0", "drop")]),
        ("drop", &[("Script", "route")]),
    ]);
    let mut teams = Teams::new(&data);
    let group = teams.start_airlift("drop", SIDE_ENEMY);
    let mut locals = HashMap::new();
    let mut b = campaign_battle(vec![unit(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1)]);
    teams.tick(&mut b, &mut locals);
    b.tick();
    teams.tick(&mut b, &mut locals);
    assert_eq!(teams.groups[&group].phase, Phase::AwaitingLanding);
    teams.land_airlift_member(group, 1, &mut b);
    assert!(teams.finish_airlift(group));
    teams.tick(&mut b, &mut locals);
    assert!(matches!(
        teams.groups[&group].phase,
        Phase::Moving {
            x: 4,
            y: 4,
            issued: true,
            ..
        }
    ));
}

#[test]
fn gather_uses_the_leaders_own_house_and_keeps_a_shared_destination() {
    let secs = sections(&[
        (
            "General",
            &[("AISafeDistance", "5"), ("RelaxedStray", "1.5")],
        ),
        ("BuildingTypes", &[("0", "HQ")]),
        ("HQ", &[("Strength", "400"), ("Cost", "1000")]),
        ("ScriptTypes", &[("0", "route")]),
        ("route", &[("0", "53,0"), ("1", "54,0")]),
        ("TeamTypes", &[("0", "team")]),
        ("team", &[("Script", "route"), ("Aggressive", "yes")]),
    ]);
    let rules = crate::rules::Rules::new(&secs);
    assert!(rules.ai_plan.is_none());
    let mut teams = Teams::new(&secs);
    teams.bind_patrol(&secs, &rules);
    let mut b = campaign_battle(vec![
        unit(1, SIDE_ENEMY, KIND_INFANTRY, 5, 16),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 6, 16),
    ]);
    b.configure_mission_houses(Some(0), []);
    b.assign_mission_house(1, 1);
    b.assign_mission_house(2, 2);
    let book = teams.rallies.as_mut().unwrap();
    book.begin(4);
    assert_eq!(book.stray, 384);
    assert_eq!(book.distance, 5);
    book.alternate(1, Some((5, 10)));
    book.alternate(2, Some((22, 10)));
    book.alternate(3, Some((12, 10)));
    book.treaty(2, 3, false);
    assert_eq!(teams.rally_cell(&mut b, SIDE_ENEMY, &[1], true), None);
    assert_eq!(
        teams.rally_cell(&mut b, SIDE_ENEMY, &[2], true),
        Some((17, 10))
    );
    teams.rallies.as_mut().unwrap().treaty(1, 2, false);
    assert_eq!(
        teams.rally_cell(&mut b, SIDE_ENEMY, &[1], false),
        Some((10, 10))
    );
    let group = teams.start("team", SIDE_ENEMY);
    teams.attach(group, 1);
    let mut locals = HashMap::new();
    teams.tick(&mut b, &mut locals);
    assert_eq!(
        teams.groups[&group].phase,
        Phase::Gathering {
            cell: (17, 10),
            issued: true
        }
    );
    let book = teams.rallies.as_mut().unwrap();
    book.alternate(2, Some((33, 17)));
    teams.tick(&mut b, &mut locals);
    assert_eq!(
        teams.groups[&group].phase,
        Phase::Gathering {
            cell: (17, 10),
            issued: true
        }
    );
    teams.rallies.as_mut().unwrap().treaty(1, 2, true);
    assert_eq!(teams.rally_cell(&mut b, SIDE_ENEMY, &[1], true), None);
    teams.detach(&[1]);
    teams.tick(&mut b, &mut locals);
    assert!(!teams.groups.contains_key(&group));
}

#[test]
fn aggressive_waypoint_counts_contacts_without_retargeting_the_squad() {
    use rera21_sim::battle::UnitAbilityBind;
    for (flag, suicide, opportunity, expected) in [
        ("yes", "yes", true, true),
        ("no", "yes", true, false),
        ("yes", "no", false, true),
        ("yes", "yes", false, false),
        ("no", "no", false, false),
    ] {
        let mut teams = Teams::new(&sections(&[
            ("Waypoints", &[("0", "5018"), ("1", "5025")]),
            ("ScriptTypes", &[("0", "route")]),
            ("route", &[("0", "3,0"), ("1", "3,1"), ("2", "5,60")]),
            ("TeamTypes", &[("0", "squad")]),
            (
                "squad",
                &[
                    ("Script", "route"),
                    ("Aggressive", flag),
                    ("Suicide", suicide),
                ],
            ),
        ]));
        let group = teams.start("squad", SIDE_ENEMY);
        teams.attach(group, 1);
        let mut b = campaign_battle(vec![
            unit(1, SIDE_ENEMY, KIND_TANK, 3, 5),
            unit(2, SIDE_PLAYER, KIND_BASE, 4, 7),
        ]);
        assert!(b.configure_abilities(
            1,
            UnitAbilityBind {
                opportunity_fire: opportunity,
                ..Default::default()
            }
        ));
        // An idle guard can lock a target even without a moving weapon.
        // Expose the enemy only after dispatch to isolate moving searches.
        b.configure_mission_houses(Some(0), []);
        b.assign_mission_house(1, 1);
        b.assign_mission_house(2, 0);
        b.set_house_alliance(1, 0, true);
        for _ in 0..60 {
            b.tick();
        }
        let mut locals = HashMap::new();
        teams.tick(&mut b, &mut locals);
        assert_eq!(teams.groups[&group].index, 0);
        assert!(!b.script_waypoint_contact(SIDE_ENEMY, 1, false));
        b.set_house_alliance(1, 0, false);
        b.tick();
        for _ in 0..10 {
            teams.tick(&mut b, &mut locals);
            if teams.groups[&group].index > 0 {
                break;
            }
            b.tick();
        }
        assert_eq!(
            teams.groups[&group].index,
            usize::from(expected),
            "aggressive={flag} suicide={suicide} opportunity={opportunity}"
        );
        if expected {
            assert!(!b.order_idle(1));
            b.tick();
            teams.tick(&mut b, &mut locals);
            assert_eq!(teams.groups[&group].index, 2);
        }
    }
}

#[test]
fn waypoint_reply_is_local_to_the_hit_member_and_resumes_after_target_loss() {
    for (action, flag, reply) in [
        ("3,0", None, true),
        ("3,0", Some("no"), true),
        ("3,0", Some("yes"), false),
        ("16,0", None, true),
        ("16,0", Some("yes"), false),
    ] {
        let mut spec = vec![("Script", "route")];
        if let Some(value) = flag {
            spec.push(("Suicide", value));
        }
        let mut teams = Teams::new(&sections(&[
            ("Waypoints", &[("0", "5020")]),
            ("ScriptTypes", &[("0", "route")]),
            ("route", &[("0", action)]),
            ("TeamTypes", &[("0", "squad")]),
            ("squad", &spec),
        ]));
        let group = teams.start("squad", SIDE_ENEMY);
        teams.attach(group, 1);
        teams.attach(group, 2);
        let mut b = campaign_battle(vec![
            unit(1, SIDE_ENEMY, KIND_TANK, 3, 5),
            unit(2, SIDE_ENEMY, KIND_TANK, 3, 4),
            unit(3, SIDE_PLAYER, KIND_INFANTRY, 4, 6),
        ]);
        let mut locals = HashMap::new();
        if action == "16,0" {
            // Isolate the individual response between leader scans.
            teams.patrol_scan = 120;
            b.tick();
        }
        teams.tick(&mut b, &mut locals);
        b.script_attack(SIDE_PLAYER, &[3], 1);
        let mut hit = false;
        for _ in 0..30 {
            b.tick();
            teams.tick(&mut b, &mut locals);
            if b.settled_wounds().iter().any(|r| r.0 == 1 && r.3 == 3) {
                hit = true;
                break;
            }
        }
        assert!(hit);
        assert_eq!(b.ai_team_attacking(SIDE_ENEMY, 1, 3), reply);
        assert!(!b.ai_team_attacking(SIDE_ENEMY, 2, 3));
        b.script_delete(SIDE_PLAYER, &[3]);
        for _ in 0..240 {
            b.tick();
            teams.tick(&mut b, &mut locals);
        }
        assert!(b.units().iter().take(2).all(|u| u.x >= 18));
    }
}

#[test]
fn aggressive_patrol_retains_a_local_reply_when_the_leader_finds_another_target() {
    for engage in [false, true] {
        let mut teams = Teams::new(&sections(&[
            ("Waypoints", &[("0", "8020")]),
            ("ScriptTypes", &[("0", "route")]),
            ("route", &[("0", "16,0")]),
            ("TeamTypes", &[("0", "squad")]),
            (
                "squad",
                &[
                    ("Script", "route"),
                    ("Aggressive", if engage { "yes" } else { "no" }),
                ],
            ),
        ]));
        let group = teams.start("squad", SIDE_ENEMY);
        teams.attach(group, 1);
        teams.attach(group, 2);
        let mut b = campaign_battle(vec![
            unit(1, SIDE_ENEMY, KIND_TANK, 3, 8),
            unit(2, SIDE_ENEMY, KIND_TANK, 3, 24),
            unit(3, SIDE_ALLY, KIND_BASE, 3, 7),
            unit(4, SIDE_ALLY, KIND_BASE, 3, 23),
        ]);
        b.configure_mission_houses(Some(0), []);
        for (id, house) in [(1, 1), (2, 1), (3, 2), (4, 2)] {
            b.assign_mission_house(id, house);
        }
        b.script_move(SIDE_ENEMY, &[1, 2], 20, 8);
        assert!(b.script_answer_fire(SIDE_ENEMY, 1, 3, SIDE_ALLY, engage));
        teams.tick(&mut b, &mut HashMap::new());
        assert!(matches!(
            teams.groups[&group].phase,
            Phase::Patrolling {
                contact: Some(4),
                ..
            }
        ));
        assert!(b.ai_team_attacking(SIDE_ENEMY, 2, 4));
        assert!(b.ai_team_attacking(SIDE_ENEMY, 1, if engage { 3 } else { 4 }));
        b.scenario_destroy(&[3]);
        assert!(!b.script_patrol_reply(1));
        assert!(b.ai_team_attacking(SIDE_ENEMY, 2, 4));
    }
}
