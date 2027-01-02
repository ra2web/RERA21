use super::super::{
    Battle, KIND_BASE, KIND_INFANTRY, KIND_TANK, MOBILITY_FLY, Order, SIDE_ENEMY, SIDE_PLAYER,
    Unit, default_hp,
};
use crate::map::terrain::CellLevel;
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
    vec![false; (w as usize) * (h as usize)]
}

fn levels_flat(w: i32, h: i32, z: u8) -> Vec<u8> {
    vec![z; (w as usize) * (h as usize)]
}

fn cell(w: i32, x: i32, y: i32) -> usize {
    (y as usize) * (w as usize) + (x as usize)
}

#[test]
fn a_walkable_apron_still_admits_the_neighbouring_turn() {
    let mut b = Battle::new(
        20,
        20,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 9, 7),
            u(2, SIDE_PLAYER, KIND_TANK, 11, 12),
        ],
        open_map(20, 20),
    );
    assert!(b.reserve_structure(1, 4, 3));
    assert!(b.set_refinery_access(1, true));
    let mover = b.ground_mover_facts(2, super::MOBILITY_LAND);
    let corridor = b.flat_corridor((11, 12), (13, 6), &mover).unwrap();
    assert!(b.passable_for(12, 9, 2));
    assert!(b.in_corridor(corridor, (13, 10), cell(20, 13, 10), &mover));
    assert!(b.remove_structure(1));
    assert!(!b.in_corridor(corridor, (13, 10), cell(20, 13, 10), &mover));
}

#[test]
fn cheaper_approach_to_rough_goal_tracks_live_occupancy() {
    use crate::map::terrain::{Grid, LandKind, pack_deck};
    let mut b = Battle::new(
        4,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_PLAYER, KIND_TANK, 2, 1),
        ],
        open_map(4, 2),
    );
    let mut grid = Grid::default();
    grid.resize(4, 2);
    grid.get_mut(3, 1).unwrap().land = LandKind::Rough;
    assert!(b.bind_terrain(grid));
    let goal = pack_deck(cell(4, 3, 1), false);
    // A blocked (2,1) queues (2,0) through two diagonals first. Two
    // eastward steps improve that cost before the rough approach.
    for airborne in [false, true, false] {
        let mode = if airborne {
            MOBILITY_FLY
        } else {
            super::MOBILITY_LAND
        };
        assert!(b.set_mobility(2, mode));
        let first = if airborne { (1, 1) } else { (1, 0) };
        assert_eq!(b.ground_step((0, 0), (3, 1), 1), Some(first));
        assert_eq!(b.ground_path.g[pack_deck(cell(4, 2, 0), false)], 2004);
        // Both routes pay two clear cells, a rough cell and E+E+SE.
        assert_eq!(b.ground_path.g[goal], 4010);
        assert_eq!(b.following_ground_step(), airborne.then_some((2, 1)));
    }
}

#[test]
fn flat_decks_match_plain_grid_on_turns_and_retargeting() {
    use crate::map::terrain::Grid;
    for (w, h) in [(2, 7), (9, 6), (64, 64)] {
        let mut blocked = open_map(w, h);
        for x in 0..w {
            blocked[cell(w, x, 2)] = x != 1;
        }
        let units = vec![u(1, SIDE_PLAYER, KIND_TANK, 0, 0)];
        let mut plain = Battle::new(w, h, units.clone(), blocked.clone());
        let mut detailed = Battle::new(w, h, units, blocked);
        let mut grid = Grid::default();
        grid.resize(w as u16, h as u16);
        assert!(detailed.bind_terrain(grid));
        for goal in [(0, h - 1), (w - 1, h - 1), (w - 1, 0), (0, h - 1)] {
            let step = plain.ground_step((0, 0), goal, 1);
            assert!(step.is_some());
            assert_eq!(detailed.ground_step((0, 0), goal, 1), step);
            assert_eq!(
                detailed.following_ground_step(),
                plain.following_ground_step()
            );
            assert!(!detailed.last_path_on_bridge());
        }
    }
}

#[test]
fn drive_bend_uses_the_second_parent_edge_and_expires_on_the_next_search() {
    use crate::map::terrain::Grid;
    for detailed in [false, true] {
        let mut blocked = vec![true; 15];
        for (x, y) in [(0, 0), (1, 0), (2, 1), (3, 1), (4, 2)] {
            blocked[cell(5, x, y)] = false;
        }
        let mut b = Battle::new(5, 3, vec![u(1, SIDE_PLAYER, KIND_TANK, 0, 0)], blocked);
        if detailed {
            let mut grid = Grid::default();
            grid.resize(5, 3);
            assert!(b.bind_terrain(grid));
        }
        assert_eq!(b.ground_step((0, 0), (4, 2), 1), Some((1, 0)));
        assert_eq!(b.following_ground_step(), Some((2, 1)));
        assert_eq!(b.ground_step((0, 0), (1, 0), 1), Some((1, 0)));
        assert_eq!(b.following_ground_step(), None);
        assert_eq!(b.ground_step((0, 0), (4, 2), 1), Some((1, 0)));
        assert_eq!(b.following_ground_step(), Some((2, 1)));
        assert_eq!(b.ground_step((0, 0), (0, 0), 1), None);
        assert_eq!(b.following_ground_step(), None);
    }
}

#[test]
fn drive_bend_does_not_reserve_two_straight_edges_before_a_later_turn() {
    let mut blocked = vec![true; 8];
    for (x, y) in [(0, 0), (1, 0), (2, 0), (3, 1)] {
        blocked[cell(4, x, y)] = false;
    }
    let mut b = Battle::new(4, 2, vec![u(1, SIDE_PLAYER, KIND_TANK, 0, 0)], blocked);
    assert_eq!(b.ground_step((0, 0), (3, 1), 1), Some((1, 0)));
    assert_eq!(b.following_ground_step(), None);
    assert_eq!(b.ground_step((0, 0), (2, 0), 1), Some((1, 0)));
    assert_eq!(b.following_ground_step(), None);
}

#[test]
fn drive_bend_rejects_bare_height_steps_and_low_spans() {
    use crate::map::terrain::{BridgeDeck, Grid};
    let mut blocked = open_map(3, 2);
    blocked[cell(3, 1, 0)] = true;
    let mut b = Battle::new(3, 2, vec![u(1, SIDE_PLAYER, KIND_TANK, 0, 0)], blocked);
    let mut grid = Grid::default();
    grid.resize(3, 2);
    assert!(b.bind_terrain(grid.clone()));
    assert_eq!(b.ground_step((0, 0), (2, 0), 1), Some((1, 1)));
    assert_eq!(b.following_ground_step(), Some((2, 0)));
    grid.get_mut(2, 0).unwrap().z = 1;
    assert!(b.bind_terrain(grid.clone()));
    assert_eq!(b.ground_step((0, 0), (2, 0), 1), Some((1, 1)));
    assert_eq!(b.following_ground_step(), None);
    grid.get_mut(2, 0).unwrap().z = 0;
    assert!(grid.set_bridge(1, 1, BridgeDeck::Low, 0, None));
    assert!(b.bind_terrain(grid));
    assert_eq!(b.ground_step((0, 0), (2, 0), 1), Some((1, 1)));
    assert_eq!(b.following_ground_step(), None);
}

fn sloped_drive(start: (i32, i32)) -> Battle {
    use crate::map::terrain::{Grid, LandKind};
    let mut b = Battle::new(
        12,
        10,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, start.0, start.1),
            u(2, SIDE_ENEMY, KIND_BASE, 11, 9),
        ],
        open_map(12, 10),
    );
    let mut grid = Grid::default();
    grid.resize(12, 10);
    // Two turns on a four-level rise. The inside corners are
    // impassable even though their TMP tiles also carry a slope.
    for (x, y, z, slope, terrain) in [
        (6, 2, 2, 0, 14),
        (5, 3, 2, 6, 13),
        (4, 4, 3, 3, 13),
        (3, 4, 4, 3, 13),
        (2, 3, 5, 11, 13),
        (2, 2, 6, 0, 14),
        (4, 3, 2, 2, 15),
        (3, 3, 5, 4, 15),
    ] {
        let tile = grid.get_mut(x, y).unwrap();
        tile.z = z;
        tile.ramp = slope;
        tile.terrain = terrain;
        tile.land = LandKind::from_terrain_byte(terrain);
    }
    assert!(b.bind_terrain(grid));
    assert!(b.configure_motion(1, 65));
    b
}

#[test]
fn drive_bend_follows_both_edges_of_a_ramp_in_either_direction() {
    for (start, via, exit, cliff) in [
        ((5, 3), (4, 4), (3, 4), (4, 3)),
        ((3, 4), (2, 3), (2, 2), (3, 3)),
    ] {
        for (from, to) in [(start, exit), (exit, start)] {
            let mut b = sloped_drive(from);
            assert_eq!(b.ground_step(from, to, 1), Some(via));
            assert_eq!(b.following_ground_step(), Some(to));
            assert!(b.ground_drive_edge_open(0, via));
            assert!(!b.ground_drive_edge_open(0, cliff));
        }
    }
    // A climb alone cannot justify a turn across a disconnected corner.
    let mut b = sloped_drive((5, 3));
    b.terrain_grid_mut().unwrap().get_mut(5, 3).unwrap().ramp = 8;
    assert_eq!(b.ground_step((5, 3), (3, 4), 1), Some((4, 4)));
    assert_eq!(b.following_ground_step(), None);
}

#[test]
fn drive_bend_rechecks_slope_orientation_at_handoff() {
    let mut b = sloped_drive((4, 4));
    let exit = (3, 4);
    assert!(b.ground_drive_edge_open(0, exit));
    b.terrain_grid_mut().unwrap().get_mut(3, 4).unwrap().ramp = 1;
    assert!(!b.ground_drive_edge_open(0, exit));
    // Opposing transverse slopes share the midpoint but leave a
    // discontinuity to either side of it.
    let mut grid = b.terrain_grid_mut().unwrap();
    grid.get_mut(4, 4).unwrap().ramp = 2;
    grid.get_mut(3, 4).unwrap().z = 3;
    grid.get_mut(3, 4).unwrap().ramp = 4;
    assert!(!b.ground_drive_edge_open(0, exit));
}

