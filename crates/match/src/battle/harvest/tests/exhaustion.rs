use super::*;

struct Scene {
    h: Harvest,
    b: Battle,
    rules: Rules,
    meta: HashMap<u32, UnitMeta>,
}

impl Scene {
    fn new(name: &str, side: u8, x: i32, y: i32) -> Self {
        Self::with_rules(name, side, x, y, profile_rules("12"))
    }

    fn with_rules(name: &str, side: u8, x: i32, y: i32, rules: Rules) -> Self {
        let meta = HashMap::from([meta_entry(1, name), meta_entry(2, "GAREFN")]);
        let mut b = open_battle(vec![
            Unit {
                id: 1,
                side,
                x,
                y,
                hp: 100,
                kind: KIND_TANK,
            },
            Unit {
                id: 2,
                side,
                x: 2,
                y: 2,
                hp: 1000,
                kind: KIND_BASE,
            },
        ]);
        b.set_campaign(true);
        assert!(b.reserve_starting_site_with_bib(2, 4, 3, true));
        assert!(b.set_refinery_access(2, true));
        let mut h = Harvest::default();
        h.bind_player_miners(&mut b, &rules, &meta, &[]);
        h.start_harvesting(&mut b, &rules, &meta, &[1]);
        Self { h, b, rules, meta }
    }

    fn advance(&mut self, end: u32, shortage: bool) {
        while self.b.tick_count() < end {
            self.h
                .dispatch_harvest_routes(&mut self.b, &self.rules, &self.meta, None, |_, _| {
                    shortage
                });
            self.b.tick();
            self.h.visit_missions(&mut self.b, &self.rules, &self.meta);
            self.h.tick(&mut self.b, &self.rules, &self.meta);
        }
    }
}

#[test]
fn unsuccessful_search_leaves_on_the_next_harvest_visit_even_without_a_peer() {
    let mut s = Scene::new("HARV", SIDE_PLAYER, 5, 3);
    s.advance(1, false);
    assert_eq!(s.h.miners[&1].clock, WorkClock::Exhausted(106));
    s.advance(105, false);
    assert!(!s.b.worker_order_active(1));
    s.advance(106, false);
    assert!(matches!(
        s.h.miners[&1].clock,
        WorkClock::LeavingRefinery(_)
    ));
    assert!(s.b.worker_order_active(1));
    s.advance(450, false);
    assert_eq!(s.h.miners[&1].phase, Phase::Stationed);
    assert_ne!((s.b.units()[0].x, s.b.units()[0].y), (5, 3));
    assert_eq!(s.b.credits(), 1000);
}

#[test]
fn empty_search_releases_the_whole_bib_but_not_the_queue_or_the_surrounding_cells() {
    let sections: Sections = serde_json::from_value(serde_json::json!({
        "VehicleTypes": [["0", "CMIN"]],
        "BuildingTypes": [["0", "GAREFN"]],
        "CMIN": [["Strength", "1000"], ["Harvester", "yes"], ["Teleporter", "yes"], ["Storage", "3"]],
        "GAREFN": [["Strength", "1000"], ["Refinery", "yes"], ["Bib", "yes"]]
    }))
    .unwrap();
    for (x, y, leaves) in [
        (5, 2, true),
        (5, 4, true),
        (5, 1, false),
        (5, 5, false),
        (6, 3, false),
    ] {
        let mut s = Scene::with_rules("CMIN", SIDE_PLAYER, x, y, Rules::new(&sections));
        s.advance(105, false);
        assert_eq!(s.h.miners[&1].clock, WorkClock::Exhausted(106));
        s.advance(106, false);
        assert_eq!(s.b.worker_order_active(1), leaves, "cell ({x}, {y})");
        if leaves {
            s.advance(450, false);
            assert_ne!((s.b.units()[0].x, s.b.units()[0].y), (x, y));
        }
        assert_eq!(s.b.credits(), 1000);
    }
}

#[test]
fn explicit_stop_and_dock_loss_invalidate_the_pending_departure() {
    for stop in [true, false] {
        let mut s = Scene::new("HARV", SIDE_PLAYER, 5, 3);
        s.advance(105, false);
        if stop {
            s.h.stop(&mut s.b, &[1], s.rules.general.guard_ground_ticks);
        } else {
            assert!(s.b.remove_structure(2));
        }
        s.advance(220, false);
        assert_eq!((s.b.units()[0].x, s.b.units()[0].y), (5, 3));
        assert!(!s.b.worker_order_active(1));
    }
}

