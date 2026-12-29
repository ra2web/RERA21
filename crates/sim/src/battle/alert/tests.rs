use super::super::{
    KIND_BASE, KIND_INFANTRY, MOBILITY_FLY, Order, SIDE_ALLY, SIDE_ENEMY, SIDE_PLAYER, Unit,
    UnitSpec, default_hp,
};
use crate::battle::Battle;
use alloc::vec;
use alloc::vec::Vec;

fn u(id: u32, side: u8, kind: u8, x: i32, y: i32) -> Unit {
    Unit {
        id,
        side,
        x,
        y,
        hp: default_hp(kind),
        kind,
    }
}

fn open_map(w: i32, h: i32) -> Vec<bool> {
    vec![false; (w as usize).saturating_mul(h as usize)]
}

fn gun(range_cells: i32, damage: i32) -> UnitSpec {
    UnitSpec {
        max_hp: 100,
        targets: 1,
        range_256: range_cells.saturating_mul(256),
        damage,
        rof: 8,
        speed: 5,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    }
}

#[test]
fn a_hunter_rearms_after_its_search_and_before_the_next_object() {
    use crate::battle::KIND_TANK;
    let mut b = Battle::new(
        9,
        9,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 4),
            u(2, SIDE_ENEMY, KIND_TANK, 2, 4),
        ],
        open_map(9, 9),
    );
    b.seed_scenario(3);
    assert!(b.configure(1, gun(4, 10)));
    b.agents[0].hunting = true;
    b.tick = 1;
    b.prepare_targeting_index();
    let mut stream = b.scenario_rng.clone();
    stream.range(0..=2); // Target search
    stream.range(0..=2); // Mission interval
    let reload = 8 + stream.range(0..=2) as u16;
    b.visit_mobile_mission(0, &|_, _, _| true);
    assert_eq!(b.agents[0].cooldown, reload);
    assert_eq!(b.shots().len(), 1);
    assert_eq!(b.scenario_rng, stream);
    b.resolve_combat();
    assert_eq!(b.shots().len(), 1);
}

#[test]
fn hunt_compares_world_distance_and_opposing_armour_effect_even_for_air_defence() {
    use crate::battle::{KIND_TANK, ThreatGlobals};
    let mut b = Battle::new(
        18,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 2),
            u(2, SIDE_ENEMY, KIND_TANK, 11, 2),
            u(3, SIDE_ENEMY, KIND_TANK, 11, 3),
        ],
        open_map(18, 8),
    );
    assert!(b.configure(1, gun(6, 5)));
    let mut anti_air = gun(5, 20);
    anti_air.targets = 2;
    assert!(b.configure(2, anti_air));
    assert!(!b.can_engage_target(1, 0));
    assert_eq!(b.hunt_nearest_foe(0), Some(2));
    // The second target is twelve world units farther. Equal scores
    // retain the first eligible contact, irrespective of the cell ring.
    for (weight, expected) in [(-120, 2), (-130, 3)] {
        b.abilities.globals.threat = ThreatGlobals {
            target_effectiveness_q16: weight * 65536,
            target_distance_q16: -10 * 65536,
            ..Default::default()
        };
        assert_eq!(b.hunt_nearest_foe(0), Some(expected));
    }
    anti_air.verses[0] = 0;
    assert!(b.configure(2, anti_air));
    assert_eq!(b.hunt_nearest_foe(0), Some(2));
}

