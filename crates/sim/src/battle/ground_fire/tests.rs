use super::*;
use crate::battle::{Ballistics, KIND_TANK, OrderTarget, SIDE_ENEMY, SIDE_PLAYER, Unit};
use crate::orders::{OrderFocus, OrderKind, OrderSpec};
use alloc::vec;

fn scene() -> Battle {
    let tank = |id, side, x, y| Unit {
        id,
        side,
        kind: KIND_TANK,
        x,
        y,
        hp: 240,
    };
    let mut b = Battle::new(
        20,
        20,
        vec![
            tank(1, SIDE_PLAYER, 2, 2),
            tank(2, SIDE_PLAYER, 4, 2),
            tank(3, SIDE_ENEMY, 18, 18),
        ],
        vec![false; 400],
    );
    let gun = Ballistics {
        affects_allies: true,
        ..Default::default()
    };
    assert!(b.configure_ballistics(1, gun, Ballistics::default()));
    b
}

#[test]
fn installed_gun_only_accepts_reachable_orders_without_blocking_other_members() {
    use crate::battle::{BuildingUse, MemberAction, Quarters, UnitSpec};
    let unit = |id, side, kind, x| Unit {
        id,
        side,
        kind,
        x,
        y: 2,
        hp: 5000,
    };
    let mut b = Battle::new(
        32,
        5,
        vec![
            unit(1, SIDE_PLAYER, KIND_BASE, 3),
            unit(2, SIDE_PLAYER, KIND_TANK, 2),
            unit(3, SIDE_PLAYER, KIND_TANK, 8),
            unit(4, SIDE_ENEMY, KIND_BASE, 24),
            unit(5, SIDE_PLAYER, KIND_BASE, 19),
        ],
        vec![false; 160],
    );
    assert!(b.configure_quarters(
        1,
        Quarters {
            bunker: true,
            ..Quarters::default()
        }
    ));
    assert!(b.configure_quarters(
        2,
        Quarters {
            bunkerable: true,
            ..Quarters::default()
        }
    ));
    b.configure_driveway(1, Some(0), None, 0);
    assert!(b.configure_lift(1, 1, 1, 1));
    assert!(b.configure_lift(2, 0, 1, 1));
    assert!(b.enter(&[2], 1, BuildingUse::TankBunker));
    for _ in 0..130 {
        b.tick();
    }
    assert_eq!(b.bunker_host(2), Some(1));
    assert!(b.configure(
        2,
        UnitSpec {
            max_hp: 5000,
            targets: TARGETS_ALL,
            range_256: 3 * 256,
            damage: 40,
            rof: 20,
            speed: 6,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    b.set_bunker_combat(1000, 1000, 2);
    assert_eq!(b.ground_attack_reach(&[2], 8, 2), Some(true));
    assert_eq!(b.ground_attack_reach(&[2], 9, 2), None);
    assert_eq!(b.ground_attack_reach(&[2, 3], 15, 2), Some(false));
    assert!(b.can_force_attack(&[2], 3));
    assert!(!b.can_force_attack(&[2], 5));
    assert!(!b.can_player_attack(&[2], 4));
    assert!(!b.can_force_attack(&[2], 4));
    assert_eq!(b.group_pointer(&[2], 4), None);
    assert_eq!(b.group_pointer(&[2, 3], 4), Some(MemberAction::Fire));
    let cell = |x| OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x, y: 2 });
    assert_eq!(b.issue_player_orders(&[2], cell(8)), 1);
    assert_eq!(b.order_attack(&[2], 4, true), 0);
    assert_eq!(b.order_force_attack(&[2], 5, true), 0);
    assert_eq!(b.issue_player_orders(&[2, 3], cell(15)), 1);
    assert_eq!(b.order_force_attack(&[2, 3], 5, false), 1);
    assert_eq!(b.order_attack_now(&[2, 3], 4), &[3]);
    assert_eq!(
        b.player_order_target(2),
        Some(OrderTarget::AttackGround { x: 8, y: 2 })
    );
    assert_eq!(b.unit_order_depth(2), 0);
    assert_eq!(b.order_force_attack(&[2], 3, false), 1);
}

fn boarder_scene() -> Battle {
    let mut b = scene();
    assert!(b.configure_ballistics(
        1,
        Ballistics {
            limbo_launch: true,
            ..Default::default()
        },
        Ballistics::default()
    ));
    assert!(b.configure_warhead(
        1,
        0,
        crate::battle::WarheadEffects {
            parasite: true,
            ..Default::default()
        }
    ));
    b
}

#[test]
fn a_drive_drops_an_empty_cell_at_the_next_attack_visit_and_keeps_its_route() {
    for x in [3, 16] {
        let mut b = boarder_scene();
        assert!(b.configure_locomotor(1, crate::battle::LocomotorKind::Drive));
        assert!(b.configure_motion(1, 65));
        b.set_ground_move_ticks(14);
        b.set_infantry_attack_ticks(22);
        b.set_infantry_guard_ticks(26, 26, 26, 27);
        b.abilities.rows[0].guard_area = true;
        let cell = OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x, y: 3 });
        assert_eq!(b.issue_player_orders(&[1], cell), 1);
        b.admit_drive_order(0);
        b.visit_ground_guard(0);
        let due = b.agents[0].scan.visit;
        assert!((22..=24).contains(&due));
        b.ensure_occupancy();
        let goal = b.ground_firing_destination(0, x, 3);
        assert_eq!(goal.is_some(), x == 16);
        assert_ne!(goal, Some((x, 3)));
        let expected = goal.map_or(Order::Idle, |(x, y)| Order::Move { x, y });
        b.tick = due - 1;
        b.visit_ground_guard(0);
        assert!(matches!(b.agents[0].order, Order::AttackGround { .. }));
        b.tick = due;
        b.visit_ground_guard(0);
        assert_eq!(b.agents[0].order, expected);
        assert_eq!(b.agents[0].firing_goal, None);
    }
}

