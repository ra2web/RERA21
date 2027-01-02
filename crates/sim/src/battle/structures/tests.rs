use alloc::vec;
use alloc::vec::Vec;

use super::*;
use crate::battle::{
    KIND_INFANTRY, MOBILITY_FLY, MOBILITY_WATER, SIDE_ALLY, SIDE_ENEMY, Special, TARGETS_GROUND,
    UnitSpec, default_hp,
};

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

fn base_duel() -> Battle {
    Battle::new(
        10,
        10,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 7, 7),
        ],
        open_map(10, 10),
    )
}

#[test]
fn a_dock_goes_to_the_nearest_open_water_of_its_size() {
    let mut water = open_map(20, 20);
    for (x, y, w, h) in [(6, 2, 3, 3), (10, 6, 6, 6)] {
        for i in 0..w * h {
            water[((y + i / w) * 20 + x + i % w) as usize] = true;
        }
    }
    let mut b = Battle::new(20, 20, Vec::new(), open_map(20, 20));
    assert_eq!(b.dock_site(2, 2, 2, 2), None, "no water at all");
    b.set_surfaces(water, open_map(20, 20));
    // The near pond has no room for the foundation and its clear border.
    assert_eq!(b.dock_site(2, 2, 2, 2), Some((10, 6)));
    assert_eq!(b.dock_site(2, 2, 1, 1), Some((6, 2)));
}

#[test]
fn a_reserved_site_is_open_busy_or_shut() {
    let mut b = base_duel();
    assert_eq!(b.ask_for_site(SIDE_ENEMY, 4, 4, 2, 2), SiteAnswer::Open);
    assert_eq!(b.ask_for_site(SIDE_ENEMY, 6, 6, 2, 2), SiteAnswer::Shut);
    assert_eq!(b.ask_for_site(SIDE_ENEMY, 9, 4, 2, 2), SiteAnswer::Shut);
    assert!(b.reinforce(u(3, SIDE_ENEMY, KIND_INFANTRY, 5, 5)));
    assert!(b.order_idle(3));
    assert_eq!(b.ask_for_site(SIDE_ENEMY, 4, 4, 2, 2), SiteAnswer::Busy);
    // The unit was told to step aside, and is not told twice.
    let order = b.agents[2].order;
    assert!(matches!(order, Order::Move { .. }), "{order:?}");
    assert_eq!(b.ask_for_site(SIDE_ENEMY, 4, 4, 2, 2), SiteAnswer::Busy);
    assert_eq!(b.agents[2].order, order);
    assert_eq!(
        b.ask_for_site(SIDE_PLAYER, 4, 4, 2, 2),
        SiteAnswer::Shut,
        "hostile unit"
    );
    b.set_mineral_present(4, 4, true);
    assert_eq!(b.ask_for_site(SIDE_ENEMY, 4, 4, 2, 2), SiteAnswer::Shut);
}

#[test]
fn placement_preview_checks_even_partial_terrain_occupation_and_hides_unseen_units() {
    let mut b = Battle::new(
        5,
        5,
        vec![u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 2)],
        open_map(5, 5),
    );
    let mut grid = crate::map::terrain::Grid::default();
    grid.resize(5, 5);
    assert!(grid.set_occupy_bits(3, 2, 1));
    assert!(grid.set_occupy_bits(3, 3, 0));
    assert!(b.bind_terrain(grid));
    for _ in 0..2 {
        for y in 1..=3 {
            for x in 1..=3 {
                assert_eq!(
                    b.placement_cell_clear(x, y, false, |_| true),
                    b.can_place(x, y, 1, 1)
                );
            }
        }
        assert!(b.placement_cell_clear(1, 2, false, |_| false));
        assert!(!b.can_place(1, 2, 1, 1));
        assert!(b.placement_cell_clear(2, 2, false, |_| true));
        assert!(!b.placement_cell_clear(3, 2, false, |_| true));
        assert!(!b.placement_cell_clear(3, 3, false, |_| true));
        assert!(!b.can_place(2, 2, 2, 2));
        b.rebuild_occupancy();
    }
}

#[test]
fn can_place_rejects_bounds_terrain_and_units() {
    let mut blocked = open_map(6, 6);
    blocked[2 * 6 + 2] = true;
    let b = Battle::new(
        6,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 4, 4),
        ],
        blocked,
    );
    assert!(b.can_place(1, 0, 1, 1));
    assert!(!b.can_place(0, 0, 1, 1), "anchor cell occupied");
    assert!(!b.can_place(2, 2, 1, 1), "blocked terrain");
    assert!(!b.can_place(4, 4, 1, 1), "other unit");
    assert!(!b.can_place(5, 5, 2, 1), "out of bounds");
    assert!(!b.can_place(0, 0, 0, 1), "non-positive extent");
    assert!(!b.can_place(-1, 0, 1, 1));
}

#[test]
fn refinery_dock_is_a_single_passable_cell_but_never_a_build_site() {
    let mut b = base_duel();
    assert!(b.reserve_structure(1, 4, 3));
    assert!(b.set_refinery_dock(1));
    assert!(b.has_refinery_dock(1));
    assert!(!b.can_place(4, 2, 1, 1));
    for y in 1..=3 {
        let cell = b.cell_index(4, y).unwrap();
        assert_eq!(b.occ[cell] == 0, y == 2);
    }
}

#[test]
fn refinery_bib_allows_through_traffic_but_holds_every_build_cell() {
    let mut b = base_duel();
    assert!(b.reserve_structure(1, 4, 3));
    for apron in [true, false, true] {
        assert!(b.set_refinery_access(1, apron));
        assert!(b.has_refinery_dock(1));
        for y in 1..=3 {
            assert!(!b.can_place(4, y, 1, 1));
            assert_eq!(b.occ[b.cell_index(4, y).unwrap()] == 0, apron || y == 2);
            assert_ne!(b.occ[b.cell_index(3, y).unwrap()], 0);
        }
    }
}

fn check_ordered_occupancy(b: &mut Battle) {
    assert!(!b.occ_dirty);
    let ground = b.occ.clone();
    let covered = b.occ_covered.clone();
    let aprons = b.apron_cells.clone();
    let columns = b.vehicle_columns.clone();
    let air = b.air_occ.clone();
    let transit = b.air_transit.clone();
    b.rebuild_occupancy();
    assert_eq!(ground, b.occ);
    assert_eq!(covered, b.occ_covered);
    assert_eq!(aprons, b.apron_cells);
    assert_eq!(columns, b.vehicle_columns);
    assert_eq!(air, b.air_occ);
    assert_eq!(transit, b.air_transit);
}

#[test]
fn ground_repaints_match_id_order_on_growth_shrink_and_apron_registration() {
    let mut b = Battle::new(
        10,
        10,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 1),
            u(2, SIDE_PLAYER, KIND_TANK, 2, 2),
            u(3, SIDE_ENEMY, KIND_BASE, 7, 7),
        ],
        open_map(10, 10),
    );
    assert!(b.set_mobility(2, MOBILITY_FLY));
    b.ensure_occupancy();
    assert!(b.reserve_structure(3, 3, 3));
    for (w, h) in [(2, 4), (4, 2), (1, 1), (4, 4)] {
        assert!(b.reserve_structure(1, w, h));
        check_ordered_occupancy(&mut b);
    }
    assert!(b.set_factory_apron(3));
    assert!(b.set_refinery_dock(1));
    check_ordered_occupancy(&mut b);
    assert!(b.set_refinery_access(1, true));
    assert!(b.reserve_structure(1, 2, 3));
    check_ordered_occupancy(&mut b);
}

#[test]
fn authored_bib_preserves_mobile_occupants_in_either_id_order() {
    for (factory, truck) in [(1, 2), (2, 1)] {
        let mut b = Battle::new(
            10,
            10,
            vec![
                u(factory, SIDE_PLAYER, KIND_BASE, 1, 1),
                u(truck, SIDE_PLAYER, KIND_TANK, 3, 2),
                u(3, SIDE_ENEMY, KIND_BASE, 7, 7),
            ],
            open_map(10, 10),
        );
        b.ensure_occupancy();
        assert!(b.reserve_starting_factory(factory, 3, 3));
        let door = b.cell_index(3, 2).unwrap();
        assert_eq!(b.apron_cells.get(&door), Some(&factory));
        assert_eq!(b.units[(b.occ[door] - 1) as usize].id, truck);
        check_ordered_occupancy(&mut b);
    }
}