#[test]
fn driving_up_a_bend_skips_the_middle_centre_and_reveals_only_at_the_exit() {
    use super::super::UnitSpec;
    let mut b = sloped_drive((5, 3));
    let spec = UnitSpec {
        max_hp: default_hp(KIND_TANK),
        targets: 0,
        range_256: 0,
        damage: 0,
        rof: 1,
        speed: 7,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    };
    assert!(b.configure(1, spec));
    assert!(b.configure_body_turn(1, 225));
    assert!(b.seed_body_yaw(1, 160));
    b.move_to(&[1], 3, 4);
    b.tick();
    for second in [false, true] {
        assert!(b.agents[0].motion.track.bending());
        assert_eq!(b.agents[0].motion.track.exiting(), second);
        let ticks = b.stride_ticks(1);
        assert!(ticks > 0);
        assert_eq!(b.stride_age(1), u16::from(!second));
        for _ in b.stride_age(1)..ticks {
            assert_eq!(b.sight_origin(0), Some([5, 3, 208]));
            let ([x, y, z], deck) = b.surface_position(1).unwrap();
            assert!(!deck);
            assert_ne!((x, y), (4 * 256, 4 * 256));
            // Ground contact moves only on a paid interval, independent
            // of the visible hull's fractional motion across the slope.
            match b.tick_count() {
                1 => assert_eq!((x, y, z), (5 * 256 - 11, 3 * 256 + 11, 214)),
                9 => assert_eq!((x, y, z), (5 * 256 - 166, 3 * 256 + 166, 325)),
                12 => assert_eq!((x, y, z), (5 * 256 - 228, 3 * 256 + 207, 352)),
                19 => assert_eq!((x, y, z), (5 * 256 - 396, 4 * 256, 420)),
                _ => {}
            }
            b.tick();
        }
    }
    assert_eq!(b.sight_origin(0), Some([3, 4, 468]));
    assert!(!b.agents[0].motion.track.bending());
}

#[test]
fn idle_navigation_uses_visible_floor_without_exposing_a_player_order() {
    let mut b = Battle::new(
        12,
        12,
        vec![u(1, SIDE_PLAYER, KIND_TANK, 5, 5)],
        open_map(12, 12),
    );
    // A single sentry is a campaign setup. A standalone skirmish
    // with no opponent has already ended and rejects player orders.
    b.set_campaign(true);
    assert_eq!(b.winner(), None);
    let pieces = (3..=7).map(|y| (5, y, 25, 9)).collect::<Vec<_>>();
    b.field_seed_bridges(&pieces, 1000);
    b.tick = 63;
    b.reposition_obscured_vehicles();
    assert_eq!(b.agents[0].order, Order::Idle);
    b.tick = 64;
    b.agents[0].sleeping = true;
    b.reposition_obscured_vehicles();
    assert_eq!(b.agents[0].order, Order::Idle);
    b.agents[0].sleeping = false;
    b.reposition_obscured_vehicles();
    assert!(matches!(b.agents[0].order, Order::Move { x: 7, .. }));
    assert_eq!(b.player_order_target(1), None);
    let automatic = b.agents[0].order;
    assert_eq!(b.order_move(&[1], -1, 5, false), 0);
    assert_eq!(b.agents[0].order, automatic);
    assert_eq!(b.player_order_target(1), None);
    b.move_to(&[1], 10, 5);
    let manual = Some(crate::battle::OrderTarget::Move { x: 10, y: 5 });
    assert_eq!(b.player_order_target(1), manual);
    b.reposition_obscured_vehicles();
    assert_eq!(b.agents[0].order, Order::Move { x: 10, y: 5 });
    b.tick();
    assert_eq!(b.player_order_target(1), manual);
}

#[test]
fn idle_exit_uses_the_last_frame_of_each_period_without_drawing_randomness() {
    let pieces = (1..=9).map(|y| (5, y, 25, 9)).collect::<Vec<_>>();
    for (tick, y) in [(64, 5), (128, 4)] {
        let mut b = Battle::new(
            12,
            12,
            vec![u(1, SIDE_PLAYER, KIND_TANK, 5, 5)],
            open_map(12, 12),
        );
        b.set_campaign(true);
        b.field_seed_bridges(&pieces, 1000);
        let before = b.scenario_rng.clone();
        b.tick = tick - 1;
        b.reposition_obscured_vehicles();
        assert_eq!(b.agents[0].order, Order::Idle);
        b.tick = tick;
        b.reposition_obscured_vehicles();
        // On a long vertical span only the far side is visible. The
        // second ring visits its rows in order 3, 7, 4, 5, 6.
        assert_eq!(b.agents[0].order, Order::Move { x: 7, y });
        assert_eq!(b.scenario_rng, before);
    }
}

#[test]
fn player_move_to_the_same_automatic_exit_shows_the_manual_target() {
    let mut b = Battle::new(
        12,
        12,
        vec![u(1, SIDE_PLAYER, KIND_TANK, 5, 5)],
        open_map(12, 12),
    );
    b.set_campaign(true);
    let pieces = (3..=7).map(|y| (5, y, 25, 9)).collect::<Vec<_>>();
    b.field_seed_bridges(&pieces, 1000);
    b.tick = 62;
    b.tick();
    assert_eq!(b.agents[0].order, Order::Idle);
    b.tick();
    let Order::Move { x, y } = b.agents[0].order else {
        panic!("the idle sentry must have chosen a ground exit");
    };
    assert_eq!(b.player_order_target(1), None);
    assert_eq!(b.order_move(&[1], x, y, false), 1);
    let manual = Some(crate::battle::OrderTarget::Move { x, y });
    assert_eq!(b.player_order_target(1), manual);
    b.tick();
    assert_eq!(b.player_order_target(1), manual);
}

#[test]
fn drive_exit_rechecks_occupants_bounds_playable_and_surface() {
    use crate::map::terrain::{BridgeDeck, Grid, LandKind};
    let mut b = Battle::new(
        4,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_PLAYER, KIND_TANK, 2, 1),
        ],
        open_map(4, 3),
    );
    assert!(b.configure_motion(1, 65));
    assert!(!b.ground_drive_edge_open(0, (1, 1)));
    assert!(!b.ground_drive_edge_open(0, (3, 1)));
    assert!(!b.ground_drive_edge_open(0, (i32::MIN, 1)));
    assert!(!b.ground_drive_edge_open(0, (2, 1)));
    assert!(b.set_mobility(2, MOBILITY_FLY));
    assert!(b.ground_drive_edge_open(0, (2, 1)));
    let mut playable = vec![true; 12];
    playable[cell(4, 2, 1)] = false;
    assert!(b.set_playable(playable));
    assert!(!b.ground_drive_edge_open(0, (2, 1)));
    let mut grid = Grid::default();
    grid.resize(4, 3);
    assert!(grid.set_bridge(1, 2, BridgeDeck::High, 4, None));
    grid.get_mut(0, 2).unwrap().z = 1;
    assert!(b.bind_terrain(grid));
    // The underpass continues the flat floor. A mismatched slope,
    // low bridge or transition to the upper layer breaks a bend.
    assert!(b.ground_drive_edge_open(0, (1, 2)));
    assert!(!b.ground_drive_edge_open(0, (0, 2)));
    assert!(b.ground_drive_edge_open(0, (2, 2)));
    b.terrain_grid_mut().unwrap().get_mut(2, 2).unwrap().land = LandKind::Rock;
    assert!(!b.ground_drive_edge_open(0, (2, 2)));
    b.terrain_grid_mut().unwrap().get_mut(1, 2).unwrap().ramp = 1;
    assert!(!b.ground_drive_edge_open(0, (1, 2)));
    b.terrain_grid_mut().unwrap().get_mut(1, 2).unwrap().ramp = 0;
    assert!(b.set_terrain_bridge(1, 2, BridgeDeck::Low, 0, None));
    assert!(!b.ground_drive_edge_open(0, (1, 2)));
    assert!(b.set_terrain_bridge(1, 2, BridgeDeck::High, 4, None));
    assert!(b.set_terrain_bridge(1, 1, BridgeDeck::High, 4, None));
    assert!(b.ground_drive_edge_open(0, (1, 2)));
    assert!(b.set_loco_bridge(1, true));
    assert!(!b.ground_drive_edge_open(0, (1, 2)));
}

#[test]
fn clear_cardinal_and_diagonal_return_first_step() {
    let mut b = Battle::new(
        8,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 7, 7),
        ],
        open_map(8, 8),
    );
    assert_eq!(b.ground_step((1, 1), (6, 1), 1), Some((2, 1)));
    assert_eq!(b.ground_step((1, 1), (1, 5), 1), Some((1, 2)));
    assert_eq!(b.ground_step((1, 1), (5, 5), 1), Some((2, 2)));
}

#[test]
fn long_clear_line_does_not_jump_obstacle() {
    let w = 20;
    let h = 3;
    let mut blocked = open_map(w, h);
    blocked[cell(w, 10, 1)] = true;
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            // Keep goal (19,1) empty; park the foe off the path goal.
            u(2, SIDE_ENEMY, KIND_TANK, 19, 0),
        ],
        blocked,
    );
    let step = b.ground_step((0, 1), (19, 1), 1).expect("detour");
    assert_ne!(step, (10, 1));
    let dx = step.0.abs();
    let dy = (step.1 - 1).abs();
    assert!(dx.max(dy) == 1 && dx + dy >= 1);
}

#[test]
fn height_cliff_blocks_edge_same_layer_blocks_cell() {
    let w = 5;
    let h = 3;
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            // Goal (4,1) stays empty.
            u(2, SIDE_ENEMY, KIND_TANK, 4, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
        ],
        open_map(w, h),
    );
    let mut levels = levels_flat(w, h, 2);
    levels[cell(w, 1, 1)] = 4; // cliff vs start height 2
    b.ground_levels = levels;
    let step = b
        .ground_step((0, 1), (4, 1), 1)
        .expect("detour around cliff");
    assert_ne!(step, (1, 1), "must not step onto height-cliff neighbour");

    // Same-layer occupancy on (1,1): peer blocks even with flat height.
    b.ground_levels = levels_flat(w, h, 0);
    b.units[2].x = 1;
    b.units[2].y = 1;
    b.rebuild_occupancy();
    let step = b
        .ground_step((0, 1), (4, 1), 1)
        .expect("detour around peer");
    assert_ne!(step, (1, 1));
}

#[test]
fn air_occupancy_does_not_block_ground_cross_layer() {
    let mut b = Battle::new(
        5,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            // Goal (4,1) empty; foe parked elsewhere.
            u(2, SIDE_ENEMY, KIND_TANK, 4, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
        ],
        open_map(5, 3),
    );
    assert!(b.set_mobility(3, MOBILITY_FLY));
    assert_eq!(b.ground_step((0, 1), (4, 1), 1), Some((1, 1)));
}

