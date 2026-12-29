use super::super::{CampaignEvent, KIND_TANK, MOBILITY_FLY, SIDE_ALLY, Unit, default_hp};
use super::*;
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
    vec![false; (w * h) as usize]
}

fn mark_engineer(b: &mut Battle, id: u32) {
    let i = b.index_of(id).unwrap();
    b.agents[i].special.engineer = true;
}

fn mark_capturable(b: &mut Battle, id: u32) {
    let i = b.index_of(id).unwrap();
    b.agents[i].special.capturable = true;
}

fn guarded_engineer(x: i32) -> Battle {
    use crate::battle::{LocomotorKind, UnitSpec, WeaponSpec};
    let mut b = Battle::new(
        18,
        18,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, x, 8),
            u(2, SIDE_PLAYER, KIND_BASE, 6, 6),
            u(3, SIDE_ENEMY, KIND_BASE, 15, 15),
        ],
        open_map(18, 18),
    );
    b.set_campaign(true);
    b.configure_mission_houses(Some(10), []);
    b.assign_mission_house(1, 20);
    b.assign_mission_house(2, 10);
    b.set_passive_search(27, None);
    b.set_ingress_ticks(14, 14);
    b.set_ground_move_ticks(14);
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    assert!(b.reserve_structure(2, 2, 2));
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 75,
            targets: 1,
            range_256: 384,
            damage: 1,
            rof: 20,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            secondary: Some(WeaponSpec {
                targets: 1,
                range_256: 5 * 256,
                damage: 1,
                rof: 0,
                verses: [1000; 11],
            }),
        }
    ));
    for id in [2, 3] {
        assert!(b.configure(
            id,
            UnitSpec {
                max_hp: 750,
                targets: 0,
                range_256: 0,
                damage: 0,
                rof: 0,
                speed: 0,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
    }
    assert!(b.configure_locomotor(1, LocomotorKind::Foot));
    assert!(b.configure_motion(1, 100));
    b.seed_infantry_spots(&[(1, 2)]);
    b.scenario_ground_guard(1, 26);
    b
}

#[test]
fn engineer_guard_scans_on_first_passive_deadline_and_leaves_without_claiming() {
    let mut b = guarded_engineer(7);
    let hp = b.units[1].hp;
    for _ in 0..45 {
        b.tick();
    }
    assert_eq!(b.agents[0].engineer_target, None);
    let start = b.surface_position(1).unwrap().0;
    b.tick();
    assert_eq!(b.agents[0].engineer_target, Some(2));
    assert_eq!(b.agents[0].scan.errand, Errand::Guard);
    assert_eq!(b.agents[0].ingress_visit, 0);
    assert_eq!(b.surface_position(1).unwrap().0, start);
    let arrival = b.agents[0].motion.walk_arrival;
    b.tick();
    assert_ne!(b.surface_position(1).unwrap().0, start);
    for _ in b.tick..arrival {
        b.tick();
    }
    assert_eq!(b.agents[0].engineer_target, None);
    assert_eq!(b.agents[0].scan.errand, Errand::Ordered);
    assert!(!b.on_shelter_footprint(0, 1));
    assert_eq!(b.mission_house(2), Some(10));
    assert_eq!(b.units[1].hp, hp);
}

#[test]
fn engineer_scanner_respects_range_alliances_and_player_control() {
    for (x, allied, human, expected) in [
        (11, false, false, Some(2)),
        (14, false, false, None),
        (11, true, false, None),
        (11, false, true, None),
    ] {
        let mut b = guarded_engineer(x);
        if allied {
            b.set_house_alliance(20, 10, true);
        }
        if human {
            b.units[0].side = SIDE_PLAYER;
            b.units[1].side = SIDE_ENEMY;
            b.assign_mission_house(1, 10);
            b.assign_mission_house(2, 20);
        }
        for _ in 0..46 {
            b.tick();
        }
        assert_eq!(b.agents[0].engineer_target, expected);
    }
}

#[test]
fn engineer_hunt_promotes_a_guard_stride_and_transfers_the_actual_house() {
    let mut b = guarded_engineer(7);
    for _ in 0..46 {
        b.tick();
    }
    let arrival = b.agents[0].motion.walk_arrival;
    b.agents[0].hunting = true;
    b.agents[0].scan.visit = b.tick + 1;
    b.tick();
    assert_eq!(b.agents[0].motion.walk_arrival, arrival);
    assert!((14..=16).contains(&(b.agents[0].ingress_visit - b.tick)));
    assert_eq!(b.agents[0].scan.errand, Errand::Ordered);
    assert_eq!(b.agents[0].engineer_target, Some(2));
    assert_eq!(b.mission_house(2), Some(10));
    for _ in b.tick..arrival {
        b.tick();
    }
    assert_eq!(b.mission_house(2), Some(20));
    assert_eq!(b.units[b.index_of(2).unwrap()].side, SIDE_ENEMY);
    assert!(b.index_of(1).is_none());
    assert!(
        b.campaign_events()
            .contains(&CampaignEvent::OwnerChanged { id: 2 })
    );
}

#[test]
fn house_hunt_sends_engineers_past_their_guard_range_to_capture() {
    let mut b = guarded_engineer(14);
    assert!(b.scenario_hunt(&[1]).is_empty());
    b.tick();
    assert_eq!(b.agents[0].engineer_target, Some(2));
    for _ in 0..250 {
        if b.index_of(1).is_none() {
            break;
        }
        b.tick();
    }
    assert_eq!(b.mission_house(2), Some(20));
}

#[test]
fn a_captured_engineer_can_hunt_for_the_controlling_house() {
    let mut b = guarded_engineer(14);
    b.assign_mission_house(3, 20);
    b.units[0].side = SIDE_PLAYER;
    b.assign_mission_house(1, 10);
    b.transfer_control(3, SIDE_ENEMY, Some(20), 1, 0);
    assert!(b.is_controlled(1));
    b.hunt_after_control(1);
    b.tick();
    assert_eq!(b.agents[0].engineer_target, Some(2));
    assert!(!b.is_player_engineer(1));
    for _ in 0..250 {
        if b.index_of(1).is_none() {
            break;
        }
        b.tick();
    }
    assert_eq!(b.mission_house(2), Some(20));
    assert!(b.index_of(1).is_none());
    assert!(!b.is_controlled(1));
}

#[test]
fn a_temporary_engineer_captures_for_the_current_house_unless_released() {
    for release in [false, true] {
        let mut b = Battle::new(
            8,
            6,
            vec![
                u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
                u(2, SIDE_ENEMY, KIND_BASE, 2, 1),
                u(3, SIDE_PLAYER, KIND_INFANTRY, 1, 4),
            ],
            open_map(8, 6),
        );
        mark_engineer(&mut b, 1);
        mark_capturable(&mut b, 2);
        b.transfer_control(3, SIDE_PLAYER, None, 1, 0);
        assert_eq!(b.engineer_target(1, 2), Some(true));
        assert!(b.capture(1, 2));
        if release {
            b.release_controlled_target(1);
            assert_eq!(b.agents[0].engineer_target, None);
            assert_eq!(b.engineer_target(1, 2), None);
        }
        b.tick_engineers();
        b.release_lost_control();
        assert_eq!(b.units[0].hp > 0, release);
        assert_eq!(
            b.units[1].side,
            if release { SIDE_ENEMY } else { SIDE_PLAYER }
        );
        assert!(!b.is_controlled(1));
    }
}

#[test]
fn released_engineer_hunts_beyond_guard_range_without_firing_a_weapon() {
    let mut b = guarded_engineer(14);
    b.hunt_after_control(1);
    assert!(b.agents[0].hunting);
    assert_eq!(b.agents[0].scan.visit, b.tick + 1);
    b.tick();
    assert_eq!(b.agents[0].engineer_target, Some(2));
    assert_eq!(b.agents[0].scan.errand, Errand::Ordered);
    assert!(b.shots().is_empty());
}

#[test]
fn engineer_hunt_seeks_a_capturable_foundation_beyond_passive_scanner_reach() {
    let mut b = guarded_engineer(14);
    b.agents[0].hunting = true;
    b.tick();
    let due = b.agents[0].ingress_visit;
    assert!((14..=16).contains(&(due - b.tick)));
    b.tick();
    assert_eq!(b.agents[0].ingress_visit, due);
    assert_eq!(b.agents[0].engineer_target, Some(2));
    assert_eq!(b.agents[0].scan.errand, Errand::Ordered);
    assert!(!b.agents[0].hunting);
}

/// What is left of a scripted engineer and of the building it was sent to.
fn scripted_visit(prepare: impl Fn(&mut Battle)) -> (bool, i32, Option<u32>) {
    let mut b = guarded_engineer(9);
    b.units[1].hp = 300;
    prepare(&mut b);
    for _ in 0..400 {
        b.script_engage_structure(SIDE_ENEMY, &[1], 2);
        b.tick();
    }
    let building = b.units[b.index_of(2).unwrap()];
    (b.index_of(1).is_some(), building.hp, b.mission_house(2))
}

#[test]
fn a_computer_ally_can_send_engineers_without_granting_player_control() {
    for repair in [false, true] {
        let mut b = guarded_engineer(9);
        b.set_house_alliance(20, 10, true);
        b.units[0].side = SIDE_ALLY;
        b.assign_mission_house(1, 20);
        b.units[1].side = if repair { SIDE_ALLY } else { SIDE_ENEMY };
        b.assign_mission_house(2, if repair { 20 } else { 30 });
        b.units[1].hp = 300;
        assert!(!b.capture(1, 2));
        assert!(!b.repair_building(1, 2));
        assert!(b.script_engage_structure(SIDE_ALLY, &[1], 2));
        for _ in 0..400 {
            b.tick();
            if b.index_of(1).is_none() {
                break;
            }
        }
        assert!(b.index_of(1).is_none());
        let building = b.units[b.index_of(2).unwrap()];
        assert_eq!(building.hp, if repair { 750 } else { 300 });
        assert_eq!(building.side, SIDE_ALLY);
        assert_eq!(b.mission_house(2), Some(20));
    }
}

#[test]
fn scripted_engineers_repair_friendly_and_civilian_buildings() {
    let full = 750;
    let own = |b: &mut Battle| {
        b.units[1].side = SIDE_ENEMY;
        b.assign_mission_house(2, 20);
    };
    let civilian = |b: &mut Battle| {
        b.units[1].side = SIDE_NEUTRAL;
        b.assign_mission_house(2, 30);
        assert!(b.configure_quarters(
            2,
            crate::battle::Quarters {
                capacity: 5,
                ..Default::default()
            }
        ));
    };
    // No building here is marked as repairable.
    assert_eq!(scripted_visit(own), (false, full, Some(20)));
    assert_eq!(
        scripted_visit(|b| b.set_house_alliance(20, 10, true)),
        (false, full, Some(10))
    );
    assert_eq!(scripted_visit(civilian), (false, full, Some(30)));
    // A civilian building without room for infantry is claimed.
    assert_eq!(
        scripted_visit(|b| {
            civilian(b);
            b.configure_quarters(2, Default::default());
        }),
        (false, 300, Some(20))
    );
    // The engineer leaves again if nothing is damaged.
    assert_eq!(
        scripted_visit(|b| {
            own(b);
            b.units[1].hp = full;
        }),
        (true, full, Some(20))
    );
    // It stays away from a hostile building that nobody can claim.
    assert_eq!(
        scripted_visit(|b| b.agents[1].special.capturable = false),
        (true, 300, Some(10))
    );
}

#[test]
fn an_engineer_waits_beside_an_intact_building_until_it_is_damaged() {
    let mut b = guarded_engineer(9);
    b.units[1].side = SIDE_ENEMY;
    b.assign_mission_house(2, 20);
    let mut visits = 0;
    let mut inside = false;
    assert!(b.script_engage_structure(SIDE_ENEMY, &[1], 2));
    assert!(b.recruit_mission(1, false) == Some(crate::battle::RecruitMission::Capture));
    for _ in 0..600 {
        assert!(b.script_engage_structure(SIDE_ENEMY, &[1], 2));
        b.tick();
        let now = b.on_shelter_footprint(0, 1);
        visits += u32::from(now && !inside);
        inside = now;
    }
    assert!(visits > 1 && b.index_of(1).is_some());
    b.units[1].hp = 749;
    for _ in 0..200 {
        b.script_engage_structure(SIDE_ENEMY, &[1], 2);
        b.tick();
    }
    assert_eq!((b.index_of(1), b.units[0].hp), (None, 750));
}

#[test]
fn a_second_engineer_walks_on_until_its_next_visit_after_a_capture() {
    for (due, repaired) in [(100, true), (2, false)] {
        let mut b = guarded_engineer(8);
        b.units[1].hp = 300;
        assert!(b.script_engage_structure(SIDE_ENEMY, &[1], 2));
        b.agents[0].ingress_visit = b.tick + due;
        // Another engineer of the same house claims the building.
        let mut rival = b.units[0];
        rival.id = 9;
        assert!(b.reinforce(rival));
        mark_engineer(&mut b, 9);
        b.assign_mission_house(9, 20);
        let (first, second) = (b.index_of(1).unwrap(), b.index_of(9).unwrap());
        let site = b.index_of(2).unwrap();
        b.apply_capture(second, site);
        assert_eq!(b.mission_house(2), Some(20));
        assert_eq!(b.agents[first].scan.errand, Errand::Lapsed);
        for _ in 0..99 {
            b.tick();
        }
        let hp = b.units[b.index_of(2).unwrap()].hp;
        assert_eq!((b.index_of(1).is_none(), hp == 750), (repaired, repaired));
        if let Some(i) = b.index_of(1) {
            assert_eq!(b.agents[i].engineer_target, None);
        }
    }
}

#[test]
fn sabotage_obeys_house_links_and_the_hut_can_restore_the_entire_span() {
    let mut b = Battle::new(
        10,
        7,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 3),
            u(2, SIDE_NEUTRAL, KIND_BASE, 2, 3),
        ],
        open_map(10, 7),
    );
    b.set_campaign(true);
    b.configure_c4(1, Some(3), false);
    b.configure_c4(2, None, true);
    assert!(b.configure_abilities(
        2,
        crate::battle::UnitAbilityBind {
            damage_immune: true,
            ..Default::default()
        }
    ));
    b.configure_quarters(
        2,
        crate::battle::Quarters {
            bridge_repair_hut: true,
            ..Default::default()
        },
    );
    let mut grid = crate::map::terrain::Grid::default();
    grid.resize(10, 7);
    for y in 0..7 {
        for x in 0..=3 {
            grid.get_mut(x, y).unwrap().z = 4;
        }
    }
    assert!(b.bind_terrain(grid));
    b.field_seed_bridges(&[(4, 3, 24, 0), (5, 3, 24, 0), (6, 3, 24, 0)], 1573);
    b.configure_bridge_damage(false, 1573);
    assert!(!b.can_demolish(1, 2));
    b.configure_bridge_damage(true, 1573);
    b.configure_mission_houses(Some(1), [(1, 2)]);
    b.assign_mission_house(1, 1);
    b.assign_mission_house(2, 2);
    assert!(!b.can_demolish(1, 2));
    b.set_house_alliance(1, 2, false);
    assert!(b.demolish(1, 2));
    let mut blasts = 0;
    for _ in 0..36 {
        b.tick();
        blasts += b
            .combat_visuals()
            .iter()
            .filter(|v| matches!(v.kind, crate::battle::CombatVisualKind::BridgeBlast))
            .count();
    }
    assert_eq!(blasts, 9);
    assert_eq!(b.units[b.index_of(2).unwrap()].hp, default_hp(KIND_BASE));
    assert!(!b.can_demolish(1, 2));
    assert!(b.field_bridge_repairable(2, 3));
    for x in 4..=6 {
        assert!(
            b.terrain_grid()
                .unwrap()
                .get(x, 3)
                .unwrap()
                .bridge_land
                .is_none()
        );
    }
    assert_eq!(b.field_repair_bridge(2, 3, 1573), 3);
    assert!(b.can_demolish(1, 2));
}