#[test]
fn berserk_hunt_scores_both_weapons_and_keeps_only_an_eligible_contact() {
    use crate::battle::{KIND_TANK, ThreatGlobals};
    let mut b = Battle::new(
        9,
        9,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 4),
            u(2, SIDE_ENEMY, KIND_TANK, 4, 4),
            u(3, SIDE_ENEMY, KIND_TANK, 4, 5),
            u(4, SIDE_ENEMY, KIND_TANK, 5, 4),
        ],
        open_map(9, 9),
    );
    for id in 1..=4 {
        let mut spec = gun(5, 6);
        if id == 4 {
            spec.verses = [100; 11];
        }
        assert!(b.configure(id, spec));
    }
    b.abilities.globals.threat = ThreatGlobals {
        target_effectiveness_q16: -200 * 65536,
        target_distance_q16: -10 * 65536,
        ..Default::default()
    };
    assert_eq!(b.hunt_nearest_foe(1), Some(1));
    assert!(b.status_berserk_start(1, 100));
    assert_eq!(b.hunt_nearest_foe(1), Some(4));
    b.tick += 1;
    b.update_maneuvers(&|_, _, _| true);
    assert_eq!(b.agents[1].order, Order::Attack { target: 4 });
    b.agents[2].order = Order::Attack { target: 2 };
    assert_eq!(b.hunt_nearest_foe(1), Some(3));
    b.tick = b.agents[1].scan.visit;
    b.update_maneuvers(&|_, _, _| true);
    assert_eq!(b.agents[1].order, Order::Attack { target: 4 });
    b.abilities.rows[3].berserk_friendly = true;
    b.tick = b.agents[1].scan.visit;
    b.update_maneuvers(&|_, _, _| true);
    assert_eq!(b.agents[1].order, Order::Attack { target: 3 });
}

#[test]
fn recovering_skirmish_hunter_drops_friendly_contact_and_seeks_a_hostile_seat() {
    use crate::battle::KIND_TANK;
    for kind in [KIND_TANK, KIND_INFANTRY] {
        let mut b = Battle::new(
            7,
            3,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
                u(2, SIDE_ENEMY, KIND_TANK, 4, 1),
                u(3, 4, kind, 5, 1),
            ],
            open_map(7, 3),
        );
        assert!(b.set_skirmish_seats([
            (SIDE_PLAYER, 1, false),
            (SIDE_ENEMY, 2, false),
            (4, 2, true)
        ]));
        for id in 1..=3 {
            assert!(b.configure(id, gun(5, 6)));
        }
        assert!(b.status_berserk_start(2, 1));
        b.agents[2].order = Order::Attack { target: 2 };
        b.tick += 1;
        b.tick_status();
        assert!(!b.is_berserk(3));
        assert!(b.timed_ground_hunter(2));
        b.update_maneuvers(&|_, _, _| true);
        assert_eq!(b.agents[2].order, Order::Attack { target: 1 });
        assert!(b.agents[2].scan.visit > b.tick);
    }
}

#[test]
fn skirmish_sleep_keeps_parked_targets_stationary_but_vulnerable() {
    use crate::battle::{KIND_TANK, SIDE_NEUTRAL};
    let mut b = Battle::new(
        10,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_NEUTRAL, KIND_TANK, 1, 0),
            u(3, SIDE_ENEMY, KIND_TANK, 9, 0),
        ],
        open_map(10, 1),
    );
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
    b.scenario_sleep(&[1, 2, 3]);
    assert!(!b.agents[0].sleeping && b.agents[1].sleeping && !b.agents[2].sleeping);
    let hp = b.units[1].hp;
    assert_eq!(b.order_force_attack(&[1], 2, false), 1);
    b.tick();
    assert!(b.units[1].hp > 0 && b.units[1].hp < hp);
    assert_eq!(b.agents[1].order, Order::Idle);
    assert!(b.agents[1].sleeping && !b.agents[1].retaliate);
    assert_eq!((b.units[1].x, b.units[1].y), (1, 0));
    assert_eq!(b.winner(), None);
}