#[test]
fn a_forced_cell_attack_keeps_the_boarders_approach_but_cannot_launch() {
    let mut b = boarder_scene();
    assert_eq!(b.ground_attack_reach(&[1], 16, 3), Some(false));
    assert_eq!(b.ground_attack_reach(&[1, 2], 16, 3), Some(false));
    let cell = OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x: 16, y: 3 });
    assert_eq!(b.issue_player_orders(&[1, 2], cell), 2);
    b.ensure_occupancy();
    let (x, y) = b.ground_firing_destination(0, 16, 3).unwrap();
    assert_ne!((x, y), (16, 3));
    assert_eq!(b.agents[0].order, Order::Move { x, y });
    assert_eq!(
        b.player_order_target(2),
        Some(OrderTarget::AttackGround { x: 16, y: 3 })
    );
    b.set_campaign(true);
    assert!(b.script_attack_ground(SIDE_PLAYER, &[1], 3, 3));
    b.collect_actor_shot(0);
    assert!(b.shot_buf.is_empty());
    assert_eq!(b.ground_firing_destination(0, 3, 3), None);
    assert!(b.order_idle(1));
}

#[test]
fn force_is_explicit_and_survives_the_launch_pass() {
    let mut b = scene();
    assert!(!b.can_player_attack(&[1], 2));
    assert!(!b.can_force_attack(&[2], 2));
    assert!(b.can_force_attack(&[1], 2));
    assert_eq!(b.order_force_attack(&[1], 2, false), 1);
    b.tick();
    assert!(b.shots().iter().any(|s| s.from == 1 && s.to == 2));
    assert!(b.units[1].hp < 240);
    assert!(!b.combat_may_target(1, 0));
    assert_eq!(
        b.player_order_target(1),
        Some(OrderTarget::Attack { target: 2 })
    );
    b.order_stop(&[1]);
    assert!(!b.directed_fire(0, 1));
}

#[test]
fn force_cell_keeps_a_fixed_target_through_queue_fire_and_stop() {
    let mut b = scene();
    let focus = |x| OrderSpec {
        kind: OrderKind::ForceAttack,
        focus: OrderFocus::Cell { x, y: 3 },
        queued: true,
    };
    assert_eq!(b.ground_attack_reach(&[1], 3, 3), Some(true));
    assert_eq!(b.ground_attack_reach(&[1], 16, 3), Some(false));
    assert_eq!(b.ground_attack_reach(&[3], 3, 3), None);
    assert_eq!(b.issue_player_orders(&[1], focus(-1)), 0);
    assert_eq!(b.issue_player_orders(&[1], focus(3)), 1);
    assert_eq!(b.unit_order_depth(1), 1);
    b.tick();
    assert_eq!(b.unit_order_depth(1), 0);
    assert!(b.shots().iter().all(|s| s.from != 1));
    b.tick();
    assert_eq!(
        b.player_order_target(1),
        Some(OrderTarget::AttackGround { x: 3, y: 3 })
    );
    assert!(
        b.shots()
            .iter()
            .any(|s| (s.from, s.to, s.tx, s.ty) == (1, 0, 3, 3))
    );
    assert_eq!(b.units[1].hp, 240);
    b.order_stop(&[1]);
    assert_eq!(b.player_order_target(1), None);
}