#[test]
fn engineer_walks_to_full_health_hut_and_repairs_only_its_broken_span() {
    use crate::map::terrain::Grid;
    let mut b = Battle::new(
        10,
        7,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 3),
            u(2, SIDE_NEUTRAL, KIND_BASE, 2, 3),
        ],
        open_map(10, 7),
    );
    b.set_campaign(true);
    mark_engineer(&mut b, 1);
    assert!(b.configure_quarters(
        2,
        crate::battle::Quarters {
            repairable: true,
            bridge_repair_hut: true,
            ..Default::default()
        }
    ));
    let mut grid = Grid::default();
    grid.resize(10, 7);
    for y in 0..7 {
        for x in 0..=3 {
            grid.get_mut(x, y).unwrap().z = 4;
        }
    }
    assert!(b.bind_terrain(grid));
    b.field_seed_bridges(&[(4, 3, 24, 0), (5, 3, 24, 0), (6, 3, 24, 0)], 1573);
    assert_eq!(b.engineer_target(1, 2), None);
    assert!(b.field_destroy_bridge_at(5, 2));
    assert_eq!(b.engineer_target(1, 2), Some(false));
    assert!(b.repair_building(1, 2));
    assert!(matches!(b.agents[0].order, Order::Move { .. }));
    assert!(!b.field_bridge_overlay(5, 3).unwrap().2);
    for _ in 0..32 {
        b.tick();
        if b.index_of(1).is_none() {
            break;
        }
    }
    assert!(b.index_of(1).is_none());
    let hut = b.units[b.index_of(2).unwrap()];
    assert_eq!((hut.side, hut.hp), (SIDE_NEUTRAL, default_hp(KIND_BASE)));
    assert!(!b.field_bridge_repairable(2, 3));
    assert!(b.field_bridge_pieces().iter().all(|p| p.hp == 1573));
    for y in 2..=4 {
        assert!(
            b.terrain_grid()
                .unwrap()
                .get(5, y)
                .unwrap()
                .bridge_land
                .is_some()
        );
    }
}