#[test]
fn ownership_change_checks_remaining_docks_before_clearing_the_current_refinery() {
    for spare in [false, true] {
        let mut s = Scene::new("HARV", SIDE_PLAYER, 5, 3);
        s.b.configure_mission_houses(Some(0), []);
        s.b.assign_mission_house(1, 0);
        s.b.assign_mission_house(2, 0);
        if spare {
            let second = Unit {
                id: 3,
                y: 7,
                ..s.b.units()[1]
            };
            assert!(s.b.reinforce(second));
            assert!(s.b.reserve_starting_site_with_bib(3, 4, 3, true));
            assert!(s.b.set_refinery_access(3, true));
            s.b.assign_mission_house(3, 0);
            insert_meta(&mut s.meta, 3, "GAREFN");
        }
        s.advance(105, false);
        assert_eq!(s.h.miners[&1].clock, WorkClock::Exhausted(106));
        s.b.assign_mission_house(2, 1);
        s.advance(106, false);
        assert_eq!(s.b.worker_order_active(1), spare);
        assert_eq!(s.b.credits(), 1000);
    }
}

#[test]
fn guard_resumption_depends_on_owner_dock_proximity_and_teleporter() {
    for (name, side, x, shortage, resumes) in [
        ("HARV", SIDE_PLAYER, 6, false, false),
        ("CMIN", SIDE_PLAYER, 6, false, true),
        ("CMIN", SIDE_PLAYER, 8, false, false),
        ("HARV", SIDE_ENEMY, 8, true, false),
        ("HARV", SIDE_ENEMY, 8, false, true),
    ] {
        let mut s = Scene::new(name, side, x, 3);
        s.advance(106, shortage);
        assert_eq!(s.h.miners[&1].phase, Phase::Stationed);
        s.h.set_map_ore(&[[9, 3, 2, 25]]);
        s.advance(108, shortage);
        assert_eq!(
            s.h.miners[&1].target_ore.is_some(),
            resumes,
            "{name} {side} {x} {shortage}"
        );
    }
}

#[test]
fn computer_arrival_starts_a_search_even_while_the_house_is_short_of_ore() {
    for truck in ["HARV", "CMIN"] {
        for found in [false, true] {
            let mut s = Scene::new(truck, SIDE_ENEMY, 5, 3);
            s.advance(106, true);
            let WorkClock::LeavingRefinery(goal) = s.h.miners[&1].clock else {
                panic!("worker must leave the refinery");
            };
            if found {
                s.h.set_map_ore(&[[9, 3, 2, 25]]);
            }
            let mut arrival = 106;
            while arrival < 450 && s.b.worker_order_active(1) {
                arrival += 1;
                s.advance(arrival, true);
            }
            assert_eq!((s.b.units()[0].x, s.b.units()[0].y), goal);
            assert_eq!(s.h.miners[&1].clock, WorkClock::Restart(arrival + 1));
            s.advance(arrival + 1, true);
            if found {
                assert_eq!(s.h.miners[&1].target_ore, Some((9, 3)));
            } else {
                assert_eq!(s.h.miners[&1].clock, WorkClock::Exhausted(arrival + 106));
                s.advance(arrival + 106, true);
                assert_eq!(s.h.miners[&1].phase, Phase::Stationed);
                s.h.set_map_ore(&[[9, 3, 2, 25]]);
                s.advance(arrival + 300, true);
                assert_eq!(s.h.miners[&1].phase, Phase::Stationed);
            }
        }
    }
}

#[test]
fn traffic_changes_the_route_without_restarting_the_harvest_wait() {
    for request in [2, 105] {
        let mut s = Scene::new("HARV", SIDE_ENEMY, 5, 3);
        let vehicle = crate::battle::techno_to_spec(s.rules.get("HARV").unwrap());
        assert!(s.b.configure(1, vehicle));
        assert!(s.b.configure_motion(1, 65));
        assert!(s.b.configure_locomotor(1, rera21_sim::battle::LocomotorKind::Drive));
        s.advance(request, true);
        s.h.request_berth(&mut s.b, 1, 2, request);
        assert!(s.b.worker_order_active(1));
        s.advance(105, true);
        assert!(matches!(
            s.h.miners[&1].clock,
            WorkClock::Yielding { due: 106, .. }
        ));
        assert_eq!(s.b.worker_order_active(1), request == 105);
        s.advance(106, true);
        if request == 105 {
            assert!(matches!(
                s.h.miners[&1].clock,
                WorkClock::LeavingRefinery(_)
            ));
        } else {
            assert_eq!(s.h.miners[&1].phase, Phase::Stationed);
        }
    }
}

#[test]
fn request_berth_leaves_a_post_unload_restart_in_place() {
    let mut s = Scene::new("HARV", SIDE_PLAYER, 5, 3);
    s.h.set_map_ore(&[[9, 3, 2, 25]]);
    let due = 20;
    s.h.miners.get_mut(&1).unwrap().clock = WorkClock::Restart(due);
    s.h.request_berth(&mut s.b, 1, 2, 5);
    assert_eq!(s.h.miners[&1].clock, WorkClock::Restart(due));
    assert_eq!((s.b.units()[0].x, s.b.units()[0].y), (5, 3));
    assert!(!s.b.worker_order_active(1));
    s.advance(due, false);
    assert_eq!(s.h.miners[&1].target_ore, Some((9, 3)));
    assert_ne!(s.h.miners[&1].phase, Phase::Stationed);
}