#[test]
fn shared_scenery_health_gates_damage_and_reopens_every_cell() {
    use crate::combat::debris::Blast;
    use crate::map::terrain::{Grid, TerrainObject};

    let mut b = scene();
    let mut grid = Grid::default();
    grid.resize(20, 20);
    let piece = TerrainObject {
        x: 7,
        y: 4,
        width: 2,
        height: 1,
        mask: 4,
        hp: 40,
        armor: 6,
        immune: false,
        legal_target: false,
    };
    assert!(grid.place_object(piece));
    assert!(!grid.place_object(TerrainObject { x: 6, ..piece }));
    assert!(!grid.get(6, 4).unwrap().terrain_object);
    assert!(grid.place_object(TerrainObject {
        y: 5,
        immune: true,
        ..piece
    }));
    let generation = grid.generation();
    assert!(b.bind_terrain(grid));
    assert_eq!(b.island_id(7, 4, false, 1), None);
    assert_eq!(b.terrain_fire_reach(&[1], 8, 4), None);
    b.agents[0].ballistics[0].terrain_fire = true;
    assert_eq!(
        b.terrain_fire_reach(&[1], 8, 4),
        b.ground_attack_reach(&[1], 8, 4)
    );
    assert!(b.order_ground_one(1, 8, 4));
    let before = b.save_stamp();
    let mut blast = Blast {
        damage: 40,
        spread_256: 384,
        edge_1000: 1000,
        ..Blast::default()
    };
    blast.verses[6] = 500;
    b.detonate_power(0, 1, (7, 4), blast, Default::default());
    assert_eq!(
        before,
        b.save_stamp(),
        "a non-wood hit must leave scenery alone"
    );
    blast.wood = true;
    b.detonate_power(0, 1, (7, 4), blast, Default::default());
    assert_ne!(before, b.save_stamp());
    let grid = b.terrain_grid().unwrap();
    assert_eq!(grid.object_at(8, 4).unwrap().hp, 20);
    assert_eq!(grid.generation(), generation);
    assert!(grid.get(8, 4).unwrap().object_blocks(false));
    assert!(!grid.get(8, 4).unwrap().object_blocks(true));
    b.detonate_power(0, 1, (8, 4), blast, Default::default());
    let grid = b.terrain_grid().unwrap();
    assert_eq!(grid.generation(), generation + 1);
    for x in [7, 8] {
        let cell = grid.get(x, 4).unwrap();
        assert!(!cell.terrain_object);
        assert_eq!(cell.occupy_bits, 0);
        assert!(grid.object_at(x, 4).is_none());
        assert_eq!(grid.object_at(x, 5).unwrap().hp, 40);
    }
    assert!(b.island_id(7, 4, false, 1).is_some());
    b.tick();
    assert_eq!(b.player_order_target(1), None);
    assert!(b.order_ground_one(1, 8, 4));
    b.tick();
    assert_eq!(
        b.player_order_target(1),
        Some(OrderTarget::AttackGround { x: 8, y: 4 })
    );
}

#[test]
fn intrinsic_immunity_blocks_cell_damage_but_keeps_ground_fire_and_forced_removal() {
    let mut b = scene();
    b.set_campaign(true);
    assert!(b.configure_abilities(
        2,
        crate::battle::UnitAbilityBind {
            damage_immune: true,
            ..Default::default()
        }
    ));
    let gun = Ballistics {
        spread_256: 256,
        affects_allies: true,
        ..Default::default()
    };
    assert!(b.configure_ballistics(1, gun, Ballistics::default()));
    assert!(!b.can_force_attack(&[1], 2));
    let spec = OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x: 4, y: 2 });
    assert_eq!(b.issue_player_orders(&[1], spec), 1);
    b.tick();
    assert!(b.shots().iter().any(|s| s.from == 1 && s.to == 0));
    b.scenario_damage(4, 2, 10);
    assert_eq!(b.power_damage(2, 10, 1, SIDE_PLAYER, false), 0);
    assert_eq!(b.units[1].hp, 240);
    assert_eq!(b.power_damage(2, 10, 1, SIDE_PLAYER, true), 10);
    b.scenario_destroy(&[2]);
    assert_eq!(b.index_of(2), None);
}

