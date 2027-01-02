use super::*;
use crate::battle::{
    KIND_BASE, KIND_INFANTRY, KIND_TANK, LocomotorKind, MOBILITY_LAND, SIDE_ENEMY, SIDE_PLAYER,
    Unit, UnitSpec, default_hp,
};
use crate::map::terrain::{BridgeDeck, Grid, LandKind};
use alloc::vec;
const START: Point = (10, 12);
const GOAL: Point = (105, 17);

fn battlefield(wall: bool, kind: u8) -> Battle {
    let mut grid = Grid::default();
    grid.resize(128, 128);
    let mut blocked = vec![false; 128 * 128];
    for (i, c) in grid.cells_mut().iter_mut().enumerate() {
        blocked[i] = wall && i % 128 == 64 && i / 128 < 110;
        c.land = if blocked[i] {
            LandKind::Water
        } else {
            LandKind::Road
        };
    }
    let mut b = Battle::new(
        128,
        128,
        vec![
            Unit {
                id: 1,
                x: START.0,
                y: START.1,
                side: SIDE_PLAYER,
                kind,
                hp: default_hp(kind),
            },
            Unit {
                id: 2,
                x: 120,
                y: 119,
                side: SIDE_ENEMY,
                kind: KIND_BASE,
                hp: default_hp(KIND_BASE),
            },
        ],
        blocked,
    );
    assert!(b.bind_terrain(grid));
    b
}

fn vehicle(wall: bool) -> Battle {
    let mut b = battlefield(wall, KIND_TANK);
    assert!(b.configure_locomotor(1, LocomotorKind::Drive));
    assert!(b.configure_motion(1, 65));
    assert!(b.configure_body_turn(1, 225));
    b.move_to(&[1], GOAL.0, GOAL.1);
    b.ensure_occupancy();
    b
}

#[test]
fn borrowing_terrain_and_no_op_writes_do_not_change_plans_or_stamps() {
    let mut b = vehicle(true);
    let before = (b.save_stamp(), b.sync_stamp());
    let first = b.ground_step(START, GOAL, 1).unwrap();
    let planned = (b.save_stamp(), b.sync_stamp());
    assert_ne!(before.0, planned.0);
    assert_ne!(before.1, planned.1);
    let searches = b.ground_path.stamp;
    let generation = b.terrain_grid().unwrap().generation();
    let _ = b.terrain_grid_mut().unwrap();
    {
        let mut grid = b.terrain_grid_mut().unwrap();
        assert!(grid.get_mut(-1, 0).is_none());
        let mut cell = grid.get_mut(0, 0).unwrap();
        cell.land = LandKind::Water;
        cell.land = LandKind::Road;
    }
    assert!(b.set_ground_levels(b.ground_levels.clone()));
    assert_eq!(generation, b.terrain_grid().unwrap().generation());
    assert_eq!(planned, (b.save_stamp(), b.sync_stamp()));
    assert_eq!(b.ground_step(START, GOAL, 1), Some(first));
    assert_eq!(searches, b.ground_path.stamp);
    b.terrain_grid_mut().unwrap().cell_mut(0).unwrap().z = 3;
    assert_eq!(b.ground_levels[0], 3);
    assert_eq!(b.terrain_grid().unwrap().generation(), generation + 1);
    assert!(b.ground_path.detours.is_empty());
}

#[test]
fn blast_replans_only_when_scenery_opens() {
    use crate::combat::debris::Blast;
    use crate::map::terrain::TerrainObject;
    let mut b = vehicle(true);
    let tree = TerrainObject {
        x: 40,
        y: 32,
        width: 1,
        height: 1,
        mask: 4,
        hp: 40,
        armor: 6,
        immune: false,
        legal_target: false,
    };
    assert!(b.terrain_grid_mut().unwrap().place_object(tree));
    b.ground_step(START, GOAL, 1).unwrap();
    assert!(!b.terrain_grid_mut().unwrap().place_object(tree));
    let mut blast = Blast {
        damage: 40,
        wood: true,
        ..Blast::default()
    };
    blast.verses[6] = 500;
    b.detonate_power(0, 1, (40, 32), blast, Default::default());
    assert_eq!(b.terrain_grid().unwrap().object_at(40, 32).unwrap().hp, 20);
    assert!(b.ground_path.detours.contains_key(&1));
    b.detonate_power(0, 1, (40, 32), blast, Default::default());
    assert!(b.terrain_grid().unwrap().object_destroyed(40, 32));
    assert!(b.ground_path.detours.is_empty());
}

