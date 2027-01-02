use super::*;
use alloc::vec;

#[test]
fn ground_objects_share_only_free_infantry_slots_and_leave_deck_open() {
    let mut g = Grid::default();
    g.resize(1, 1);
    assert!(g.sub_cell_free_of_terrain(0, 0, 0));
    assert!(g.set_occupy_bits(0, 0, 0));
    assert_eq!(
        g.passable_speed(0, 0, SpeedClass::Track, false, false, false),
        0
    );
    assert!(g.sub_cell_free_of_terrain(0, 0, 4));
    assert!(g.set_occupy_bits(0, 0, 4));
    assert_eq!(
        g.passable_speed(0, 0, SpeedClass::Track, false, false, true),
        0
    );
    assert!(g.passable_speed(0, 0, SpeedClass::Foot, true, false, false) > 0);
    assert!(!g.sub_cell_free_of_terrain(0, 0, 4));
    assert!(g.sub_cell_free_of_terrain(0, 0, 2));
    assert!(g.set_occupy_bits(0, 0, 7));
    assert_eq!(
        g.passable_speed(0, 0, SpeedClass::Foot, true, false, false),
        0
    );
    assert!(g.set_bridge(0, 0, BridgeDeck::High, 4, Some(LandKind::Road)));
    assert!(g.passable_speed(0, 0, SpeedClass::Track, false, true, false) > 0);
}

#[test]
fn elevation_ground_allows_one_rejects_cliff() {
    let mut g = Grid::default();
    g.resize(3, 1);
    g.cells_mut()[0].z = 2;
    g.cells_mut()[1].z = 3;
    g.cells_mut()[2].z = 5;
    assert_eq!(
        g.edge_ok((0, 0), false, (1, 0), false),
        EdgeLink::Open {
            from_bridge: false,
            to_bridge: false
        }
    );
    assert_eq!(g.edge_ok((0, 0), false, (2, 0), false), EdgeLink::Blocked);
}

#[test]
fn floor_links_follow_height_and_live_bridge_edits_in_both_directions() {
    let mut grid = Grid::default();
    grid.resize(2, 1);
    let check = |grid: &Grid, open| {
        for (from, to) in [(0, 1), (1, 0)] {
            let edge = grid.edge_ok((from, 0), false, (to, 0), false);
            assert_eq!(matches!(edge, EdgeLink::Open { .. }), open);
        }
    };
    grid.cells_mut()[1].z = 2;
    check(&grid, false);
    grid.cells_mut()[1].z = 1;
    check(&grid, true);
    assert!(grid.set_bridge(1, 0, BridgeDeck::High, 4, Some(LandKind::Road)));
    check(&grid, true);
    assert_eq!(grid.edge_ok((0, 0), false, (1, 0), true), EdgeLink::Blocked);
    assert!(grid.set_bridge(1, 0, BridgeDeck::Low, 0, Some(LandKind::Road)));
    check(&grid, false);
    assert!(grid.destroy_bridge(1, 0));
    check(&grid, true);
}

#[test]
fn bridge_deck_requires_equal_height_and_passable_land() {
    let mut g = Grid::default();
    g.resize(2, 1);
    assert!(g.set_bridge(0, 0, BridgeDeck::High, 4, Some(LandKind::Clear)));
    assert!(g.set_bridge(1, 0, BridgeDeck::High, 4, Some(LandKind::Clear)));
    assert_eq!(
        g.edge_ok((0, 0), true, (1, 0), true),
        EdgeLink::Open {
            from_bridge: true,
            to_bridge: true
        }
    );
    g.cells_mut()[1].bridge_elev = 5;
    assert_eq!(g.edge_ok((0, 0), true, (1, 0), true), EdgeLink::Blocked);
    assert!(g.passable_speed(0, 0, SpeedClass::Foot, true, true, false) > 0);
    assert_eq!(
        g.passable_speed(0, 0, SpeedClass::Foot, true, true, false),
        1000
    );
}