#[test]
fn a_scripted_engineer_is_used_up_at_the_hut_of_an_intact_bridge() {
    use crate::map::terrain::Grid;
    for broken in [true, false] {
        let mut b = Battle::new(
            9,
            7,
            vec![
                u(1, SIDE_ENEMY, KIND_INFANTRY, 0, 3),
                u(2, SIDE_NEUTRAL, KIND_BASE, 2, 3),
                u(3, SIDE_ENEMY, KIND_BASE, 8, 6),
            ],
            open_map(9, 7),
        );
        b.set_campaign(true);
        b.configure_mission_houses(Some(10), []);
        b.assign_mission_house(1, 20);
        mark_engineer(&mut b, 1);
        b.configure_quarters(
            2,
            crate::battle::Quarters {
                bridge_repair_hut: true,
                ..Default::default()
            },
        );
        let mut grid = Grid::default();
        grid.resize(9, 7);
        assert!(b.bind_terrain(grid));
        b.field_seed_bridges(&[(4, 3, 94, 1), (5, 3, 74, 1), (6, 3, 92, 1)], 1337);
        if broken {
            assert!(b.field_destroy_bridge_at(5, 3));
        }
        assert!(b.script_engage_structure(SIDE_ENEMY, &[1], 2));
        for _ in 0..60 {
            b.tick();
        }
        assert_eq!(b.index_of(1), None);
        assert!(!b.field_bridge_repairable(2, 3));
        assert_eq!(b.drain_radar_pulses().len(), usize::from(broken));
    }
}

#[test]
fn closed_gap_cancels_a_second_engineer_without_consuming_it() {
    use crate::map::terrain::Grid;
    let mut b = Battle::new(
        9,
        7,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 3),
            u(2, SIDE_NEUTRAL, KIND_BASE, 2, 3),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 1, 4),
        ],
        open_map(9, 7),
    );
    b.set_campaign(true);
    mark_engineer(&mut b, 1);
    mark_engineer(&mut b, 3);
    b.configure_quarters(
        2,
        crate::battle::Quarters {
            repairable: true,
            bridge_repair_hut: true,
            ..Default::default()
        },
    );
    let mut grid = Grid::default();
    grid.resize(9, 7);
    assert!(b.bind_terrain(grid));
    b.field_seed_bridges(&[(4, 3, 94, 1), (5, 3, 74, 1), (6, 3, 92, 1)], 1337);
    assert!(b.field_destroy_bridge_at(5, 3));
    assert!(b.repair_building(1, 2));
    assert!(b.repair_building(3, 2));
    assert!(b.drain_radar_pulses().is_empty());
    b.tick_engineers();
    assert_eq!(b.units[0].hp, 0);
    assert!(b.units[2].hp > 0);
    assert_eq!(b.agents[2].engineer_target, None);
    assert_eq!(b.engineer_target(3, 2), None);
    assert!(b.field_bridge_overlay(5, 3).unwrap().2);
    assert_eq!(
        b.drain_radar_pulses(),
        [crate::battle::RadarPulse {
            kind: crate::battle::RadarEventKind::BridgeRepaired,
            side: SIDE_PLAYER,
            x: 1,
            y: 3,
            source: (2, 3),
            tick: b.tick_count(),
        }]
    );
    b.tick_engineers();
    assert!(b.drain_radar_pulses().is_empty());
}