#[test]
fn reserve_structure_paints_footprint_and_allows_self() {
    let mut b = base_duel();
    assert!(b.reserve_structure(1, 3, 3));
    let fp = b.footprint(1).unwrap();
    assert_eq!((fp.w, fp.h), (3, 3));
    // Self re-reserve with same or larger area that only overlaps self.
    assert!(b.reserve_structure(1, 3, 3));
    assert!(b.reserve_structure(1, 2, 2));
    // Enemy infantry cannot sit on reserved cell for placement checks.
    assert!(!b.can_place(2, 2, 1, 1));
    // Open cell outside footprint.
    assert!(b.can_place(4, 1, 1, 1));
    // Non-base / missing id.
    assert!(!b.reserve_structure(99, 2, 2));
    assert!(!b.reserve_structure(3, 2, 2));
}

#[test]
fn reserve_blocks_bfs_and_reinforce_without_terrain_edit() {
    let mut b = Battle::new(
        5,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 1),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(9, SIDE_ENEMY, KIND_BASE, 4, 3),
        ],
        open_map(5, 4),
    );
    let blocked_before = b.blocked.clone();
    assert!(b.reserve_structure(1, 3, 1)); // cells (1,1)(2,1)(3,1)
    assert_eq!(b.blocked, blocked_before);

    // Reinforce onto a footprint cell must spiral away.
    // Existing max id is 9; reinforce requires a strictly greater id.
    assert!(b.reinforce(u(10, SIDE_PLAYER, KIND_INFANTRY, 2, 1)));
    let placed = b.units().iter().find(|x| x.id == 10).unwrap();
    assert!(
        !(placed.y == 1 && placed.x >= 1 && placed.x <= 3),
        "reinforce must avoid footprint, got ({}, {})",
        placed.x,
        placed.y
    );

    // Path across the reserved strip must detour; never stand on footprint cells.
    b.move_to(&[2], 4, 1);
    for _ in 0..80 {
        b.tick();
        let inf = b.units().iter().find(|x| x.id == 2).unwrap();
        let on_fp = inf.y == 1 && inf.x >= 1 && inf.x <= 3;
        assert!(
            !on_fp,
            "BFS stepped onto structure at ({}, {})",
            inf.x, inf.y
        );
    }
    let inf = b.units().iter().find(|x| x.id == 2).unwrap();
    assert_eq!(
        (inf.x, inf.y),
        (4, 1),
        "detour around footprint should reach goal"
    );
}

#[test]
fn structure_size_tracks_reserve_move_fail_shrink_and_release() {
    let mut b = Battle::new(
        8,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 1),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 0, 1),
            u(9, SIDE_ENEMY, KIND_BASE, 7, 5),
        ],
        open_map(8, 6),
    );
    assert!(b.structure_size(1).is_none());
    assert!(b.reserve_structure(1, 3, 2));
    assert_eq!(b.structure_size(1), Some((3, 2)));
    // 3×2 blocks placement through reserved cells and reads width/height.
    assert!(!b.can_place(2, 1, 1, 1));
    assert!(!b.can_place(3, 2, 1, 1));
    assert!(b.can_place(4, 1, 1, 1));
    b.move_to(&[2], 4, 1);
    for _ in 0..64 {
        b.tick();
        let inf = b.units().iter().find(|x| x.id == 2).unwrap();
        let on_fp = inf.x >= 1 && inf.x <= 3 && inf.y >= 1 && inf.y <= 2;
        assert!(!on_fp, "must not cross 3×2 at ({}, {})", inf.x, inf.y);
    }
    assert_eq!(b.structure_size(1), Some((3, 2)));

    // Failed reserve leaves the prior size intact.
    assert!(!b.reserve_structure(1, 6, 4), "oob must fail");
    assert_eq!(b.structure_size(1), Some((3, 2)));
    assert!(!b.can_place(2, 2, 1, 1));

    // Shrink frees the dropped cells while keeping the new size readable.
    assert!(b.reserve_structure(1, 2, 1));
    assert_eq!(b.structure_size(1), Some((2, 1)));
    assert!(b.can_place(3, 1, 1, 1));
    assert!(b.can_place(1, 2, 1, 1));
    assert!(!b.can_place(2, 1, 1, 1));

    // Sell / destroy clear size and release empty ground.
    assert!(b.remove_structure(1));
    assert!(b.structure_size(1).is_none());
    assert!(b.can_place(1, 1, 3, 2));

    let mut doomed = Battle::new(
        4,
        4,
        vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 0,
                y: 0,
                hp: 1,
                kind: KIND_BASE,
            },
            u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 3),
        ],
        open_map(4, 4),
    );
    assert!(doomed.reserve_structure(1, 3, 2));
    assert_eq!(doomed.structure_size(1), Some((3, 2)));
    if let Some(i) = doomed.index_of(1) {
        doomed.units[i].hp = 0;
    }
    doomed.cull_dead();
    assert!(doomed.structure_size(1).is_none());
    assert!(doomed.can_place(0, 0, 3, 2));
    assert!(doomed.structure_size(99).is_none());
}

#[test]
fn remove_structure_sells_player_base_and_frees_cells() {
    let mut b = base_duel();
    assert!(b.reserve_structure(1, 2, 2));
    assert!(!b.can_place(1, 1, 1, 1));
    assert!(b.remove_structure(1));
    assert!(b.units().iter().all(|u| u.id != 1));
    assert!(b.footprint(1).is_none());
    assert!(b.can_place(1, 1, 2, 2));
    // Enemy / dead / non-base.
    assert!(!b.remove_structure(2));
    assert!(!b.remove_structure(1));
    assert!(b.reserve_structure(2, 2, 2));
    assert!(!b.remove_structure(2), "enemy base not sellable");
}

#[test]
fn remove_structure_walk_in_after_sale_keeps_air_overlay() {
    // Land sale: non-anchor footprint cells must free so a new unit can sit there.
    let mut land = Battle::new(
        10,
        10,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 7, 7),
            // Flyer shares a non-anchor footprint cell on the air layer.
            u(3, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
        ],
        open_map(10, 10),
    );
    assert!(land.set_mobility(3, MOBILITY_FLY));
    assert!(land.reserve_structure(1, 2, 2));
    assert!(land.remove_structure(1));
    let flyer = land.units().iter().find(|x| x.id == 3).unwrap();
    assert_eq!(
        (flyer.x, flyer.y),
        (2, 1),
        "air overlay unit must survive sale"
    );
    assert!(
        land.can_place(2, 1, 1, 1),
        "air co-occupancy must not block freed ground"
    );
    assert!(land.reinforce(u(4, SIDE_PLAYER, KIND_INFANTRY, 2, 2)));
    let walker = land.units().iter().find(|x| x.id == 4).unwrap();
    assert_eq!(
        (walker.x, walker.y),
        (2, 2),
        "new ground unit must walk into sold non-anchor cell"
    );

    // Water sale: same occupancy release for naval walk-in.
    let mut wet = wet_duel(3, 3);
    assert!(wet.reserve_structure(1, 2, 2));
    assert!(wet.remove_structure(1));
    assert!(wet.reinforce_as(u(5, SIDE_PLAYER, KIND_TANK, 4, 4), MOBILITY_WATER));
    let ship = wet.units().iter().find(|x| x.id == 5).unwrap();
    assert_eq!(
        (ship.x, ship.y),
        (4, 4),
        "naval unit must enter sold water footprint cell"
    );
}