#[test]
fn diagonal_allowed_without_orthogonal_clearance() {
    // Both orthogonal cells beside the diagonal edge are blocked; baseline
    // does not require them open, so (0,1)→(1,0) stays a legal edge.
    let w = 3;
    let h = 3;
    let mut blocked = open_map(w, h);
    blocked[cell(w, 0, 0)] = true;
    blocked[cell(w, 1, 1)] = true;
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 2, 2),
        ],
        blocked,
    );
    let from = b.cell_index(0, 1).unwrap();
    let to = b.cell_index(1, 0).unwrap();
    assert!(b.ground_edge_ok(from, to, 0, 1));
    assert_eq!(b.ground_step((0, 1), (2, 0), 1), Some((1, 0)));
}

#[test]
fn detour_around_wall_and_out_of_bounds_none() {
    let w = 5;
    let h = 3;
    let mut blocked = open_map(w, h);
    for y in 0..h {
        blocked[cell(w, 2, y)] = true;
    }
    // Leave a gap at (2,2) so a south detour exists.
    blocked[cell(w, 2, 2)] = false;
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            // Goal (4,1) empty.
            u(2, SIDE_ENEMY, KIND_TANK, 4, 0),
        ],
        blocked,
    );
    let step = b.ground_step((0, 1), (4, 1), 1).expect("detour");
    assert_ne!(step.0, 2);
    assert!(b.ground_step((0, 1), (99, 99), 1).is_none());
    assert!(b.ground_step((-1, 0), (1, 0), 1).is_none());
}

#[test]
fn sealed_pocket_returns_none_near_and_far() {
    let mut blocked = open_map(6, 3);
    for y in 0..3 {
        blocked[cell(6, 2, y)] = true;
    }
    let mut b = Battle::new(
        6,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            // Goal (5,1) empty; Idle → strict unreachable.
            u(2, SIDE_ENEMY, KIND_TANK, 5, 0),
        ],
        blocked,
    );
    assert!(b.ground_step((0, 1), (5, 1), 1).is_none());

    let mut far = open_map(40, 40);
    for y in 0..40 {
        far[cell(40, 20, y)] = true;
    }
    let mut b = Battle::new(
        40,
        40,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 20),
            u(2, SIDE_ENEMY, KIND_TANK, 38, 19),
        ],
        far,
    );
    assert!(b.ground_step((1, 20), (38, 20), 1).is_none());
}

#[test]
fn move_order_best_effort_advances_to_far_wall() {
    let mut blocked = open_map(8, 1);
    blocked[3] = true;
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            // Goal (6,0) empty and beyond the wall.
            u(2, SIDE_ENEMY, KIND_TANK, 7, 0),
        ],
        blocked,
    );
    let i = b.index_of(1).unwrap();
    b.agents[i].order = Order::Move { x: 6, y: 0 };
    assert_eq!(b.ground_step((0, 0), (6, 0), 1), Some((1, 0)));

    // Already at the closest reachable cell → no further progress.
    b.agents[i].order = Order::Move { x: 6, y: 0 };
    assert!(b.ground_step((2, 0), (6, 0), 1).is_none());

    // Non-Move stays strict: sealed far goal → None even from the origin.
    b.agents[i].order = Order::Idle;
    assert!(b.ground_step((0, 0), (6, 0), 1).is_none());
}

#[test]
fn repeated_calls_are_deterministic() {
    let mut blocked = open_map(7, 5);
    blocked[cell(7, 3, 2)] = true;
    blocked[cell(7, 3, 1)] = true;
    let mut b = Battle::new(
        7,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 2),
            // Goal (5,2) empty.
            u(2, SIDE_ENEMY, KIND_TANK, 5, 0),
        ],
        blocked,
    );
    let a = b.ground_step((1, 2), (5, 2), 1);
    let c = b.ground_step((1, 2), (5, 2), 1);
    assert_eq!(a, c);
    let step = a.expect("reachable detour");
    let dx = (step.0 - 1).abs();
    let dy = (step.1 - 2).abs();
    assert!(dx.max(dy) == 1 && dx + dy >= 1);
}

#[test]
fn near_and_far_priority_match_the_same_integer_root_at_the_boundary() {
    let limit = super::NEAR as i32;
    for x in 0..=limit + 1 {
        for y in 0..=limit + 1 {
            let expected = ((x * x + y * y) as u64 * 1_000_000).isqrt() as u32;
            assert_eq!(super::remaining_cost((x, -y), (0, 0)), expected);
        }
    }
    assert_eq!(
        super::remaining_cost((i32::MIN, 0), (i32::MAX, 0)),
        u32::MAX
    );
}

#[test]
fn remaining_distance_uses_euclidean_thousandths_in_every_quadrant() {
    assert_eq!(super::remaining_cost((2, 2), (2, 2)), 0);
    assert_eq!(super::remaining_cost((2, 2), (1, 1)), 1414);
    assert_eq!(super::remaining_cost((4, 3), (6, 2)), 2236);
    assert_eq!(super::remaining_cost((4, 1), (1, 5)), 5000);
    assert_eq!(super::remaining_cost((0, 0), (2040, 1530)), 2_550_000);
}

#[test]
fn open_bends_take_the_diagonal_before_the_cardinal_step() {
    use crate::map::terrain::{Grid, pack_deck};
    let mut b = Battle::new(
        5,
        5,
        vec![u(1, SIDE_PLAYER, KIND_TANK, 2, 2)],
        open_map(5, 5),
    );
    for detailed in [false, true] {
        if detailed {
            let mut grid = Grid::default();
            grid.resize(5, 5);
            assert!(b.bind_terrain(grid));
        }
        for (goal, corner, cost) in [
            ((4, 1), (3, 1), 2007), // NE, E
            ((3, 0), (3, 1), 2006), // NE, N
            ((4, 3), (3, 3), 2008), // SE, E
            ((3, 4), (3, 3), 2009), // SE, S
            ((0, 3), (1, 3), 2011), // SW, W
            ((1, 4), (1, 3), 2010), // SW, S
            ((0, 1), (1, 1), 2012), // NW, W
            ((1, 0), (1, 1), 2009), // NW, N
        ] {
            assert_eq!(b.ground_step((2, 2), goal, 1), Some(corner));
            assert_eq!(b.following_ground_step(), Some(goal));
            let i = cell(5, goal.0, goal.1);
            let node = if detailed { pack_deck(i, false) } else { i };
            assert_eq!(b.ground_path.g[node], cost);
        }
    }
}

#[test]
fn open_tie_break_keeps_min_f_then_g_then_cell() {
    use super::Open;
    let a = Open::new(10, 4, 7);
    let b = Open::new(10, 4, 3);
    assert!(b > a, "lower cell pops first when f and g tie");
    let c = Open::new(10, 3, 9);
    assert!(c > a, "lower g pops first when f ties");
    let d = Open::new(9, 99, 99);
    assert!(d > a, "lower f pops first");
    let high = Open::new(u32::MAX, u32::MAX - 1, u32::MAX);
    assert!(high > Open::new(u32::MAX, u32::MAX, 0));
    assert_eq!(high.cost_and_node(), (u32::MAX - 1, u32::MAX as usize));
}

#[test]
fn narrow_maps_keep_compass_costs_when_index_deltas_coincide() {
    use crate::map::terrain::{Grid, LandKind, pack_deck};
    for width in [1, 2] {
        let x = width - 1;
        let mut b = Battle::new(
            width,
            3,
            vec![u(1, SIDE_PLAYER, KIND_TANK, x, 0)],
            open_map(width, 3),
        );
        let mut grid = Grid::default();
        grid.resize(width as u16, 3);
        grid.get_mut(0, 2).unwrap().land = LandKind::Rough;
        assert!(b.bind_terrain(grid));
        assert_eq!(b.ground_step((x, 0), (0, 2), 1), Some((0, 1)));
        let goal = pack_deck(cell(width, 0, 2), false);
        assert_eq!(b.ground_path.g[goal], if width == 1 { 3006 } else { 3010 });
    }
}

#[test]
fn near_path_block_forces_stable_detour_step() {
    let w = 6;
    let h = 3;
    let mut blocked = open_map(w, h);
    blocked[cell(w, 2, 1)] = true;
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 5, 0),
        ],
        blocked,
    );
    let first = b.ground_step((0, 1), (5, 1), 1).expect("detour");
    assert_ne!(first, (2, 1));
    let again = b.ground_step((0, 1), (5, 1), 1);
    assert_eq!(again, Some(first));
    let dx = first.0.abs();
    let dy = (first.1 - 1).abs();
    assert!(dx.max(dy) == 1 && dx + dy >= 1);
}

#[test]
fn playable_gate_blocks_ordinary_route_script_clears() {
    let w = 5;
    let h = 2;
    let mut mask = vec![true; (w * h) as usize];
    mask[cell(w, 2, 0)] = false;
    mask[cell(w, 2, 1)] = false;
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 4, 1),
        ],
        open_map(w, h),
    );
    assert!(b.set_playable(mask));
    // Gated ordinary path cannot cross the unplayable column.
    let gated = b.with_path_playable_gate(true, |b| b.ground_step((0, 0), (4, 0), 1));
    assert!(gated.is_none());
    // Script / ungated path may leave the mask.
    let open = b.with_path_playable_gate(false, |b| b.ground_step((0, 0), (4, 0), 1));
    assert_eq!(open, Some((1, 0)));
}

#[test]
fn illegal_cells_and_width_one_corridor() {
    // Height-1 empty corridor: no foe on the goal (manual ground_step).
    let mut b = Battle::new(
        4,
        1,
        vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)],
        open_map(4, 1),
    );
    assert!(b.ground_step((0, 0), (-1, 0), 1).is_none());
    assert!(b.ground_step((0, 0), (0, 1), 1).is_none());
    assert!(b.ground_step((99, 0), (3, 0), 1).is_none());
    assert_eq!(b.ground_step((0, 0), (3, 0), 1), Some((1, 0)));

    // Goal occupied by enemy → reject (strict occupancy).
    let mut occupied = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 3, 0),
        ],
        open_map(4, 1),
    );
    assert!(occupied.ground_step((0, 0), (3, 0), 1).is_none());

    // Blocked height-1: Idle strict None; Move best-effort first step.
    let mut blocked = open_map(5, 1);
    blocked[2] = true;
    let mut sealed = Battle::new(5, 1, vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)], blocked);
    assert!(sealed.ground_step((0, 0), (4, 0), 1).is_none());
    let i = sealed.index_of(1).unwrap();
    sealed.agents[i].order = Order::Move { x: 4, y: 0 };
    assert_eq!(sealed.ground_step((0, 0), (4, 0), 1), Some((1, 0)));

    // Width-1 height-5 vertical corridor with mid block.
    let mut vblocked = open_map(1, 5);
    vblocked[cell(1, 0, 2)] = true;
    let mut vertical = Battle::new(1, 5, vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)], vblocked);
    assert!(vertical.ground_step((0, 0), (0, 4), 1).is_none());
    let vi = vertical.index_of(1).unwrap();
    vertical.agents[vi].order = Order::Move { x: 0, y: 4 };
    assert_eq!(vertical.ground_step((0, 0), (0, 4), 1), Some((0, 1)));
}