#[test]
fn hostile_hut_uses_span_state_for_service_and_immunity_for_weapon_orders() {
    use crate::battle::{MemberAction, Quarters, UnitAbilityBind};
    use crate::map::terrain::Grid;
    let mut b = Battle::new(
        9,
        7,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 3),
            u(2, SIDE_ENEMY, KIND_BASE, 2, 3),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 1, 4),
            u(4, SIDE_PLAYER, KIND_TANK, 0, 1),
        ],
        open_map(9, 7),
    );
    b.set_campaign(true);
    b.configure_mission_houses(Some(10), []);
    for id in [1, 3, 4] {
        b.assign_mission_house(id, 10);
    }
    b.assign_mission_house(2, 20);
    mark_engineer(&mut b, 1);
    mark_engineer(&mut b, 3);
    mark_capturable(&mut b, 2);
    assert!(b.configure_abilities(
        2,
        UnitAbilityBind {
            damage_immune: true,
            ..Default::default()
        }
    ));
    let hut = Quarters {
        repairable: true,
        bridge_repair_hut: true,
        ..Default::default()
    };
    assert!(b.configure_quarters(2, hut));
    let mut grid = Grid::default();
    grid.resize(9, 7);
    assert!(b.bind_terrain(grid));
    b.field_seed_bridges(&[(4, 3, 94, 1), (5, 3, 74, 1), (6, 3, 92, 1)], 1337);
    assert!(b.engineer_service_site(&[1], 2));
    assert_eq!(b.engineer_target(1, 2), None);
    assert!(!b.repair_building(1, 2));
    assert!(!b.capture(1, 2));
    assert_eq!(b.group_pointer(&[4, 1], 2), Some(MemberAction::NoEnter));
    assert!(b.field_destroy_bridge_at(5, 3));
    assert!(b.configure_quarters(
        2,
        Quarters {
            repairable: false,
            ..hut
        }
    ));
    assert_eq!(b.engineer_target(1, 2), None);
    assert!(b.configure_quarters(2, hut));
    assert_eq!(b.engineer_target(1, 2), Some(false));
    assert_eq!(b.group_pointer(&[4], 2), Some(MemberAction::Approach));
    assert!(!b.can_player_attack(&[4], 2));
    assert!(!b.can_force_attack(&[4], 2));
    for queued in [false, true] {
        assert_eq!(b.order_force_attack(&[4], 2, queued), 0);
        assert_eq!(b.order_attack(&[4], 2, queued), 0);
    }
    assert_eq!(b.group_pointer(&[4, 1, 3], 2), Some(MemberAction::Repair));
    assert_eq!(b.order_group_target(vec![4, 1, 3], 2), [1, 3, 4]);
    assert!(matches!(b.agents[3].order, Order::Move { .. }));
    b.tick_engineers();
    assert_eq!(b.units[0].hp, 0);
    assert!(b.units[2].hp > 0);
    assert_eq!(b.agents[2].engineer_target, None);
    assert_eq!(
        (b.units[1].side, b.units[1].hp),
        (SIDE_ENEMY, default_hp(KIND_BASE))
    );
    assert!(!b.field_bridge_repairable(2, 3));
    assert_eq!(b.drain_radar_pulses().len(), 1);
    assert!(b.field_destroy_bridge_at(5, 3));
    assert!(b.repair_building(3, 2));
    assert_eq!(b.order_stop(&[3]), 1);
    b.tick_engineers();
    assert!(b.units[2].hp > 0);
    assert!(b.field_bridge_repairable(2, 3));
    assert!(b.repair_building(3, 2));
    b.tick_engineers();
    assert_eq!(b.units[2].hp, 0);
    assert!(!b.field_bridge_repairable(2, 3));
}

#[test]
fn bridge_service_finishes_on_landing_and_a_stop_before_landing_spares_the_engineer() {
    use crate::battle::{LocomotorKind, Quarters, UnitSpec};
    use crate::map::terrain::Grid;
    let mut b = Battle::new(
        9,
        7,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 3),
            u(2, SIDE_ENEMY, KIND_BASE, 2, 3),
        ],
        open_map(9, 7),
    );
    b.set_campaign(true);
    mark_engineer(&mut b, 1);
    assert!(b.configure_quarters(
        2,
        Quarters {
            repairable: true,
            bridge_repair_hut: true,
            ..Default::default()
        }
    ));
    assert!(b.reserve_structure(2, 1, 1));
    // The generic base has a gun. This hut and its engineer are unarmed.
    let unarmed = UnitSpec {
        max_hp: default_hp(KIND_INFANTRY),
        targets: 0,
        range_256: 0,
        damage: 0,
        rof: 0,
        speed: 4,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    };
    assert!(b.configure(1, unarmed));
    assert!(b.configure(
        2,
        UnitSpec {
            max_hp: default_hp(KIND_BASE),
            speed: 0,
            ..unarmed
        }
    ));
    assert!(b.configure_locomotor(1, LocomotorKind::Foot));
    assert!(b.configure_motion(1, 100));
    let mut grid = Grid::default();
    grid.resize(9, 7);
    assert!(b.bind_terrain(grid));
    b.field_seed_bridges(&[(4, 3, 94, 1), (5, 3, 74, 1), (6, 3, 92, 1)], 1337);
    assert!(b.field_destroy_bridge_at(5, 3));
    assert!(b.repair_building(1, 2));
    b.tick();
    assert!(b.on_shelter_footprint(0, 1));
    assert_eq!(b.player_interaction_target(1), Some(2));
    assert!(b.field_bridge_repairable(2, 3));
    b.stop(&[1]);
    assert!(!b.on_shelter_footprint(0, 1));
    assert_eq!(b.player_interaction_target(1), None);
    assert!(b.field_bridge_repairable(2, 3));
    assert!(b.repair_building(1, 2));
    for _ in 0..128 {
        b.tick();
        if b.index_of(1).is_none() {
            break;
        }
    }
    assert!(b.campaign_events().contains(&CampaignEvent::Enter {
        target: 2,
        actor: 1
    }));
    assert!(
        b.campaign_events()
            .contains(&CampaignEvent::Consumed { id: 1 })
    );
    assert!(b.index_of(1).is_none());
    assert!(!b.field_bridge_repairable(2, 3));
    assert_eq!(b.drain_radar_pulses().len(), 1);
}