#[test]
fn costly_route_is_bounded_and_kept_during_hull_turns() {
    let mut b = vehicle(true);
    let first = b.ground_step(START, GOAL, 1).unwrap();
    let turn = b.following_ground_step();
    let stamp = b.ground_path.stamp;
    assert_eq!(b.ground_path.detours[&1].cells.len(), PREFIX + 1);
    assert_eq!(b.ground_step(START, GOAL, 1), Some(first));
    assert_eq!(turn, b.following_ground_step());
    assert_eq!(stamp, b.ground_path.stamp, "should not search twice");
    b.move_to(&[1], 18, 22);
    assert!(b.ground_path.detours.is_empty());
}

#[test]
fn short_or_straight_paths_and_chases_are_not_admitted() {
    let mut b = vehicle(false);
    assert!(b.ground_step(START, GOAL, 1).is_some());
    assert!(b.ground_path.detours.is_empty());
    let mut b = vehicle(true);
    let near = (START.0 + 6, START.1 + 5);
    b.move_to(&[1], near.0, near.1);
    assert!(!b.detour_move(0, START, near));
    b.agents[0].order = Order::Idle;
    assert!(b.ground_step(START, GOAL, 1).is_some());
    assert!(b.ground_path.detours.is_empty());
}

#[test]
fn terrain_edits_and_policy_changes_drop_old_geometry() {
    let mut b = vehicle(true);
    let at = b.ground_step(START, GOAL, 1).unwrap();
    assert!(b.set_terrain_wall(at.0, at.1, 100));
    assert!(b.ground_path.detours.is_empty());
    assert_ne!(b.ground_step(START, GOAL, 1), Some(at));
    assert!(!b.ground_path.detours.is_empty());
    b.terrain_grid_mut().unwrap().get_mut(0, 0).unwrap().land = LandKind::Water;
    assert!(b.ground_path.detours.is_empty());
    assert!(b.set_playable(vec![true; 128 * 128]));
    b.ground_step(START, GOAL, 1).unwrap();
    let m = b.ground_mover_at(1, MOBILITY_LAND, Some(0));
    assert_eq!(
        b.with_path_playable_gate(true, |b| b.detour_step(START, GOAL, &m)),
        None
    );
    assert!(b.ground_path.detours.is_empty());
}

#[test]
fn bridge_edits_and_unit_removal_invalidate_a_live_plan() {
    let mut b = vehicle(true);
    let prime = |b: &mut Battle| {
        assert!(b.ground_step(START, GOAL, 1).is_some());
        assert!(b.ground_path.detours.contains_key(&1));
    };
    prime(&mut b);
    b.field_seed_bridges(
        &[(113, 90, 94, 1), (114, 90, 74, 1), (115, 90, 92, 1)],
        1500,
    );
    assert!(b.ground_path.detours.is_empty());
    prime(&mut b);
    assert!(b.field_destroy_bridge_at(114, 90));
    assert!(b.ground_path.detours.is_empty());
    prime(&mut b);
    assert_eq!(b.field_repair_bridge(111, 90, 1500), 1);
    assert!(b.ground_path.detours.is_empty());
    prime(&mut b);
    b.forget_unit_systems(1);
    assert!(b.ground_path.detours.is_empty());
}

