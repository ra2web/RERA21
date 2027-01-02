use super::*;
use crate::battle::{
    KIND_BASE, KIND_INFANTRY, LocomotorKind, SIDE_ENEMY, SIDE_PLAYER, Unit, UnitSpec,
};
use crate::map::terrain::{BridgeDeck, Grid, LandKind};
use alloc::vec;

const STARTS: [Point; 2] = [(8, 12), (10, 25)];
const GOALS: [Point; 2] = [(110, 18), (107, 31)];

fn field(paired: bool) -> Battle {
    let mut grid = Grid::default();
    grid.resize(128, 128);
    let mut blocked = vec![false; grid.cell_count()];
    for (i, c) in grid.cells_mut().iter_mut().enumerate() {
        blocked[i] = i % 128 == 64 && i / 128 < 96;
        c.land = if blocked[i] {
            LandKind::Water
        } else {
            LandKind::Road
        };
    }
    let mut units: Vec<_> = STARTS
        .into_iter()
        .enumerate()
        .map(|(i, (x, y))| Unit {
            id: i as u32 + 1,
            kind: KIND_INFANTRY,
            side: SIDE_PLAYER,
            x,
            y,
            hp: 100,
        })
        .collect();
    units.push(Unit {
        id: 3,
        kind: KIND_BASE,
        side: SIDE_ENEMY,
        x: 119,
        y: 112,
        hp: 1000,
    });
    let mut b = Battle::new(128, 128, units, blocked);
    assert!(b.bind_terrain(grid));
    for (i, (x, y)) in GOALS.into_iter().enumerate() {
        let id = i as u32 + 1;
        assert!(b.configure(
            id,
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
        assert!(b.configure_locomotor(id, LocomotorKind::Foot));
        assert!(b.configure_motion(id, 65));
        b.agents[i].order = Order::Move { x, y };
    }
    b.seed_infantry_spots(&[(1, 2), (2, 2)]);
    b.ensure_occupancy();
    // Exercise both branches even on a serial build. The scope runs inline.
    b.ground_path.batch.active = paired;
    b
}

fn route(b: &mut Battle, ui: usize) -> (Point, Vec<(usize, u32)>) {
    let step = b.ground_step(STARTS[ui], GOALS[ui], ui as u32 + 1).unwrap();
    let path = &b.ground_path;
    let (end, _) = path.route.unwrap();
    let mut chain = Vec::new();
    let mut node = end as i32;
    while let Ok(index) = usize::try_from(node) {
        chain.push((index, path.g[index]));
        node = path.parent[index];
    }
    (step, chain)
}

#[test]
fn paired_marches_restore_the_exact_chain_and_plan() {
    let mut live = field(false);
    let mut pair = field(true);
    assert_eq!(route(&mut live, 0), route(&mut pair, 0));
    assert!(pair.ground_path.batch.next.is_some());
    assert_eq!(live.sync_stamp(), pair.sync_stamp());
    let expected = route(&mut live, 1);
    assert_eq!(expected, route(&mut pair, 1));
    assert!(pair.ground_path.batch.next.is_none());
    // Only the final chain is copied on acceptance, unlike a full expansion.
    let path = &pair.ground_path;
    assert_eq!(
        path.seen.iter().filter(|&&s| s == path.stamp).count(),
        expected.1.len()
    );
    assert!(pair.has_march(2));
    assert_eq!(live.sync_stamp(), pair.sync_stamp());
    assert_eq!(live.save_stamp(), pair.save_stamp());
}

#[test]
fn opening_a_previously_rejected_alternative_forces_a_live_search() {
    let mut live = field(false);
    let mut pair = field(true);
    let blocked = pair.cell_index(11, 25).unwrap();
    for b in [&mut live, &mut pair] {
        b.occ[blocked] = 3;
        route(b, 0);
        b.occ[blocked] = 0;
    }
    assert!(pair.ground_path.batch.next.is_some());
    assert_eq!(pair.ground_path.batch.draft.record(blocked).unwrap().g, 0);
    assert_eq!(route(&mut live, 1), route(&mut pair, 1));
    assert_eq!(live.sync_stamp(), pair.sync_stamp());
    let path = &pair.ground_path;
    assert!(path.seen.iter().filter(|&&s| s == path.stamp).count() > PAIR_AT);
}

#[test]
fn avoid_partial_results_across_bridge_edits_and_visit_passes() {
    let mut b = field(true);
    route(&mut b, 0);
    let q = b.ground_path.batch.next.unwrap();
    assert!(b.set_terrain_bridge(11, 25, BridgeDeck::High, 3, None));
    assert_eq!(b.accept_march(q.start, q.goal, &q.mover), None);
    let mut draft = Draft::default();
    assert!(!draft.search(&b, &q));
    let mut b = field(true);
    route(&mut b, 0);
    b.end_march_batch();
    assert!(b.ground_path.batch.next.is_none());
    assert!(!b.ground_path.batch.active);
}