#[test]
fn sleep_wake_only_marked_and_campaign_gated() {
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, SIDE_ENEMY, KIND_BASE, 4, 0),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 6, 0),
        ],
        open_map(8, 1),
    );
    b.scenario_sleep(&[1, 2, 3]);
    assert!(!b.agents[b.index_of(1).unwrap()].sleeping);
    b.set_campaign(true);
    b.scenario_sleep(&[1, 2, 3, 4]);
    assert!(b.agents[b.index_of(1).unwrap()].sleeping);
    assert!(b.agents[b.index_of(2).unwrap()].sleeping);
    assert!(
        !b.agents[b.index_of(3).unwrap()].sleeping,
        "buildings ignore sleep"
    );
    assert!(b.agents[b.index_of(4).unwrap()].sleeping);

    // Wake only clears marked sleepers; active unit 4 stays sleeping until listed
    // while non-sleeper stays untouched when woken without the flag.
    let i2 = b.index_of(2).unwrap();
    b.agents[i2].sleeping = false;
    b.agents[i2].order = Order::Attack { target: 4 };
    b.scenario_wake(&[1, 2]);
    assert!(!b.agents[b.index_of(1).unwrap()].sleeping);
    assert!(
        matches!(
            b.agents[b.index_of(2).unwrap()].order,
            Order::Attack { target: 4 }
        ),
        "wake must not rewrite active non-sleepers"
    );
    assert!(b.agents[b.index_of(4).unwrap()].sleeping);
    b.scenario_wake(&[4]);
    assert!(!b.agents[b.index_of(4).unwrap()].sleeping);

    b.end_campaign(SIDE_PLAYER);
    b.scenario_sleep(&[1]);
    assert!(!b.agents[b.index_of(1).unwrap()].sleeping);
}

#[test]
fn hunt_nearest_engageable_skips_worker_ally_and_invalid_weapon() {
    let mut b = Battle::new(
        16,
        1,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            u(3, SIDE_ALLY, KIND_INFANTRY, 2, 0),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 3, 0),
            u(5, SIDE_PLAYER, KIND_INFANTRY, 10, 0),
            u(6, SIDE_PLAYER, KIND_INFANTRY, 4, 0),
        ],
        open_map(16, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, gun(5, 12)));
    assert!(b.configure(2, gun(5, 12)));
    assert!(b.configure(3, gun(5, 12)));
    assert!(b.configure(4, gun(5, 12)));
    assert!(b.configure(5, gun(5, 12)));
    // Ground-only gun: flyer 6 is illegal; land 4 is farther but valid.
    assert!(b.set_mobility(6, MOBILITY_FLY));
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 100,
            targets: 1,
            range_256: 12 * 256,
            damage: 12,
            rof: 8,
            speed: 5,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        },
    ));
    b.set_worker(2, true);

    b.scenario_hunt(&[1, 2, 3]);
    let a1 = &b.agents[b.index_of(1).unwrap()];
    assert!(a1.hunting);
    assert!(matches!(a1.order, Order::Attack { target: 4 }));
    assert!(
        !b.agents[b.index_of(2).unwrap()].hunting,
        "workers skip hunt"
    );
    assert!(
        !b.agents[b.index_of(3).unwrap()].hunting,
        "side2 must not hunt"
    );

    // Equal distance: smaller id wins (player 4 and a twin at same cell is N/A;
    // place two foes same dist via different axes).
    let mut tie = Battle::new(
        5,
        5,
        vec![
            u(10, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
            u(20, SIDE_PLAYER, KIND_INFANTRY, 2, 0),
            u(7, SIDE_PLAYER, KIND_INFANTRY, 0, 2),
        ],
        open_map(5, 5),
    );
    tie.set_campaign(true);
    assert!(tie.configure(10, gun(8, 10)));
    assert!(tie.configure(20, gun(8, 10)));
    assert!(tie.configure(7, gun(8, 10)));
    tie.scenario_hunt(&[10]);
    assert!(matches!(
        tie.agents[tie.index_of(10).unwrap()].order,
        Order::Attack { target: 7 }
    ));
}