#[test]
fn scaled_capture_keeps_the_reservation_until_landing_and_releases_on_stop() {
    for interrupt in [false, true] {
        let mut b = Battle::new(
            10,
            10,
            vec![
                u(1, SIDE_PLAYER, KIND_INFANTRY, 6, 4),
                u(2, SIDE_NEUTRAL, KIND_BASE, 4, 4),
                u(3, SIDE_ENEMY, KIND_INFANTRY, 9, 9),
            ],
            open_map(10, 10),
        );
        mark_engineer(&mut b, 1);
        mark_capturable(&mut b, 2);
        assert!(b.reserve_structure(2, 2, 2));
        assert!(b.configure(
            1,
            super::super::UnitSpec {
                max_hp: 100,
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
        assert!(b.configure_motion(1, 100));
        assert!(b.capture(1, 2));
        b.tick();
        assert_eq!(b.player_interaction_target(1), Some(2));
        assert_eq!(b.units[b.index_of(2).unwrap()].side, SIDE_NEUTRAL);
        assert!(b.on_shelter_footprint(b.index_of(1).unwrap(), b.index_of(2).unwrap()));
        if interrupt {
            b.stop(&[1]);
            assert_eq!(b.player_interaction_target(1), None);
            assert!(!b.on_shelter_footprint(b.index_of(1).unwrap(), b.index_of(2).unwrap()));
        }
        for _ in 0..128 {
            b.tick();
        }
        assert_eq!(b.index_of(1).is_some(), interrupt);
        assert_eq!(
            b.units[b.index_of(2).unwrap()].side,
            if interrupt { SIDE_NEUTRAL } else { SIDE_PLAYER }
        );
    }
}

#[test]
fn adjacent_capture_consumes_engineer_and_flips_building() {
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 2, 1),
        ],
        open_map(6, 4),
    );
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    let building_hp = b.units().iter().find(|x| x.id == 2).unwrap().hp;

    assert!(b.capture(1, 2));
    assert_eq!(b.agents[b.index_of(1).unwrap()].engineer_target, Some(2));
    // Not consumed inside capture — only on the engineer tick.
    assert!(b.units().iter().any(|x| x.id == 1 && x.hp > 0));
    assert_eq!(
        b.units().iter().find(|x| x.id == 2).unwrap().side,
        SIDE_ENEMY
    );

    b.tick_engineers();
    assert!(
        b.units().iter().any(|x| x.id == 1 && x.hp <= 0),
        "engineer hp cleared for cull"
    );
    let building = b.units().iter().find(|x| x.id == 2).unwrap();
    assert_eq!(building.side, SIDE_PLAYER);
    assert_eq!(building.hp, building_hp);
    assert_eq!(building.kind, KIND_BASE);
    assert!(b.agents[b.index_of(1).unwrap()].engineer_target.is_none());
}

#[test]
fn distant_capture_sets_edge_move_without_remote_consume() {
    let mut b = Battle::new(
        10,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 6, 1),
        ],
        open_map(10, 4),
    );
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    assert!(b.capture(1, 2));
    let i = b.index_of(1).unwrap();
    assert!(matches!(b.agents[i].order, Order::Move { .. }));
    b.tick_engineers();
    assert!(
        b.units().iter().any(|x| x.id == 1 && x.hp > 0),
        "must not consume while not adjacent"
    );
    assert_eq!(
        b.units().iter().find(|x| x.id == 2).unwrap().side,
        SIDE_ENEMY
    );
}

#[test]
fn capture_rejects_invalid_pairs() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(3, SIDE_ENEMY, KIND_BASE, 2, 1),
            u(4, SIDE_ENEMY, KIND_BASE, 4, 1),
            u(5, SIDE_ENEMY, KIND_INFANTRY, 5, 1),
            u(6, SIDE_PLAYER, KIND_TANK, 6, 1),
            u(7, SIDE_ALLY, KIND_BASE, 7, 1),
            u(8, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        ],
        open_map(8, 4),
    );
    mark_engineer(&mut b, 1);
    mark_engineer(&mut b, 8);
    mark_capturable(&mut b, 3);
    mark_capturable(&mut b, 7);
    let fly = b.index_of(8).unwrap();
    b.agents[fly].mobility = MOBILITY_FLY;

    assert!(!b.capture(2, 3), "non-engineer infantry");
    assert!(!b.capture(1, 4), "building not capturable");
    assert!(!b.capture(1, 5), "infantry is not a building");
    assert!(!b.capture(6, 3), "tank cannot capture");
    assert!(!b.capture(1, 7), "ally building");
    assert!(!b.capture(8, 3), "flying engineer");
    assert!(!b.capture(1, 99), "missing target");
    assert!(!b.capture(99, 3), "missing engineer");

    // Dead engineer / building.
    let ei = b.index_of(1).unwrap();
    b.units[ei].hp = 0;
    assert!(!b.capture(1, 3));
    b.units[ei].hp = default_hp(KIND_INFANTRY);
    let bi = b.index_of(3).unwrap();
    b.units[bi].hp = 0;
    assert!(!b.capture(1, 3));
}

#[test]
fn cancel_capture_clears_only_listed_ids() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 0, 2),
            u(3, SIDE_ENEMY, KIND_BASE, 5, 1),
            u(4, SIDE_ENEMY, KIND_BASE, 5, 2),
        ],
        open_map(8, 4),
    );
    mark_engineer(&mut b, 1);
    mark_engineer(&mut b, 2);
    mark_capturable(&mut b, 3);
    mark_capturable(&mut b, 4);
    assert!(b.capture(1, 3));
    assert!(b.capture(2, 4));
    b.cancel_capture(&[1]);
    assert!(b.agents[b.index_of(1).unwrap()].engineer_target.is_none());
    assert_eq!(b.agents[b.index_of(2).unwrap()].engineer_target, Some(4));
    assert!(b.units().iter().all(|x| x.hp > 0));
}

#[test]
fn second_engineer_does_not_double_consume() {
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 3, 1),
            u(3, SIDE_ENEMY, KIND_BASE, 2, 1),
        ],
        open_map(6, 4),
    );
    mark_engineer(&mut b, 1);
    mark_engineer(&mut b, 2);
    mark_capturable(&mut b, 3);
    assert!(b.capture(1, 3));
    assert!(b.capture(2, 3));
    b.tick_engineers();
    let dead = b
        .units()
        .iter()
        .filter(|x| x.kind == KIND_INFANTRY && x.hp <= 0)
        .count();
    assert_eq!(dead, 1, "exactly one engineer consumed");
    assert_eq!(
        b.units().iter().find(|x| x.id == 3).unwrap().side,
        SIDE_PLAYER
    );
    // Surviving engineer must have dropped the now-invalid target.
    let alive = b
        .units()
        .iter()
        .find(|x| x.kind == KIND_INFANTRY && x.hp > 0)
        .unwrap();
    assert!(
        b.agents[b.index_of(alive.id).unwrap()]
            .engineer_target
            .is_none()
    );
}

#[test]
fn engineer_approach_follows_center_bearing_until_the_edge() {
    let mut b = Battle::new(
        10,
        10,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 7, 2),
            u(2, SIDE_ENEMY, KIND_BASE, 2, 2),
        ],
        open_map(10, 10),
    );
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    assert!(b.reserve_structure(2, 2, 2));
    assert!(b.capture(1, 2));
    assert!(matches!(
        b.agents[b.index_of(1).unwrap()].order,
        Order::Move { x: 4, y: 3 }
    ));
}