#[test]
fn combat_death_releases_footprint_without_changing_terrain() {
    let mut b = Battle::new(
        4,
        4,
        vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 0,
                y: 0,
                hp: 1,
                kind: KIND_BASE,
            },
            u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 3),
        ],
        open_map(4, 4),
    );
    let blocked_before = b.blocked.clone();
    assert!(b.reserve_structure(1, 2, 2));
    assert!(!b.can_place(1, 1, 1, 1));
    // Force kill via direct HP then cull (combat path shares prune + rebuild).
    if let Some(i) = b.index_of(1) {
        b.units[i].hp = 0;
    }
    b.cull_dead();
    assert!(b.footprint(1).is_none());
    assert!(b.can_place(0, 0, 2, 2));
    assert_eq!(b.blocked, blocked_before);
}

#[test]
fn surfaces_reject_water_and_void_for_placement() {
    let w = 4;
    let h = 2;
    let mut water = open_map(w, h);
    water[1] = true;
    let mut voids = open_map(w, h);
    voids[2] = true;
    let mut b = Battle::new(
        w,
        h,
        vec![u(1, SIDE_PLAYER, KIND_BASE, 0, 0)],
        open_map(w, h),
    );
    b.set_surfaces(water, voids);
    assert!(!b.can_place(1, 0, 1, 1));
    assert!(!b.can_place(2, 0, 1, 1));
    assert!(b.can_place(3, 0, 1, 1));
    assert!(!b.reserve_structure(1, 2, 1), "extends onto water");
    assert!(b.reserve_structure(1, 1, 1));
}

fn mcv_at(id: u32, x: i32, y: i32, hp: i32) -> Unit {
    Unit {
        id,
        side: SIDE_PLAYER,
        x,
        y,
        hp,
        kind: KIND_TANK,
    }
}

#[test]
fn can_place_and_morph_ignore_air_occupancy() {
    // Flyer shares the cell with ground placement; ground peer still blocks.
    let mut b = Battle::new(
        8,
        8,
        vec![
            mcv_at(1, 3, 3, 240),
            u(2, SIDE_ENEMY, KIND_BASE, 7, 7),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 4, 4),
            u(4, SIDE_ENEMY, KIND_INFANTRY, 5, 5),
        ],
        open_map(8, 8),
    );
    assert!(b.set_mobility(3, MOBILITY_FLY));
    assert!(
        b.can_place(4, 4, 1, 1),
        "air unit must not block ground placement"
    );
    assert!(!b.can_place(5, 5, 1, 1), "ground peer still blocks");
    // Deploy covering the flyer cell is legal; covering the ground peer is not.
    assert!(b.morph_unit(1, 4, 4, KIND_BASE, 800, 1, 1));
    assert!(b.footprint(1).is_some());
    assert!(!b.morph_unit(1, 5, 5, KIND_TANK, 240, 1, 1), "ground peer");
}

#[test]
fn morph_unit_round_trip_releases_old_and_keeps_peers() {
    // MCV at (5,5) deploys to 4×4 origin (4,4); undeploy returns to (5,5).
    let mut b = Battle::new(
        12,
        12,
        vec![
            mcv_at(1, 5, 5, 120),
            u(2, SIDE_ENEMY, KIND_BASE, 10, 10),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        ],
        open_map(12, 12),
    );
    assert!(b.set_mobility(1, MOBILITY_FLY));
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 240,
            range_256: 0,
            damage: 0,
            rof: 0,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            targets: 3,
            secondary: None,
        },
    ));
    b.move_to(&[1], 8, 8);
    let peer_before = *b.units().iter().find(|u| u.id == 3).unwrap();

    // Deploy: tank → base, hp ratio 120/240 → 400/800.
    assert!(b.morph_unit(1, 4, 4, KIND_BASE, 400, 4, 4));
    let yard = b.units().iter().find(|u| u.id == 1).unwrap();
    assert_eq!(
        (yard.x, yard.y, yard.kind, yard.hp, yard.side),
        (4, 4, KIND_BASE, 400, SIDE_PLAYER)
    );
    let fp = b.footprint(1).unwrap();
    assert_eq!((fp.w, fp.h), (4, 4));
    assert!(!b.can_place(4, 4, 1, 1), "new footprint occupied");
    let ui = b.index_of(1).unwrap();
    assert_eq!(b.agents[ui].order, Order::Idle);
    assert!(b.agents[ui].spec.is_none());
    assert_eq!(b.agents[ui].mobility, MOBILITY_LAND);

    // Peer occupancy / id index untouched; morph alone does not decide winner.
    assert_eq!(b.units().iter().find(|u| u.id == 3).unwrap(), &peer_before);
    assert!(!b.can_place(0, 0, 1, 1), "peer still holds cell");
    assert!(b.winner().is_none());

    // Undeploy: base → tank at center +1,+1; outer corner must free.
    assert!(b.morph_unit(1, 5, 5, KIND_TANK, 120, 1, 1));
    let mcv = b.units().iter().find(|u| u.id == 1).unwrap();
    assert_eq!((mcv.x, mcv.y, mcv.kind, mcv.hp), (5, 5, KIND_TANK, 120));
    assert!(b.footprint(1).is_none());
    assert!(b.can_place(4, 4, 1, 1), "old corner released");
    assert!(b.can_place(7, 7, 1, 1), "far footprint cell released");
    assert!(!b.can_place(5, 5, 1, 1), "mcv cell held");
    assert_eq!(b.units().iter().find(|u| u.id == 3).unwrap(), &peer_before);
    assert!(b.winner().is_none());
}

#[test]
fn morph_unit_failures_are_atomic() {
    let mut b = Battle::new(
        10,
        10,
        vec![
            mcv_at(1, 3, 3, 240),
            u(2, SIDE_ENEMY, KIND_BASE, 9, 9),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 4, 4),
            u(4, SIDE_ENEMY, KIND_TANK, 1, 1),
        ],
        open_map(10, 10),
    );
    let snapshot = b.units().to_vec();
    let structures_before = b.structures.clone();

    // Illegal kind switches.
    assert!(!b.morph_unit(1, 2, 2, KIND_INFANTRY, 100, 1, 1));
    assert!(!b.morph_unit(1, 2, 2, KIND_TANK, 240, 1, 1));
    assert!(!b.morph_unit(3, 5, 5, KIND_BASE, 800, 2, 2));

    // Non-player / missing / non-positive hp or extent.
    assert!(!b.morph_unit(4, 0, 0, KIND_BASE, 800, 2, 2));
    assert!(!b.morph_unit(99, 2, 2, KIND_BASE, 800, 2, 2));
    assert!(!b.morph_unit(1, 2, 2, KIND_BASE, 0, 2, 2));
    assert!(!b.morph_unit(1, 2, 2, KIND_BASE, 800, 0, 2));

    // Occupied by other / out of bounds.
    assert!(!b.morph_unit(1, 4, 4, KIND_BASE, 800, 1, 1), "peer cell");
    assert!(!b.morph_unit(1, 9, 9, KIND_BASE, 800, 2, 2), "oob");

    // All of the above failures must leave units and footprints untouched.
    assert_eq!(b.units(), snapshot.as_slice());
    assert_eq!(b.structures, structures_before);

    // Mobile form must stay 1×1 (checked after a legal deploy).
    assert!(b.morph_unit(1, 5, 5, KIND_BASE, 800, 4, 4));
    assert!(!b.morph_unit(1, 6, 6, KIND_TANK, 240, 2, 2));
    let yard = b.units().iter().find(|u| u.id == 1).unwrap();
    assert_eq!((yard.x, yard.y, yard.kind, yard.hp), (5, 5, KIND_BASE, 800));
    assert!(b.footprint(1).is_some());

    // Blocked terrain.
    let mut blocked = open_map(10, 10);
    blocked[5 * 10 + 5] = true;
    let mut rocky = Battle::new(
        10,
        10,
        vec![mcv_at(1, 3, 3, 240), u(2, SIDE_ENEMY, KIND_BASE, 9, 9)],
        blocked,
    );
    assert!(!rocky.morph_unit(1, 5, 5, KIND_BASE, 800, 1, 1));
    assert_eq!(
        rocky.units().iter().find(|u| u.id == 1).unwrap().kind,
        KIND_TANK
    );

    // Ended battle rejects; state unchanged.
    let mut ended = Battle::new(
        6,
        6,
        vec![mcv_at(1, 2, 2, 240), u(2, SIDE_ENEMY, KIND_BASE, 5, 5)],
        open_map(6, 6),
    );
    if let Some(i) = ended.index_of(2) {
        ended.units[i].hp = 0;
    }
    ended.cull_dead();
    ended.refresh_winner();
    assert_eq!(ended.winner(), Some(SIDE_PLAYER));
    let after_win = ended.units().to_vec();
    assert!(!ended.morph_unit(1, 1, 1, KIND_BASE, 800, 2, 2));
    assert_eq!(ended.units(), after_win.as_slice());
}