#[test]
fn terrain_passable_coord_and_index_agree() {
    let mut blocked = open_map(3, 2);
    blocked[cell(3, 1, 0)] = true;
    let b = Battle::new(
        3,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 2, 1),
        ],
        blocked,
    );
    assert!(!b.terrain_passable(-1, 0, 0));
    assert!(!b.terrain_passable(1, 0, 0));
    let i = b.cell_index(1, 0).unwrap();
    assert!(!b.terrain_passable_at(i, 0));
    let open_i = b.cell_index(0, 1).unwrap();
    assert!(b.terrain_passable(0, 1, 0));
    assert!(b.terrain_passable_at(open_i, 0));
}

#[test]
fn bridge_deck_blocks_unequal_height_and_allows_equal() {
    use crate::map::terrain::{BridgeDeck, Grid, LandKind};
    let mut b = Battle::new(
        3,
        1,
        vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)],
        open_map(3, 1),
    );
    let mut g = Grid::default();
    g.resize(3, 1);
    assert!(g.set_bridge(0, 0, BridgeDeck::High, 4, Some(LandKind::Clear)));
    assert!(g.set_bridge(1, 0, BridgeDeck::High, 4, Some(LandKind::Clear)));
    assert!(g.set_bridge(2, 0, BridgeDeck::High, 4, Some(LandKind::Clear)));
    assert!(b.bind_terrain(g));
    assert!(b.set_unit_on_bridge(1, true));
    assert_eq!(b.ground_step((0, 0), (2, 0), 1), Some((1, 0)));
    // Unequal deck elev: seal the middle link.
    b.terrain_grid_mut()
        .unwrap()
        .cell_mut(1)
        .unwrap()
        .bridge_elev = 6;
    assert!(b.ground_step((0, 0), (2, 0), 1).is_none());
}

#[test]
fn wall_blocks_until_crushed_or_destroyed() {
    use crate::map::terrain::Grid;
    let mut b = Battle::new(
        4,
        1,
        vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)],
        open_map(4, 1),
    );
    let mut g = Grid::default();
    g.resize(4, 1);
    assert!(b.bind_terrain(g));
    assert!(b.set_terrain_wall(1, 0, 50));
    // Foot cannot cross the wall.
    assert!(b.ground_step((0, 0), (3, 0), 1).is_none());
    b.set_crush_walls(true);
    assert_eq!(b.ground_step((0, 0), (3, 0), 1), Some((1, 0)));
    b.set_crush_walls(false);
    assert!(b.damage_terrain_wall(1, 0, 50));
    assert_eq!(b.ground_step((0, 0), (3, 0), 1), Some((1, 0)));
}

#[test]
fn infantry_sub_cell_soft_occupancy_allows_other_slot() {
    use crate::map::terrain::Grid;
    let mut b = Battle::new(
        3,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
        ],
        open_map(3, 1),
    );
    let mut g = Grid::default();
    g.resize(3, 1);
    assert!(b.bind_terrain(g));
    assert!(b.set_unit_sub_cell(1, 2));
    assert!(b.set_unit_sub_cell(2, 4));
    assert!(b.occupy_sub_cell(1, 0, 4, 2));
    // Peer on sub 4 must not seal sub 2 for unit 1; goal (2,0) stays empty.
    assert_eq!(b.ground_step((0, 0), (2, 0), 1), Some((1, 0)));
    // Same sub-cell: hard block on the only corridor cell.
    assert!(b.release_sub_cell(1, 0, 4, 2));
    assert!(b.occupy_sub_cell(1, 0, 2, 2));
    assert!(b.set_unit_sub_cell(2, 2));
    b.rebuild_occupancy();
    assert!(b.ground_step((0, 0), (2, 0), 1).is_none());
}

#[test]
fn water_islands_split_foot_and_bridge_reconnects() {
    use super::super::MOBILITY_AMPHIBIOUS;
    use crate::map::terrain::{BridgeDeck, Grid, LandKind};
    let mut b = Battle::new(
        3,
        1,
        vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)],
        open_map(3, 1),
    );
    let mut g = Grid::default();
    g.resize(3, 1);
    g.cells_mut()[0].land = LandKind::Clear;
    g.cells_mut()[1].land = LandKind::Water;
    g.cells_mut()[2].land = LandKind::Clear;
    assert!(b.bind_terrain(g));
    assert!(!b.same_island(CellLevel::ground(0, 0), CellLevel::ground(2, 0), 1));
    assert!(b.ground_step((0, 0), (2, 0), 1).is_none());
    // Amphibious joins shores through water without a bridge.
    assert!(b.set_mobility(1, MOBILITY_AMPHIBIOUS));
    assert!(b.same_island(CellLevel::ground(0, 0), CellLevel::ground(2, 0), 1));
    assert_eq!(b.ground_step((0, 0), (2, 0), 1), Some((1, 0)));
    assert!(b.set_mobility(1, 0)); // land foot again
    assert!(b.set_terrain_bridge(1, 0, BridgeDeck::Low, 0, Some(LandKind::Road)));
    assert!(b.same_island(CellLevel::ground(0, 0), CellLevel::ground(2, 0), 1));
    assert_eq!(b.ground_step((0, 0), (2, 0), 1), Some((1, 0)));
    assert!(b.last_path_on_bridge());
}

#[test]
fn wall_material_gates_intermediate_steps_contact_and_connectivity_per_mover() {
    use crate::map::terrain::{Grid, SpeedClass, WallPass};
    let mut b = Battle::new(
        5,
        1,
        vec![u(1, SIDE_PLAYER, KIND_TANK, 0, 0)],
        open_map(5, 1),
    );
    let mut grid = Grid::default();
    grid.resize(5, 1);
    grid.cells_mut()[1].terrain = 10; // beach underneath the overlay
    assert!(b.bind_terrain(grid));
    assert!(b.configure_locomotor(1, crate::battle::LocomotorKind::Drive));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_speed_class(1, Some(SpeedClass::Track)));
    assert!(b.configure_loco_flags(1, true, false, false, false, false));
    assert!(b.set_terrain_wall(3, 0, 50));
    assert_eq!(b.path_wall_pass(Some(0)), WallPass::Blocked);
    assert!(b.set_terrain_wall_with_crushability(1, 0, 50, true));
    for (crusher, omni, all, soft, hard) in [
        (true, false, false, true, false),
        (false, false, false, false, false),
        (false, true, true, true, true),
        (false, true, false, true, false),
        (false, false, true, false, false),
        (true, false, true, true, true),
        (true, false, false, true, false),
    ] {
        assert!(b.configure_loco_flags(1, crusher, omni, all, false, false));
        assert_eq!(b.can_crush_wall_at(0, 1, 0), soft);
        assert_eq!(b.can_crush_wall_at(0, 3, 0), hard);
        assert!(!b.can_crush_wall_at(0, 2, 0));
        assert_eq!(
            b.same_island(CellLevel::ground(0, 0), CellLevel::ground(2, 0), 1),
            soft
        );
        assert_eq!(
            b.same_island(CellLevel::ground(0, 0), CellLevel::ground(4, 0), 1),
            hard
        );
        assert_eq!(b.ground_step((0, 0), (2, 0), 1), soft.then_some((1, 0)));
        assert_eq!(b.ground_step((0, 0), (4, 0), 1), hard.then_some((1, 0)));
        let (grid, walls) = (b.terrain_grid().unwrap(), b.path_wall_pass(Some(0)));
        assert_eq!(
            grid.passable_speed(1, 0, SpeedClass::Track, false, false, walls),
            if soft { 800 } else { 0 }
        );
    }
    b.set_crush_walls(true);
    assert!(b.same_island(CellLevel::ground(0, 0), CellLevel::ground(4, 0), 1));
    assert!(!b.can_crush_wall_at(0, 3, 0));
    b.set_crush_walls(false);
    assert!(b.damage_terrain_wall(1, 0, 50));
    assert_eq!(b.path_wall_pass(Some(0)), WallPass::Blocked);
    assert!(!b.can_crush_wall_at(0, 1, 0));
    // While a stride reserves the destination, the overlay may still
    // be present. Travel uses the same beach speed as the search.
    b.terrain_grid_mut().unwrap().cell_mut(0).unwrap().terrain = 10;
    assert!(b.set_terrain_wall_with_crushability(0, 0, 50, true));
    assert_eq!(b.tile_speed_permille(0), 800);
}

#[test]
fn formation_does_not_skip_a_wall_open_to_the_next_mover() {
    let mut b = Battle::new(
        5,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
            u(2, SIDE_PLAYER, KIND_TANK, 1, 0),
        ],
        open_map(5, 1),
    );
    let mut grid = crate::map::Grid::default();
    grid.resize(5, 1);
    assert!(grid.set_wall_with_crushability(3, 0, 50, true));
    assert!(b.bind_terrain(grid));
    b.order_ids = vec![1, 2];
    for id in [1, 2] {
        assert!(b.configure_loco_flags(id, id == 2, false, false, false, false));
    }
    b.assign_move_destinations(3, 0);
    assert_ne!(b.dests[0], (3, 0));
    assert_eq!(b.dests[1], (3, 0));
}

#[test]
fn path_queries_do_not_share_wall_breaking_between_tracks() {
    use crate::map::terrain::Grid;
    for breaker in [1, 2] {
        let mut b = Battle::new(
            3,
            2,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 0, 0),
                u(2, SIDE_PLAYER, KIND_TANK, 0, 1),
            ],
            open_map(3, 2),
        );
        let mut grid = Grid::default();
        grid.resize(3, 2);
        assert!(b.bind_terrain(grid));
        for id in [1, 2] {
            assert!(b.set_terrain_wall(1, id as i32 - 1, 50));
            assert!(b.configure_locomotor(id, crate::battle::LocomotorKind::Drive));
            assert!(b.configure_motion(id, 65));
            assert!(b.configure_loco_flags(id, true, false, id == breaker, false, false));
        }
        for id in [1, 2, 1, 2] {
            let y = id as i32 - 1;
            assert!(b.sync_crush_path(3 - id));
            assert!(!b.crush_walls());
            assert_eq!(b.island_id(1, y, false, id).is_some(), id == breaker);
            let step = b.ground_step((0, y), (2, y), id);
            assert_eq!(step, (id == breaker).then_some((1, y)));
        }
        let y = breaker as i32 - 1;
        b.on_cell_entered(breaker as usize - 1, (0, y), (1, y));
        let grid = b.terrain_grid().unwrap();
        assert!(!grid.get(1, y).unwrap().wall);
        assert!(grid.get(1, 1 - y).unwrap().wall);
    }
}

