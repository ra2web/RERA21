use super::*;
use crate::battle::{
    Ballistics, KIND_BASE, KIND_INFANTRY, KIND_TANK, MOBILITY_FLY, SIDE_ENEMY, SIDE_PLAYER,
    UnitSpec, WeaponSpec, default_hp,
};
use alloc::vec;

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

fn open_map(w: i32, h: i32) -> alloc::vec::Vec<bool> {
    vec![false; (w * h) as usize]
}

fn range_spec(cells: i32) -> UnitSpec {
    UnitSpec {
        max_hp: 100,
        range_256: cells.saturating_mul(256),
        damage: 12,
        rof: 8,
        speed: 4,
        armor: 0,
        verses: [1000; 11],
        targets: 3,
        secondary: None,
    }
}

fn ground_primary_air_secondary(primary_cells: i32, secondary_cells: i32) -> UnitSpec {
    UnitSpec {
        max_hp: 100,
        range_256: primary_cells.saturating_mul(256),
        damage: 12,
        rof: 8,
        speed: 4,
        armor: 0,
        verses: [1000; 11],
        targets: 1,
        secondary: Some(WeaponSpec {
            targets: 2,
            range_256: secondary_cells.saturating_mul(256),
            damage: 10,
            rof: 8,
            verses: [1000; 11],
        }),
    }
}

fn min_ballistics(minimum_cells: u32) -> Ballistics {
    Ballistics {
        arm: 0,
        turn: 0,
        gravity: 0,
        instant: Default::default(),
        mount: Default::default(),
        laser_id: 0,
        impact_id: 0,
        style: 0,
        speed_256: 0,
        spread_256: 0,
        edge_1000: 1000,
        affects_allies: false,
        anim: [0; 16],
        burst: 1,
        burst_delays: [0; 7],
        minimum_256: minimum_cells.saturating_mul(256),
        launch_ticks: 0,
        acceleration_q8: 0,
        beam: None,
        ..Default::default()
    }
}

#[test]
fn paratrooper_and_aircraft_reach_uses_slant_distance_for_ground_shooters() {
    for kind in [KIND_INFANTRY, KIND_TANK, KIND_BASE] {
        let mut b = Battle::new(
            16,
            12,
            vec![
                u(1, SIDE_PLAYER, kind, 3, 4),
                u(2, SIDE_ENEMY, KIND_TANK, 9, 4),
            ],
            open_map(16, 12),
        );
        assert!(b.set_mobility(2, MOBILITY_FLY));
        assert!(b.configure(1, ground_primary_air_secondary(4, 8)));
        assert!(b.set_air_height(2, 6 * 256));
        b.prepare_targeting_index();
        assert!(!b.in_attack_range(0, 1, 6));
        assert_eq!(b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY), None);
        assert_eq!(
            b.try_nearest_living_in_weapon_range_spatial(0, SIDE_ENEMY),
            Some(None)
        );
        assert!(b.set_air_height(2, 4 * 256));
        assert!(b.in_attack_range(0, 1, 6));
        assert_eq!(
            b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY),
            Some(2)
        );
        assert_eq!(
            b.try_nearest_living_in_weapon_range_spatial(0, SIDE_ENEMY),
            Some(Some(2))
        );
        assert!(b.configure_ballistics(1, Ballistics::default(), min_ballistics(7)));
        assert!(!b.below_weapon_minimum(0, 1, 6));
        assert!(b.set_air_height(2, 2 * 256));
        assert!(b.below_weapon_minimum(0, 1, 6));
        assert!(!b.in_attack_range(0, 1, 6));
    }
}

#[test]
fn paratrooper_death_uses_the_airborne_contact_instead_of_a_ground_sequence() {
    use crate::battle::{CombatVisualKind, MOBILITY_LAND};

    let mut b = Battle::new(5, 5, vec![], open_map(5, 5));
    let mut reports = b.board_airlift(1);
    assert!(
        b.release_paratrooper(
            u(1, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
            MOBILITY_LAND,
            3,
            631,
            false,
            &mut reports,
        )
        .is_some()
    );
    b.units[0].hp = 0;
    b.combat_fell(0, 1);
    match b.combat_visuals()[0].kind {
        CombatVisualKind::InfantryDeath {
            code: 3, position, ..
        }
        | CombatVisualKind::InfantryDeathClip {
            code: 3, position, ..
        } => assert_eq!(position[2], 631),
        _ => panic!("missing airborne explosion"),
    }
    assert!(!b.advance_paratrooper(1, 0));
}

#[test]
fn paratrooper_is_a_live_air_target_with_a_ground_slot_until_touchdown() {
    use crate::battle::{AIR_TARGET_HEIGHT, MOBILITY_LAND};

    let mut b = Battle::new(
        16,
        12,
        vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 3, 4)],
        open_map(16, 12),
    );
    b.set_campaign(true);
    b.start_object_visits(&[]);
    assert!(b.configure(1, ground_primary_air_secondary(4, 8)));
    let mut reports = b.board_airlift(1);
    let serial = b
        .release_paratrooper(
            u(2, SIDE_ENEMY, KIND_INFANTRY, 9, 4),
            MOBILITY_LAND,
            4,
            AIR_TARGET_HEIGHT,
            false,
            &mut reports,
        )
        .unwrap();
    assert_ne!(serial, 0);
    assert_eq!(b.unit_sub_cell(2), Some(4));
    assert!(!b.spawn_cell_open(9, 4, MOBILITY_LAND));
    assert!(b.spawn_cell_open(9, 4, MOBILITY_FLY));
    assert!(b.air_target(1));
    assert!(!b.unit_mobile(1));
    assert!(!b.can_engage_target(1, 0));
    let mut air_only = range_spec(8);
    air_only.targets = crate::battle::TARGETS_AIR | crate::battle::TARGETS_SURFACE_OBJECT;
    assert!(b.configure(1, air_only));
    let naval = crate::battle::NavalProfile {
        land: 1,
        sea: 6,
        ..Default::default()
    };
    assert!(b.configure_naval(1, naval));
    b.prepare_targeting_index();
    assert_eq!(b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY), None);
    assert_eq!(
        b.try_nearest_living_in_weapon_range_spatial(0, SIDE_ENEMY),
        Some(None)
    );
    assert!(!b.can_player_attack(&[1], 2));
    assert!(!b.can_force_attack(&[1], 2));
    assert_eq!(b.order_force_attack(&[1], 2, false), 0);
    assert_eq!(b.order_force_attack(&[1], 2, true), 0);
    assert!(b.configure_naval(1, Default::default()));
    assert!(b.configure(1, ground_primary_air_secondary(4, 8)));
    b.prepare_targeting_index();
    assert_eq!(
        b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY),
        Some(2)
    );
    assert_eq!(
        b.try_nearest_living_in_weapon_range_spatial(0, SIDE_ENEMY),
        Some(Some(2))
    );
    assert_eq!(b.select_engage_weapon(0, 1).unwrap().0, 1);
    assert!(b.can_player_attack(&[1], 2));
    assert!(b.can_force_attack(&[1], 2));
    let hp = b.units[1].hp;
    b.attack(&[1], 2);
    for _ in 0..20 {
        b.tick();
        if b.units[1].hp < hp {
            break;
        }
    }
    let injured = b.units[1].hp;
    assert!(injured > 0 && injured < hp);

    assert!(b.advance_paratrooper(2, AIR_TARGET_HEIGHT - 1));
    assert!(!b.air_target(1));
    assert!(!b.unit_mobile(1));
    assert_eq!(b.select_engage_weapon(0, 1).unwrap().0, 0);
    assert!(!b.in_attack_range(0, 1, 6));
    assert!(!b.advance_paratrooper(2, 0));
    assert!(b.unit_mobile(1));
    assert!(b.can_engage_target(1, 0));
    assert_eq!(b.units.len(), 2);
    assert_eq!(b.agents[1].activation, serial);
    assert_eq!((b.units[1].hp, b.unit_sub_cell(2)), (injured, Some(4)));
}

#[test]
fn airborne_reach_drives_scan_pursuit_and_fire_without_changing_ground_reach() {
    let mut b = Battle::new(
        40,
        20,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 20, 10),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 11, 9),
        ],
        open_map(40, 20),
    );
    assert!(b.configure(1, range_spec(6)));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_locomotor(1, crate::battle::LocomotorKind::Drive));
    assert!(b.configure_air_range_bonus(1, 4 * 256));
    let check = |b: &mut Battle, hit: bool| {
        b.prepare_targeting_index();
        let wanted = hit.then_some(2);
        assert_eq!(b.in_attack_range(0, 1, 9), hit);
        assert_eq!(b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY), wanted);
        assert_eq!(
            b.try_nearest_living_in_weapon_range_spatial(0, SIDE_ENEMY),
            Some(wanted)
        );
    };
    check(&mut b, false);
    assert!(b.set_mobility(2, MOBILITY_FLY));
    b.agents[1].motion.jet = 1;
    b.agents[1].motion.air_height = crate::battle::AIR_TARGET_HEIGHT - 1;
    check(&mut b, false);
    b.agents[1].motion.air_height = 500;
    check(&mut b, true);
    b.agents[1].motion.air_height = 5 * 256;
    check(&mut b, false);
    b.agents[1].motion.air_height = 500;
    assert!(b.configure_air_range_bonus(1, 0));
    check(&mut b, false);
    assert!(b.configure_air_range_bonus(1, 4 * 256));
    assert!(b.configure_guard(1, 5, false));
    b.prepare_targeting_index();
    assert_eq!(nearest_living_in_weapon_range(&b, 0, SIDE_ENEMY), None);
    assert!(b.in_attack_range(0, 1, 9));
    assert_eq!(b.agents[0].spec.unwrap().range_256, 6 * 256);
    assert_eq!(b.select_base_weapon(0, 1).unwrap().1.range_256, 6 * 256);
    // A normal airborne unit can be fired on before the vehicle has
    // driven a single step. No scripted jumpjet movement is needed.
    b.agents[1].motion.jet = 0;
    b.attack(&[1], 2);
    let before = b.units[1].hp;
    b.tick();
    assert_eq!((b.units[0].x, b.units[0].y), (20, 10));
    assert!(b.units[1].hp < before);
}