#[test]
fn crushable_wall_keeps_underlying_cost_and_resets_on_replacement() {
    let mut grid = Grid::default();
    grid.resize(3, 1);
    let mut speeds = LandSpeeds::default();
    speeds.set(LandKind::Road, SpeedClass::Track, 800);
    grid.set_land_speeds(speeds);
    grid.cells_mut()[1].terrain = 11;
    grid.cells_mut()[2].terrain = 9;
    let speed = |g: &Grid, x, walls: WallPass| {
        g.passable_speed(x, 0, SpeedClass::Track, false, false, walls)
    };
    for x in [1, 1, 2] {
        assert!(grid.set_wall_with_crushability(x, 0, 50, true));
    }
    assert!(grid.has_crushable_walls());
    assert_eq!(speed(&grid, 1, WallPass::Blocked), 0);
    assert_eq!(speed(&grid, 1, WallPass::Crushable), 800);
    assert_eq!(speed(&grid, 2, WallPass::All), 0);
    assert!(!grid.damage_wall(1, 0, 49));
    assert_eq!(speed(&grid, 1, WallPass::Crushable), 800);
    assert!(grid.set_wall(1, 0, 50));
    assert_eq!(speed(&grid, 1, WallPass::Crushable), 0);
    assert_eq!(speed(&grid, 1, WallPass::All), 800);
    assert!(grid.has_crushable_walls());
    assert!(grid.damage_wall(2, 0, 50));
    assert!(!grid.has_crushable_walls());
    assert!(!grid.cells()[2].wall_crushable);
    assert_eq!(grid.cells()[2].land, LandKind::Water);
}

#[test]
fn wall_blocks_until_crushed_or_destroyed() {
    let mut g = Grid::default();
    g.resize(1, 1);
    assert!(g.set_wall(0, 0, 100));
    assert_eq!(
        g.passable_speed(0, 0, SpeedClass::Foot, true, false, false),
        0
    );
    assert_eq!(
        g.passable_speed(0, 0, SpeedClass::Track, false, false, false),
        0
    );
    assert!(g.passable_speed(0, 0, SpeedClass::Track, false, false, true) > 0);
    assert!(g.passable_speed(0, 0, SpeedClass::Foot, true, false, true) > 0);
    assert!(g.damage_wall(0, 0, 100));
    assert_eq!(g.get(0, 0).unwrap().land, LandKind::Clear);
    assert!(g.passable_speed(0, 0, SpeedClass::Foot, true, false, false) > 0);
}

#[test]
fn tmp_ramp_planes_share_edges_and_resolve_inside_the_cell() {
    assert_eq!(ramp_rise(0, 120, 0), 0);
    for r in 1..=4 {
        assert_eq!(ramp_rise(r, 0, 0), 52);
    }
    for r in 5..=8 {
        assert_eq!(ramp_rise(r, 0, 0), 0);
    }
    for r in 9..=16 {
        assert_eq!(ramp_rise(r, 0, 0), 104);
    }
    assert_eq!(ramp_rise(3, -128, 0), 104);
    assert_eq!(ramp_rise(3, 127, 0), 0);
    assert_eq!(ramp_rise(15, -128, -128), 208);
    assert_eq!(ramp_rise(5, 64, 64), 52);
}

#[test]
fn bind_surface_and_destroy_bridge() {
    let mut g = Grid::default();
    g.resize(2, 2);
    let terrain = vec![9u8, 1, 1, 1]; // water, clear…
    let levels = vec![0u8, 1, 1, 2];
    assert!(g.bind_surface(&terrain, &levels));
    assert_eq!(g.get(0, 0).unwrap().land, LandKind::Water);
    assert!(g.set_bridge(1, 0, BridgeDeck::Low, 2, Some(LandKind::Road)));
    assert!(g.destroy_bridge(1, 0));
    assert!(!g.get(1, 0).unwrap().has_bridge());
}