#[test]
fn drive_route_and_pace_use_the_same_surface_class() {
    use crate::map::terrain::{Grid, LandKind, LandSpeeds, SpeedClass};
    let mut b = Battle::new(
        3,
        2,
        vec![u(1, SIDE_PLAYER, KIND_TANK, 0, 0)],
        open_map(3, 2),
    );
    let mut grid = Grid::default();
    grid.resize(3, 2);
    grid.cells_mut()[0].land = LandKind::Rough;
    grid.cells_mut()[1].land = LandKind::Rough;
    let mut speeds = LandSpeeds::default();
    speeds.set(LandKind::Rough, SpeedClass::Track, 1000);
    speeds.set(LandKind::Rough, SpeedClass::Wheel, 400);
    grid.set_land_speeds(speeds);
    assert!(b.bind_terrain(grid));
    assert!(b.configure_locomotor(1, crate::battle::LocomotorKind::Drive));
    assert!(b.configure_motion(1, 65));
    assert_eq!(b.tile_speed_permille(0), 1000);
    assert_eq!(b.ground_step((0, 0), (2, 0), 1), Some((1, 0)));
    assert!(b.configure_speed_class(1, Some(SpeedClass::Wheel)));
    assert_eq!(b.tile_speed_permille(0), 400);
    assert_eq!(b.ground_step((0, 0), (2, 0), 1), Some((1, 1)));
    speeds.set(LandKind::Rough, SpeedClass::Wheel, 1500);
    b.terrain_grid_mut().unwrap().set_land_speeds(speeds);
    assert_eq!(b.tile_speed_permille(0), 1500);
    assert_eq!(b.drive_track_pace(0, 20), 20);
    assert!(b.island_id(1, 0, false, 1).is_some());
    speeds.set(LandKind::Rough, SpeedClass::Wheel, 0);
    b.terrain_grid_mut().unwrap().set_land_speeds(speeds);
    assert_eq!(b.island_id(1, 0, false, 1), None);
}

#[test]
fn weighted_path_prefers_road_over_rough() {
    use crate::map::terrain::{Grid, LandKind};
    // Corridor: start -- rough -- goal on top row; road on bottom.
    //  S R G
    //  . . .
    // Wheel ×2 rough makes (0,0)→(1,0)→(2,0) cost 3000; paved diagonal
    // (0,0)→(1,1)→(2,0) costs 2828. Min weighted cost takes the legal
    // diagonal and never steps onto the slow cell first.
    let mut b = Battle::new(
        3,
        2,
        vec![u(1, SIDE_PLAYER, KIND_TANK, 0, 0)],
        open_map(3, 2),
    );
    let mut g = Grid::default();
    g.resize(3, 2);
    for c in g.cells_mut() {
        c.land = LandKind::Road;
    }
    g.cells_mut()[1].land = LandKind::Rough; // (1,0)
    assert!(b.bind_terrain(g));
    let step = b.ground_step((0, 0), (2, 0), 1).expect("path");
    assert_ne!(step, (1, 0), "must not step onto double-cost rough first");
    let dx = step.0.abs();
    let dy = step.1.abs();
    assert!(
        dx.max(dy) == 1 && dx + dy >= 1,
        "first step must be an 8-neighbour"
    );
    assert_eq!(
        step,
        (1, 1),
        "min weighted cost uses the paved diagonal, not a cardinal-only south"
    );
    // Arrival cell is Road (index 1+3 = (1,1)).
    assert_eq!(
        b.terrain_grid().unwrap().get(step.0, step.1).unwrap().land,
        LandKind::Road
    );
}

#[test]
fn terrain_open_diagonal_clear_line_first_step() {
    use crate::map::terrain::{Grid, LandKind};
    // Uniform Road: pure diagonal short-circuit must survive bind_terrain
    // (no D1 cardinal-only gate) and return the first diagonal cell.
    let mut b = Battle::new(
        5,
        5,
        vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)],
        open_map(5, 5),
    );
    let mut g = Grid::default();
    g.resize(5, 5);
    for c in g.cells_mut() {
        c.land = LandKind::Road;
    }
    assert!(b.bind_terrain(g));
    assert_eq!(b.ground_step((0, 0), (4, 4), 1), Some((1, 1)));
    assert_eq!(b.ground_step((0, 0), (3, 0), 1), Some((1, 0)));
    // Mixed heading (not pure diagonal / cardinal) still reaches via A*.
    let mixed = b.ground_step((0, 0), (3, 1), 1).expect("mixed");
    let dx = mixed.0.abs();
    let dy = mixed.1.abs();
    assert!(dx.max(dy) == 1 && dx + dy >= 1);
}

#[test]
fn high_bridge_lower_layer_soft_and_collapse_drops() {
    use crate::map::terrain::{BridgeDeck, Grid, LandKind};
    let mut b = Battle::new(
        2,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        ],
        open_map(2, 1),
    );
    let mut g = Grid::default();
    g.resize(2, 1);
    assert!(g.set_bridge(0, 0, BridgeDeck::High, 4, Some(LandKind::Clear)));
    assert!(g.set_bridge(1, 0, BridgeDeck::High, 4, Some(LandKind::Clear)));
    assert!(b.bind_terrain(g));
    assert!(b.set_unit_on_bridge(1, true));
    // Peer on ground under high bridge must not seal the deck for unit 1.
    b.rebuild_occupancy();
    assert_eq!(b.ground_step((0, 0), (1, 0), 1), Some((1, 0)));
    assert!(b.last_path_on_bridge());
    // The falling unit has released the deck, without a ground claim.
    assert!(b.field_add_bridge(0, 0, 24, 100)); // high concrete
    assert!(b.field_destroy_bridge_at(0, 0));
    assert!(!b.unit_on_bridge(1));
    assert_eq!(b.bridge_fall_height(1), Some(416));
    assert_eq!(b.deck_mark(0, true), 0);
}

#[test]
fn terrain_edit_invalidates_flow_generation() {
    use crate::map::terrain::Grid;
    let mut b = Battle::new(
        4,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_TANK, 3, 0),
        ],
        open_map(4, 1),
    );
    let mut g = Grid::default();
    g.resize(4, 1);
    assert!(b.bind_terrain(g));
    let warm = b.field_step((0, 0), (2, 0), 1);
    assert!(warm.is_some());
    assert!(b.flow.ready);
    assert!(b.set_terrain_wall(1, 0, 40));
    assert!(!b.flow.ready, "wall edit must invalidate flow");
}

#[test]
fn sealed_goal_large_map_skips_full_astar_flood() {
    // 64×64: tiny terrain pocket (3×3 room) — reverse probe seals, skips A*.
    let w = 64;
    let h = 64;
    let mut blocked = open_map(w, h);
    // Room at top-right: open (61..63, 0..2); wall ring seals it from the west.
    for x in 60..64 {
        blocked[cell(w, x, 3)] = true;
    }
    for y in 0..3 {
        blocked[cell(w, 60, y)] = true;
    }
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 32),
            u(2, SIDE_ENEMY, KIND_TANK, 62, 1),
        ],
        blocked,
    );
    assert!(b.cell_count() >= 4096);
    // Goal (62,1) inside the sealed room; foe parked off the goal cell.
    b.units[1].x = 62;
    b.units[1].y = 0;
    b.rebuild_occupancy();
    assert!(b.ground_step((1, 32), (62, 1), 1).is_none());
    let stamp = b.bfs_stamp;
    let covered = b.bfs_seen.iter().filter(|&&m| m == stamp).count();
    assert!(
        covered <= 64,
        "sealed reverse probe must early-exit without flooding, covered={covered}"
    );
    assert!(covered >= 1, "goal pocket must keep a stamp mark");
}

#[test]
fn sealed_goal_large_map_move_improves_without_flood() {
    let w = 64;
    let h = 64;
    let mut blocked = open_map(w, h);
    for x in 60..64 {
        blocked[cell(w, x, 3)] = true;
    }
    for y in 0..3 {
        blocked[cell(w, 60, y)] = true;
    }
    let mut b = Battle::new(w, h, vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 32)], blocked);
    let i = b.index_of(1).unwrap();
    b.agents[i].order = Order::Move { x: 62, y: 1 };
    let step = b.ground_step((1, 32), (62, 1), 1).expect("improve");
    let h0 = super::remaining_cost((1, 32), (62, 1));
    let h1 = super::remaining_cost(step, (62, 1));
    assert!(h1 < h0, "Move must approach the sealed goal");
    let dx = (step.0 - 1).abs();
    let dy = (step.1 - 32).abs();
    assert!(dx.max(dy) == 1 && dx + dy >= 1);
    let stamp = b.bfs_stamp;
    let covered = b.bfs_seen.iter().filter(|&&m| m == stamp).count();
    assert!(
        covered <= 64,
        "improve path must not run full A*, covered={covered}"
    );
}

#[test]
fn sealed_probe_narrow_door_still_finds_shortest_first_step() {
    // Large map with a one-cell door into a room: must not false-seal.
    let w = 64;
    let h = 64;
    let mut blocked = open_map(w, h);
    for x in 60..64 {
        blocked[cell(w, x, 3)] = true;
    }
    for y in 0..3 {
        blocked[cell(w, 60, y)] = true;
    }
    blocked[cell(w, 60, 1)] = false; // door on the west wall
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 62, 0),
        ],
        blocked,
    );
    let step = b.ground_step((1, 1), (62, 1), 1).expect("door path");
    let dx = (step.0 - 1).abs();
    let dy = (step.1 - 1).abs();
    assert!(dx.max(dy) == 1 && dx + dy >= 1);
    assert!(step.0 >= 1, "first step advances toward the door");
    let again = b.ground_step((1, 1), (62, 1), 1);
    assert_eq!(again, Some(step), "reachable path stays deterministic");
}