#[test]
fn morph_unit_ignores_self_and_rejects_water() {
    let mut b = Battle::new(
        8,
        8,
        vec![mcv_at(1, 3, 3, 240), u(2, SIDE_ENEMY, KIND_BASE, 7, 7)],
        open_map(8, 8),
    );
    // New 4×4 covers the MCV's own cell — self occupancy must not block.
    assert!(b.morph_unit(1, 2, 2, KIND_BASE, 800, 4, 4));
    assert_eq!(b.footprint(1).unwrap().w, 4);

    let mut water = open_map(8, 8);
    water[2 * 8 + 2] = true;
    let mut wet = Battle::new(
        8,
        8,
        vec![mcv_at(1, 3, 3, 240), u(2, SIDE_ENEMY, KIND_BASE, 7, 7)],
        open_map(8, 8),
    );
    wet.set_surfaces(water, open_map(8, 8));
    assert!(
        !wet.morph_unit(1, 2, 2, KIND_BASE, 800, 4, 4),
        "ground-only: water cell in footprint"
    );
    let mcv = wet.units().iter().find(|u| u.id == 1).unwrap();
    assert_eq!((mcv.x, mcv.y, mcv.kind), (3, 3, KIND_TANK));
}

#[test]
fn scenario_sell_batch_any_side_skips_shelter_and_gates() {
    use crate::battle::{Quarters, SIDE_NEUTRAL};

    let mut b = Battle::new(
        10,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(2, SIDE_ENEMY, KIND_BASE, 3, 0),
            u(3, SIDE_NEUTRAL, KIND_BASE, 6, 0),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 9, 0),
            u(5, SIDE_PLAYER, KIND_BASE, 8, 2),
            u(6, SIDE_ENEMY, KIND_INFANTRY, 9, 3),
        ],
        open_map(10, 4),
    );
    assert!(b.reserve_structure(1, 2, 2));
    assert!(b.reserve_structure(2, 2, 1));
    assert!(b.reserve_structure(5, 1, 1));
    assert!(b.configure_quarters(
        5,
        Quarters {
            capacity: 3,
            map_garrison: true,
            ..Quarters::default()
        },
    ));

    // Non-campaign is a no-op; player sell still rejects foreign bases.
    assert!(b.scenario_sell(&[1, 2, 3, 5, 1, 99, 4]).is_empty());
    assert!(!b.remove_structure(2), "player sell stays side-gated");
    assert!(b.units().iter().any(|x| x.id == 1));

    b.set_campaign(true);
    let sold = b.scenario_sell(&[5, 2, 1, 3, 1, 99, 4, 5]);
    assert_eq!(
        sold,
        vec![1, 2, 3],
        "sorted dedup; shelter + non-base skipped"
    );
    assert!(!b.units().iter().any(|x| x.id == 1));
    assert!(!b.units().iter().any(|x| x.id == 2));
    assert!(!b.units().iter().any(|x| x.id == 3));
    assert!(b.units().iter().any(|x| x.id == 5), "shelter unsold");
    assert!(b.units().iter().any(|x| x.id == 4));
    assert!(b.footprint(1).is_none());
    assert!(b.footprint(2).is_none());
    assert!(b.can_place(0, 0, 2, 2));
    assert!(b.can_place(3, 0, 2, 1));

    // Ended campaign rejects further sells; ordinary player sell unchanged.
    b.end_campaign(SIDE_PLAYER);
    let n = b.units().len();
    assert!(b.scenario_sell(&[5]).is_empty());
    assert_eq!(b.units().len(), n);
    assert!(b.is_shelter(5));
}

/// Paint a solid water rectangle; remaining cells stay land.
fn water_rect(w: i32, h: i32, x0: i32, y0: i32, ww: i32, wh: i32) -> Vec<bool> {
    let mut water = open_map(w, h);
    let mut dy = 0;
    while dy < wh {
        let mut dx = 0;
        while dx < ww {
            let x = x0 + dx;
            let y = y0 + dy;
            if x >= 0 && y >= 0 && x < w && y < h {
                water[(y * w + x) as usize] = true;
            }
            dx += 1;
        }
        dy += 1;
    }
    water
}

fn wet_duel(wx: i32, wy: i32) -> Battle {
    let mut b = Battle::new(
        10,
        10,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, wx, wy),
            u(2, SIDE_ENEMY, KIND_BASE, 9, 9),
        ],
        open_map(10, 10),
    );
    // 4×4 water pocket covering the yard anchor and room for a perimeter ring.
    b.set_surfaces(water_rect(10, 10, 2, 2, 5, 5), open_map(10, 10));
    assert!(b.set_mobility(1, MOBILITY_WATER));
    b
}

#[test]
fn campaign_assembly_requires_the_whole_rectangle_including_passable_foundations() {
    let mut b = Battle::new(
        12,
        12,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 1),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 9, 9),
        ],
        open_map(12, 12),
    );
    b.set_campaign(true);
    assert!(b.reserve_structure(1, 4, 3));
    assert!(b.set_refinery_access(1, true));
    assert_eq!(b.occ[b.cell_index(4, 3).unwrap()], 0);
    assert_ne!(b.team_assembly_cell(2, 4, 3), Some((4, 3)));
    assert_eq!(b.team_assembly_cell(2, 5, 3), Some((5, 3)));
    let mut grid = crate::map::terrain::Grid::default();
    grid.resize(12, 12);
    assert!(grid.set_occupy_bits(7, 5, 4));
    assert!(b.bind_terrain(grid));
    assert_ne!(b.team_assembly_cell(2, 5, 3), Some((5, 3)));
    assert_eq!(b.team_assembly_cell(2, 5, 2), Some((5, 2)));
}

#[test]
fn assembly_uses_leader_surface_and_rejects_landlocked_ships() {
    let mut b = Battle::new(
        10,
        10,
        vec![
            u(1, SIDE_PLAYER, crate::battle::KIND_TANK, 2, 2),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 9, 9),
        ],
        open_map(10, 10),
    );
    b.set_surfaces(water_rect(10, 10, 2, 2, 4, 4), open_map(10, 10));
    assert!(b.set_mobility(1, MOBILITY_WATER));
    assert_eq!(b.team_assembly_cell(1, 7, 7), Some((4, 4)));
    assert_eq!(b.team_assembly_cell(2, 7, 7), Some((7, 7)));
    b.set_surfaces(open_map(10, 10), open_map(10, 10));
    assert_eq!(b.team_assembly_cell(1, 7, 7), None);
    assert_eq!(b.team_assembly_cell(99, 7, 7), None);
}

#[test]
fn can_place_water_requires_surfaces_water_and_clear_cells() {
    let mut b = Battle::new(
        8,
        6,
        vec![
            // Keep the yard off the water probe cells (2,2) so clear-water asserts hold.
            u(1, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(2, SIDE_ENEMY, KIND_BASE, 7, 5),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 4, 2),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 5, 2),
        ],
        open_map(8, 6),
    );
    // Without surfaces every water check fails.
    assert!(!b.can_place_water(2, 2, 2, 2));
    assert!(b.water_exit(2, 2, 2, 2).is_none());
    // Surfaces on but no water bits still reject.
    b.set_surfaces(open_map(8, 6), open_map(8, 6));
    assert!(!b.can_place_water(2, 2, 1, 1), "no water cells");

    let mut voids = open_map(8, 6);
    voids[3 * 8 + 3] = true;
    b.set_surfaces(water_rect(8, 6, 2, 2, 4, 3), voids);
    assert!(b.set_mobility(3, MOBILITY_WATER));
    assert!(b.set_mobility(4, MOBILITY_FLY));
    assert!(b.can_place_water(2, 2, 2, 1));
    assert!(!b.can_place_water(3, 3, 1, 1), "void cell");
    assert!(!b.can_place_water(0, 0, 1, 1), "dry land");
    // Half-shore: one land cell inside the footprint.
    assert!(!b.can_place_water(1, 2, 2, 2), "shore straddles land");
    // Occupancy: naval/ground on water blocks; flyer does not.
    assert!(!b.can_place_water(4, 2, 1, 1), "ship/ground blocks");
    assert!(
        b.can_place_water(5, 2, 1, 1),
        "air unit must not block water placement"
    );
}