#[test]
fn occupied_cell_is_repaired_only_via_two_legal_edges() {
    let mut b = vehicle(false);
    let m = b.ground_mover_at(1, MOBILITY_LAND, Some(0));
    let ix = |x, y| (x + 128 * y) as usize;
    let (x, y) = START;
    let blocked = ix(x + 1, y);
    let to = ix(x + 2, y);
    let here = ix(x, y);
    b.occ[blocked] = 2;
    b.ground_path.detours.insert(
        1,
        Plan {
            pass_retry: None,
            walk: None,
            march: None,
            goal: ix(GOAL.0, GOAL.1),
            gated: false,
            speed: m.speed,
            walls: m.crush_walls,
            cells: VecDeque::from([here as u32, blocked as u32, to as u32]),
        },
    );
    let next = b.detour_step(START, GOAL, &m).unwrap();
    let alt = ix(next.0, next.1);
    assert_ne!(alt, blocked);
    assert_eq!(b.ground_edge_arrive(here, alt, false, &m), Some(false));
    assert_eq!(b.ground_edge_arrive(alt, to, false, &m), Some(false));
    // Both possible substitutes are now occupied as well.
    b.occ[ix(x + 1, y + 1)] = 2;
    b.occ[ix(x + 1, y - 1)] = 2;
    assert_eq!(b.detour_step(START, GOAL, &m), None);
    assert!(b.ground_path.detours.is_empty());
}

#[test]
fn vehicle_rounds_the_water_barrier_without_crossing_blocked_cells() {
    let mut b = vehicle(true);
    let mut reached = false;
    for _ in 0..1800 {
        b.tick();
        let u = b.units()[0];
        assert!(u.x != 64 || u.y >= 110);
        if (u.x, u.y) == GOAL {
            reached = true;
            break;
        }
    }
    assert!(reached);
}

fn walker() -> Battle {
    let mut b = battlefield(true, KIND_INFANTRY);
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 100,
            targets: 0,
            range_256: 0,
            damage: 0,
            rof: 1,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(b.configure_locomotor(1, LocomotorKind::Foot));
    assert!(b.configure_motion(1, 65));
    b.seed_infantry_spots(&[(1, 2)]);
    b.move_to(&[1], GOAL.0, GOAL.1);
    b.ensure_occupancy();
    b
}

#[test]
fn walk_consumes_only_confirmed_steps_and_probes_do_not_advance_the_plan() {
    let mut b = walker();
    let before = (b.save_stamp(), b.sync_stamp());
    let first = b.ground_step(START, GOAL, 1).unwrap();
    let planned = (b.save_stamp(), b.sync_stamp());
    assert_ne!(before.0, planned.0);
    assert_ne!(before.1, planned.1);
    assert!(b.has_march(1));
    let plan = &b.ground_path.detours[&1];
    let walk = plan.walk.unwrap();
    assert_eq!(plan.cells.len(), WALK_DIRECTIONS + 1);
    let second = b.cell_xy(unpack_deck(plan.cells[2] as usize).0);
    let rng = b.scenario_rng.clone();
    let stamp = b.ground_path.stamp;
    assert_eq!(b.ground_step(START, GOAL, 1), Some(first));
    assert_eq!(b.ground_path.stamp, stamp + 1, "goal pocket check only");
    assert_eq!((b.save_stamp(), b.sync_stamp()), planned);
    assert_eq!(b.scenario_rng, rng);
    b.resolve_movement();
    assert_eq!((b.units[0].x, b.units[0].y), first);
    assert_eq!(b.ground_step(first, GOAL, 1), Some(second));
    let plan = &b.ground_path.detours[&1];
    assert_eq!(plan.cells.len(), WALK_DIRECTIONS);
    assert_eq!(plan.walk.unwrap().remaining, walk.remaining - walk.stride);
    b.stop(&[1]);
    assert!(!b.has_march(1));
}