#[test]
fn islands_split_water_and_join_amphibious_bridge() {
    let mut g = Grid::default();
    g.resize(3, 1);
    // Land | Water | Land
    g.cells_mut()[0].land = LandKind::Clear;
    g.cells_mut()[1].land = LandKind::Water;
    g.cells_mut()[2].land = LandKind::Clear;
    let mut ids = Vec::new();
    let mut stack = Vec::new();
    g.rebuild_islands(SpeedClass::Foot, true, false, &mut ids, &mut stack);
    let a = Grid::island_at(&ids, 3, 0, 0, false).unwrap();
    let b = Grid::island_at(&ids, 3, 2, 0, false).unwrap();
    assert_ne!(a, b, "foot cannot cross water");
    assert!(Grid::island_at(&ids, 3, 1, 0, false).is_none());

    g.rebuild_islands(SpeedClass::Amphibious, false, false, &mut ids, &mut stack);
    let a = Grid::island_at(&ids, 3, 0, 0, false).unwrap();
    let b = Grid::island_at(&ids, 3, 2, 0, false).unwrap();
    assert_eq!(a, b, "amphibious joins both shores");

    assert!(g.set_bridge(1, 0, BridgeDeck::Low, 0, Some(LandKind::Road)));
    g.rebuild_islands(SpeedClass::Foot, true, false, &mut ids, &mut stack);
    let a = Grid::island_at(&ids, 3, 0, 0, false).unwrap();
    let mid = Grid::island_at(&ids, 3, 1, 0, true).unwrap();
    let b = Grid::island_at(&ids, 3, 2, 0, false).unwrap();
    assert_eq!(a, mid);
    assert_eq!(mid, b, "low bridge reconnects foot islands");
}

#[test]
fn island_bank_keeps_separate_speed_planes() {
    let mut g = Grid::default();
    g.resize(3, 1);
    g.cells_mut()[0].land = LandKind::Clear;
    g.cells_mut()[1].land = LandKind::Water;
    g.cells_mut()[2].land = LandKind::Clear;
    let mut bank = IslandBank::default();
    let foot = bank.islands(
        &g,
        IslandKey {
            speed: SpeedClass::Foot,
            infantry: true,
            crush_walls: false,
        },
    );
    let a = Grid::island_at(foot, 3, 0, 0, false).unwrap();
    let b = Grid::island_at(foot, 3, 2, 0, false).unwrap();
    assert_ne!(a, b);
    let amph = bank.islands(
        &g,
        IslandKey {
            speed: SpeedClass::Amphibious,
            infantry: false,
            crush_walls: false,
        },
    );
    let a = Grid::island_at(amph, 3, 0, 0, false).unwrap();
    let b = Grid::island_at(amph, 3, 2, 0, false).unwrap();
    assert_eq!(a, b);
    // Foot plane must still be cached after amphibious rebuild.
    let foot2 = bank.islands(
        &g,
        IslandKey {
            speed: SpeedClass::Foot,
            infantry: true,
            crush_walls: false,
        },
    );
    let a = Grid::island_at(foot2, 3, 0, 0, false).unwrap();
    let b = Grid::island_at(foot2, 3, 2, 0, false).unwrap();
    assert_ne!(a, b);
    bank.invalidate();
    let _ = bank.islands(
        &g,
        IslandKey {
            speed: SpeedClass::Foot,
            infantry: true,
            crush_walls: false,
        },
    );
}

#[test]
fn islands_join_diagonally_across_open_land() {
    let mut g = Grid::default();
    g.resize(2, 2);
    for c in g.cells_mut() {
        c.land = LandKind::Road;
    }
    g.cells_mut()[3].land = LandKind::Rough; // (1,1)
    let mut ids = Vec::new();
    let mut stack = Vec::new();
    g.rebuild_islands(SpeedClass::Wheel, false, false, &mut ids, &mut stack);
    let a = Grid::island_at(&ids, 2, 0, 0, false).unwrap();
    let b = Grid::island_at(&ids, 2, 1, 1, false).unwrap();
    assert_eq!(a, b, "diagonal adjacency joins the same island");
}