#[test]
fn hunt_compares_foundation_centers_before_breaking_ties() {
    use crate::battle::KIND_TANK;
    for (upper, lower) in [(2, 3), (3, 2)] {
        // The two sites share a cell ring. Their centers are at 2.5 and
        // 5.5, so only the hunter in row 4 has a tie.
        for (row, expected) in [(3, upper), (4, 2), (5, lower)] {
            let mut b = Battle::new(
                16,
                9,
                vec![
                    u(1, SIDE_ENEMY, KIND_TANK, 1, row),
                    u(upper, SIDE_PLAYER, KIND_BASE, 12, 2),
                    u(lower, SIDE_PLAYER, KIND_BASE, 12, 5),
                ],
                open_map(16, 9),
            );
            b.set_campaign(true);
            assert!(b.configure(1, gun(14, 10)));
            assert!(b.reserve_structure(upper, 2, 2));
            assert!(b.reserve_structure(lower, 2, 2));
            b.scenario_hunt(&[1]);
            assert_eq!(b.agents[0].order, Order::Attack { target: expected });
            let other = if expected == lower { upper } else { lower };
            b.agents[0].order = Order::Attack { target: other };
            b.visit_hunt(0);
            assert_eq!(b.agents[0].order, Order::Attack { target: other });
            let ti = b.index_of(other).unwrap();
            b.units[ti].hp = 0;
            b.tick = b.agents[0].scan.visit;
            b.visit_hunt(0);
            assert_eq!(b.agents[0].order, Order::Attack { target: expected });
        }
    }
}

#[test]
fn hunt_reacquires_after_target_loss_on_stagger() {
    let mut b = Battle::new(
        12,
        1,
        vec![
            u(15, SIDE_ENEMY, KIND_INFANTRY, 0, 0),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 2, 0),
            u(8, SIDE_PLAYER, KIND_INFANTRY, 9, 0),
        ],
        open_map(12, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(15, gun(4, 20)));
    assert!(b.configure(2, gun(4, 20)));
    assert!(b.configure(8, gun(4, 20)));
    b.scenario_hunt(&[15]);
    assert!(matches!(
        b.agents[b.index_of(15).unwrap()].order,
        Order::Attack { target: 2 }
    ));

    // Simulate quarry death → idle; retry only when tick ≡ id (mod 15).
    let hi = b.index_of(15).unwrap();
    b.agents[hi].order = Order::Idle;
    let ti = b.index_of(2).unwrap();
    b.units[ti].hp = 0;
    b.tick = 1;
    b.tick_hunters(&|_, _, _| true);
    assert!(
        b.order_idle(15),
        "off-cadence idle must not rescan every tick"
    );
    b.tick = 15; // 15 % 15 == 15 % 15
    b.tick_hunters(&|_, _, _| true);
    assert!(matches!(
        b.agents[b.index_of(15).unwrap()].order,
        Order::Attack { target: 8 }
    ));
}

#[test]
fn hunt_ignored_outside_campaign() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 0, 0),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 3, 0),
        ],
        open_map(6, 1),
    );
    assert!(b.configure(1, gun(5, 10)));
    b.scenario_hunt(&[1]);
    assert!(!b.agents[b.index_of(1).unwrap()].hunting);
    assert!(b.order_idle(1));
}

#[test]
fn house_hunt_reports_only_the_workers_leaving_their_jobs() {
    use crate::battle::KIND_TANK;
    let mut b = Battle::new(
        10,
        4,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 2, 1),
            u(3, SIDE_ENEMY, KIND_TANK, 3, 1),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 8, 1),
        ],
        open_map(10, 4),
    );
    b.set_campaign(true);
    for i in [1, 2, 4] {
        assert!(b.configure(i, gun(3, 5)));
    }
    assert!(b.configure(
        3,
        UnitSpec {
            targets: 0,
            ..gun(0, 0)
        }
    ));
    b.set_worker(2, true);
    b.set_worker(3, true);
    assert_eq!(b.scenario_hunt(&[3, 1, 2, 2]), &[2]);
    assert!(b.agents[0].hunting && b.agents[1].hunting);
    let hunting = b.sync_stamp();
    b.agents[1].hunting = false;
    assert_ne!(b.sync_stamp(), hunting);
    assert!(!b.agents[2].hunting);
}