#[test]
fn air_reach_respects_slot_minimum_and_unlimited_range_on_weapon_changes() {
    let mut b = Battle::new(
        32,
        10,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 10, 4),
            u(2, SIDE_ENEMY, KIND_TANK, 17, 4),
        ],
        open_map(32, 10),
    );
    assert!(b.set_mobility(2, MOBILITY_FLY));
    let mut spec = ground_primary_air_secondary(4, 5);
    spec.secondary.as_mut().unwrap().range_256 += 192;
    assert!(b.configure(1, spec));
    assert!(b.configure_air_range_bonus(1, 320));
    b.prepare_targeting_index();
    assert_eq!(b.select_engage_weapon(0, 1).unwrap().0, 1);
    assert_eq!(
        b.try_nearest_living_in_weapon_range_spatial(0, SIDE_ENEMY),
        Some(Some(2))
    );
    assert!(b.configure_ballistics(1, Ballistics::default(), min_ballistics(8)));
    assert!(!b.in_attack_range(0, 1, 7));
    spec.secondary = None;
    assert!(b.configure(1, spec));
    assert!(!b.in_attack_range(0, 1, 7));
    spec.targets = 3;
    spec.range_256 = i32::MAX;
    assert!(b.configure(1, spec));
    assert_eq!(b.select_engage_weapon(0, 1).unwrap().1.range_256, i32::MAX);
    spec.range_256 = 0;
    assert!(b.configure(1, spec));
    assert!(!b.in_attack_range(0, 1, 7));
}

#[test]
fn ground_gunner_checks_diagonal_distance_in_both_search_paths() {
    let mut b = Battle::new(
        64,
        32,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 27, 11),
            u(2, SIDE_ENEMY, KIND_TANK, 32, 14),
        ],
        open_map(64, 32),
    );
    assert!(b.configure(2, range_spec(5)));
    assert!(b.configure_motion(2, 65));
    assert!(b.configure_locomotor(2, crate::battle::LocomotorKind::Drive));
    let gun = Ballistics {
        style: 1,
        gravity: 6,
        ..min_ballistics(0)
    };
    assert!(b.configure_ballistics(2, gun, Ballistics::default()));
    for (x, expected) in [(27, None), (28, Some(1)), (29, Some(1))] {
        b.test_set_unit_xy(1, x, 11);
        b.prepare_targeting_index();
        assert_eq!(
            b.try_nearest_living_in_weapon_range_spatial(1, SIDE_PLAYER),
            Some(expected)
        );
        assert_eq!(
            b.nearest_living_in_weapon_range_scan(1, SIDE_PLAYER),
            expected
        );
    }
}

#[test]
fn search_includes_a_foundation_when_only_its_near_edge_is_in_range() {
    let mut b = Battle::new(
        64,
        32,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 31, 10),
            u(2, SIDE_ENEMY, KIND_TANK, 37, 11),
        ],
        open_map(64, 32),
    );
    assert!(b.reserve_structure(1, 4, 4));
    assert!(b.configure(2, range_spec(3)));
    assert!(b.configure_motion(2, 65));
    assert!(b.configure_locomotor(2, crate::battle::LocomotorKind::Drive));
    b.prepare_targeting_index();
    assert_eq!(
        b.try_nearest_living_in_weapon_range_spatial(1, SIDE_PLAYER),
        Some(Some(1))
    );
    assert_eq!(
        b.nearest_living_in_weapon_range_scan(1, SIDE_PLAYER),
        Some(1)
    );
}

#[test]
fn cross_bucket_boundary_matches_scan() {
    // Spatial buckets are 32×32; (31,0) and (32,0) sit in adjacent columns.
    let w = 64;
    let h = 4;
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 32, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 31, 0),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 60, 0),
        ],
        open_map(w, h),
    );
    assert!(b.configure(2, range_spec(2)));
    b.prepare_targeting_index();
    let spatial = nearest_living_in_weapon_range(&b, b.index_of(2).unwrap(), SIDE_PLAYER);
    let scan = b.nearest_living_in_weapon_range_scan(b.index_of(2).unwrap(), SIDE_PLAYER);
    assert_eq!(spatial, Some(1));
    assert_eq!(spatial, scan);
}

#[test]
fn guard_offers_one_ground_unit_per_cell_in_entry_order() {
    let mut b = Battle::new(
        12,
        9,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 4),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 7, 4),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 7, 4),
            u(4, SIDE_ENEMY, KIND_INFANTRY, 7, 4),
        ],
        open_map(12, 9),
    );
    assert!(b.configure(1, range_spec(9)));
    b.prepare_targeting_index();
    for (arrived, expected) in [(None, 4), (Some(1), 2)] {
        if let Some(i) = arrived {
            b.abilities.rows[i].entered_cell_at = 10;
        }
        assert_eq!(acquire_in_range(&mut b, 0, SIDE_ENEMY), Some(expected));
        assert_eq!(
            b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY),
            Some(expected)
        );
    }
}

#[test]
fn guard_scores_health_inside_a_band_and_stops_after_a_near_contact() {
    let mut b = Battle::new(
        12,
        9,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 4),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 6, 4),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 7, 4),
        ],
        open_map(12, 9),
    );
    assert!(b.configure(1, range_spec(9)));
    b.abilities.globals.threat.target_strength_q16 = -200 << 16;
    b.units[2].hp = 1;
    for (x, expected) in [(6, 3), (3, 2)] {
        b.test_set_unit_xy(2, x, 4);
        b.prepare_targeting_index();
        assert_eq!(acquire_in_range(&mut b, 0, SIDE_ENEMY), Some(expected));
        assert_eq!(
            b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY),
            Some(expected)
        );
    }
}

#[test]
fn tied_side_contacts_offer_west_before_east() {
    let mut b = Battle::new(
        7,
        3,
        vec![
            u(10, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 4, 1),
            u(7, SIDE_ENEMY, KIND_TANK, 2, 1),
        ],
        open_map(7, 3),
    );
    // Both players at Chebyshev distance 2 from the enemy.
    assert!(b.configure(7, range_spec(3)));
    b.prepare_targeting_index();
    let ei = b.index_of(7).unwrap();
    let spatial = nearest_living_in_weapon_range(&b, ei, SIDE_PLAYER);
    let scan = b.nearest_living_in_weapon_range_scan(ei, SIDE_PLAYER);
    assert_eq!(spatial, Some(10));
    assert_eq!(spatial, scan);
}

#[test]
fn dead_units_are_ignored() {
    let mut b = Battle::new(
        5,
        1,
        vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 1,
                y: 0,
                hp: 0,
                kind: KIND_INFANTRY,
            },
            u(2, SIDE_PLAYER, KIND_INFANTRY, 2, 0),
            u(9, SIDE_ENEMY, KIND_INFANTRY, 0, 0),
        ],
        open_map(5, 1),
    );
    assert!(b.configure(9, range_spec(3)));
    b.prepare_targeting_index();
    let ei = b.index_of(9).unwrap();
    assert_eq!(nearest_living_in_weapon_range(&b, ei, SIDE_PLAYER), Some(2));
    assert_eq!(
        b.nearest_living_in_weapon_range_scan(ei, SIDE_PLAYER),
        Some(2)
    );
}

#[test]
fn guard_index_includes_a_walk_reservation_but_rejects_a_jump() {
    let mut b = Battle::new(
        40,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 5, 0),
        ],
        open_map(40, 4),
    );
    assert!(b.configure(2, range_spec(4)));
    b.prepare_targeting_index();
    let before = b.units[0];
    b.test_set_unit_xy(1, 1, 0);
    b.agents[0].walk_visited = true;
    b.note_walker_reservation(0, before);
    let scan = b.nearest_living_in_weapon_range_scan(1, SIDE_PLAYER);
    assert_eq!(scan, Some(1));
    assert_eq!(
        b.try_nearest_living_in_weapon_range_spatial(1, SIDE_PLAYER),
        Some(scan)
    );

    let prior = b.units[0];
    b.test_set_unit_xy(1, 10, 0);
    b.note_walker_reservation(0, prior);
    assert_eq!(
        b.try_nearest_living_in_weapon_range_spatial(1, SIDE_PLAYER),
        None
    );
}

#[test]
fn spawn_and_move_rebuild_stay_consistent_with_scan() {
    let mut b = Battle::new(
        40,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 5, 0),
        ],
        open_map(40, 4),
    );
    assert!(b.configure(2, range_spec(4)));
    b.prepare_targeting_index();
    let ei = b.index_of(2).unwrap();
    assert_eq!(
        nearest_living_in_weapon_range(&b, ei, SIDE_PLAYER),
        b.nearest_living_in_weapon_range_scan(ei, SIDE_PLAYER)
    );

    // Move player across a bucket edge, then rebuild — must track the new cell.
    b.test_set_unit_xy(1, 33, 0);
    b.invalidate_targeting_index();
    b.prepare_targeting_index();
    let after_move = nearest_living_in_weapon_range(&b, ei, SIDE_PLAYER);
    assert_eq!(
        after_move,
        b.nearest_living_in_weapon_range_scan(ei, SIDE_PLAYER)
    );
    assert_eq!(after_move, None, "moved out of configured range");

    // Birth into the index: insert dead, rebuild, revive, rebuild.
    b.test_insert_unit(Unit {
        id: 4,
        side: SIDE_PLAYER,
        x: 6,
        y: 0,
        hp: 0,
        kind: KIND_INFANTRY,
    });
    b.invalidate_targeting_index();
    b.prepare_targeting_index();
    let ei = b.index_of(2).unwrap();
    assert_eq!(
        nearest_living_in_weapon_range(&b, ei, SIDE_PLAYER),
        b.nearest_living_in_weapon_range_scan(ei, SIDE_PLAYER)
    );
    b.test_set_unit_hp(4, default_hp(KIND_INFANTRY));
    b.invalidate_targeting_index();
    b.prepare_targeting_index();
    let after_birth = nearest_living_in_weapon_range(&b, ei, SIDE_PLAYER);
    assert_eq!(
        after_birth,
        b.nearest_living_in_weapon_range_scan(ei, SIDE_PLAYER)
    );
    assert_eq!(after_birth, Some(4));
}

#[test]
fn parasite_leaves_the_index_and_returns_after_its_host_dies() {
    let mut b = Battle::new(
        64,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 34, 3),
            u(2, SIDE_PLAYER, KIND_TANK, 28, 3),
            u(3, SIDE_ENEMY, KIND_TANK, 31, 3),
            u(4, SIDE_PLAYER, KIND_TANK, 30, 3),
            u(5, SIDE_ENEMY, KIND_TANK, 32, 4),
        ],
        open_map(64, 8),
    );
    for id in 3..=5 {
        assert!(b.configure(id, range_spec(5)));
    }
    let hit = crate::battle::WarheadEffects {
        parasite: true,
        ..Default::default()
    };
    b.warhead_hit(3, 2, 300, 0, Some(hit));
    assert!(b.is_infested(3));
    b.prepare_targeting_index();
    // Equal distances across a bucket boundary. West comes first
    // regardless of entity id. Require a successful indexed answer.
    assert_eq!(
        b.try_nearest_living_in_weapon_range_spatial(2, SIDE_PLAYER),
        Some(Some(2))
    );
    assert_eq!(
        b.nearest_living_in_weapon_range_scan(2, SIDE_PLAYER),
        Some(2)
    );
    assert_eq!(b.nearest_living_in_weapon_range_scan(3, SIDE_ENEMY), None);
    assert_eq!(
        b.try_nearest_living_in_weapon_range_spatial(3, SIDE_ENEMY),
        Some(None)
    );
    for _ in 0..=range_spec(5).rof {
        b.tick_status();
    }
    assert!(!b.is_infested(3));
    b.prepare_targeting_index();
    assert_eq!(
        b.try_nearest_living_in_weapon_range_spatial(4, SIDE_PLAYER),
        Some(Some(4))
    );
    assert_eq!(
        b.nearest_living_in_weapon_range_scan(4, SIDE_PLAYER),
        Some(4)
    );
}