#[test]
fn service_walks_keep_the_sector_route_to_the_entrance_until_the_edge() {
    use crate::battle::{LocomotorKind, UnitSpec};
    for (site, expected) in [
        ((7, 23), [(20, 13), (20, 14), (19, 15)]),
        ((27, 12), [(22, 13), (23, 13), (24, 13)]),
    ] {
        let mut b = Battle::new(
            32,
            32,
            vec![
                u(1, SIDE_PLAYER, KIND_INFANTRY, 21, 12),
                u(2, SIDE_NEUTRAL, KIND_BASE, site.0, site.1),
                u(3, SIDE_ENEMY, KIND_BASE, 1, 1),
            ],
            open_map(32, 32),
        );
        mark_engineer(&mut b, 1);
        mark_capturable(&mut b, 2);
        assert!(b.reserve_structure(2, 4, 4));
        assert!(b.configure(
            1,
            UnitSpec {
                max_hp: 75,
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
        assert!(b.configure_locomotor(1, LocomotorKind::Foot));
        assert!(b.configure_motion(1, 100));
        b.seed_infantry_spots(&[(1, 2)]);
        assert!(b.capture(1, 2));
        for next in expected {
            b.tick();
            assert_eq!((b.units[0].x, b.units[0].y), next);
            assert_eq!(b.unit_sub_cell(1), Some(2));
            let arrival = b.agents[0].motion.walk_arrival;
            for _ in b.tick..arrival {
                b.tick();
            }
        }
        b.stop(&[1]);
        b.tick();
        assert_eq!(b.player_interaction_target(1), None);
        assert_eq!((b.units[0].x, b.units[0].y), expected[2]);
        assert_eq!(b.units[1].side, SIDE_NEUTRAL);
        b.agents[1].special.capturable = false;
        assert!(!b.capture(1, 2));
        mark_capturable(&mut b, 2);
        let (x, y) = site;
        for row in y - 1..=y + 4 {
            for col in x - 1..=x + 4 {
                if !b.cell_on_shelter(1, col, row) {
                    let cell = b.cell_index(col, row).unwrap();
                    b.blocked[cell] = true;
                }
            }
        }
        assert!(!b.capture(1, 2));
        assert_eq!(b.player_interaction_target(1), None);
    }
}

#[test]
fn footprint_edge_approach_for_large_building() {
    let mut b = Battle::new(
        10,
        10,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_BASE, 4, 4),
        ],
        open_map(10, 10),
    );
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    assert!(b.reserve_structure(2, 4, 4));
    assert!(b.capture(1, 2));
    let Order::Move { x, y } = b.agents[b.index_of(1).unwrap()].order else {
        panic!("expected approach move");
    };
    // Destination must sit on the Chebyshev-1 ring of the 4×4 footprint.
    let on_ring = (3..=8).contains(&x)
        && (3..=8).contains(&y)
        && !((4..=7).contains(&x) && (4..=7).contains(&y));
    assert!(on_ring, "approach ({x},{y}) must be footprint edge");
    // Still remote: no consume.
    b.tick_engineers();
    assert!(b.units().iter().any(|u| u.id == 1 && u.hp > 0));
    assert_eq!(
        b.units().iter().find(|u| u.id == 2).unwrap().side,
        SIDE_ENEMY
    );
}

#[test]
fn tick_engineers_empty_is_noop() {
    let mut b = Battle::new(
        4,
        4,
        vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)],
        open_map(4, 4),
    );
    b.tick_engineers();
    assert_eq!(b.units().len(), 1);
}

#[test]
fn invalid_target_mid_approach_clears_order() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 5, 1),
        ],
        open_map(8, 4),
    );
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    assert!(b.capture(1, 2));
    let bi = b.index_of(2).unwrap();
    b.units[bi].hp = 0;
    b.tick_engineers();
    assert!(b.agents[b.index_of(1).unwrap()].engineer_target.is_none());
    assert!(b.units().iter().any(|x| x.id == 1 && x.hp > 0));
}

#[test]
fn wall_nearest_edge_unreachable_picks_reachable_alternative() {
    // Pocket (3,0) is the Chebyshev-nearest edge but sealed by walls;
    // (5,0) remains reachable via the open bottom row.
    // Row0: E . # . B .
    // Row1: . . # # # .
    // Row2: . . . . . .
    let w = 7;
    let h = 3;
    let mut blocked = open_map(w, h);
    for &(x, y) in &[(2, 0), (2, 1), (3, 1), (4, 1), (5, 1)] {
        blocked[(y * w + x) as usize] = true;
    }
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_BASE, 4, 0),
        ],
        blocked,
    );
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    assert!(b.capture(1, 2), "reachable far edge must allow order");
    let Order::Move { x, y } = b.agents[b.index_of(1).unwrap()].order else {
        panic!("expected approach move");
    };
    assert_ne!((x, y), (3, 0), "must not target sealed nearest edge");
    assert_eq!((x, y), (5, 0), "expected reachable alternative edge");
    b.tick_engineers();
    assert!(
        b.units().iter().any(|u| u.id == 1 && u.hp > 0),
        "no remote consume"
    );
    assert_eq!(
        b.units().iter().find(|u| u.id == 2).unwrap().side,
        SIDE_ENEMY
    );
}

#[test]
fn wall_two_entrances_picks_shorter_bfs_not_chebyshev() {
    // U-pocket around the building: top edge (4,1) and bottom (4,3) share
    // Chebyshev distance 4 from E, but bottom is 5 BFS steps vs top's 9.
    // Old Chebyshev+(y,x) tie-break would pick (4,1); BFS must pick (4,3).
    // Row0: . . . . . .
    // Row1: . # # # . .
    // Row2: . # . # B .
    // Row3: . # . # . .
    // Row4: E . . . . .
    let w = 6;
    let h = 5;
    let mut blocked = open_map(w, h);
    for &(x, y) in &[(1, 1), (2, 1), (3, 1), (1, 2), (3, 2), (1, 3), (3, 3)] {
        blocked[(y * w + x) as usize] = true;
    }
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 4),
            u(2, SIDE_ENEMY, KIND_BASE, 4, 2),
        ],
        blocked,
    );
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    assert!(b.capture(1, 2), "shorter entrance must allow order");
    let Order::Move { x, y } = b.agents[b.index_of(1).unwrap()].order else {
        panic!("expected approach move");
    };
    assert_ne!(
        (x, y),
        (4, 1),
        "must not prefer equal-Chebyshev long top path"
    );
    assert_eq!((x, y), (4, 3), "expected shorter BFS bottom entrance");
}

#[test]
fn tick_keeps_existing_valid_edge_move() {
    let mut b = Battle::new(
        10,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 6, 1),
        ],
        open_map(10, 4),
    );
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    assert!(b.capture(1, 2));
    let ei = b.index_of(1).unwrap();
    // Far-side edge is valid but not nearest; tick must not re-pick (5,1).
    b.agents[ei].order = Order::Move { x: 7, y: 1 };
    b.tick_engineers();
    assert!(
        matches!(b.agents[ei].order, Order::Move { x: 7, y: 1 }),
        "valid edge Move must be kept"
    );
    assert_eq!(b.agents[ei].engineer_target, Some(2));
    assert!(b.units().iter().any(|u| u.id == 1 && u.hp > 0));
}