#[test]
fn walking_prefix_revalidates_live_edges_goal_and_order() {
    for offset in [1, 2] {
        let mut b = walker();
        let first = b.ground_step(START, GOAL, 1).unwrap();
        let plan = &b.ground_path.detours[&1];
        let cell = unpack_deck(plan.cells[offset] as usize).0;
        b.occ[cell] = 2;
        let stamp = b.ground_path.stamp;
        let next = b.ground_step(START, GOAL, 1).unwrap();
        assert!(
            b.ground_path.stamp >= stamp + 2,
            "must search around live traffic"
        );
        if offset == 1 {
            assert_ne!(first, next);
        }
        b.move_to(&[1], 16, 24);
        assert!(!b.has_march(1));
    }
    let mut b = walker();
    b.ground_step(START, GOAL, 1).unwrap();
    let cell = b.cell_index(GOAL.0, GOAL.1).unwrap();
    b.occ[cell] = 2;
    assert_eq!(b.ground_step(START, GOAL, 1), None);
    b.occ[cell] = 0;
    b.agents[0].order = Order::Attack { target: 2 };
    b.ground_step(START, GOAL, 1).unwrap();
    assert!(!b.has_march(1));
}

#[test]
fn wall_edits_check_the_complete_march_but_distant_edits_preserve_it() {
    let mut b = walker();
    let first = b.ground_step(START, GOAL, 1).unwrap();
    assert!(b.has_march(1));
    assert!(b.set_terrain_wall(0, 121, 100));
    assert!(b.has_march(1));
    assert_eq!(b.ground_step(START, GOAL, 1), Some(first));
    assert!(b.set_terrain_wall(GOAL.0, GOAL.1, 100));
    assert!(!b.has_march(1));
    assert_eq!(b.ground_step(START, GOAL, 1), None);
    assert!(b.damage_terrain_wall(GOAL.0, GOAL.1, 100));
    b.ground_step(START, GOAL, 1).unwrap();
    assert!(b.has_march(1));
    b.terrain_grid_mut()
        .unwrap()
        .get_mut(first.0, first.1)
        .unwrap()
        .land = LandKind::Rough;
    assert!(!b.has_march(1));
}

#[test]
fn construction_far_from_a_route_preserves_it_until_the_footprint_reaches_it() {
    let mut b = walker();
    let first = b.ground_step(START, GOAL, 1).unwrap();
    assert!(b.has_march(1));
    let site = Unit {
        id: 3,
        x: 0,
        y: 121,
        side: SIDE_ENEMY,
        kind: KIND_BASE,
        hp: 100,
    };
    assert!(b.reinforce_as(site, MOBILITY_LAND));
    assert!(b.has_march(1));
    assert!(b.place_structure(site.id, 3, 2));
    assert!(b.has_march(1));
    assert_eq!(b.ground_step(START, GOAL, 1), Some(first));
    // The anchor is in the sector east of the river and west of the goal.
    let site = Unit {
        id: 4,
        x: 76,
        y: GOAL.1,
        ..site
    };
    assert!(b.reinforce_as(site, MOBILITY_LAND));
    assert!(b.has_march(1));
    assert!(b.place_structure(site.id, GOAL.0 - site.x + 1, 1));
    assert!(!b.has_march(1));
    assert_eq!(b.ground_step(START, GOAL, 1), None);
}

#[test]
fn new_producer_checks_the_whole_site_and_commits_only_its_final_obstacles() {
    use crate::battle::FoundationAccess::{FactoryApron, Refinery, Solid};
    for access in [
        FactoryApron,
        Refinery { apron: true },
        Refinery { apron: false },
    ] {
        let mut added = walker();
        let mut changed = walker();
        for b in [&mut added, &mut changed] {
            assert!(b.ground_step(START, GOAL, 1).is_some());
            assert!(b.has_march(1));
        }
        assert!(added.place_structure_with_access(2, 3, 3, access));
        assert!(added.has_march(1));
        assert!(changed.place_structure(2, 3, 3));
        assert!(changed.has_march(1));
        match access {
            FactoryApron => assert!(changed.set_factory_apron(2)),
            Refinery { apron } => assert!(changed.set_refinery_access(2, apron)),
            Solid => unreachable!(),
        }
        assert!(!changed.has_march(1));
        assert_eq!(added.occ, changed.occ);
        assert_eq!(added.apron_cells, changed.apron_cells);
        assert_eq!(added.footprint(2), changed.footprint(2));
        added.discard_marches();
        assert_eq!(added.sync_stamp(), changed.sync_stamp());

        let mut busy = walker();
        let occupant = Unit {
            id: 3,
            x: 122,
            y: 120,
            side: SIDE_PLAYER,
            kind: KIND_TANK,
            hp: 100,
        };
        assert!(busy.reinforce_as(occupant, MOBILITY_LAND));
        let old = busy.sync_stamp();
        assert!(!busy.place_structure_with_access(2, 3, 3, access));
        assert_eq!(busy.sync_stamp(), old);
        assert!(!busy.has_factory_apron(2));
    }
}