#[test]
fn cell_splash_is_resolved_at_impact_not_by_a_lock_on_the_occupant() {
    let mut b = scene();
    let gun = Ballistics {
        spread_256: 256,
        affects_allies: true,
        ..Default::default()
    };
    assert!(b.configure_ballistics(1, gun, Ballistics::default()));
    let spec = OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x: 4, y: 2 });
    assert_eq!(b.issue_player_orders(&[1], spec), 1);
    b.tick();
    assert!(b.shots().iter().any(|s| s.from == 1 && s.to == 0));
    assert!(b.units[1].hp < 240);
    assert_eq!(
        b.player_order_target(1),
        Some(OrderTarget::AttackGround { x: 4, y: 2 })
    );
}

#[test]
fn wall_click_follows_initial_ownership_and_selected_warhead() {
    use crate::battle::{FieldOverlay, KIND_BASE, WallMaterial};
    let mut b = scene();
    let mut grid = crate::map::terrain::Grid::default();
    grid.resize(20, 20);
    assert!(b.bind_terrain(grid));
    let wall = WallMaterial {
        overlay: 1,
        strength: 200,
        ..Default::default()
    };
    let fence = WallMaterial {
        overlay: 2,
        wood: true,
        ..wall
    };
    b.bind_wall_types(&[WallMaterial::default(), wall, fence]);
    let gun = Ballistics {
        wall: true,
        ..Default::default()
    };
    assert!(b.configure_ballistics(1, gun, Ballistics::default()));
    assert!(b.configure_ballistics(
        2,
        Ballistics {
            wood: true,
            ..Default::default()
        },
        Ballistics::default()
    ));
    assert!(b.field_add_overlay(FieldOverlay {
        x: 5,
        y: 2,
        overlay_id: 1,
        value: 0,
        wall_hp: 200
    }));
    b.bind_map_walls();
    assert!(b.wall_attack_reach(&[1], 5, 2).is_none());
    b.units[2].kind = KIND_BASE;
    b.bind_map_walls();
    assert!(b.wall_attack_reach(&[1], 5, 2).is_some());
    assert!(b.wall_attack_reach(&[2], 5, 2).is_none());
    assert!(b.build_wall(wall, SIDE_PLAYER, 6, 2));
    assert!(b.wall_attack_reach(&[1], 6, 2).is_none());
    assert!(b.build_wall(fence, SIDE_ENEMY, 7, 2));
    assert!(b.wall_attack_reach(&[2], 7, 2).is_some());
    assert!(b.field_clear_overlay(5, 2));
    assert!(b.wall_attack_reach(&[1], 5, 2).is_none());
    assert!(b.build_wall(fence, SIDE_PLAYER, 5, 2));
    assert!(b.wall_attack_reach(&[1], 5, 2).is_none());
}

#[test]
fn equidistant_map_wall_uses_placement_order_and_keeps_its_owner() {
    use crate::battle::{FieldOverlay, KIND_BASE};
    let mut b = scene();
    b.units[1].kind = KIND_BASE;
    b.units[2].kind = KIND_BASE;
    b.units[2].x = 8;
    b.units[2].y = 2;
    b.start_object_visits(&[(3, 0), (2, 0)]);
    let mut grid = crate::map::terrain::Grid::default();
    grid.resize(20, 20);
    assert!(b.bind_terrain(grid));
    assert!(b.field_add_overlay(FieldOverlay {
        x: 6,
        y: 2,
        overlay_id: 1,
        value: 0,
        wall_hp: 200
    }));
    b.bind_map_walls();
    assert_eq!(b.wall_house(6, 2), Some((SIDE_ENEMY, None)));
    b.units[2].side = SIDE_PLAYER;
    b.bind_map_walls();
    assert_eq!(b.wall_house(6, 2), Some((SIDE_ENEMY, None)));
}