#[test]
fn large_footprint_adjacent_via_corner_clamp() {
    let mut b = Battle::new(
        10,
        10,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 3, 3),
            u(2, SIDE_ENEMY, KIND_BASE, 4, 4),
        ],
        open_map(10, 10),
    );
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    assert!(b.reserve_structure(2, 4, 4));
    // (3,3) is Chebyshev-1 to footprint corner (4,4).
    assert!(b.capture(1, 2));
    assert!(matches!(
        b.agents[b.index_of(1).unwrap()].order,
        Order::Idle
    ));
    b.tick_engineers();
    assert!(b.units().iter().any(|u| u.id == 1 && u.hp <= 0));
    assert_eq!(
        b.units().iter().find(|u| u.id == 2).unwrap().side,
        SIDE_PLAYER
    );
}

#[test]
fn neutral_capturable_site_consumes_engineer_keeps_id() {
    // Campaign so a lone neutral site does not auto-settle skirmish win/loss.
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_NEUTRAL, KIND_BASE, 2, 1),
        ],
        open_map(6, 4),
    );
    b.set_campaign(true);
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    let building_hp = b.units().iter().find(|x| x.id == 2).unwrap().hp;

    assert!(b.capture(1, 2));
    b.tick_engineers();
    assert!(
        b.units().iter().any(|x| x.id == 1 && x.hp <= 0),
        "engineer consumed"
    );
    let building = b.units().iter().find(|x| x.id == 2).expect("id kept");
    assert_eq!(building.id, 2, "occupancy id unchanged");
    assert_eq!(building.side, SIDE_PLAYER);
    assert_eq!(building.hp, building_hp);
    assert_eq!(building.kind, KIND_BASE);
}

#[test]
fn neutral_shelter_and_illegal_targets_reject_capture() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_NEUTRAL, KIND_BASE, 2, 1),
            u(3, SIDE_NEUTRAL, KIND_BASE, 4, 1),
            u(4, SIDE_NEUTRAL, KIND_INFANTRY, 5, 1),
            u(5, SIDE_ALLY, KIND_BASE, 6, 1),
        ],
        open_map(8, 4),
    );
    b.set_campaign(true);
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    mark_capturable(&mut b, 3);
    mark_capturable(&mut b, 5);
    // Shelter: capacity > 0 blocks capture even when Capturable is set.
    assert!(b.configure_quarters(
        2,
        crate::battle::Quarters {
            capacity: 5,
            ..Default::default()
        }
    ));

    assert!(!b.capture(1, 2), "garrison shelter is not a capture site");
    assert!(b.capture(1, 3), "capacity-0 capturable neutral ok");
    b.cancel_capture(&[1]);
    assert!(!b.capture(1, 4), "neutral infantry is not a building");
    assert!(!b.capture(1, 5), "ally building");
    // Non-capturable neutral base.
    let ni = b.index_of(3).unwrap();
    b.agents[ni].special.capturable = false;
    assert!(!b.capture(1, 3), "ordinary house rejected");
}

#[test]
fn uncaptured_neutral_does_not_count_as_enemy() {
    let mut b = Battle::new(
        4,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_NEUTRAL, KIND_BASE, 2, 0),
        ],
        open_map(4, 2),
    );
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    // Skirmish: only player + neutral ⇒ player win; neutral is not an enemy.
    assert_eq!(b.winner(), Some(SIDE_PLAYER));
    assert!(!b.capture(1, 2), "ended battle rejects capture");
}

#[test]
fn skirmish_capture_accepts_side_four_rejects_teammate() {
    let mut b = Battle::new(
        10,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 5, 1),
            u(3, 4, KIND_BASE, 2, 1),
        ],
        open_map(10, 4),
    );
    // Player allies with seat 1; seat 4 is hostile.
    assert!(b.set_skirmish_teams(&[(0, 1), (1, 1), (4, 0)]));
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    mark_capturable(&mut b, 3);
    assert!(!b.capture(1, 2), "same-team building blocked");
    assert!(b.capture(1, 3), "hostile side 4 capturable");
    b.tick_engineers();
    assert_eq!(
        b.units().iter().find(|u| u.id == 3).unwrap().side,
        SIDE_PLAYER
    );
}

#[test]
fn campaign_capture_records_enter_consumed_owner_once() {
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 2, 1),
        ],
        open_map(6, 4),
    );
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    b.set_campaign(true);
    assert!(b.capture(1, 2));
    assert!(
        b.campaign_events().is_empty(),
        "order alone must not emit lifecycle events"
    );
    b.tick_engineers();
    assert_eq!(
        b.campaign_events(),
        &[
            CampaignEvent::Enter {
                target: 2,
                actor: 1
            },
            CampaignEvent::Consumed { id: 1 },
            CampaignEvent::OwnerChanged { id: 2 },
        ]
    );
    assert!(
        !b.campaign_events()
            .iter()
            .any(|e| matches!(e, CampaignEvent::Destroyed { .. })),
        "engineer consume is Consumed, not Destroyed"
    );
    b.clear_campaign_events();
    assert!(b.campaign_events().is_empty());
    // Second tick: building already player-owned; no further events.
    b.tick_engineers();
    assert!(b.campaign_events().is_empty());
}

#[test]
fn capture_failure_and_non_campaign_leave_no_partial_events() {
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 2, 1),
        ],
        open_map(6, 4),
    );
    mark_engineer(&mut b, 1);
    mark_capturable(&mut b, 2);
    // Non-campaign success still consumes, but records nothing.
    assert!(b.capture(1, 2));
    b.tick_engineers();
    assert!(b.campaign_events().is_empty());
    assert!(!b.units().iter().any(|u| u.id == 1 && u.hp > 0));

    // Failed order (not capturable): no partial Enter/Consumed.
    let mut fail = Battle::new(
        6,
        4,
        vec![
            u(10, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(11, SIDE_ENEMY, KIND_BASE, 2, 1),
        ],
        open_map(6, 4),
    );
    mark_engineer(&mut fail, 10);
    fail.set_campaign(true);
    assert!(!fail.capture(10, 11));
    assert!(fail.campaign_events().is_empty());
    fail.tick_engineers();
    assert!(fail.campaign_events().is_empty());
    assert_eq!(
        fail.units().iter().find(|u| u.id == 11).unwrap().side,
        SIDE_ENEMY
    );
}

#[test]
fn repair_consumes_engineer_and_fills_building() {
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_PLAYER, KIND_BASE, 2, 1),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 5, 3),
        ],
        open_map(6, 4),
    );
    mark_engineer(&mut b, 1);
    assert!(b.configure_quarters(
        2,
        crate::battle::Quarters {
            repairable: true,
            ..Default::default()
        },
    ));
    let bi = b.index_of(2).unwrap();
    let max = b.unit_max_hp(bi);
    b.units[bi].hp = max / 2;
    assert!(b.repair_building(1, 2));
    b.tick_engineers();
    assert!(b.units().iter().any(|u| u.id == 1 && u.hp <= 0));
    assert_eq!(b.units().iter().find(|u| u.id == 2).unwrap().hp, max);
    assert!(b.building_pulses().iter().any(|p| matches!(
        p,
        BuildingPulse::Repaired {
            building: 2,
            actor: 1
        }
    )));
    assert!(matches!(
        b.facility_cues(),
        [crate::battle::FacilityCue::Repaired {
            building: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 1
        }]
    ));
}