#[test]
fn shifting_a_berth_on_the_same_edge_can_open_a_shortcut() {
    use crate::battle::FoundationAccess::Refinery;
    let mut b = walker();
    assert!(b.place_structure_with_access(2, 3, 3, Refinery { apron: false }));
    assert!(b.ground_step(START, GOAL, 1).is_some());
    assert!(b.has_march(1));
    let before = b.cell_index(122, 120).unwrap();
    let after = b.cell_index(122, 121).unwrap();
    assert_eq!((b.occ[before], b.occ[after]), (0, 2));
    assert!(b.reserve_structure(2, 3, 4));
    assert_eq!((b.occ[before], b.occ[after]), (2, 0));
    assert!(!b.has_march(1));
}

#[test]
fn removing_a_single_cell_base_invalidates_marches_even_on_a_dirty_grid() {
    let remove = |dirty| {
        let mut b = walker();
        // A base without a registered footprint blocks the only nearby gap.
        let cell = b.cell_index(64, 14).unwrap();
        b.blocked[cell] = false;
        b.terrain_grid_mut().unwrap().cell_mut(cell).unwrap().land = LandKind::Road;
        (b.units[1].x, b.units[1].y) = (64, 14);
        b.rebuild_occupancy();
        assert!(b.ground_step(START, GOAL, 1).is_some());
        assert!(b.has_march(1));
        b.units[1].hp = 0;
        b.occ_dirty = dirty;
        b.cull_dead();
        assert!(!b.has_march(1));
        (
            b.sync_stamp(),
            b.save_stamp(),
            b.ground_step(START, GOAL, 1),
        )
    };
    assert_eq!(remove(true), remove(false));
}

#[test]
fn a_foundation_or_gate_can_close_the_only_gap_beyond_the_march_prefix() {
    let mut b = walker();
    // Extend the water barrier to leave a single crossing at (64, 110).
    for y in 111..128 {
        let cell = b.cell_index(64, y).unwrap();
        b.blocked[cell] = true;
        b.terrain_grid_mut().unwrap().cell_mut(cell).unwrap().land = LandKind::Water;
    }
    (b.units[1].x, b.units[1].y) = (63, 110);
    b.rebuild_occupancy();
    assert!(b.reserve_structure(2, 1, 1));
    assert!(b.ground_step(START, GOAL, 1).is_some());
    assert!(b.has_march(1));
    // Rebinding the same footprint does not change any passage.
    assert!(b.reserve_structure(2, 1, 1));
    assert!(b.has_march(1));
    assert!(b.reserve_structure(2, 2, 1));
    assert!(!b.has_march(1));
    assert_eq!(b.ground_step(START, GOAL, 1), None);

    // Let an ally open the gate. A former ally can still plan through
    // the open gate until its first closing step.
    b.set_gate(2, 1, 0);
    assert!(b.set_campaign_alliance(SIDE_ENEMY, SIDE_PLAYER, true));
    let gap = b.cell_index(64, 110).unwrap();
    assert_eq!(b.request_gate(0, gap), Some(false));
    b.visit_gate(1);
    assert_eq!(b.gate_position(2), Some((1, 1)));
    assert!(b.set_campaign_alliance(SIDE_ENEMY, SIDE_PLAYER, false));
    assert!(b.ground_step(START, GOAL, 1).is_some());
    assert!(b.has_march(1));
    b.tick += 1;
    b.visit_gate(1);
    assert_eq!(b.gate_position(2), Some((0, 1)));
    assert!(!b.has_march(1));
    assert_eq!(b.ground_step(START, GOAL, 1), None);
}