#[test]
fn wall_edits_repair_planes_without_exposing_them_to_read_only_queries() {
    let mut grid = Grid::default();
    grid.resize(5, 3);
    let mut bank = IslandBank::default();
    let foot = IslandKey {
        speed: SpeedClass::Foot,
        infantry: true,
        crush_walls: WallPass::Blocked,
    };
    let crusher = IslandKey {
        speed: SpeedClass::Track,
        infantry: false,
        crush_walls: WallPass::Crushable,
    };
    for key in [foot, crusher] {
        bank.islands_for(&grid, key);
        assert!(bank.ready_plane(&grid, key).is_some());
    }

    // Each edit leaves the neighbours connected around the other side.
    for y in [0, 1] {
        assert!(grid.set_wall_with_crushability(2, y, 100, true));
        bank.wall_changed(&grid, 2, y);
        assert!(bank.active().is_empty());
        for slot in &bank.slots {
            assert_eq!(slot.generation, Some(grid.generation()));
            assert!(bank.ready_plane(&grid, slot.key).is_none());
        }
    }
    let center = pack_deck(grid.index(2, 1).unwrap(), false);
    assert_eq!(bank.islands_for(&grid, foot)[center], 0);
    assert!(bank.ready_plane(&grid, foot).is_some());
    assert!(bank.ready_plane(&grid, crusher).is_none());
    assert_ne!(bank.islands_for(&grid, crusher)[center], 0);

    // The third wall cuts the foot plane, but does not impede crushers.
    assert!(grid.set_wall_with_crushability(2, 2, 100, true));
    bank.wall_changed(&grid, 2, 2);
    assert_eq!(bank.slots[0].generation, None);
    assert_eq!(bank.slots[1].generation, Some(grid.generation()));
    let ids = bank.islands_for(&grid, foot);
    assert_ne!(ids[center - 2], ids[center + 2]);
    assert!(!grid.damage_wall(2, 1, 1));
    bank.wall_changed(&grid, 2, 1);
    assert_eq!(bank.slots[0].generation, Some(grid.generation()));
    assert!(bank.ready_plane(&grid, foot).is_none());
    assert!(grid.damage_wall(2, 1, 99));
    bank.wall_changed(&grid, 2, 1);
    assert_eq!(bank.slots[0].generation, None);
    let ids = bank.islands_for(&grid, foot);
    assert_eq!(ids[center - 2], ids[center + 2]);

    // A wall cannot revive labels invalidated by a separate terrain edit.
    assert!(grid.set_bridge(1, 0, BridgeDeck::Low, 1, None));
    assert!(grid.set_wall(3, 1, 10));
    bank.wall_changed(&grid, 3, 1);
    assert!(bank.slots.iter().all(|s| s.generation.is_none()));
}

#[test]
fn repaired_labels_match_full_flood_on_mixed_heights_and_decks() {
    let mut grid = Grid::default();
    grid.resize(13, 11);
    for (i, cell) in grid.cells_mut().iter_mut().enumerate() {
        cell.terrain = [1, 1, 9, 1, 7, 10, 1][i % 7];
        cell.land = LandKind::from_terrain_byte(cell.terrain);
        cell.z = ((i / 17) % 3) as u8;
        cell.terrain_object = i.is_multiple_of(11);
        cell.occupy_bits = if i.is_multiple_of(2) { 4 } else { 31 };
        if i.is_multiple_of(5) {
            cell.bridge = if i.is_multiple_of(3) {
                BridgeDeck::Low
            } else {
                BridgeDeck::High
            };
            cell.bridge_land = Some(if i.is_multiple_of(4) {
                LandKind::Wall
            } else {
                LandKind::Road
            });
            cell.bridge_elev = 1;
            cell.bridge_along_x = Some(i.is_multiple_of(2));
        }
    }
    let mut speeds = LandSpeeds::default();
    speeds.set(LandKind::Wall, SpeedClass::Hover, 200);
    grid.set_land_speeds(speeds);
    let mut bank = IslandBank::default();
    let mut scratch = Vec::new();
    let mut expected = vec![0; 2 * grid.cell_count()];
    let mut seed = 11u32;
    for step in 0..240 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let x = (seed % 13) as i32;
        let y = ((seed >> 16) % 11) as i32;
        let hp = if seed & 1 == 0 { 0 } else { 8 };
        assert!(grid.set_wall_with_crushability(x, y, hp, seed & 2 != 0));
        bank.wall_changed(&grid, x, y);
        for speed in [
            SpeedClass::Foot,
            SpeedClass::Track,
            SpeedClass::Float,
            SpeedClass::Hover,
        ] {
            for crush_walls in [WallPass::Blocked, WallPass::Crushable, WallPass::All] {
                let key = IslandKey {
                    speed,
                    infantry: speed == SpeedClass::Foot,
                    crush_walls,
                };
                expected.fill(0);
                grid.flood_islands(key, &mut expected, &mut scratch);
                assert_eq!(
                    bank.islands_for(&grid, key),
                    expected,
                    "edit {step}, {key:?}"
                );
            }
        }
    }
}