#[test]
fn off_map_flight_can_still_be_in_weapon_range() {
    let mut b = Battle::new(
        64,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 62, 3),
            u(2, SIDE_ENEMY, KIND_TANK, 61, 3),
        ],
        open_map(64, 8),
    );
    assert!(b.set_mobility(1, MOBILITY_FLY));
    assert!(b.configure(2, ground_primary_air_secondary(2, 3)));
    for (x, expected) in [(65, None), (64, Some(1)), (63, Some(1))] {
        b.test_set_unit_xy(1, x, 3);
        b.prepare_targeting_index();
        assert_eq!(
            b.try_nearest_living_in_weapon_range_spatial(1, SIDE_PLAYER),
            Some(expected)
        );
        assert_eq!(
            b.nearest_living_in_weapon_range_scan(1, SIDE_PLAYER),
            expected
        );
        assert_eq!(
            b.targeting.as_ref().unwrap().outside.len(),
            usize::from(x >= 64)
        );
        assert_eq!(nearest_living_in_weapon_range(&b, 1, SIDE_PLAYER), expected);
    }
}

#[test]
fn infested_battle_matches_full_scan_including_guard_draws() {
    let scene = || {
        let mut b = Battle::new(
            64,
            8,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 31, 3),
                u(2, SIDE_ENEMY, KIND_TANK, 34, 3),
                u(3, SIDE_ENEMY, KIND_TANK, 32, 3),
            ],
            open_map(64, 8),
        );
        b.set_base_ai(true);
        b.set_passive_search(5, None);
        assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
        for id in 1..=3 {
            assert!(b.configure(id, range_spec(5)));
        }
        let hit = crate::battle::WarheadEffects {
            parasite: true,
            ..Default::default()
        };
        b.warhead_hit(2, 0, 1, 0, Some(hit));
        assert!(b.is_infested(1));
        b
    };
    let mut indexed = scene();
    let mut scan = scene();
    scan.targeting = None;
    let initial = indexed.scenario_rng.clone();
    for _ in 0..48 {
        indexed.tick();
        scan.tick();
        assert_eq!(indexed.units(), scan.units());
        assert_eq!(indexed.scenario_rng, scan.scenario_rng);
        for (a, b) in indexed.agents.iter().zip(&scan.agents) {
            assert_eq!(a.order, b.order);
            assert_eq!(a.scan, b.scan);
        }
    }
    assert_ne!(indexed.scenario_rng, initial);
    assert!(indexed.units()[1].hp < default_hp(KIND_TANK));
}

#[test]
fn stale_index_after_move_falls_back_to_scan() {
    let mut b = Battle::new(
        40,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 4, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 5, 0),
        ],
        open_map(40, 2),
    );
    assert!(b.configure(2, range_spec(3)));
    b.prepare_targeting_index();
    // Mutate without rebuild: spatial must detect dirty coords and scan.
    b.test_set_unit_xy(1, 20, 0);
    let ei = b.index_of(2).unwrap();
    let got = nearest_living_in_weapon_range(&b, ei, SIDE_PLAYER);
    assert_eq!(got, b.nearest_living_in_weapon_range_scan(ei, SIDE_PLAYER));
    assert_eq!(got, None);
}

#[test]
fn campaign_idle_enemy_acquires_across_bucket() {
    let w = 64;
    let h = 2;
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 32, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 31, 0),
        ],
        open_map(w, h),
    );
    b.set_campaign(true);
    assert!(b.configure(2, range_spec(2)));
    b.tick();
    assert!(b.test_order_is_attack(2, 1));
}

#[test]
fn nearest_invalid_target_skips_to_farther_valid() {
    // Ground-only primary: flyer at dist 1 is illegal; land unit at dist 3 is legal.
    let mut b = Battle::new(
        16,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 3, 0),
            u(9, SIDE_ENEMY, KIND_INFANTRY, 0, 0),
        ],
        open_map(16, 4),
    );
    assert!(b.set_mobility(1, MOBILITY_FLY));
    assert!(b.configure(
        9,
        UnitSpec {
            max_hp: 100,
            range_256: 5 * 256,
            damage: 12,
            rof: 8,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            targets: 1,
            secondary: None,
        },
    ));
    b.prepare_targeting_index();
    let ei = b.index_of(9).unwrap();
    let spatial = nearest_living_in_weapon_range(&b, ei, SIDE_PLAYER);
    let scan = b.nearest_living_in_weapon_range_scan(ei, SIDE_PLAYER);
    assert_eq!(spatial, Some(2));
    assert_eq!(spatial, scan);
}

#[test]
fn secondary_only_range_covers_air_target() {
    // Primary ground reach 2; secondary AA reach 5. Flyer at dist 4 needs secondary.
    let mut b = Battle::new(
        16,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 4, 0),
            u(9, SIDE_ENEMY, KIND_INFANTRY, 0, 0),
        ],
        open_map(16, 4),
    );
    assert!(b.set_mobility(1, MOBILITY_FLY));
    assert!(b.configure(9, ground_primary_air_secondary(2, 5)));
    b.prepare_targeting_index();
    let ei = b.index_of(9).unwrap();
    let spatial = nearest_living_in_weapon_range(&b, ei, SIDE_PLAYER);
    let scan = b.nearest_living_in_weapon_range_scan(ei, SIDE_PLAYER);
    assert_eq!(spatial, Some(1));
    assert_eq!(spatial, scan);
}

#[test]
fn grid_and_scan_agree_with_secondary_max_radius() {
    // Secondary outranges primary across a 32-cell bucket seam; both paths must match.
    let w = 64;
    let h = 4;
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 35, 0),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 33, 0),
            u(9, SIDE_ENEMY, KIND_INFANTRY, 31, 0),
        ],
        open_map(w, h),
    );
    assert!(b.set_mobility(1, MOBILITY_FLY));
    assert!(b.set_mobility(2, MOBILITY_FLY));
    // Primary reach 1 (too short for either flyer); secondary AA reach 4 covers both.
    assert!(b.configure(9, ground_primary_air_secondary(1, 4)));
    b.prepare_targeting_index();
    let ei = b.index_of(9).unwrap();
    let spatial = nearest_living_in_weapon_range(&b, ei, SIDE_PLAYER);
    let scan = b.nearest_living_in_weapon_range_scan(ei, SIDE_PLAYER);
    assert_eq!(spatial, scan);
    assert_eq!(spatial, Some(2));
}

#[test]
fn utility_building_is_a_computer_target_but_forbidden_targets_stay_excluded() {
    for (source, target) in [(SIDE_ENEMY, SIDE_PLAYER), (SIDE_PLAYER, SIDE_ENEMY)] {
        let mut b = Battle::new(
            16,
            4,
            vec![
                u(1, source, KIND_TANK, 0, 0),
                u(2, target, KIND_BASE, 1, 0),
                u(3, target, KIND_BASE, 2, 0),
            ],
            open_map(16, 4),
        );
        assert!(b.configure(1, range_spec(5)));
        assert!(b.configure_search(
            2,
            SearchTraits {
                barred: true,
                harmless: true,
                ..Default::default()
            }
        ));
        assert!(b.configure_search(
            3,
            SearchTraits {
                harmless: true,
                ..Default::default()
            }
        ));
        b.prepare_targeting_index();
        let expected = (source == SIDE_ENEMY).then_some(3);
        assert_eq!(nearest_living_in_weapon_range(&b, 0, target), expected);
        assert_eq!(b.nearest_living_in_weapon_range_scan(0, target), expected);
        assert_eq!(b.nearest_hostile_living(source, 0, 0, Some(0)), expected);
        assert_eq!(b.hunt_nearest_foe(0), expected);
        assert_eq!(b.maneuver_target_valid(0, 3), expected.is_some());
    }
}

#[test]
fn a_barred_building_is_passed_over_and_a_manual_attack_still_hits() {
    // Protected enemy building at dist 1; ordinary infantry at dist 3.
    // Auto-acquire must pick the farther infantry; player attack still locks the building.
    let mut b = Battle::new(
        16,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_BASE, 1, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
        ],
        open_map(16, 4),
    );
    assert!(b.configure_search(
        2,
        SearchTraits {
            barred: true,
            ..Default::default()
        }
    ));
    assert!(b.configure(1, range_spec(5)));
    b.prepare_targeting_index();
    let pi = b.index_of(1).unwrap();
    let spatial = nearest_living_in_weapon_range(&b, pi, SIDE_ENEMY);
    let scan = b.nearest_living_in_weapon_range_scan(pi, SIDE_ENEMY);
    assert_eq!(spatial, Some(3));
    assert_eq!(spatial, scan);

    b.attack(&[1], 2);
    assert!(b.test_order_is_attack(1, 2));
}

#[test]
fn secondary_land_orders_do_not_grant_passive_shore_acquisition() {
    let mut b = Battle::new(
        24,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 2),
            u(2, SIDE_ENEMY, KIND_TANK, 13, 2),
            u(3, SIDE_ENEMY, KIND_TANK, 5, 2),
        ],
        open_map(24, 8),
    );
    let mut water = open_map(24, 8);
    water[2 * 24 + 1] = true;
    water[2 * 24 + 5] = true;
    b.set_surfaces(water, vec![]);
    let mut spec = ground_primary_air_secondary(7, 20);
    spec.secondary.as_mut().unwrap().targets = 1;
    assert!(b.configure(1, spec));
    b.agents[0].naval.land = 2;
    b.agents[0].naval.sea = 7;
    b.agents[2].naval.naval = true;
    b.prepare_targeting_index();
    assert_eq!(
        b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY),
        Some(3)
    );
    b.units[2].hp = 0;
    assert_eq!(b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY), None);
    assert_eq!(
        b.try_nearest_living_in_weapon_range_spatial(0, SIDE_ENEMY),
        Some(None)
    );
    assert_eq!(b.attack_slot(1, 2), Some(1));
    assert!(b.can_player_attack(&[1], 2));
    b.attack(&[1], 2);
    assert!(matches!(
        b.agents[0].order,
        super::super::Order::Attack { target: 2 }
    ));
    b.agents[0].naval.land = 0;
    assert!(b.acquisition_candidate(0, 1));
}