#[test]
fn opening_a_wall_off_route_must_drop_the_march() {
    // Water barrier along x=64 for y<110. Wall off one cell so the first march
    // must go south; that gap's sector is outside the recorded corridor.
    let (start, gap, goal) = ((63, 14), (64, 14), (105, 40));
    let mut b = walker();
    b.blocked[(gap.0 + 128 * gap.1) as usize] = false;
    b.terrain_grid_mut()
        .unwrap()
        .get_mut(gap.0, gap.1)
        .unwrap()
        .land = LandKind::Road;
    assert!(b.set_terrain_wall(gap.0, gap.1, 100));
    (b.units[0].x, b.units[0].y) = start;
    b.occ_dirty = true;
    b.ensure_occupancy();
    b.move_to(&[1], goal.0, goal.1);

    assert_ne!(b.ground_step(start, goal, 1), Some(gap));
    assert!(b.has_march(1));
    // Distant additions still keep the local sector rule.
    assert!(b.set_terrain_wall(0, 121, 100));
    assert!(b.has_march(1));

    assert!(b.damage_terrain_wall(gap.0, gap.1, 100));
    assert!(!b.has_march(1));
    assert_eq!(b.ground_step(start, goal, 1), Some(gap));
}

#[test]
fn advancing_on_land_reuses_steps_but_crossings_and_special_probes_do_not() {
    let mut b = walker();
    b.attack_move(&[1], GOAL.0, GOAL.1);
    assert!(matches!(b.agents[0].maneuver, Maneuver::Advance { .. }));
    let first = b.ground_step(START, GOAL, 1).unwrap();
    assert!(b.has_march(1));
    let m = b.ground_mover_at(1, MOBILITY_LAND, Some(0));
    assert!(b.march_order(START, GOAL, &m));
    for probe in [
        MoverFacts { breach: 1, ..m },
        MoverFacts { through: 2, ..m },
        MoverFacts { facility: 2, ..m },
        MoverFacts { lone: true, ..m },
        MoverFacts {
            deck_goal: true,
            ..m
        },
    ] {
        assert!(!b.march_order(START, GOAL, &probe));
    }
    assert_eq!(b.ground_step(START, GOAL, 1), Some(first));
    assert!(b.set_terrain_bridge(GOAL.0, GOAL.1, BridgeDeck::Low, 0, Some(LandKind::Road)));
    assert!(!b.has_march(1));
    assert!(b.ground_step(START, GOAL, 1).is_some());
    assert!(!b.has_march(1));
}

#[test]
fn scouting_unrelated_cells_does_not_change_a_long_advance() {
    let (mut scouted, mut plain) = (walker(), walker());
    for b in [&mut scouted, &mut plain] {
        assert!(b.configure_motion(1, 6));
        b.attack_move(&[1], GOAL.0, GOAL.1);
    }
    let mut advanced = false;
    for tick in 0..1200 {
        if tick % 19 == 0 {
            scouted.units_with_a_way(&[1], (1, 120));
        }
        scouted.tick();
        plain.tick();
        let u = plain.units[0];
        assert_eq!((scouted.units[0].x, scouted.units[0].y), (u.x, u.y));
        assert!(u.x != 64 || u.y >= 110);
        advanced |= plain
            .ground_path
            .detours
            .get(&1)
            .is_some_and(|p| p.march.is_some() && p.cells.len() < WALK_DIRECTIONS);
        if tick % 19 == 0 {
            assert_eq!(scouted.sync_stamp(), plain.sync_stamp());
        }
        if (u.x, u.y) == GOAL {
            assert!(advanced);
            assert_eq!(scouted.save_stamp(), plain.save_stamp());
            return;
        }
    }
    panic!("the advance should have reached the far bank");
}