#[test]
fn can_place_water_rejects_invalid_extents_and_overflow() {
    let mut b = Battle::new(
        6,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 5, 5),
        ],
        open_map(6, 6),
    );
    b.set_surfaces(water_rect(6, 6, 0, 0, 6, 6), open_map(6, 6));
    assert!(!b.can_place_water(0, 0, 0, 1));
    assert!(!b.can_place_water(0, 0, 1, 0));
    assert!(!b.can_place_water(-1, 0, 1, 1));
    assert!(!b.can_place_water(5, 5, 2, 1), "oob");
    assert!(!b.can_place_water(i32::MIN, 0, 1, 1));
    assert!(!b.can_place_water(0, i32::MIN, 1, 1));
    assert!(!b.can_place_water(i32::MAX - 1, 0, 3, 1), "add overflow");
    assert!(b.water_exit(0, 0, 0, 1).is_none());
    assert!(b.water_exit(i32::MIN, 0, 1, 1).is_none());
    assert!(b.water_exit(5, 5, 2, 1).is_none());
}

#[test]
fn reserve_structure_water_bound_uses_water_rules_and_sale_releases() {
    let mut b = wet_duel(3, 3);
    // Land can_place still rejects water cells; empty water away from self is free.
    // can_place_water cannot ignore the yard's own cell — only reserve_structure can.
    assert!(!b.can_place(3, 3, 2, 2));
    assert!(b.can_place_water(5, 5, 1, 1), "empty water away from self");
    assert!(b.reserve_structure(1, 2, 2));
    assert_eq!(b.structure_size(1), Some((2, 2)));
    assert!(!b.can_place_water(3, 3, 1, 1), "self footprint occupies");
    // Re-reserve overlapping self succeeds.
    assert!(b.reserve_structure(1, 2, 2));
    // wet_duel water is 2..=6; 3×3 from (3,3) stays inside, so only 5×5 exits onto land.
    assert!(!b.reserve_structure(1, 5, 5), "5×5 extends onto land");
    assert_eq!(b.structure_size(1), Some((2, 2)));

    // Sell frees ground occupancy so water placement works again.
    assert!(b.remove_structure(1));
    assert!(b.structure_size(1).is_none());
    assert!(b.can_place_water(3, 3, 2, 2));
}

#[test]
fn reserve_structure_land_building_still_rejects_water() {
    // Default mobility stays land: water under the footprint blocks reserve.
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 5, 3),
        ],
        open_map(6, 4),
    );
    let mut water = open_map(6, 4);
    // Cell (2,1): y*width + x.
    water[6 + 2] = true;
    b.set_surfaces(water, open_map(6, 4));
    assert!(!b.reserve_structure(1, 2, 1), "land reserve onto water");
    assert!(b.reserve_structure(1, 1, 1));
}

#[test]
fn shipyard_opening_point_is_rechecked_from_the_actual_launch_side() {
    let mut b = wet_duel(3, 3);
    b.set_surfaces(water_rect(10, 10, 1, 1, 8, 8), open_map(10, 10));
    assert!(b.reserve_structure(1, 4, 4));
    let rally = b.shipyard_rendezvous(1, 3, 3).unwrap();
    assert_eq!(rally, (4, 4));
    assert_eq!(b.shipyard_departure((6, 7), rally), Some((2, 6)));
    assert_eq!(b.shipyard_departure((7, 4), rally), Some((6, 2)));
    assert_eq!(b.shipyard_departure((6, 7), (8, 6)), Some((8, 6)));
}

#[test]
fn shipyard_uses_centre_rings_and_a_user_rally_ray() {
    let mut b = wet_duel(3, 3);
    assert!(b.reserve_structure(1, 2, 2));
    assert_eq!(b.shipyard_exit(3, 3, 2, 2, None), Some((3, 5)));
    assert_eq!(b.shipyard_exit(3, 3, 2, 2, Some((0, 3))), Some((2, 4)));
    assert_eq!(b.shipyard_exit(3, 3, 2, 2, Some((3, 0))), Some((4, 2)));
    assert!(b.reinforce_exact(u(8, SIDE_PLAYER, KIND_TANK, 4, 2), MOBILITY_WATER));
    assert_eq!(b.shipyard_exit(3, 3, 2, 2, Some((3, 0))), Some((3, 5)));
}

#[test]
fn shipyard_uses_the_delivery_step_and_the_products_shore_speed() {
    use crate::battle::MOBILITY_AMPHIBIOUS;
    use crate::map::terrain::{Grid, LandKind, LandSpeeds};
    let mut b = wet_duel(3, 3);
    assert!(b.reserve_structure(1, 2, 2));
    let mut terrain = [9; 100];
    terrain[35] = 10;
    b.water[35] = false;
    assert!(b.bind_terrain(Grid::from_surface(10, 10, &terrain, &[0; 100]).unwrap()));
    let yard = (3, 3, 2, 2);
    let hover =
        |b: &Battle| b.shipyard_exit_for(yard, None, MOBILITY_AMPHIBIOUS, Some(SpeedClass::Hover));
    // The first ring visits (3,5), (4,5), (5,3), (5,5), (5,4).
    b.tick = 2;
    assert_eq!(hover(&b), Some((5, 3)));
    assert_eq!(b.shipyard_exit(3, 3, 2, 2, None), Some((5, 5)));
    let mut speeds = LandSpeeds::default();
    speeds.set(LandKind::Beach, SpeedClass::Hover, 0);
    b.terrain_grid_mut().unwrap().set_land_speeds(speeds);
    assert_eq!(hover(&b), Some((5, 5)));
    let vessel = u(3, SIDE_PLAYER, KIND_TANK, 5, 3);
    assert!(!b.launch_at(vessel, MOBILITY_AMPHIBIOUS, Some(SpeedClass::Hover)));
    assert!(b.launch_at(vessel, MOBILITY_WATER, Some(SpeedClass::FloatBeach)));
    assert!(!b.launch_at(
        u(4, SIDE_PLAYER, KIND_TANK, 5, 3),
        MOBILITY_WATER,
        Some(SpeedClass::FloatBeach)
    ));
    assert_eq!(hover(&b), Some((5, 5)));
}

#[test]
fn water_exit_row_major_ring_and_sealed_none() {
    let mut b = wet_duel(3, 3);
    assert!(b.reserve_structure(1, 2, 2)); // covers (3,3)(4,3)(3,4)(4,4)
    // Ring starts at top-left of outer box; first free water cell is (2,2).
    assert_eq!(b.water_exit(3, 3, 2, 2), Some((2, 2)));

    // Seal every Chebyshev-1 water cell with ground units; exit must stay None
    // (no teleport / spiral beyond the ring).
    let ring = [
        (2, 2),
        (3, 2),
        (4, 2),
        (5, 2),
        (2, 3),
        (5, 3),
        (2, 4),
        (5, 4),
        (2, 5),
        (3, 5),
        (4, 5),
        (5, 5),
    ];
    for (nid, &(x, y)) in (10u32..).zip(&ring) {
        assert!(
            b.reinforce_as(u(nid, SIDE_PLAYER, KIND_INFANTRY, x, y), MOBILITY_WATER),
            "seal ({x},{y})"
        );
    }
    assert!(b.water_exit(3, 3, 2, 2).is_none(), "sealed ring");
    // A launch passes the moored ships. The next ring holds the last water.
    assert_eq!(b.shipyard_exit(3, 3, 2, 2, Some((5, 5))), Some((2, 6)));
    for (nid, y) in (30u32..).zip(2..7) {
        assert!(b.reinforce_exact(u(nid, SIDE_PLAYER, KIND_TANK, 6, y), MOBILITY_WATER));
    }
    for (nid, x) in (40u32..).zip(2..6) {
        assert!(b.reinforce_exact(u(nid, SIDE_PLAYER, KIND_TANK, x, 6), MOBILITY_WATER));
    }
    assert!(b.shipyard_exit(3, 3, 2, 2, Some((5, 5))).is_none());
}