#[test]
fn low_flights_use_the_surface_weapon_for_orders_and_patrols() {
    use crate::battle::{AIR_TARGET_HEIGHT, FLAG_ON_BRIDGE, MOBILITY_AMPHIBIOUS, TARGETS_ALL};

    let mut b = Battle::new(
        24,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 2),
            u(2, SIDE_ENEMY, KIND_TANK, 13, 2),
        ],
        open_map(24, 8),
    );
    b.set_campaign(true);
    b.set_surfaces(vec![true; 24 * 8], vec![]);
    let mut spec = ground_primary_air_secondary(7, 20);
    spec.secondary.as_mut().unwrap().targets = TARGETS_ALL;
    assert!(b.configure(1, spec));
    b.agents[0].naval.land = 2;
    b.agents[0].naval.sea = 7;
    assert!(b.set_mobility(2, MOBILITY_FLY));
    b.agents[1].motion.jet = 1;
    b.prepare_targeting_index();
    for (height, slot, contact) in [
        (AIR_TARGET_HEIGHT - 1, 0, None),
        (AIR_TARGET_HEIGHT, 1, Some(2)),
        (0, 0, None),
    ] {
        b.agents[1].motion.air_height = height;
        assert_eq!(b.attack_slot(1, 2), Some(slot));
        assert_eq!(
            b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY),
            contact
        );
        assert_eq!(
            b.try_nearest_living_in_weapon_range_spatial(0, SIDE_ENEMY),
            Some(contact)
        );
        assert_eq!(
            b.script_patrol_target(SIDE_PLAYER, &[1], &[], &mut vec![]),
            contact
        );
    }
    assert!(b.set_mobility(2, MOBILITY_AMPHIBIOUS));
    assert_eq!(b.attack_slot(1, 2), Some(0));
    b.agents[1].motion.flags |= FLAG_ON_BRIDGE;
    assert_eq!(b.attack_slot(1, 2), Some(1));
    b.agents[1].motion.flags &= !FLAG_ON_BRIDGE;
    b.set_surfaces(open_map(24, 8), vec![]);
    assert_eq!(b.attack_slot(1, 2), Some(1));
}

#[test]
fn equal_air_contacts_use_insertion_order_in_both_searches() {
    let mut b = Battle::new(
        12,
        10,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 4),
            u(2, SIDE_ENEMY, KIND_TANK, 5, 5),
            u(3, SIDE_ENEMY, KIND_TANK, 5, 3),
        ],
        open_map(12, 10),
    );
    assert!(b.configure(1, range_spec(8)));
    assert!(b.set_mobility(2, MOBILITY_FLY));
    assert!(b.set_mobility(3, MOBILITY_FLY));
    b.prepare_targeting_index();
    assert_eq!(
        b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY),
        Some(2)
    );
    assert_eq!(
        b.try_nearest_living_in_weapon_range_spatial(0, SIDE_ENEMY),
        Some(Some(2))
    );
}

#[test]
fn airborne_guard_tracks_sector_arrival_in_both_searches() {
    let mut b = Battle::new(
        120,
        120,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 66, 62),
            u(2, SIDE_ENEMY, KIND_TANK, 58, 63),
            u(3, SIDE_ENEMY, KIND_TANK, 58, 61),
        ],
        open_map(120, 120),
    );
    assert!(b.configure(1, range_spec(12)));
    assert!(b.set_mobility(2, MOBILITY_FLY));
    assert!(b.set_mobility(3, MOBILITY_FLY));
    let check = |b: &mut Battle, id| {
        b.prepare_targeting_index();
        assert_eq!(
            b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY),
            Some(id)
        );
        assert_eq!(
            b.try_nearest_living_in_weapon_range_spatial(0, SIDE_ENEMY),
            Some(Some(id))
        );
    };
    check(&mut b, 2);
    // Move within a sector and rebuild the same occupancy. Neither changes priority.
    let shift = |b: &mut Battle, x| {
        let old = b.cell_index(b.units[1].x, b.units[1].y).unwrap();
        b.release_air_mark(old, 2);
        b.units[1].x = x;
        b.claim_air_mark(b.cell_index(x, b.units[1].y).unwrap(), 2);
    };
    b.tick = 1;
    shift(&mut b, 55);
    shift(&mut b, 58);
    b.rebuild_occupancy();
    assert_eq!(b.agents[1].air_membership.entered, 0);
    check(&mut b, 2);
    b.tick = 2;
    let before = b.save_stamp();
    shift(&mut b, 54);
    shift(&mut b, 58);
    assert_eq!(b.agents[1].air_membership.entered, 2);
    assert_ne!(b.save_stamp(), before);
    check(&mut b, 3);
    // An explicit order is independent of automatic search order.
    b.attack(&[1], 2);
    assert!(matches!(
        b.agents[0].order,
        super::super::Order::Attack { target: 2 }
    ));
}

#[test]
fn sector_precedence_visits_center_axes_then_quadrants() {
    let rank = |p| super::super::air_traffic::sector_order((8, 8), p);
    let sequence = [
        (8, 8),
        (10, 8),
        (9, 8),
        (8, 6),
        (8, 7),
        (8, 10),
        (8, 9),
        (6, 8),
        (7, 8),
        (7, 7),
        (6, 6),
        (6, 7),
        (7, 6),
        (7, 9),
        (9, 7),
        (9, 9),
        (10, 9),
        (9, 10),
        (11, 10),
    ];
    assert!(sequence.windows(2).all(|p| rank(p[0]) < rank(p[1])));
    let mut keys = alloc::collections::BTreeSet::new();
    for y in 0..20 {
        for x in 0..20 {
            assert!(keys.insert(rank((x, y))));
        }
    }
}

#[test]
fn patrol_guard_can_designate_a_contact_beyond_the_guns_without_extending_weapon_reach() {
    for (guard, expected) in [(0, None), (1, None), (9, None), (14, Some(2))] {
        let mut b = Battle::new(
            24,
            8,
            vec![
                u(1, SIDE_ENEMY, KIND_TANK, 3, 4),
                u(2, SIDE_PLAYER, KIND_TANK, 12, 4),
            ],
            open_map(24, 8),
        );
        b.set_campaign(true);
        assert!(b.configure(1, range_spec(1)));
        assert!(b.configure_guard(1, guard, false));
        b.prepare_targeting_index();
        assert_eq!(
            b.script_patrol_target(SIDE_ENEMY, &[1], &[], &mut vec![]),
            expected
        );
        assert!(!b.in_attack_range(0, 1, 9));
        assert_eq!(b.nearest_living_in_weapon_range_scan(0, SIDE_PLAYER), None);
        assert_eq!(
            b.try_nearest_living_in_weapon_range_spatial(0, SIDE_PLAYER),
            Some(None)
        );
    }
}

#[test]
fn unlimited_launcher_obeys_local_patrol_search_but_can_engage_a_designated_submarine() {
    use crate::battle::{MOBILITY_WATER, NavalProfile};

    for (distance, guard, expected) in [
        (10, 0, Some(2)),
        (11, 0, None),
        (96, 0, None),
        (11, 12, Some(2)),
        (12, 12, None),
    ] {
        let mut b = Battle::new(
            104,
            8,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 3, 4),
                u(2, SIDE_ENEMY, KIND_TANK, 3 + distance, 4),
            ],
            open_map(104, 8),
        );
        b.set_campaign(true);
        b.set_surfaces(vec![true; 104 * 8], vec![false; 104 * 8]);
        assert!(b.set_mobility(1, MOBILITY_WATER));
        assert!(b.set_mobility(2, MOBILITY_WATER));
        let mut guns = range_spec(10);
        guns.secondary = Some(WeaponSpec {
            targets: 1,
            range_256: i32::MAX,
            damage: 50,
            rof: 150,
            verses: [1000; 11],
        });
        assert!(b.configure(1, guns));
        assert!(b.configure_guard(1, guard, false));
        assert!(b.configure_naval(
            1,
            NavalProfile {
                sea: 1,
                ..Default::default()
            }
        ));
        // A visible submersible isolates the scan from sonar and cloak checks.
        assert!(b.configure_naval(
            2,
            NavalProfile {
                underwater_type: true,
                ..Default::default()
            }
        ));
        b.prepare_targeting_index();
        assert_eq!(
            b.script_patrol_target(SIDE_PLAYER, &[1], &[], &mut vec![]),
            expected
        );
        assert_eq!(
            b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY),
            expected
        );
        assert_eq!(
            b.try_nearest_living_in_weapon_range_spatial(0, SIDE_ENEMY),
            Some(expected)
        );
        assert_eq!(b.select_engage_weapon(0, 1).unwrap().0, 1);
        assert!(b.in_attack_range(0, 1, distance));
        b.attack(&[1], 2);
        assert!(b.test_order_is_attack(1, 2));
    }
}

#[test]
fn unlimited_primary_only_contributes_explicit_guard_range_to_the_search() {
    let mut b = Battle::new(
        32,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 3, 4),
            u(2, SIDE_ENEMY, KIND_TANK, 24, 4),
        ],
        open_map(32, 8),
    );
    let mut guns = ground_primary_air_secondary(1, 6);
    guns.range_256 = i32::MAX;
    assert!(b.configure(1, guns));
    assert_eq!(b.attack_range_query_radius(0), Some(6));
    guns.secondary = None;
    assert!(b.configure(1, guns));
    assert_eq!(b.attack_range_query_radius(0), Some(0));
    assert!(b.configure_guard(1, 9, false));
    assert_eq!(b.attack_range_query_radius(0), Some(9));
    assert!(b.in_attack_range(0, 1, 21));
}