#[test]
fn dual_terrain_occupied_goal_rejects_without_flood() {
    use crate::map::terrain::Grid;
    let w = 64;
    let h = 64;
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 32),
            u(2, SIDE_ENEMY, KIND_TANK, 50, 32),
        ],
        open_map(w, h),
    );
    let mut g = Grid::default();
    g.resize(w as u16, h as u16);
    assert!(b.bind_terrain(g));
    let stamp_before = b.ground_path.stamp;
    // Occupied goal: standable gate rejects before probe/A* (dual previously flooded).
    assert!(b.ground_step((1, 32), (50, 32), 1).is_none());
    assert_eq!(
        b.ground_path.stamp, stamp_before,
        "occupied goal must not begin a dual A* / sealed stamp"
    );
    assert!(
        b.ground_path.heap.is_empty(),
        "occupied goal must not push open-set nodes"
    );
}

#[test]
fn crowded_formation_seal_on_large_map_is_strict_none() {
    // Goal cell empty but ringed by stationary peers — reverse probe seals.
    let w = 64;
    let h = 64;
    let mut units = vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 32)];
    // Seal (63,32) with NESW peers (goal itself empty).
    units.push(u(10, SIDE_ENEMY, KIND_INFANTRY, 62, 32));
    units.push(u(11, SIDE_ENEMY, KIND_INFANTRY, 63, 31));
    units.push(u(12, SIDE_ENEMY, KIND_INFANTRY, 63, 33));
    // Diagonals also filled so 8-neighbour reverse cannot escape the pocket.
    units.push(u(13, SIDE_ENEMY, KIND_INFANTRY, 62, 31));
    units.push(u(14, SIDE_ENEMY, KIND_INFANTRY, 62, 33));
    let mut b = Battle::new(w, h, units, open_map(w, h));
    assert!(b.ground_step((0, 32), (63, 32), 1).is_none());
    let stamp = b.bfs_stamp;
    let covered = b.bfs_seen.iter().filter(|&&m| m == stamp).count();
    assert!(
        covered <= 64,
        "formation seal must not flood the map, covered={covered}"
    );
}

#[test]
fn single_layer_peer_block_still_detours_with_cell_facts() {
    // Legacy single-layer: dynamic occupancy must remain visible after a
    // prior search filled neighbour facts on the open corridor.
    let w = 5;
    let h = 3;
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 4, 0),
        ],
        open_map(w, h),
    );
    assert_eq!(b.ground_step((0, 1), (4, 1), 1), Some((1, 1)));
    // Seal the first step cell; next search must not reuse the open fact.
    assert!(b.reinforce_exact(u(3, SIDE_ENEMY, KIND_INFANTRY, 1, 1), super::MOBILITY_LAND,));
    let step = b.ground_step((0, 1), (4, 1), 1).expect("detour");
    assert_ne!(step, (1, 1));
    let dx = step.0.abs();
    let dy = (step.1 - 1).abs();
    assert!(dx.max(dy) == 1 && dx + dy >= 1);
}

#[test]
fn bridge_path_survives_repeated_fact_searches() {
    use crate::map::terrain::{BridgeDeck, Grid, LandKind};
    let mut b = Battle::new(
        4,
        1,
        vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)],
        open_map(4, 1),
    );
    let mut g = Grid::default();
    g.resize(4, 1);
    for x in 0..4 {
        assert!(g.set_bridge(x, 0, BridgeDeck::High, 4, Some(LandKind::Clear)));
    }
    assert!(b.bind_terrain(g));
    assert!(b.set_unit_on_bridge(1, true));
    let first = b.ground_step((0, 0), (3, 0), 1);
    assert_eq!(first, Some((1, 0)));
    assert!(b.last_path_on_bridge());
    // Same corridor again: fact table regenerates, decision unchanged.
    assert_eq!(b.ground_step((0, 0), (3, 0), 1), first);
    assert!(b.last_path_on_bridge());
    // Collapse middle deck → sealed across the gap.
    assert!(b.destroy_terrain_bridge(1, 0));
    assert!(b.ground_step((0, 0), (3, 0), 1).is_none());
}

#[test]
fn road_seal_and_wall_edit_drop_stale_speed_facts() {
    use crate::map::terrain::{Grid, LandKind};
    let mut b = Battle::new(
        4,
        1,
        vec![u(1, SIDE_PLAYER, KIND_TANK, 0, 0)],
        open_map(4, 1),
    );
    let mut g = Grid::default();
    g.resize(4, 1);
    for c in g.cells_mut() {
        c.land = LandKind::Road;
    }
    assert!(b.bind_terrain(g));
    assert_eq!(b.ground_step((0, 0), (3, 0), 1), Some((1, 0)));
    // Wall on the corridor: Foot/Wheel without crush cannot cross.
    assert!(b.set_terrain_wall(1, 0, 40));
    assert!(b.ground_step((0, 0), (3, 0), 1).is_none());
    // Crush opens the same cell; speed/standable facts must refresh.
    b.set_crush_walls(true);
    assert_eq!(b.ground_step((0, 0), (3, 0), 1), Some((1, 0)));
    b.set_crush_walls(false);
    assert!(b.damage_terrain_wall(1, 0, 40));
    // Rough replaces Road: clear-line must refuse and A* may still step east
    // when no faster paved detour exists on a 1-row map.
    b.terrain_grid_mut().unwrap().cell_mut(1).unwrap().land = LandKind::Rough;
    b.invalidate_path_caches();
    let step = b.ground_step((0, 0), (3, 0), 1).expect("rough corridor");
    assert_eq!(step, (1, 0));
    // Fact hit equals probe: Wheel rough speed 500 → orth cost 2000.
    let mover = b.ground_mover_facts(1, 0);
    b.ground_path.begin_facts(b.cell_count(), true);
    let cell = b.cell_index(1, 0).unwrap();
    let (ok, cost) = b.ground_fact_get(cell, false, &mover);
    assert!(ok);
    assert_eq!(cost, 2000);
    let again = b.ground_fact_get(cell, false, &mover);
    assert_eq!(again, (ok, cost));
}

#[test]
fn terrain_cost_matches_weighted_ceil() {
    assert_eq!(super::terrain_cost(0), 0);
    assert_eq!(super::terrain_cost(1000), 1000);
    assert_eq!(super::terrain_cost(500), 2000);
    assert_eq!(super::terrain_cost(700), 1429);
}

#[test]
fn hover_sentries_keep_their_map_positions_behind_cliffs_and_below_spans() {
    use crate::battle::{LocomotorKind, MOBILITY_AMPHIBIOUS};
    use crate::map::terrain::Grid;
    for span in [false, true] {
        let mut b = Battle::new(
            12,
            12,
            vec![u(1, SIDE_PLAYER, KIND_TANK, 5, 5)],
            open_map(12, 12),
        );
        b.set_campaign(true);
        if span {
            let pieces = (1..=9).map(|y| (5, y, 25, 9)).collect::<Vec<_>>();
            b.field_seed_bridges(&pieces, 1000);
        } else {
            let mut grid = Grid::default();
            grid.resize(12, 12);
            grid.get_mut(6, 6).unwrap().z = 4;
            assert!(b.bind_terrain(grid));
        }
        assert!(b.set_mobility(1, MOBILITY_AMPHIBIOUS));
        assert!(b.configure_locomotor(1, LocomotorKind::Hover));
        for _ in 0..200 {
            b.tick();
            assert_eq!(b.agents[0].order, Order::Idle);
            assert_eq!((b.units[0].x, b.units[0].y), (5, 5));
        }
        // Switching only the locomotor restores the regular idle search.
        assert!(b.configure_locomotor(1, LocomotorKind::Drive));
        b.tick = 256;
        b.reposition_obscured_vehicles();
        assert!(matches!(b.agents[0].order, Order::Move { .. }));
    }
}

#[test]
fn infantry_share_by_current_house_and_its_directed_alliances() {
    use super::super::{SIDE_ALLY, SIDE_NEUTRAL};
    let mut b = Battle::new(
        8,
        8,
        vec![
            u(1, SIDE_ALLY, KIND_INFANTRY, 3, 4),
            u(2, SIDE_NEUTRAL, KIND_INFANTRY, 4, 4),
            u(3, SIDE_ALLY, KIND_INFANTRY, 5, 4),
        ],
        open_map(8, 8),
    );
    b.set_campaign(true);
    b.configure_mission_houses(None, [(5, 7)]);
    let can_enter = |b: &Battle| b.walk_cell_open(cell(8, 4, 4), false, 1, SIDE_ALLY);
    assert!(!can_enter(&b));
    b.assign_mission_house(1, 5);
    b.assign_mission_house(2, 5);
    b.assign_mission_house(3, 8);
    assert!(can_enter(&b));
    assert!(!b.walk_cell_open(cell(8, 5, 4), false, 1, SIDE_ALLY));
    b.assign_mission_house(2, 7);
    assert!(can_enter(&b));
    assert!(!b.walk_cell_open(cell(8, 3, 4), false, 2, SIDE_NEUTRAL));
    b.set_house_alliance(5, 7, false);
    assert!(!can_enter(&b));
    b.assign_mission_house(2, 5);
    assert!(can_enter(&b));
    assert!(!b.walk_cell_open(cell(8, 4, 4), false, 0, SIDE_ALLY));
}

fn high_span_attack() -> (Battle, (i32, i32), (i32, i32), usize) {
    use crate::map::terrain::Grid;
    let w = 64;
    let h = 24;
    let start = (2, 15);
    let goal = (58, 18);
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, start.0, start.1),
            u(2, SIDE_ENEMY, KIND_BASE, 61, 18),
        ],
        open_map(w, h),
    );
    let mut levels = levels_flat(w, h, 0);
    for y in 9..=11 {
        for z in 1..=4 {
            levels[cell(w, 3 + z, y)] = z as u8;
            levels[cell(w, 56 - z, y)] = z as u8;
        }
    }
    let grid = Grid::from_surface(w as u16, h as u16, &vec![0; b.cell_count()], &levels).unwrap();
    assert!(b.bind_terrain(grid));
    let overlays: Vec<_> = (8..52).map(|x| (x, 10, 24, 0)).collect();
    b.field_seed_bridges(&overlays, 1000);
    b.agents[0].order = Order::Attack { target: 2 };
    b.rebuild_occupancy();
    (b, start, goal, overlays.len())
}

#[test]
fn long_attack_uses_a_high_span_and_rechecks_the_two_banks_after_a_gap() {
    use crate::map::terrain::unpack_deck;
    let (mut b, start, goal, length) = high_span_attack();
    let crosses = |b: &mut Battle| {
        b.ground_step(start, goal, 1)
            .expect("a route across or around");
        let mut node = b.ground_path.route.unwrap().0;
        let mut deck = 0;
        loop {
            deck += usize::from(unpack_deck(node).1);
            let parent = b.ground_path.parent[node];
            if parent < 0 {
                break;
            }
            node = parent as usize;
        }
        deck
    };
    // A region shortcut never skips the physical traversal.
    assert_eq!(crosses(&mut b), length);
    assert!(b.field_destroy_bridge_at(30, 10));
    assert_eq!(crosses(&mut b), 0);
    assert_eq!(b.field_repair_bridge(7, 10, 1000), 1);
    assert_eq!(crosses(&mut b), length);
    // Traffic crossing below the same structure must not be sent up the ramp.
    assert_eq!(b.ground_step((29, 8), (29, 14), 1), Some((29, 9)));
    assert!(!b.last_path_on_bridge());
}