#[test]
fn can_place_water_contrasts_void_blocked_ground_air() {
    // Same water pocket; void / blocked / ground / air cells must diverge.
    let mut blocked = open_map(8, 6);
    blocked[2 * 8 + 3] = true; // (3,2) reef on water
    let mut b = Battle::new(
        8,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 7, 5),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 4, 2),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 5, 2),
        ],
        blocked,
    );
    let mut voids = open_map(8, 6);
    voids[3 * 8 + 3] = true; // (3,3)
    b.set_surfaces(water_rect(8, 6, 2, 2, 4, 3), voids);
    assert!(b.set_mobility(3, MOBILITY_WATER));
    assert!(b.set_mobility(4, MOBILITY_FLY));

    assert!(b.can_place_water(2, 2, 1, 1), "clear water");
    assert!(!b.can_place_water(3, 3, 1, 1), "void");
    assert!(
        !b.can_place_water(3, 2, 1, 1),
        "blocked==true rejects even when water=true"
    );
    assert!(!b.can_place_water(4, 2, 1, 1), "ground/naval occupancy");
    assert!(
        b.can_place_water(5, 2, 1, 1),
        "air co-occupancy does not block"
    );
}

#[test]
fn water_exit_skips_ground_keeps_air_covered() {
    // Pre-seat a naval unit on the first ring cell so exit advances in row-major order.
    let mut b = Battle::new(
        10,
        10,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 3, 3),
            u(2, SIDE_ENEMY, KIND_BASE, 9, 9),
            u(8, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
        ],
        open_map(10, 10),
    );
    b.set_surfaces(water_rect(10, 10, 2, 2, 5, 5), open_map(10, 10));
    assert!(b.set_mobility(1, MOBILITY_WATER));
    assert!(b.set_mobility(8, MOBILITY_WATER));
    assert!(b.reserve_structure(1, 2, 2));
    assert_eq!(b.water_exit(3, 3, 2, 2), Some((3, 2)));

    // Flyer covering the preferred cell must not push the exit away.
    let mut air = Battle::new(
        10,
        10,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 3, 3),
            u(2, SIDE_ENEMY, KIND_BASE, 9, 9),
            u(7, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
        ],
        open_map(10, 10),
    );
    air.set_surfaces(water_rect(10, 10, 2, 2, 5, 5), open_map(10, 10));
    assert!(air.set_mobility(1, MOBILITY_WATER));
    assert!(air.set_mobility(7, MOBILITY_FLY));
    assert!(air.reserve_structure(1, 2, 2));
    assert_eq!(air.water_exit(3, 3, 2, 2), Some((2, 2)));
}

#[test]
fn water_structure_blocks_ships_not_planes() {
    let mut b = wet_duel(3, 3);
    assert!(b.reserve_structure(1, 2, 2));
    // Ship cannot occupy a footprint cell via reinforce spiral onto it.
    assert!(b.reinforce_as(u(5, SIDE_PLAYER, KIND_TANK, 3, 3), MOBILITY_WATER));
    let ship = b.units().iter().find(|u| u.id == 5).unwrap();
    let on_fp = ship.x >= 3 && ship.x <= 4 && ship.y >= 3 && ship.y <= 4;
    assert!(
        !on_fp,
        "ship must not sit on water yard, got ({},{})",
        ship.x, ship.y
    );
    // Flyer may share a footprint cell for placement checks.
    assert!(b.reinforce(u(6, SIDE_PLAYER, KIND_INFANTRY, 0, 0)));
    assert!(b.set_mobility(6, MOBILITY_FLY));
    // Move flyer onto footprint via direct coordinate is not exposed; can_place_water
    // already proves air does not block — morph stays land-only on water.
    assert!(
        !b.morph_unit(5, 3, 3, KIND_BASE, 800, 1, 1),
        "morph remains land-only"
    );
}

#[test]
fn morph_stays_land_only_when_yard_is_water_bound() {
    let mut b = Battle::new(
        8,
        8,
        vec![mcv_at(1, 3, 3, 240), u(2, SIDE_ENEMY, KIND_BASE, 7, 7)],
        open_map(8, 8),
    );
    b.set_surfaces(water_rect(8, 8, 2, 2, 4, 4), open_map(8, 8));
    assert!(
        !b.morph_unit(1, 2, 2, KIND_BASE, 800, 2, 2),
        "morph rejects water cells even if can_place_water would accept"
    );
    // Positive water probe must not overlap the MCV cell at (3,3).
    assert!(b.can_place_water(4, 4, 2, 2));
    let mcv = b.units().iter().find(|u| u.id == 1).unwrap();
    assert_eq!((mcv.x, mcv.y, mcv.kind), (3, 3, KIND_TANK));
}

fn ai_mcv(id: u32, side: u8, x: i32, y: i32, hp: i32) -> Unit {
    Unit {
        id,
        side,
        x,
        y,
        hp,
        kind: KIND_TANK,
    }
}

/// Player + side-4 MCV duel with skirmish seats registered.
fn skirmish_side4_mcv() -> Battle {
    let mut b = Battle::new(
        12,
        12,
        vec![
            mcv_at(1, 1, 1, 240),
            ai_mcv(2, 4, 5, 5, 240),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 11, 11),
        ],
        open_map(12, 12),
    );
    assert!(b.set_skirmish_teams(&[(0, 0), (4, 0)]));
    b
}

#[test]
fn deployment_pivot_roundtrips_compact_and_large_foundations() {
    for (w, h, x, y) in [
        (2, 2, 5, 5),
        (2, 3, 5, 4),
        (3, 2, 4, 5),
        (3, 3, 4, 4),
        (4, 4, 4, 4),
    ] {
        let mut b = Battle::new(
            12,
            12,
            vec![mcv_at(1, 1, 1, 240), ai_mcv(2, 4, 5, 5, 240)],
            open_map(12, 12),
        );
        assert!(b.set_skirmish_teams(&[(0, 0), (4, 0)]));
        assert!(b.can_unfold(4, 2, w, h));
        assert!(b.can_deploy_ai_at(4, 2, 5, 5, w, h));
        assert!(b.deploy_ai_base(4, 2, 800, w, h));
        assert_eq!((b.units()[1].x, b.units()[1].y), (x, y));
        assert!(b.pack_ai_base(4, 2, 240));
        assert_eq!((b.units()[1].x, b.units()[1].y), (5, 5));
        assert!(b.script_deploy_vehicle(4, 2, 800, w, h));
        assert_eq!((b.units()[1].x, b.units()[1].y), (x, y));
    }
}

#[test]
fn deploy_ai_base_side4_expands_at_minus_one() {
    let mut b = skirmish_side4_mcv();
    assert!(b.can_deploy_ai_at(4, 2, 5, 5, 4, 4));
    assert!(b.deploy_ai_base(4, 2, 800, 4, 4));
    let yard = b.units().iter().find(|u| u.id == 2).unwrap();
    assert_eq!(
        (yard.x, yard.y, yard.kind, yard.hp, yard.side),
        (4, 4, KIND_BASE, 800, 4)
    );
    assert_eq!(b.structure_size(2), Some((4, 4)));
    assert!(!b.can_place(4, 4, 1, 1));
    let ui = b.index_of(2).unwrap();
    assert_eq!(b.agents[ui].order, Order::Idle);
    assert_eq!(b.agents[ui].mobility, MOBILITY_LAND);
    // Player MCV untouched; morph_unit remains the player path.
    let player = b.units().iter().find(|u| u.id == 1).unwrap();
    assert_eq!((player.x, player.y, player.kind), (1, 1, KIND_TANK));
}