#[test]
fn guard_range_caps_auto_both_paths_manual_keeps_weapon() {
    // Max 25 / min 8 / GuardRange 10: auto must not reach 25; explicit attack still may.
    let mut b = Battle::new(
        40,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 25, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 9, 0),
            u(4, SIDE_ENEMY, KIND_INFANTRY, 5, 0),
            u(5, SIDE_ENEMY, KIND_INFANTRY, 10, 0),
        ],
        open_map(40, 2),
    );
    assert!(b.configure(1, range_spec(25)));
    assert!(b.configure_ballistics(1, min_ballistics(8), Ballistics::default()));
    assert!(b.configure_guard(1, 10, false));
    b.prepare_targeting_index();
    let pi = b.index_of(1).unwrap();

    // Nearest legal auto target is id 3 at distance 9 (5 is below minimum).
    let spatial = nearest_living_in_weapon_range(&b, pi, SIDE_ENEMY);
    let scan = b.nearest_living_in_weapon_range_scan(pi, SIDE_ENEMY);
    assert_eq!(spatial, Some(3));
    assert_eq!(spatial, scan);

    // The outer ring and the far target both stay outside the search.
    b.test_set_unit_hp(3, 0);
    b.test_set_unit_hp(4, 0);
    b.invalidate_targeting_index();
    b.prepare_targeting_index();
    let spatial = nearest_living_in_weapon_range(&b, pi, SIDE_ENEMY);
    let scan = b.nearest_living_in_weapon_range_scan(pi, SIDE_ENEMY);
    assert_eq!(spatial, None);
    assert_eq!(spatial, scan);

    // The contact at the boundary is still a legal manual target.
    assert!(b.can_player_attack(&[1], 5));
    b.attack(&[1], 5);
    assert!(b.test_order_is_attack(1, 5));

    // A direct order can also use the full weapon reach.

    let ti = b.index_of(2).unwrap();
    assert!(b.in_attack_range(pi, ti, 25));
    b.attack(&[1], 2);
    assert!(b.test_order_is_attack(1, 2));
}

#[test]
fn guard_zero_keeps_full_weapon_auto_both_paths() {
    let mut b = Battle::new(
        40,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 20, 0),
        ],
        open_map(40, 2),
    );
    assert!(b.configure(1, range_spec(25)));
    assert!(b.configure_guard(1, 0, false));
    b.prepare_targeting_index();
    let pi = b.index_of(1).unwrap();
    let spatial = nearest_living_in_weapon_range(&b, pi, SIDE_ENEMY);
    let scan = b.nearest_living_in_weapon_range_scan(pi, SIDE_ENEMY);
    assert_eq!(spatial, Some(2));
    assert_eq!(spatial, scan);
}

#[test]
fn a_scripted_patrol_can_designate_with_an_active_only_weapon_but_requires_a_live_leader() {
    let mut b = Battle::new(
        12,
        4,
        vec![
            u(1, SIDE_ENEMY, KIND_TANK, 1, 1),
            u(2, SIDE_PLAYER, KIND_TANK, 2, 1),
        ],
        open_map(12, 4),
    );
    b.set_campaign(true);
    assert!(b.configure(1, range_spec(5)));
    assert!(b.configure_guard(1, 0, true));
    b.prepare_targeting_index();
    assert_eq!(b.nearest_living_in_weapon_range_scan(0, SIDE_PLAYER), None);
    assert_eq!(
        b.try_nearest_living_in_weapon_range_spatial(0, SIDE_PLAYER),
        Some(None)
    );
    let mut cell = vec![];
    assert_eq!(
        b.script_patrol_target(SIDE_ENEMY, &[1], &[], &mut cell),
        Some(2)
    );
    b.start_boarding(0, 2, true);
    assert!(b.units[0].in_parasite_limbo());
    assert_eq!(
        b.script_patrol_target(SIDE_ENEMY, &[1], &[], &mut cell),
        None
    );
}

#[test]
fn no_passive_blocks_new_auto_both_paths() {
    let mut b = Battle::new(
        16,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
        ],
        open_map(16, 2),
    );
    assert!(b.configure(1, range_spec(5)));
    assert!(b.configure_guard(1, 0, true));
    b.prepare_targeting_index();
    let pi = b.index_of(1).unwrap();
    let spatial = nearest_living_in_weapon_range(&b, pi, SIDE_ENEMY);
    let scan = b.nearest_living_in_weapon_range_scan(pi, SIDE_ENEMY);
    assert_eq!(spatial, None);
    assert_eq!(spatial, scan);

    // Explicit attack is still allowed.
    b.attack(&[1], 2);
    assert!(b.test_order_is_attack(1, 2));
}

#[test]
fn skirmish_spatial_and_scan_agree_on_side_four() {
    // Side 4 is a second computer seat; both paths must find it via hostile.
    let mut b = Battle::new(
        16,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 8, 0),
            u(3, 4, KIND_INFANTRY, 2, 0),
        ],
        open_map(16, 2),
    );
    assert!(b.set_skirmish_teams(&[(0, 0), (1, 0), (4, 0)]));
    assert!(b.configure(1, range_spec(5)));
    b.prepare_targeting_index();
    let pi = b.index_of(1).unwrap();
    // Legacy side hint is ignored once configured; hostile picks nearest (id 3).
    let spatial = nearest_living_in_weapon_range(&b, pi, SIDE_ENEMY);
    let scan = b.nearest_living_in_weapon_range_scan(pi, SIDE_ENEMY);
    assert_eq!(spatial, Some(3));
    assert_eq!(spatial, scan);
}

#[test]
fn skirmish_near_teammate_does_not_mask_far_hostile() {
    // Ally at Chebyshev 1 must not beat a hostile at distance 3.
    let mut b = Battle::new(
        16,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            u(3, 4, KIND_INFANTRY, 3, 0),
        ],
        open_map(16, 2),
    );
    // Player + side 1 share team 1; side 4 is independent hostile.
    assert!(b.set_skirmish_teams(&[(0, 1), (1, 1), (4, 0)]));
    assert!(b.configure(1, range_spec(5)));
    b.prepare_targeting_index();
    let pi = b.index_of(1).unwrap();
    let spatial = nearest_living_in_weapon_range(&b, pi, SIDE_ENEMY);
    let scan = b.nearest_living_in_weapon_range_scan(pi, SIDE_ENEMY);
    assert_eq!(spatial, Some(3));
    assert_eq!(spatial, scan);
}

#[test]
fn limbo_cell_scan_skips_undetected_cloak() {
    use super::super::abilities::UnitAbilityBind;
    let mut b = Battle::new(
        10,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 1),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 4, 1),
        ],
        open_map(10, 3),
    );
    b.abilities.ensure_len(b.units().len());
    assert!(b.configure_abilities(
        2,
        UnitAbilityBind {
            cloakable: true,
            ..UnitAbilityBind::default()
        },
    ));
    b.tick_abilities();
    assert!(b.is_cloaked(2));
    let oi = b.index_of(1).unwrap();
    // Cloaked 2 at dist 2 must lose to visible 3 at dist 3.
    let hit = b
        .nearest_hostile_from_cell(oi, 5, |_| Some(()))
        .map(|(i, _)| b.units[i].id);
    assert_eq!(
        hit,
        Some(3),
        "cloaked enemy must not win limbo passive scan"
    );
}

#[test]
fn configured_guns_share_radial_limits_across_search_and_direct_orders() {
    use crate::battle::{MOBILITY_WATER, Special};
    for (kind, water, controller) in [
        (KIND_INFANTRY, false, false),
        (KIND_BASE, false, false),
        (KIND_TANK, true, false),
        (KIND_INFANTRY, false, true),
    ] {
        let mut b = Battle::new(
            32,
            24,
            vec![
                u(1, SIDE_PLAYER, kind, 6, 6),
                u(2, SIDE_ENEMY, KIND_TANK, 11, 11),
            ],
            open_map(32, 24),
        );
        assert!(b.configure(1, range_spec(5)));
        if water {
            assert!(b.set_mobility(1, MOBILITY_WATER));
        }
        if controller {
            assert!(b.configure_special(
                1,
                Special {
                    capacity: 1,
                    ..Default::default()
                }
            ));
        }
        assert!(b.configure_ballistics(1, min_ballistics(5), Ballistics::default()));
        for (x, y, close, expected) in [
            (11, 11, false, None),
            (9, 10, false, Some(2)),
            (9, 9, true, None),
            (11, 6, false, Some(2)),
        ] {
            b.test_set_unit_xy(2, x, y);
            let d = chebyshev(6, 6, x, y);
            assert_eq!(b.below_weapon_minimum(0, 1, d), close);
            assert_eq!(
                b.in_attack_range(0, 1, d),
                expected.is_some(),
                "kind={kind}, controller={controller}, ({x},{y})"
            );
            b.prepare_targeting_index();
            assert_eq!(
                b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY),
                expected
            );
            assert_eq!(
                b.try_nearest_living_in_weapon_range_spatial(0, SIDE_ENEMY),
                Some(expected)
            );
        }
    }
}

#[test]
fn high_ground_requires_a_projectile_opt_in_for_objects_and_cells() {
    use crate::map::terrain::Grid;
    let mut b = Battle::new(
        16,
        12,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 3, 3),
            u(2, SIDE_ENEMY, KIND_TANK, 10, 3),
        ],
        open_map(16, 12),
    );
    let mut grid = Grid::default();
    grid.resize(16, 12);
    grid.get_mut(3, 3).unwrap().z = 4;
    assert!(b.bind_terrain(grid));
    assert!(b.configure(1, range_spec(5)));
    b.set_elevation_model(&ElevationModel::from_increments(4, |steps| {
        (steps * 2).min(2)
    }));
    for style in [0, 1] {
        for enabled in [true, false] {
            let mut gun = min_ballistics(0);
            gun.style = style;
            gun.subject_to_elevation = enabled;
            assert!(b.configure_ballistics(1, gun, Ballistics::default()));
            assert_eq!(b.ground_attack_reach(&[1], 10, 3), Some(enabled));
            // Both distant targets are reachable from high ground, but
            // only the diagonal one lies inside the normal search square.
            for (x, y, reachable, found) in [
                (10, 3, enabled, false),
                (8, 6, enabled, enabled),
                (7, 3, true, true),
            ] {
                b.test_set_unit_xy(2, x, y);
                assert_eq!(b.in_attack_range(0, 1, chebyshev(3, 3, x, y)), reachable);
                b.prepare_targeting_index();
                let expected = found.then_some(2);
                assert_eq!(
                    b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY),
                    expected
                );
                assert_eq!(
                    b.try_nearest_living_in_weapon_range_spatial(0, SIDE_ENEMY),
                    Some(expected)
                );
            }
        }
    }
}