#[test]
fn walking_attack_keeps_its_crossing_until_a_local_blockage_or_bridge_loss() {
    use crate::battle::{ExplicitFire, LocomotorKind, UnitSpec};
    let (mut b, start, goal, _) = high_span_attack();
    assert!(b.configure(
        1,
        UnitSpec {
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
    assert!(b.configure_locomotor(1, LocomotorKind::Foot));
    assert!(b.configure_motion(1, 65));
    b.agents[0].order = Order::Attack { target: 2 };
    b.agents[0].explicit_fire = Some(ExplicitFire::Player);
    b.rebuild_occupancy();
    let mover = b.ground_mover_facts(1, super::MOBILITY_LAND);
    let stamps = (b.save_stamp(), b.sync_stamp());
    let first = b.ground_route_search(start, goal, mover).unwrap();
    let searches = b.ground_path.stamp;
    assert!(b.ground_path.detours.contains_key(&1));
    assert_ne!(stamps.0, b.save_stamp());
    assert_ne!(stamps.1, b.sync_stamp());
    let distant = b.cell_index(52, 10).unwrap();
    b.occ[distant] = 2;
    assert_eq!(b.ground_route_search(start, goal, mover), Some(first));
    assert_eq!(b.ground_path.stamp, searches);
    b.occ[distant] = 0;
    let local = b.cell_index(first.0, first.1).unwrap();
    b.occ[local] = 2;
    assert_ne!(b.ground_route_search(start, goal, mover), Some(first));
    assert_ne!(b.ground_path.stamp, searches);
    b.occ[local] = 0;
    b.ground_path.discard_route(1);
    assert_eq!(b.ground_route_search(start, goal, mover), Some(first));
    assert!(b.ground_path.detours.contains_key(&1));
    assert!(b.field_destroy_bridge_at(30, 10));
    assert!(!b.ground_path.detours.contains_key(&1));
}

fn gate_corridor(kind: u8, owner: u8) -> Battle {
    use crate::map::terrain::Grid;
    let mut floor = open_map(7, 7);
    for x in [0, 1, 5, 6] {
        floor[cell(7, x, 3)] = true;
    }
    let mut b = Battle::new(
        7,
        7,
        vec![u(1, SIDE_PLAYER, kind, 3, 2), u(2, owner, KIND_BASE, 2, 3)],
        floor,
    );
    b.set_campaign(true);
    let mut grid = Grid::default();
    grid.resize(7, 7);
    assert!(b.bind_terrain(grid));
    assert!(b.reserve_structure(2, 3, 1));
    b.set_gate(2, 4, 3);
    b
}

#[test]
fn gate_crossing_waits_preserves_the_footprint_and_closes_after_clearance() {
    use super::super::SIDE_ALLY;
    for (kind, owner) in [(KIND_INFANTRY, SIDE_PLAYER), (KIND_TANK, SIDE_ALLY)] {
        let mut b = gate_corridor(kind, owner);
        b.move_to(&[1], 3, 4);
        for _ in 0..4 {
            b.tick();
            assert_eq!(b.units()[0].y, 2);
        }
        for _ in 0..20 {
            b.tick();
            if b.units()[0].y == 3 {
                break;
            }
        }
        assert_eq!(b.units()[0].y, 3);
        assert_eq!(b.gate_position(2), Some((4, 4)));
        b.stop(&[1]);
        b.rebuild_occupancy();
        for _ in 0..12 {
            b.tick();
        }
        let x = b.units()[0].x;
        assert_eq!(b.occ[cell(7, x, 3)], 1);
        assert!(b.structure_on_cell(x, 3));
        assert_eq!(b.gate_position(2), Some((4, 4)));
        b.move_to(&[1], 3, 4);
        for _ in 0..30 {
            b.tick();
        }
        assert_eq!(b.units()[0].y, 4);
        assert_eq!(b.occ[cell(7, x, 3)], 2);
        assert_eq!(b.gate_position(2), Some((0, 4)));
    }
}

#[test]
fn gate_requests_follow_the_live_owners_directed_alliance() {
    let mut b = gate_corridor(KIND_INFANTRY, SIDE_PLAYER);
    let c = cell(7, 3, 3);
    b.configure_mission_houses(None, [(5, 7)]);
    b.assign_mission_house(1, 5);
    b.assign_mission_house(2, 7);
    assert!(!b.gate_route(1, 1));
    assert_eq!(b.request_gate(0, c), Some(false));
    b.visit_gate(1);
    assert_eq!(b.gate_position(2), Some((0, 4)));
    b.assign_mission_house(1, 7);
    b.assign_mission_house(2, 5);
    assert!(b.gate_route(1, 1));
    assert!(!b.walk_cell_open(c, false, 1, SIDE_PLAYER));
    assert_eq!(b.request_gate(0, c), Some(false));
    for _ in 0..4 {
        b.visit_gate(1);
    }
    b.set_house_alliance(5, 7, false);
    assert_eq!(b.request_gate(0, c), Some(true));
    for _ in 0..4 {
        b.visit_gate(1);
    }
    assert_eq!(b.gate_position(2), Some((3, 4)));
    assert!(!b.gate_route(1, 1));
    b.assign_mission_house(2, 7);
    assert_eq!(b.request_gate(0, c), Some(false));
    b.visit_gate(1);
    assert_eq!(b.gate_position(2), Some((4, 4)));
}

#[test]
fn gate_stop_cancels_entry_and_removal_frees_the_corridor() {
    let mut b = gate_corridor(KIND_INFANTRY, SIDE_PLAYER);
    b.move_to(&[1], 3, 4);
    b.tick();
    b.tick();
    assert_eq!(b.gate_position(2), Some((1, 4)));
    b.stop(&[1]);
    for _ in 0..16 {
        b.tick();
    }
    assert_eq!(b.units()[0].y, 2);
    assert_eq!(b.gate_position(2), Some((0, 4)));
    b.move_to(&[1], 3, 4);
    b.tick();
    assert!(b.remove_structure(2));
    assert_eq!(b.gate_position(2), None);
    for _ in 0..24 {
        b.tick();
    }
    assert_eq!(b.units()[0].y, 4);
}

#[test]
fn gate_completion_reopens_a_corridor_cached_during_construction() {
    let mut b = gate_corridor(KIND_INFANTRY, SIDE_PLAYER);
    assert!(b.begin_buildup_for(2, 3));
    let start = cell(7, 3, 2);
    let goal = cell(7, 3, 4);
    let walker = b.ground_mover_at(1, super::MOBILITY_LAND, Some(0));
    b.label_surface(start, &walker);
    assert!(b.no_surface_progress(start, goal, &walker, false));
    for _ in 0..3 {
        b.tick();
    }
    b.label_surface(start, &walker);
    assert!(!b.no_surface_progress(start, goal, &walker, false));
    b.move_to(&[1], 3, 4);
    for _ in 0..24 {
        b.tick();
    }
    assert_eq!(b.units()[0].y, 4);
}

#[test]
fn mineral_rate_follows_live_presence_without_routing_around_it() {
    use crate::map::terrain::{Grid, LandKind, LandSpeeds, SpeedClass};
    let mut b = Battle::new(
        5,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 0, 1),
            u(2, SIDE_PLAYER, crate::battle::KIND_INFANTRY, 0, 0),
        ],
        open_map(5, 3),
    );
    let mut grid = Grid::default();
    grid.resize(5, 3);
    let mut speeds = LandSpeeds::default();
    speeds.set(LandKind::Tiberium, SpeedClass::Track, 710);
    speeds.set(LandKind::Tiberium, SpeedClass::Wheel, 300);
    speeds.set(LandKind::Tiberium, SpeedClass::Foot, 800);
    grid.set_land_speeds(speeds);
    assert!(b.bind_terrain(grid));
    assert!(b.configure_locomotor(1, crate::battle::LocomotorKind::Drive));
    assert!(b.configure_motion(1, 65));
    for x in 0..4 {
        b.set_mineral_present(x, 1, true);
    }
    b.set_mineral_present(0, 0, true);
    assert_eq!(b.tile_speed_permille(0), 710);
    assert_eq!(b.tile_speed_permille(1), 1000);
    assert!(b.configure_speed_class(1, Some(SpeedClass::Wheel)));
    assert_eq!(b.drive_track_pace(0, 20), 6);
    assert_eq!(b.ground_step((0, 1), (4, 1), 1), Some((1, 1)));
    b.set_mineral_present(0, 1, false);
    assert_eq!(b.tile_speed_permille(0), 1000);
    use crate::map::terrain::OverlayLand;
    b.bind_overlay_land(&[Some(OverlayLand::Travel(LandKind::Tiberium))]);
    for x in 0..4 {
        b.set_mineral_present(x, 1, false);
        assert!(b.field_add_overlay(crate::battle::FieldOverlay {
            x: x as i16,
            y: 1,
            overlay_id: 0,
            value: 0,
            wall_hp: 0
        }));
    }
    assert_eq!(b.tile_speed_permille(0), 300);
    assert_eq!(b.ground_step((0, 1), (4, 1), 1), Some((1, 1)));
    assert!(b.field_clear_overlay(0, 1));
    assert_eq!(b.tile_speed_permille(0), 1000);
}

#[test]
fn archipelago_uses_open_sea_and_respects_a_restored_land_link() {
    use crate::battle::{MOBILITY_WATER, TARGETS_GROUND, UnitSpec};
    use crate::map::terrain::{BridgeDeck, Grid, LandKind, LandSpeeds, SpeedClass};
    let mut b = Battle::new(
        48,
        22,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 41, 10),
            u(2, SIDE_ENEMY, KIND_TANK, 25, 10),
            u(3, SIDE_PLAYER, KIND_BASE, 32, 6),
        ],
        open_map(48, 22),
    );
    let mut water = vec![false; 48 * 22];
    let mut grid = Grid::default();
    grid.resize(48, 22);
    let mut speeds = LandSpeeds::default();
    speeds.set(LandKind::Clear, SpeedClass::Float, 0);
    grid.set_land_speeds(speeds);
    for y in 0..22usize {
        for x in 0..48usize {
            if (20..32).contains(&x) || ((4..10).contains(&x) && (7..14).contains(&y)) {
                grid.cells_mut()[y * 48 + x].land = LandKind::Water;
                water[y * 48 + x] = true;
            }
        }
    }
    b.set_surfaces(water, vec![false; 48 * 22]);
    assert!(b.bind_terrain(grid));
    let home = (12, 10);
    let rival = (41, 10);
    assert!(b.needs_sea_crossing(home, rival));
    assert!(b.dock_site(12, 10, 2, 2).unwrap().0 < 10);
    let dock = b.overseas_dock(home, rival, (2, 2), (27, 21), 15).unwrap();
    assert!((20..29).contains(&dock.0));
    assert!(b.overseas_dock(home, rival, (2, 2), (27, 21), 5).is_none());
    assert!(b.set_mobility(2, MOBILITY_WATER));
    assert!(b.configure(
        2,
        UnitSpec {
            max_hp: 100,
            targets: TARGETS_GROUND,
            range_256: 5 * 256,
            damage: 10,
            rof: 10,
            speed: 6,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(b.chart_ships(&[2]));
    assert!(b.ships_can_bombard(&[2], 3));
    assert!(!b.ships_can_bombard(&[2], 1));
    for x in 20..32 {
        assert!(b.set_terrain_bridge(x, 17, BridgeDeck::Low, 0, Some(LandKind::Road)));
    }
    assert!(!b.needs_sea_crossing(home, rival));
}

#[test]
fn swimming_infantry_consider_elevated_crossings_and_recheck_a_gap() {
    use super::{MOBILITY_AMPHIBIOUS, unpack_deck};
    let (mut b, start, goal, _) = high_span_attack();
    assert!(b.set_mobility(1, MOBILITY_AMPHIBIOUS));
    assert!(b.ground_step(start, goal, 1).is_some());
    let mut node = b.ground_path.route.unwrap().0;
    let mut used_deck = false;
    while b.ground_path.parent[node] >= 0 {
        used_deck |= unpack_deck(node).1;
        node = b.ground_path.parent[node] as usize;
    }
    assert!(used_deck);
    assert!(b.field_destroy_bridge_at(30, 10));
    assert!(b.ground_step(start, goal, 1).is_some());
    let mut node = b.ground_path.route.unwrap().0;
    while b.ground_path.parent[node] >= 0 {
        assert!(!unpack_deck(node).1);
        node = b.ground_path.parent[node] as usize;
    }
}

#[test]
fn a_blocked_destination_in_the_far_bank_region_keeps_the_crossing() {
    use super::{MOBILITY_LAND, pack_deck};
    let (mut b, start, goal, _) = high_span_attack();
    let mover = b.ground_mover_at(1, MOBILITY_LAND, Some(0));
    let from = b.cell_index(start.0, start.1).unwrap();
    let end = b.cell_index(goal.0, goal.1).unwrap();
    let slot = b.span_corridor(from, end, &mover, false).unwrap();
    // A sealed landing on the opposite bank allows only an approach.
    // The search must still cross the selected span to reach it.
    b.ground_path.begin_facts(b.cell_count(), true);
    for (dx, dy) in super::NEIGH8 {
        let cell = b.cell_index(goal.0 + dx, goal.1 + dy).unwrap();
        b.blocked[cell] = true;
    }
    assert!(
        b.expand_ground_route(start, goal, &mover, true, None, Some(slot))
            .is_some()
    );
    let touched = |x, y| {
        b.ground_path.seen[pack_deck(b.cell_index(x, y).unwrap(), false)] == b.ground_path.stamp
    };
    assert!(touched(56, 18));
    assert!(!touched(30, 18));
}

#[test]
fn a_blocked_corner_accepts_the_last_floor_edge_across_regions_but_not_a_cliff() {
    use super::{MOBILITY_LAND, pack_deck};
    let (mut b, start, _, _) = high_span_attack();
    let goal = (56, 16);
    let mover = b.ground_mover_at(1, MOBILITY_LAND, Some(0));
    let from = b.cell_index(start.0, start.1).unwrap();
    let end = b.cell_index(goal.0, goal.1).unwrap();
    let slot = b.span_corridor(from, end, &mover, false).unwrap();
    let at = |x, y| cell(64, x, y);
    for (x, y) in [(55, 16), (56, 15), (55, 15)] {
        assert!(b.reached_destination_region(slot, at(x, y), end));
    }
    assert!(!b.reached_destination_region(slot, at(54, 16), end));
    assert!(!b.reached_destination_region(slot, at(7, 9), at(8, 8)));

    // Every approach to this occupied corner ends outside the goal's
    // square. Only a second, unrestricted search would use the street.
    for x in 56..64 {
        for y in 16..24 {
            b.blocked[at(x, y)] = true;
        }
    }
    b.ground_path.begin_facts(b.cell_count(), true);
    let stamp = b.ground_path.stamp;
    assert!(
        b.expand_ground_route(start, goal, &mover, true, None, Some(slot))
            .is_some()
    );
    assert_eq!(b.ground_path.stamp, stamp + 1);
    assert!(
        (9..=11).any(|y| { b.ground_path.seen[pack_deck(at(30, y), true)] == b.ground_path.stamp })
    );
}

#[test]
fn friendly_wall_cost_tracks_the_issuing_house_without_changing_contact() {
    use crate::battle::FieldOverlay;
    let mut b = Battle::new(
        7,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 2),
            u(2, SIDE_ENEMY, KIND_BASE, 4, 0),
        ],
        open_map(7, 5),
    );
    let mut grid = crate::map::Grid::default();
    grid.resize(7, 5);
    assert!(b.bind_terrain(grid));
    assert!(b.configure_loco_flags(1, true, false, false, false, false));
    assert!(b.field_add_overlay_with_crushability(
        FieldOverlay {
            x: 2,
            y: 2,
            overlay_id: 1,
            value: 0,
            wall_hp: 50,
        },
        true
    ));
    b.bind_map_walls();
    b.rebuild_occupancy();
    let mover = b.ground_mover_facts(1, super::MOBILITY_LAND);
    let at = (2, 2);
    let tile = b.cell_index(2, 2).unwrap();
    for (friendly, cost) in [(false, 1000), (true, 60000), (false, 1000)] {
        b.set_campaign_alliance(SIDE_PLAYER, SIDE_ENEMY, friendly);
        assert_eq!(b.ground_cell_probe(tile, at, false, &mover), (true, cost));
        let first = b.ground_step((1, 2), (5, 2), 1).unwrap();
        assert_eq!(first == at, !friendly);
        assert!(b.can_crush_wall_at(0, 2, 2));
    }
}