#[test]
fn deploy_ai_base_rejects_player_and_foreign_owners() {
    let mut b = skirmish_side4_mcv();
    let snap = b.units().to_vec();
    let structures_before = b.structures.clone();

    // Player seat / player-owned id are never AI-deployable.
    assert!(!b.deploy_ai_base(SIDE_PLAYER, 1, 800, 4, 4));
    assert!(!b.can_deploy_ai_at(SIDE_PLAYER, 1, 1, 1, 4, 4));
    // Forged owner: side-4 API on a player vehicle.
    assert!(!b.deploy_ai_base(4, 1, 800, 4, 4));
    assert!(!b.can_deploy_ai_at(4, 1, 1, 1, 4, 4));
    // Unconfigured seat 1 is not a registered combatant here.
    assert!(!b.deploy_ai_base(SIDE_ENEMY, 2, 800, 4, 4));
    assert!(!b.can_deploy_ai_at(SIDE_ENEMY, 2, 5, 5, 4, 4));

    assert_eq!(b.units(), snap.as_slice());
    assert_eq!(b.structures, structures_before);
    assert!(b.structure_size(2).is_none());
}

#[test]
fn deploy_ai_base_occupied_is_atomic_and_probe_ignores_self() {
    let mut b = Battle::new(
        12,
        12,
        vec![
            mcv_at(1, 1, 1, 240),
            ai_mcv(2, 4, 5, 5, 240),
            // Blocks yard cell (4,4) inside a 4×4 from vehicle (5,5).
            u(3, SIDE_PLAYER, KIND_INFANTRY, 4, 4),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 11, 11),
        ],
        open_map(12, 12),
    );
    assert!(b.set_skirmish_teams(&[(0, 0), (4, 0)]));
    let snap = b.units().to_vec();
    let structures_before = b.structures.clone();

    assert!(!b.can_deploy_ai_at(4, 2, 5, 5, 4, 4), "peer blocks yard");
    assert!(!b.deploy_ai_base(4, 2, 800, 4, 4));
    assert_eq!(b.units(), snap.as_slice());
    assert_eq!(b.structures, structures_before);

    // Other candidate: only id 2 is ignored; open parking away from the peer.
    assert!(b.can_deploy_ai_at(4, 2, 8, 8, 4, 4));
    // Peer still blocks if the candidate footprint covers them.
    assert!(!b.can_deploy_ai_at(4, 2, 4, 4, 2, 2));
    assert!(b.can_deploy_ai_at(4, 2, 5, 4, 2, 2));
    // Underflow / map-edge rejection without mutation.
    assert!(!b.can_deploy_ai_at(4, 2, 0, 0, 4, 4));
    assert!(!b.can_deploy_ai_at(4, 2, i32::MIN, 5, 4, 4));
    assert_eq!(b.units(), snap.as_slice());

    // Busy order blocks expand; state unchanged (player move_to cannot drive side 4).
    b.ai_move_for(4, &[2], 8, 8);
    assert!(!b.order_idle(2));
    assert!(!b.deploy_ai_base(4, 2, 800, 4, 4));
    let mcv = b.units().iter().find(|u| u.id == 2).unwrap();
    assert_eq!((mcv.x, mcv.y, mcv.kind), (5, 5, KIND_TANK));
    assert!(b.structure_size(2).is_none());
}

#[test]
fn can_deploy_ai_at_ignores_self_footprint_cells() {
    // 4×4 from (4,4) covers the MCV at (5,5); self occupancy must not block the probe.
    let b = skirmish_side4_mcv();
    assert!(b.can_deploy_ai_at(4, 2, 5, 5, 4, 4));
    assert!(!b.can_deploy_ai_at(4, 2, 5, 5, 0, 4), "non-positive");
    assert!(!b.can_deploy_ai_at(4, 2, 11, 11, 4, 4), "oob extent");
}

#[test]
fn deploy_ai_base_local_occ_matches_rebuild_keeps_flyer() {
    // In-place expand: local paint must match a full rebuild; co-cell air stays put.
    let mut b = Battle::new(
        12,
        12,
        vec![
            mcv_at(1, 1, 1, 240),
            ai_mcv(2, 4, 5, 5, 240),
            // Shares a future yard cell with the foundation; air must not move.
            u(3, SIDE_PLAYER, KIND_INFANTRY, 6, 6),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 11, 11),
        ],
        open_map(12, 12),
    );
    assert!(b.set_skirmish_teams(&[(0, 0), (4, 0)]));
    assert!(b.set_mobility(3, MOBILITY_FLY));
    let flyer_cell = b.cell_index(6, 6).unwrap();
    let air_before = b.layer_mark(flyer_cell, MOBILITY_FLY);
    assert_ne!(air_before, 0);
    let ui_before = b.index_of(2).unwrap();

    assert!(b.deploy_ai_base(4, 2, 800, 4, 4));
    assert_eq!(b.index_of(2), Some(ui_before), "roster index stable");
    assert_eq!(
        b.layer_mark(flyer_cell, MOBILITY_FLY),
        air_before,
        "same-cell flyer unchanged"
    );
    assert_eq!(b.structure_size(2), Some((4, 4)));
    assert!(!b.can_place(4, 4, 1, 1));
    assert!(!b.can_place(5, 5, 1, 1));
    assert!(!b.can_place(7, 7, 1, 1));

    let occ_local = b.occ.clone();
    let air_local = b.air_occ.clone();
    let covered_local = b.occ_covered.clone();
    b.rebuild_occupancy();
    assert_eq!(b.occ.as_slice(), occ_local.as_slice());
    assert_eq!(b.air_occ, air_local);
    assert_eq!(b.occ_covered, covered_local);
}

#[test]
fn deploy_ai_base_multi_seat_sequential_matches_rebuild() {
    let mut b = Battle::new(
        16,
        16,
        vec![
            mcv_at(1, 1, 1, 240),
            ai_mcv(2, 4, 5, 5, 240),
            ai_mcv(3, 5, 10, 10, 240),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 15, 15),
        ],
        open_map(16, 16),
    );
    assert!(b.set_skirmish_teams(&[(0, 0), (4, 0), (5, 0)]));
    assert!(b.deploy_ai_base(4, 2, 800, 4, 4));
    assert!(b.deploy_ai_base(5, 3, 800, 4, 4));
    assert_eq!(b.structure_size(2), Some((4, 4)));
    assert_eq!(b.structure_size(3), Some((4, 4)));
    assert!(!b.can_place(4, 4, 1, 1));
    assert!(!b.can_place(9, 9, 1, 1));

    let occ_local = b.occ.clone();
    let air_local = b.air_occ.clone();
    let covered_local = b.occ_covered.clone();
    b.rebuild_occupancy();
    assert_eq!(b.occ.as_slice(), occ_local.as_slice());
    assert_eq!(b.air_occ, air_local);
    assert_eq!(b.occ_covered, covered_local);
}

/// Enemy-owned MCV expands at x−1,y−1 with scaled hp and a retained footprint.
#[test]
fn script_deploy_vehicle_enemy_own_keeps_hp_and_footprint() {
    let mut b = Battle::new(
        12,
        12,
        vec![
            mcv_at(1, 1, 1, 240),
            ai_mcv(2, SIDE_ENEMY, 5, 5, 120),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 11, 11),
        ],
        open_map(12, 12),
    );
    assert!(b.script_deploy_vehicle(SIDE_ENEMY, 2, 400, 4, 4));
    let yard = b.units().iter().find(|u| u.id == 2).unwrap();
    assert_eq!(
        (yard.x, yard.y, yard.kind, yard.hp, yard.side),
        (4, 4, KIND_BASE, 400, SIDE_ENEMY)
    );
    assert_eq!(b.structure_size(2), Some((4, 4)));
    assert!(!b.can_place(4, 4, 1, 1));
    assert!(!b.can_place(7, 7, 1, 1));
    let ui = b.index_of(2).unwrap();
    assert_eq!(b.agents[ui].order, Order::Idle);
    assert_eq!(b.agents[ui].mobility, MOBILITY_LAND);
    // Player MCV and morph_unit path stay untouched.
    let player = b.units().iter().find(|u| u.id == 1).unwrap();
    assert_eq!((player.x, player.y, player.kind), (1, 1, KIND_TANK));
}