#[test]
fn a_team_sends_its_spy_in_and_its_engineer_to_claim() {
    let quarters = |infiltrate, spyable| crate::battle::Quarters {
        infiltrate,
        spyable,
        ..Default::default()
    };
    let mut b = Battle::new(
        12,
        6,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
            u(2, SIDE_PLAYER, KIND_BASE, 2, 1),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 7, 3),
            u(4, SIDE_NEUTRAL, KIND_BASE, 8, 3),
        ],
        open_map(12, 6),
    );
    b.set_campaign(true);
    assert!(b.configure_quarters(1, quarters(true, false)));
    assert!(b.configure_quarters(2, quarters(false, true)));
    mark_engineer(&mut b, 3);
    mark_capturable(&mut b, 4);
    assert!(!b.can_infiltrate(1, 2), "only its own house commands it");
    assert!(b.script_engage_structure(SIDE_ENEMY, &[1], 2));
    assert!(b.script_engage_structure(SIDE_ENEMY, &[3], 4));
    b.tick_engineers();
    assert!(b.building_pulses().iter().any(|p| matches!(
        p,
        BuildingPulse::Infiltrated {
            building: 2,
            actor: 1,
            side: SIDE_ENEMY
        }
    )));
    assert_eq!(
        b.units().iter().find(|u| u.id == 4).unwrap().side,
        SIDE_ENEMY
    );
    let mut sent = b.units().iter().filter(|u| u.id % 2 == 1);
    assert!(sent.all(|u| u.hp <= 0));
}

#[test]
fn infiltrate_consumes_spy_on_hostile_spyable() {
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 2, 1),
        ],
        open_map(6, 4),
    );
    assert!(b.configure_quarters(
        1,
        crate::battle::Quarters {
            infiltrate: true,
            ..Default::default()
        },
    ));
    assert!(b.configure_quarters(
        2,
        crate::battle::Quarters {
            spyable: true,
            ..Default::default()
        },
    ));
    assert!(b.infiltrate(1, 2));
    b.tick_engineers();
    assert!(b.units().iter().any(|u| u.id == 1 && u.hp <= 0));
    assert_eq!(
        b.units().iter().find(|u| u.id == 2).unwrap().side,
        SIDE_ENEMY,
        "infiltrate does not flip ownership"
    );
    assert!(b.building_pulses().iter().any(|p| matches!(
        p,
        BuildingPulse::Infiltrated {
            building: 2,
            actor: 1,
            side: SIDE_PLAYER
        }
    )));
}

#[test]
fn controlled_spy_uses_the_current_house_for_infiltration() {
    let mut b = Battle::new(
        8,
        6,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 2, 1),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 1, 4),
        ],
        open_map(8, 6),
    );
    for (id, infiltrate, spyable) in [(1, true, false), (2, false, true)] {
        assert!(b.configure_quarters(
            id,
            crate::battle::Quarters {
                infiltrate,
                spyable,
                ..Default::default()
            }
        ));
    }
    assert!(!b.can_infiltrate(1, 2));
    b.transfer_control(3, SIDE_PLAYER, None, 1, 0);
    assert!(b.infiltrate(1, 2));
    b.tick_engineers();
    b.release_lost_control();
    assert!(!b.is_controlled(1));
    assert_eq!(b.units[1].side, SIDE_ENEMY);
    assert!(matches!(
        b.building_pulses(),
        [BuildingPulse::Infiltrated {
            building: 2,
            actor: 1,
            side: SIDE_PLAYER
        }]
    ));
}

#[test]
fn a_spy_enters_a_map_building_unless_its_owner_is_an_ally() {
    let quarters = |infiltrate, spyable| crate::battle::Quarters {
        infiltrate,
        spyable,
        ..Default::default()
    };
    for (campaign, ally) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut b = Battle::new(
            6,
            4,
            vec![
                u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
                u(2, SIDE_NEUTRAL, KIND_BASE, 2, 1),
                u(3, SIDE_ENEMY, KIND_BASE, 5, 3),
            ],
            open_map(6, 4),
        );
        assert!(b.configure_quarters(1, quarters(true, false)));
        assert!(b.configure_quarters(2, quarters(false, true)));
        if campaign {
            b.set_campaign(true);
            b.configure_mission_houses(Some(1), ally.then_some((1, 2)));
            b.assign_mission_house(2, 2);
        } else {
            assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
            if ally {
                b.set_common_ally(2);
            }
        }
        assert_eq!(b.infiltrate(1, 2), !ally, "{campaign}");
        b.tick_engineers();
        assert_eq!(
            b.building_pulses().iter().any(|p| matches!(
                p,
                BuildingPulse::Infiltrated {
                    building: 2,
                    actor: 1,
                    side: SIDE_PLAYER
                }
            )),
            !ally
        );
        assert_eq!(b.units()[0].hp > 0, ally);
        assert_eq!(b.units()[1].side, SIDE_NEUTRAL);
    }
}

#[test]
fn repair_rejects_full_hp_and_infiltrate_rejects_friendly() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_PLAYER, KIND_BASE, 2, 1),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 3, 1),
            u(4, SIDE_PLAYER, KIND_BASE, 4, 1),
            u(5, SIDE_ENEMY, KIND_INFANTRY, 7, 3),
        ],
        open_map(8, 4),
    );
    mark_engineer(&mut b, 1);
    assert!(b.configure_quarters(
        2,
        crate::battle::Quarters {
            repairable: true,
            ..Default::default()
        },
    ));
    assert!(b.configure_quarters(
        3,
        crate::battle::Quarters {
            infiltrate: true,
            ..Default::default()
        },
    ));
    assert!(b.configure_quarters(
        4,
        crate::battle::Quarters {
            spyable: true,
            ..Default::default()
        },
    ));
    assert!(!b.repair_building(1, 2), "full HP rejected");
    assert!(!b.infiltrate(3, 4), "friendly spyable rejected");
}

#[test]
fn capturing_and_vacating_an_outpost_checks_the_house_even_on_one_side() {
    let mut b = guarded_engineer(7);
    b.configure_mission_sight(false, [21]);
    b.agents[1].special.needs_engineer = true;
    b.transfer_owner(1, SIDE_ENEMY, Some((21, SIDE_ENEMY)));
    assert!(!b.weapon_powered(1));
    b.apply_capture(0, 1);
    assert_eq!(b.mission_house(2), Some(20));
    assert!(b.weapon_powered(1));
    b.assign_mission_house(2, 21);
    assert!(!b.weapon_powered(1));
    b.assign_mission_house(2, 20);
    assert!(b.weapon_powered(1));
    b.assign_side(1, crate::battle::SIDE_NEUTRAL);
    assert!(!b.weapon_powered(1));
}