#[test]
fn order_zone_and_transit_power_are_independent() {
    use super::{GoalSearch, WallPass};
    let mut b = Battle::new(
        7,
        5,
        vec![u(1, SIDE_PLAYER, KIND_TANK, 1, 2)],
        open_map(7, 5),
    );
    let mut grid = crate::map::Grid::default();
    grid.resize(7, 5);
    for y in 0..5 {
        assert!(grid.set_wall_with_crushability(3, y, 50, true));
    }
    assert!(b.bind_terrain(grid));
    assert!(b.configure_loco_flags(1, true, false, false, false, false));
    let goal = (5, 2);
    let mut search = GoalSearch::default();
    for zone in [WallPass::Blocked, WallPass::Crushable, WallPass::All] {
        assert!(b.set_wall_zone(1, zone));
        let target = b.reachable_goal(0, goal, &mut search, true).unwrap();
        if zone == WallPass::Blocked {
            assert!(target.0 < 3);
        } else {
            assert_eq!(target, goal);
        }
        let next = b
            .reachable_goal(0, (3, 2), &mut GoalSearch::default(), true)
            .unwrap();
        assert_ne!(next.0, 3);
        assert!(b.can_crush_wall_at(0, 3, 2));
    }
    assert!(b.set_wall_zone(1, WallPass::Blocked));
    assert!(b.damage_terrain_wall(3, 0, 50));
    assert_eq!(
        b.reachable_goal(0, goal, &mut GoalSearch::default(), true),
        Some(goal)
    );
    assert!(b.can_crush_wall_at(0, 3, 2));
}

#[test]
fn wall_order_uses_the_completed_step_for_adjacent_parking() {
    use super::{GoalSearch, WallPass};
    let mut b = Battle::new(
        7,
        5,
        vec![u(1, SIDE_PLAYER, KIND_TANK, 1, 2)],
        open_map(7, 5),
    );
    let mut grid = crate::map::Grid::default();
    grid.resize(7, 5);
    for y in 1..=3 {
        assert!(grid.set_wall_with_crushability(3, y, 50, true));
    }
    assert!(b.bind_terrain(grid));
    assert!(b.configure_loco_flags(1, true, false, false, false, false));
    assert!(b.set_wall_zone(1, WallPass::Blocked));
    let spots = [(2, 1), (2, 3), (4, 1), (4, 3), (2, 2), (4, 2)];
    for (frame, spot) in spots.into_iter().enumerate() {
        b.tick = frame as u32;
        assert_eq!(
            b.reachable_goal(0, (3, 2), &mut GoalSearch::default(), true),
            Some(spot)
        );
    }
}

#[test]
fn hidden_and_regular_buildings_compete_in_original_placement_order() {
    use crate::battle::{FieldOverlay, WallSite};
    let claim = |visit, excluded: &[u32]| {
        let mut b = Battle::new(
            7,
            5,
            vec![u(1, SIDE_PLAYER, KIND_BASE, 1, 2)],
            open_map(7, 5),
        );
        b.set_campaign(true);
        b.start_object_visits(&[(1, 0)]);
        b.assign_mission_house(1, 6);
        let mut grid = crate::map::Grid::default();
        grid.resize(7, 5);
        assert!(b.bind_terrain(grid));
        assert!(b.field_add_overlay(FieldOverlay {
            x: 3,
            y: 2,
            overlay_id: 1,
            value: 0,
            wall_hp: 50,
        }));
        b.bind_map_walls_with(
            &[WallSite {
                origin: [5, 2],
                foundation: [1, 1],
                side: SIDE_ENEMY,
                house: 7,
                visit,
                source_row: 0,
            }],
            excluded,
        );
        b.wall_house(3, 2)
    };
    assert_eq!(claim(0, &[]), Some((SIDE_ENEMY, Some(7))));
    assert_eq!(claim(1, &[]), Some((SIDE_PLAYER, Some(6))));
    assert_eq!(claim(1, &[6]), Some((SIDE_ENEMY, Some(7))));
    assert_eq!(claim(0, &[7]), Some((SIDE_PLAYER, Some(6))));
    assert_eq!(claim(0, &[6, 7]), None);
}