#[test]
fn an_elevated_turret_scans_from_its_foundation_center_before_testing_reach() {
    use crate::battle::MOBILITY_WATER;
    use crate::map::terrain::{Grid, LandKind};
    let mut b = Battle::new(
        24,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 19, 3),
            u(2, SIDE_ENEMY, KIND_TANK, 5, 3),
        ],
        open_map(24, 8),
    );
    let mut grid = Grid::default();
    grid.resize(24, 8);
    for x in 3..=5 {
        grid.get_mut(x, 3).unwrap().land = LandKind::Water;
    }
    for y in 3..=4 {
        for x in 19..=20 {
            grid.get_mut(x, y).unwrap().z = 4;
        }
    }
    assert!(b.bind_terrain(grid));
    assert!(b.reserve_structure(1, 2, 2));
    assert!(b.set_mobility(2, MOBILITY_WATER));
    assert!(b.configure(1, range_spec(15)));
    b.set_elevation_model(&ElevationModel::from_increments(4, |steps| {
        (steps * 2).min(2)
    }));
    let mut gun = min_ballistics(3);
    gun.style = 1;
    gun.subject_to_elevation = true;
    assert!(b.configure_ballistics(1, gun, Ballistics::default()));
    assert_eq!(b.guard_cell(0), (20, 4));
    for x in [5, 4, 3] {
        b.test_set_unit_xy(2, x, 3);
        assert!(b.in_attack_range(0, 1, 19 - x));
        b.prepare_targeting_index();
        let expected = (x == 5).then_some(2);
        assert_eq!(
            b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY),
            expected
        );
        assert_eq!(
            b.try_nearest_living_in_weapon_range_spatial(0, SIDE_ENEMY),
            Some(expected)
        );
    }
}

#[test]
fn hunt_and_quarry_skip_boarders_before_looking_up_the_target_island() {
    use crate::map::terrain::Grid;
    let mut b = Battle::new(
        16,
        16,
        vec![
            u(1, SIDE_ENEMY, KIND_TANK, 6, 6),
            u(2, SIDE_PLAYER, KIND_TANK, 8, 6),
            u(3, SIDE_PLAYER, KIND_TANK, 9, 6),
        ],
        open_map(16, 16),
    );
    b.set_campaign(true);
    let mut grid = Grid::default();
    grid.resize(16, 16);
    assert!(b.bind_terrain(grid));
    assert!(b.configure(1, range_spec(6)));
    b.start_boarding(1, 1, false);
    assert!(b.search_region(0).is_some());
    for expected in [Some(3), None] {
        assert_eq!(b.hunt_nearest_foe(0), expected);
        assert_eq!(
            b.script_quarry_target(SIDE_ENEMY, &[1], &[], |_, _, _| true),
            expected
        );
        b.units[2].hp = 0;
    }
}

#[test]
fn quarry_search_respects_jumpjet_layer_without_disarming_local_defense() {
    use crate::battle::AIR_TARGET_HEIGHT;
    for kind in [KIND_INFANTRY, KIND_TANK] {
        let mut b = Battle::new(
            16,
            16,
            vec![
                u(1, SIDE_ENEMY, KIND_TANK, 6, 6),
                u(2, SIDE_PLAYER, kind, 8, 6),
            ],
            open_map(16, 16),
        );
        b.set_campaign(true);
        assert!(b.configure(1, range_spec(6)));
        assert!(b.set_mobility(2, MOBILITY_FLY));
        b.agents[1].motion.jet = 1;
        let find = |b: &mut Battle| b.script_quarry_target(SIDE_ENEMY, &[1], &[], |_, _, _| true);
        b.agents[1].motion.air_height = AIR_TARGET_HEIGHT - 1;
        assert_eq!(find(&mut b), Some(2));
        b.agents[1].motion.air_height = AIR_TARGET_HEIGHT;
        assert_eq!(find(&mut b), None);
        assert!(b.script_can_attack(SIDE_ENEMY, &[1], 2));
        b.prepare_targeting_index();
        assert_eq!(
            b.nearest_living_in_weapon_range_scan(0, SIDE_PLAYER),
            Some(2)
        );
        assert_eq!(
            b.try_nearest_living_in_weapon_range_spatial(0, SIDE_PLAYER),
            Some(Some(2))
        );
        b.agents[1].motion.air_height = AIR_TARGET_HEIGHT - 1;
        assert_eq!(find(&mut b), Some(2));
        // A conventional aircraft does not use a jumpjet's layer transitions.
        if kind == KIND_TANK {
            b.agents[1].motion.jet = 0;
            b.agents[1].motion.air_height = AIR_TARGET_HEIGHT;
            assert_eq!(find(&mut b), Some(2));
        }
    }
}

#[test]
fn mixed_air_contacts_use_real_coordinates_and_stable_ties() {
    let mut b = Battle::new(
        32,
        16,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 2, 8),
            u(2, SIDE_PLAYER, KIND_TANK, 5, 8),
            u(3, SIDE_ENEMY, KIND_TANK, 1, 8),
        ],
        open_map(32, 16),
    );
    for id in [1, 2] {
        assert!(b.set_mobility(id, MOBILITY_FLY));
    }
    assert!(b.configure(3, ground_primary_air_secondary(2, 4)));
    b.test_set_unit_xy(1, -3, 8);
    b.prepare_targeting_index();
    let pick = |b: &Battle| {
        b.nearest_hostile_from_cell(2, 4, |i| {
            let p = b.units[i];
            (chebyshev(1, 8, p.x, p.y) <= 4).then_some(p.id)
        })
    };
    assert_eq!(pick(&b), Some((0, 1)));
    let indexed = b.try_nearest_living_in_weapon_range_spatial(2, SIDE_PLAYER);
    assert_eq!(
        indexed,
        Some(b.nearest_living_in_weapon_range_scan(2, SIDE_PLAYER))
    );
    b.invalidate_targeting_index();
    assert_eq!(pick(&b), Some((0, 1)));
    b.test_set_unit_xy(1, -4, 8);
    b.prepare_targeting_index();
    assert_eq!(pick(&b), Some((1, 2)));
    b.test_set_unit_hp(1, 0);
    b.prepare_targeting_index();
    assert!(b.targeting.as_ref().unwrap().outside.is_empty());
}

#[test]
fn projected_grid_preserves_roster_rows_and_bucket_order_across_rebuilds() {
    let units = (0..2053)
        .map(|i| {
            u(
                i + 1,
                SIDE_ENEMY,
                KIND_TANK,
                (i % 73) as i32,
                (i / 73) as i32,
            )
        })
        .collect();
    let mut b = Battle::new(73, 67, units, open_map(73, 67));
    let mut expected = SpatialIndex::new(73, 67).unwrap();
    for stride in [1, 7, 0, 3] {
        let mut points = Vec::new();
        let mut outside = Vec::new();
        for (i, unit) in b.units.iter_mut().enumerate() {
            unit.hp = i32::from(stride != 0 && i.is_multiple_of(stride));
            unit.x = (i * 31 % 79) as i32 - 3;
            unit.y = (i * 29 % 67) as i32;
            if unit.hp > 0 {
                if (0..73).contains(&unit.x) {
                    points.push(Point {
                        id: i as u32,
                        x: unit.x as u16,
                        y: unit.y as u16,
                    });
                } else {
                    outside.push(i);
                }
            }
        }
        expected.rebuild(&points).unwrap();
        b.prepare_targeting_index();
        let state = b.targeting.as_ref().unwrap();
        assert!(state.ready);
        assert_eq!(state.outside, outside);
        for (x, y, r) in [
            (0, 0, 0),
            (31, 32, 1),
            (72, 66, 12),
            (32, 33, 32),
            (u16::MAX, 0, 12),
            (32, 32, u16::MAX),
        ] {
            assert!(
                state
                    .grid
                    .candidates(x, y, r)
                    .eq(expected.candidates(x, y, r))
            );
            if let Some(buckets) = state.grid.local_buckets(x, y, r) {
                assert!(
                    buckets
                        .flat_map(|(_, slice)| slice)
                        .eq(expected.candidates(x, y, r))
                );
            }
        }
    }
}

#[test]
fn off_grid_reinforcements_match_guard_events_and_random_draws() {
    let scene = || {
        let mut b = Battle::new(
            48,
            12,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 2, 2),
                u(2, SIDE_ENEMY, KIND_TANK, 1, 3),
                u(3, SIDE_PLAYER, KIND_TANK, 5, 4),
                u(4, SIDE_ENEMY, KIND_TANK, 7, 4),
            ],
            open_map(48, 12),
        );
        b.set_base_ai(true);
        b.set_passive_search(5, None);
        assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
        for id in 1..=4 {
            assert!(b.configure(id, ground_primary_air_secondary(4, 5)));
        }
        assert!(b.set_mobility(1, MOBILITY_FLY));
        b.test_set_unit_xy(1, -1, 2);
        b
    };
    let (mut fast, mut full) = (scene(), scene());
    full.targeting = None;
    let initial = fast.scenario_rng.clone();
    for _ in 0..64 {
        fast.tick();
        full.tick();
        assert_eq!(fast.units(), full.units());
        assert_eq!(fast.scenario_rng, full.scenario_rng);
        for (a, b) in fast.agents.iter().zip(&full.agents) {
            assert_eq!(a.order, b.order);
            assert_eq!(a.scan, b.scan);
        }
    }
    assert_ne!(fast.scenario_rng, initial);
}

#[test]
fn explicit_guard_includes_downhill_contacts_across_bucket_boundaries() {
    use crate::map::terrain::Grid;
    let mut b = Battle::new(
        64,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 25, 3),
            u(2, SIDE_ENEMY, KIND_TANK, 32, 3),
        ],
        open_map(64, 8),
    );
    let mut grid = Grid::default();
    grid.resize(64, 8);
    grid.get_mut(25, 3).unwrap().z = 4;
    assert!(b.bind_terrain(grid));
    assert!(b.configure(1, range_spec(5)));
    b.set_elevation_model(&ElevationModel::from_increments(4, |steps| {
        (steps * 2).min(2)
    }));
    for (guard, enabled, expected) in [(10, true, Some(2)), (10, false, None), (7, true, None)] {
        let mut gun = min_ballistics(0);
        gun.subject_to_elevation = enabled;
        assert!(b.configure_ballistics(1, gun, Ballistics::default()));
        assert!(b.configure_guard(1, guard, false));
        b.prepare_targeting_index();
        assert_eq!(
            b.nearest_living_in_weapon_range_scan(0, SIDE_ENEMY),
            expected
        );
        assert_eq!(
            b.try_nearest_living_in_weapon_range_spatial(0, SIDE_ENEMY),
            Some(expected)
        );
    }
}