/// Wrong owner / ally-as-owned / missing / dead / non-tank never mutate.
#[test]
fn script_deploy_vehicle_rejects_wrong_owner_ally_and_gates() {
    let mut b = Battle::new(
        12,
        12,
        vec![
            mcv_at(1, 1, 1, 240),
            ai_mcv(2, SIDE_ENEMY, 5, 5, 240),
            ai_mcv(3, SIDE_ALLY, 8, 8, 240),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 11, 11),
        ],
        open_map(12, 12),
    );
    let snap = b.units().to_vec();
    let structures_before = b.structures.clone();

    // Forged owner: player API on an enemy vehicle.
    assert!(!b.script_deploy_vehicle(SIDE_PLAYER, 2, 800, 4, 4));
    // Ally is not owned by player or enemy.
    assert!(!b.script_deploy_vehicle(SIDE_PLAYER, 3, 800, 4, 4));
    assert!(!b.script_deploy_vehicle(SIDE_ENEMY, 3, 800, 4, 4));
    assert_eq!(b.units(), snap.as_slice());
    assert_eq!(b.structures, structures_before);
    assert!(b.structure_size(2).is_none());
    assert!(b.structure_size(3).is_none());

    // Real ally owner still expands — exact-side gate, not "hostile only".
    assert!(b.script_deploy_vehicle(SIDE_ALLY, 3, 800, 4, 4));
    assert_eq!(b.structure_size(3), Some((4, 4)));
    let ally = b.units().iter().find(|u| u.id == 3).unwrap();
    assert_eq!(
        (ally.x, ally.y, ally.kind, ally.side),
        (7, 7, KIND_BASE, SIDE_ALLY)
    );

    // Dead / missing / non-tank rejects stay atomic for the enemy MCV.
    let mut b = Battle::new(
        12,
        12,
        vec![
            mcv_at(1, 1, 1, 240),
            ai_mcv(2, SIDE_ENEMY, 5, 5, 240),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 11, 11),
        ],
        open_map(12, 12),
    );
    let dead = b.index_of(2).unwrap();
    b.units[dead].hp = 0;
    let snap = b.units().to_vec();
    let structures_before = b.structures.clone();
    assert!(!b.script_deploy_vehicle(SIDE_ENEMY, 2, 800, 4, 4));
    assert!(!b.script_deploy_vehicle(SIDE_ENEMY, 99, 800, 4, 4));
    assert!(!b.script_deploy_vehicle(SIDE_PLAYER, 4, 800, 4, 4));
    assert_eq!(b.units(), snap.as_slice());
    assert_eq!(b.structures, structures_before);
    assert!(b.structure_size(2).is_none());
}

/// Occupied foundation refuses atomically; clearing the peer then succeeds.
#[test]
fn script_deploy_vehicle_occupied_atomic_then_retry_succeeds() {
    let mut b = Battle::new(
        12,
        12,
        vec![
            mcv_at(1, 1, 1, 240),
            ai_mcv(2, SIDE_ENEMY, 5, 5, 240),
            // Blocks yard cell (4,4) inside a 4×4 from vehicle (5,5).
            u(3, SIDE_PLAYER, KIND_INFANTRY, 4, 4),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 11, 11),
        ],
        open_map(12, 12),
    );
    let snap = b.units().to_vec();
    let structures_before = b.structures.clone();
    assert!(!b.script_deploy_vehicle(SIDE_ENEMY, 2, 800, 4, 4));
    assert_eq!(b.units(), snap.as_slice());
    assert_eq!(b.structures, structures_before);
    assert!(b.structure_size(2).is_none());

    // Move the blocker off the foundation, then retry.
    let bi = b.index_of(3).unwrap();
    b.units[bi].x = 10;
    b.units[bi].y = 10;
    b.rebuild_occupancy();
    assert!(b.script_deploy_vehicle(SIDE_ENEMY, 2, 800, 4, 4));
    let yard = b.units().iter().find(|u| u.id == 2).unwrap();
    assert_eq!((yard.x, yard.y, yard.kind, yard.hp), (4, 4, KIND_BASE, 800));
    assert_eq!(b.structure_size(2), Some((4, 4)));
}

/// Mind-controlled victims are rejected for both old and new sides.
#[test]
fn script_deploy_vehicle_rejects_mind_controlled() {
    let mut b = Battle::new(
        12,
        12,
        vec![
            mcv_at(1, 1, 1, 240),
            ai_mcv(2, SIDE_ENEMY, 5, 5, 240),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 3, 3),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 11, 11),
        ],
        open_map(12, 12),
    );
    assert!(b.configure(
        3,
        UnitSpec {
            max_hp: 100,
            targets: TARGETS_GROUND,
            range_256: 5 * 256,
            damage: 1,
            rof: 12,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        },
    ));
    assert!(b.configure_special(
        3,
        Special {
            capacity: 1,
            ..Special::default()
        },
    ));
    let ai = b.index_of(3).unwrap();
    let ti = b.index_of(2).unwrap();
    assert!(b.control_fire(ai, ti));
    assert!(b.is_controlled(2));
    assert_eq!(b.units[b.index_of(2).unwrap()].side, SIDE_PLAYER);
    let snap = b.units().to_vec();
    assert!(!b.script_deploy_vehicle(SIDE_ENEMY, 2, 800, 4, 4));
    assert!(!b.script_deploy_vehicle(SIDE_PLAYER, 2, 800, 4, 4));
    assert_eq!(b.units(), snap.as_slice());
    assert!(b.structure_size(2).is_none());
}

/// Player seat uses the same script expand path (exact side, fixed origin).
#[test]
fn script_deploy_vehicle_player_own_expands() {
    let mut b = Battle::new(
        10,
        10,
        vec![mcv_at(1, 3, 3, 240), u(2, SIDE_ENEMY, KIND_INFANTRY, 9, 9)],
        open_map(10, 10),
    );
    assert!(b.script_deploy_vehicle(SIDE_PLAYER, 1, 800, 4, 4));
    let yard = b.units().iter().find(|u| u.id == 1).unwrap();
    assert_eq!(
        (yard.x, yard.y, yard.kind, yard.hp, yard.side),
        (2, 2, KIND_BASE, 800, SIDE_PLAYER)
    );
    assert_eq!(b.structure_size(1), Some((4, 4)));
}

/// Stacks elsewhere must not force every cell into a roster walk; stacked and
/// clear cells keep the same occupancy answers as a full rebuild baseline.
#[test]
fn stacked_cover_keeps_unstacked_place_checks() {
    let mut b = Battle::new(
        10,
        10,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(2, SIDE_ENEMY, KIND_BASE, 9, 9),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 4, 4),
            u(4, SIDE_PLAYER, KIND_INFANTRY, 5, 5),
        ],
        open_map(10, 10),
    );
    // Soft-stack two infantry onto one cell so occ_covered is non-empty.
    let ui = b.index_of(4).unwrap();
    b.units[ui].x = 4;
    b.units[ui].y = 4;
    b.rebuild_occupancy();
    assert!(
        !b.occ_covered.is_empty(),
        "fixture must exercise stacked cover"
    );
    assert!(!b.can_place(4, 4, 1, 1), "stacked cell stays blocked");
    assert!(b.can_place(6, 6, 1, 1), "clear cell stays free");
    assert!(!b.can_place(0, 0, 1, 1), "unstacked base still blocks");
    assert!(b.can_place(7, 1, 2, 2), "open yard away from the stack");

    // Answers must match a dirty full-scan path (ignore fast-path gating).
    b.occ_dirty = true;
    assert!(!b.can_place(4, 4, 1, 1));
    assert!(b.can_place(6, 6, 1, 1));
    assert!(!b.can_place(0, 0, 1, 1));
    assert!(b.can_place(7, 1, 2, 2));
}