#[test]
fn moving_sentry_checks_aircraft_near_its_body_and_ground_near_its_post() {
    let mut b = Battle::new(
        64,
        16,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 4, 6),
            u(2, SIDE_ENEMY, KIND_TANK, 6, 6),
        ],
        open_map(64, 16),
    );
    assert!(b.configure(1, ground_primary_air_secondary(3, 4)));
    for (mobility, post, target_x, expected) in [
        (crate::battle::MOBILITY_LAND, (48, 6), 6, None),
        (crate::battle::MOBILITY_LAND, (5, 6), 6, Some(2)),
        (MOBILITY_FLY, (48, 6), 6, Some(2)),
        (MOBILITY_FLY, (5, 6), 6, Some(2)),
        (MOBILITY_FLY, (48, 6), 48, None),
    ] {
        assert!(b.set_mobility(2, mobility));
        b.test_set_unit_xy(2, target_x, 6);
        b.prepare_targeting_index();
        let search = area::Search {
            post,
            radius: 8 * 256,
            explored: None,
            island: None,
        };
        for (name, source) in [
            ("oracle", ContactSource::Roster),
            ("index", ContactSource::Spatial),
        ] {
            let mut contacts = Vec::new();
            let result = b.scan_guard_contacts(0, SIDE_ENEMY, &mut contacts, source, Some(search));
            assert_eq!(result, Some(expected), "{name} post {post:?}, x={target_x}");
            assert!(contacts.len() <= 1);
        }
    }
}

#[test]
fn area_guard_rejects_a_stale_point_in_either_search_bucket() {
    let mut b = Battle::new(
        64,
        16,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 4, 6),
            u(2, SIDE_ENEMY, KIND_TANK, 6, 6),
            u(3, SIDE_ENEMY, KIND_TANK, 49, 6),
        ],
        open_map(64, 16),
    );
    assert!(b.configure(1, ground_primary_air_secondary(3, 4)));
    assert!(b.set_mobility(2, MOBILITY_FLY));
    let area = Some(area::Search {
        post: (48, 6),
        radius: 8 * 256,
        explored: None,
        island: None,
    });
    let scan =
        |b: &Battle, source| b.scan_guard_contacts(0, SIDE_ENEMY, &mut Vec::new(), source, area);
    // A stale aircraft in the second bucket must discard even a valid first pass.
    for (id, x) in [(3, 49), (2, 6)] {
        b.prepare_targeting_index();
        assert_eq!(scan(&b, ContactSource::Spatial), Some(Some(2)));
        b.test_set_unit_xy(id, x + 2, 6);
        assert_eq!(scan(&b, ContactSource::Spatial), None);
        let full = scan(&b, ContactSource::Roster);
        assert_eq!(full, Some(Some(2)));
        assert_eq!(acquire(&mut b, 0, SIDE_ENEMY, area), full.flatten());
        b.test_set_unit_xy(id, x, 6);
    }
}

#[test]
fn area_guard_merges_off_grid_air_and_ground_once_with_shared_or_split_centres() {
    let mut b = Battle::new(
        64,
        16,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 6),
            u(2, SIDE_ENEMY, KIND_TANK, 2, 6),
            u(3, SIDE_ENEMY, KIND_TANK, 3, 6),
            u(4, SIDE_ENEMY, KIND_TANK, 7, 6),
        ],
        open_map(64, 16),
    );
    assert!(b.configure(1, ground_primary_air_secondary(3, 4)));
    assert!(b.set_mobility(3, MOBILITY_FLY));
    for id in [2, 3] {
        b.test_set_unit_xy(id, -1, 6);
    }
    b.prepare_targeting_index();
    for post in [(1, 6), (2, 6)] {
        let area = Some(area::Search {
            post,
            radius: 8 * 256,
            explored: None,
            island: None,
        });
        let scan = |source| {
            let mut contacts = Vec::new();
            let found = b.scan_guard_contacts(0, SIDE_ENEMY, &mut contacts, source, area);
            assert!(contacts.iter().map(|c| b.units[c.index].id).eq([3, 2, 4]));
            found
        };
        let full = scan(ContactSource::Roster);
        assert!(matches!(full, Some(Some(2 | 3))));
        assert_eq!(scan(ContactSource::Spatial), full);
    }
}

fn assert_team_matches_scan(b: &mut Battle, attacker: u32, side: u8) -> Option<u32> {
    let ui = b.index_of(attacker).unwrap();
    b.prepare_team_search();
    let team = b
        .try_nearest_living_in_weapon_range_spatial(ui, side)
        .expect("active index");
    let scan = b.nearest_living_in_weapon_range_scan(ui, side);
    assert_eq!(team, scan, "attacker {attacker} side {side}");
    team
}

#[test]
fn with_team_searches_air_and_oob_match_full_scan() {
    let mut b = Battle::new(
        32,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 6, 3),
            u(3, SIDE_PLAYER, KIND_TANK, 5, 3),
            u(9, SIDE_ENEMY, KIND_TANK, 5, 3),
        ],
        open_map(32, 8),
    );
    assert!(b.set_mobility(1, MOBILITY_FLY));
    assert!(b.set_mobility(3, MOBILITY_FLY));
    // Near on-map flyer at dist 1; just-off-map flyer at Chebyshev 6.
    assert!(b.configure(9, ground_primary_air_secondary(2, 8)));
    b.test_set_unit_xy(3, -1, 3);

    b.with_team_searches(|b| {
        assert!(b.targeting.as_ref().is_some_and(|s| s.team_phase));
        b.prepare_team_search();
        let state = b.targeting.as_ref().unwrap();
        assert!(state.ready);
        let outside = &state.outside;
        assert!(outside.contains(&b.index_of(1).unwrap()));
        assert!(outside.contains(&b.index_of(3).unwrap()));
        assert!(!outside.contains(&b.index_of(9).unwrap()));

        assert_eq!(assert_team_matches_scan(b, 9, SIDE_PLAYER), Some(1));

        b.test_set_unit_hp(1, 0);
        b.invalidate_targeting_index();
        assert_eq!(assert_team_matches_scan(b, 9, SIDE_PLAYER), Some(3));
    });

    let state = b.targeting.as_ref().unwrap();
    assert!(!state.team_phase);
    assert!(!state.ready);
}

#[test]
fn defense_only_reuses_verified_buckets_for_the_same_owner() {
    let mut b = Battle::new(
        544,
        16,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 28, 4),
            u(2, SIDE_PLAYER, KIND_TANK, 31, 4),
            u(3, SIDE_ENEMY, KIND_TANK, 35, 4),
            u(4, SIDE_PLAYER, KIND_TANK, 58, 4),
            u(5, SIDE_PLAYER, KIND_TANK, 30, 3),
            u(6, SIDE_PLAYER, KIND_TANK, 515, 4),
            u(7, SIDE_ENEMY, KIND_TANK, 513, 4),
        ],
        open_map(544, 16),
    );
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
    for id in 1..=7 {
        assert!(b.configure(id, range_spec(4)));
    }
    b.abilities.rows[4].attack_friendlies = true;
    b.prepare_targeting_index();
    let mut cache = defense::FriendlyBuckets::default();
    let scan = |b: &Battle, i: usize, source: ContactSource<'_>| {
        let mut contacts = Vec::new();
        let target = b.scan_guard_contacts(i, b.hostile_side_hint(i), &mut contacts, source, None);
        let ids: Vec<_> = contacts.iter().map(|c| b.units[c.index].id).collect();
        (target, ids)
    };
    // The first guard sees no enemies. The mixed bucket still has one
    // in reach of the next guard. The last pair collides with slot zero.
    for i in [0, 1, 2, 4, 5, 0, 1] {
        let expected = scan(&b, i, ContactSource::Spatial);
        let actual = scan(&b, i, ContactSource::Defense(&mut cache));
        assert_eq!(actual, expected, "guard={i}");
        match i {
            0 => {
                assert_eq!(cache[0], Some((0, SIDE_PLAYER)));
                assert_eq!(cache[1], None);
            }
            1 => assert!(actual.1.contains(&3)),
            2 => assert!(actual.1.contains(&2)),
            4 => assert!(actual.1.contains(&1)),
            5 => assert!(actual.1.contains(&7)),
            _ => unreachable!(),
        }
    }
    // A subsequent observation cannot trust the previous snapshot.
    b.test_set_unit_xy(2, 32, 4);
    let mut fresh = defense::FriendlyBuckets::default();
    assert_eq!(scan(&b, 0, ContactSource::Defense(&mut fresh)).0, None);
    assert_eq!(fresh[0], None);
}

#[test]
fn defense_observations_share_live_damage_estimates_in_roster_order() {
    use crate::battle::Order;

    fn scene(dense: bool, delay: u16) -> Battle {
        let mut units = vec![
            u(1, SIDE_PLAYER, KIND_TANK, 4, 4),
            u(2, SIDE_PLAYER, KIND_TANK, 4, 5),
            u(3, SIDE_ENEMY, KIND_TANK, 5, 4),
            u(4, SIDE_ENEMY, KIND_TANK, 6, 5),
        ];
        if dense {
            // Fill the arena on the first query. The second guard must
            // still run a live search, with the first reservation applied.
            for i in 0..24 {
                units.push(u(
                    5 + i,
                    SIDE_ENEMY,
                    KIND_TANK,
                    8 + (i % 3) as i32,
                    2 + (i / 3) as i32,
                ));
            }
        }
        let mut b = Battle::new(16, 16, units, open_map(16, 16));
        b.set_base_ai(true);
        b.set_passive_search(delay, None);
        assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
        b.tick = 60;
        for i in 0..2 {
            assert!(b.configure(b.units[i].id, range_spec(6)));
            b.agents[i].search.vhp_scan = VhpScan::Strong;
            b.units[i + 2].hp = 12;
        }
        b.prepare_targeting_index();
        b
    }

    let mut blocks = [DefenseBlock::default(), DefenseBlock::default()];
    for (dense, delay) in [(false, 0), (true, 0), (true, 5), (false, 5)] {
        let mut direct = scene(dense, delay);
        let mut split = scene(dense, delay);
        direct.apply_defense(0..2, None);
        let cut = if dense { 2 } else { 1 };
        let before = split.save_stamp();
        // The second block may complete first or be empty on reuse.
        blocks[1].observe(&split, cut..2);
        blocks[0].observe(&split, 0..cut);
        assert_eq!(blocks[1].rows(), cut..2);
        assert_eq!(blocks[0].choose(&mut split, 0), Some(Some(3)));
        if dense {
            assert_eq!(blocks[0].choose(&mut split, 1), None);
        } else {
            assert_eq!(blocks[1].choose(&mut split, 1), Some(Some(3)));
        }
        assert_eq!(split.save_stamp(), before);
        for block in &blocks {
            split.apply_defense(block.rows(), Some(block));
        }
        for (i, target) in [(0, 3), (1, 4)] {
            assert_eq!(split.agents[i].order, Order::Guard { target });
            assert_eq!(split.agents[i].order, direct.agents[i].order);
            assert_eq!(split.agents[i].scan, direct.agents[i].scan);
            assert_eq!(split.agents[i + 2].estimate.value(12), Some(0));
        }
        assert_eq!(split.scenario_rng, direct.scenario_rng);
        assert_eq!(split.save_stamp(), direct.save_stamp());
    }
}

#[test]
fn contact_filters_follow_treaties_and_same_side_exceptions() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_PLAYER, KIND_TANK, 2, 1),
            u(3, SIDE_ENEMY, KIND_TANK, 3, 1),
        ],
        open_map(8, 4),
    );
    assert!(b.configure(1, range_spec(5)));
    let admits = |b: &Battle, side| {
        let filter = b.contact_filter(0, side, b.mends(0));
        [0, 1, 2].map(|i| filter.accepts(b, 0, i))
    };
    // Without a skirmish roster callers can request an exact display side.
    assert_eq!(admits(&b, SIDE_PLAYER), [false, true, false]);
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
    assert_eq!(admits(&b, SIDE_PLAYER), [false, false, true]);

    b.set_campaign(true);
    for (id, owner) in [(1, 10), (2, 11), (3, 12)] {
        b.assign_mission_house(id, owner);
    }
    b.set_house_alliance(10, 12, true);
    assert_eq!(admits(&b, SIDE_ENEMY), [false, true, false]);
    b.set_house_alliance(10, 11, true);
    assert_eq!(admits(&b, SIDE_ENEMY), [false; 3]);

    b.set_campaign(false);
    b.abilities.rows[0].attack_friendlies = true;
    assert_eq!(admits(&b, SIDE_ENEMY), [false, true, true]);
    assert!(b.status_berserk_start(0, 10));
    b.abilities.rows[2].berserk_friendly = true;
    assert_eq!(admits(&b, SIDE_ENEMY), [false, true, false]);

    let mut repair = range_spec(5);
    repair.damage = -12;
    assert!(b.configure(1, repair));
    b.units[1].hp = 25;
    b.units[2].hp = 25;
    b.abilities.rows[1].berserk_friendly = true;
    assert_eq!(admits(&b, SIDE_ENEMY), [false, true, false]);
}

#[test]
fn team_bucket_edges_keep_the_full_ordered_contact_list() {
    use super::super::abilities::UnitAbilityBind;
    let mut b = Battle::new(
        96,
        48,
        vec![
            u(1, SIDE_ENEMY, KIND_TANK, 31, 8),
            u(2, SIDE_PLAYER, KIND_BASE, 19, 7),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 32, 8),
            u(4, SIDE_PLAYER, KIND_TANK, 59, 10),
            u(5, SIDE_PLAYER, KIND_TANK, 58, 10),
            u(6, SIDE_PLAYER, KIND_INFANTRY, 35, 9),
            u(7, SIDE_PLAYER, KIND_INFANTRY, 35, 9),
        ],
        open_map(96, 48),
    );
    assert!(b.reserve_structure(2, 9, 2));
    assert!(b.set_mobility(4, MOBILITY_FLY));
    assert!(b.configure(1, ground_primary_air_secondary(5, 5)));
    assert!(b.configure_abilities(
        3,
        UnitAbilityBind {
            cloakable: true,
            ..UnitAbilityBind::default()
        },
    ));
    b.tick_abilities();
    assert!(b.is_cloaked(3));
    b.with_team_searches(|b| {
        for guard in [0, 1, 5, 16, 32] {
            assert!(b.configure_guard(1, guard, false));
            b.prepare_team_search();
            let scan = |source| {
                let mut contacts = Vec::new();
                let hit = b
                    .scan_guard_contacts(0, SIDE_PLAYER, &mut contacts, source, None)
                    .expect("valid query");
                let ids: Vec<_> = contacts.iter().map(|c| b.units[c.index].id).collect();
                (hit, ids)
            };
            let expected = scan(ContactSource::Roster);
            assert_ne!(expected.0, Some(3));
            assert!(expected.1.contains(&4));
            if guard == 5 {
                assert!(expected.1.contains(&2));
                assert!(!expected.1.contains(&5));
            }
            assert_eq!(scan(ContactSource::Spatial), expected, "guard={guard}");
        }
        // A stale anchor in the unused part of the edge bucket might now
        // stand beside the attacker. It must trigger the full retry.
        assert!(b.configure_guard(1, 5, false));
        b.prepare_team_search();
        b.test_set_unit_xy(5, 32, 9);
        assert_eq!(
            b.try_nearest_living_in_weapon_range_spatial(0, SIDE_PLAYER),
            None
        );
        let expected = b.nearest_living_in_weapon_range_scan(0, SIDE_PLAYER);
        assert_eq!(b.nearest_living_in_weapon_range(0, SIDE_PLAYER), expected);
    });
}

#[test]
fn with_team_searches_tied_contacts_match_full_scan() {
    let mut ground = Battle::new(
        7,
        3,
        vec![
            u(10, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 4, 1),
            u(7, SIDE_ENEMY, KIND_TANK, 2, 1),
        ],
        open_map(7, 3),
    );
    assert!(ground.configure(7, range_spec(3)));
    ground.with_team_searches(|b| {
        // Equal Chebyshev distance 2: west wins in both paths.
        assert_eq!(assert_team_matches_scan(b, 7, SIDE_PLAYER), Some(10));
    });

    let mut air = Battle::new(
        12,
        10,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 4),
            u(2, SIDE_ENEMY, KIND_TANK, 5, 5),
            u(3, SIDE_ENEMY, KIND_TANK, 5, 3),
        ],
        open_map(12, 10),
    );
    assert!(air.configure(1, range_spec(8)));
    assert!(air.set_mobility(2, MOBILITY_FLY));
    assert!(air.set_mobility(3, MOBILITY_FLY));
    air.with_team_searches(|b| {
        // Same insertion-order tie as the ordinary spatial path.
        assert_eq!(assert_team_matches_scan(b, 1, SIDE_ENEMY), Some(2));
    });
}

#[test]
fn with_team_searches_rebuilds_after_an_insert_invalidates_the_index() {
    let mut b = Battle::new(
        40,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 8, 0),
            u(9, SIDE_ENEMY, KIND_INFANTRY, 5, 0),
        ],
        open_map(40, 4),
    );
    assert!(b.configure(9, range_spec(4)));

    b.with_team_searches(|b| {
        assert_eq!(assert_team_matches_scan(b, 9, SIDE_PLAYER), Some(1));
        assert!(b.targeting.as_ref().unwrap().ready);

        // Production inserts call `on_unit_row_insert`, which drops the index.
        assert!(b.reinforce(u(12, SIDE_PLAYER, KIND_INFANTRY, 6, 0)));
        assert!(!b.targeting.as_ref().unwrap().ready);

        assert_eq!(assert_team_matches_scan(b, 9, SIDE_PLAYER), Some(12));
        assert!(b.targeting.as_ref().unwrap().ready);
        assert!(
            !b.targeting
                .as_ref()
                .unwrap()
                .outside
                .contains(&b.index_of(12).unwrap())
        );
    });
}

#[test]
fn team_search_covers_air_beyond_ground_rings_after_takeoff() {
    let mut b = Battle::new(
        110,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 100, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 1),
        ],
        open_map(110, 4),
    );
    let mut spec = ground_primary_air_secondary(3, 8);
    spec.secondary.as_mut().unwrap().range_256 = i32::MAX;
    assert!(b.configure(2, spec));
    b.with_team_searches(|b| {
        assert_eq!(assert_team_matches_scan(b, 2, SIDE_PLAYER), None);
        assert!(b.set_mobility(1, MOBILITY_FLY));
        assert_eq!(assert_team_matches_scan(b, 2, SIDE_PLAYER), Some(1));
    });
}

#[test]
fn selling_a_structure_between_team_orders_rebuilds_ground_and_air_indices() {
    let mut b = Battle::new(
        40,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 25, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 1, 1),
            u(3, SIDE_PLAYER, KIND_TANK, 5, 1),
        ],
        open_map(40, 6),
    );
    assert!(b.configure(2, range_spec(8)));
    assert!(b.set_mobility(3, MOBILITY_FLY));
    b.with_team_searches(|b| {
        assert_eq!(assert_team_matches_scan(b, 2, SIDE_PLAYER), Some(3));
        assert_eq!(b.sell_owned_structures(SIDE_PLAYER, &[1]), [1]);
        assert!(!b.targeting.as_ref().unwrap().ready);
        assert_eq!(assert_team_matches_scan(b, 2, SIDE_PLAYER), Some(3));
    });
}

#[test]
fn cancelled_ingress_refreshes_the_team_search_at_the_door() {
    let mut b = Battle::new(
        32,
        12,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 10, 5),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 10, 5),
            u(3, SIDE_ENEMY, KIND_TANK, 6, 5),
        ],
        open_map(32, 12),
    );
    assert!(b.configure(3, range_spec(9)));
    b.ensure_occupancy();
    b.agents[1].garrison_target = Some(1);
    b.with_team_searches(|b| {
        b.prepare_team_search();
        assert!(b.targeting.as_ref().unwrap().ready);
        b.cancel_garrison(&[2]);
        assert!(!b.on_shelter_footprint(1, 0));
        assert!(!b.targeting.as_ref().unwrap().ready);
        assert!(assert_team_matches_scan(b, 3, SIDE_PLAYER).is_some());
    });
}

#[test]
fn distributed_contacts_rotate_with_identical_live_and_batched_selection() {
    let setup = || {
        let units = vec![
            u(1, SIDE_PLAYER, KIND_TANK, 4, 4),
            u(2, SIDE_ENEMY, KIND_TANK, 5, 4),
            u(3, SIDE_ENEMY, KIND_TANK, 4, 5),
        ];
        let mut b = Battle::new(16, 16, units, open_map(16, 16));
        b.set_base_ai(true);
        b.set_passive_search(0, None);
        assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
        b.tick = 60;
        assert!(b.configure(1, range_spec(6)));
        b.agents[0].distribution = Some(Default::default());
        b.prepare_targeting_index();
        b
    };
    let (mut live, mut batched) = (setup(), setup());
    let mut block = DefenseBlock::default();
    let mut targets = Vec::new();
    for _ in 0..4 {
        let before = batched.save_stamp();
        block.observe(&batched, 0..1);
        assert_eq!(before, batched.save_stamp());
        let side = live.hostile_side_hint(0);
        let id = acquire_in_range(&mut live, 0, side).unwrap();
        assert_eq!(block.choose(&mut batched, 0), Some(Some(id)));
        targets.push(id);
        live.finish_distributed_shot(0, id);
        batched.finish_distributed_shot(0, id);
        assert_eq!(live.save_stamp(), batched.save_stamp());
    }
    assert_ne!(targets[0], targets[1]);
    assert_eq!(targets[..2], targets[2..]);
}
