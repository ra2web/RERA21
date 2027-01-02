//! Shared terrain geometry for the forward search and the reverse goal probe.
//! No movement permissions, costs or reservations survive a search here.
use super::{Battle, TerrainGrid};
use alloc::vec::Vec;

const SIDE: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Floor {
    Unknown,
    Level,
    Detailed,
}

#[derive(Default)]
pub(super) struct Sectors(Vec<Floor>);

impl Sectors {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }
}

impl Battle {
    /// For a lower-layer centre on this floor, every in-bounds neighbour
    /// has precisely one geometric edge. The mover still tests its endpoint.
    #[inline]
    pub(super) fn level_neighbours(&mut self, x: i32, y: i32) -> bool {
        let path = &mut self.ground_path;
        let Some(grid) = path.terrain.as_ref() else {
            return false;
        };
        if i32::from(grid.width()) != self.width || i32::from(grid.height()) != self.height {
            return false;
        }
        path.floors.level(grid, x, y)
    }
}

impl Sectors {
    #[inline]
    pub(super) fn level(&mut self, grid: &TerrainGrid, x: i32, y: i32) -> bool {
        let cols = usize::from(grid.width()).div_ceil(SIDE);
        let cache = &mut self.0;
        if cache.is_empty() {
            cache.resize(
                cols * usize::from(grid.height()).div_ceil(SIDE),
                Floor::Unknown,
            );
        }
        let (sx, sy) = (x as usize / SIDE, y as usize / SIDE);
        let slot = &mut cache[sy * cols + sx];
        if *slot == Floor::Unknown {
            *slot = scan(grid, sx * SIDE, sy * SIDE);
        }
        *slot == Floor::Level
    }
}

fn scan(grid: &TerrainGrid, x: usize, y: usize) -> Floor {
    let width = usize::from(grid.width());
    let height = usize::from(grid.height());
    let cells = grid.cells();
    let z = cells[y * width + x].z;
    // Include the one-cell border so a diagonal into another sector
    // cannot slip past a bridge, a ramp or an elevation change.
    let left = x.saturating_sub(1);
    let right = (x + SIDE + 1).min(width);
    for row in y.saturating_sub(1)..(y + SIDE + 1).min(height) {
        let at = row * width;
        if cells[at + left..at + right]
            .iter()
            .any(|c| c.z != z || c.ramp != 0 || c.has_bridge())
        {
            return Floor::Detailed;
        }
    }
    Floor::Level
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battle::{KIND_TANK, MOBILITY_FLY, MOBILITY_LAND, SIDE_PLAYER, Unit};
    use crate::map::terrain::{BridgeDeck, LandKind};
    use alloc::vec;

    fn field() -> Battle {
        let mut grid = TerrainGrid::default();
        grid.resize(69, 65);
        for y in 5..55 {
            grid.get_mut(17, y).unwrap().land = LandKind::Rough;
        }
        let tank = Unit {
            id: 1,
            x: 1,
            y: 1,
            hp: 100,
            side: SIDE_PLAYER,
            kind: KIND_TANK,
        };
        let mut b = Battle::new(
            69,
            65,
            vec![
                tank,
                Unit {
                    id: 2,
                    x: 2,
                    y: 2,
                    ..tank
                },
            ],
            vec![false; grid.cell_count()],
        );
        assert!(b.bind_terrain(grid));
        b.rebuild_occupancy();
        b
    }

    #[test]
    fn level_floor_checks_the_diagonal_border_and_live_geometry() {
        let mut b = field();
        assert!(b.level_neighbours(68, 64));
        assert!(b.level_neighbours(7, 7));
        for deck in [BridgeDeck::High, BridgeDeck::Low] {
            assert!(b.set_terrain_bridge(8, 8, deck, 3, None));
            assert!(!b.level_neighbours(7, 7));
            assert!(b.destroy_terrain_bridge(8, 8));
            assert!(b.level_neighbours(7, 7));
        }
        b.terrain_grid_mut().unwrap().get_mut(8, 8).unwrap().z = 3;
        assert!(!b.level_neighbours(7, 7));
        b.terrain_grid_mut().unwrap().get_mut(8, 8).unwrap().z = 0;
        assert!(b.level_neighbours(7, 7));
        b.terrain_grid_mut().unwrap().get_mut(8, 8).unwrap().ramp = 1;
        assert!(!b.level_neighbours(7, 7));
        assert!(b.level_neighbours(24, 24));
    }

    #[test]
    fn shared_floor_matches_individual_edge_checks_across_live_traffic() {
        let mut shared = field();
        let mut detailed = field();
        for mode in [MOBILITY_LAND, MOBILITY_FLY, MOBILITY_LAND] {
            for b in [&mut shared, &mut detailed] {
                assert!(b.set_mobility(2, mode));
                b.rebuild_occupancy();
            }
            // Force the full per-edge check on one peer only.
            detailed.level_neighbours(1, 1);
            detailed.ground_path.floors.0.fill(Floor::Detailed);
            for goal in [(10, 8), (62, 41), (31, 62), (68, 64), (2, 2)] {
                let step = shared.ground_step((1, 1), goal, 1);
                assert_eq!(step, detailed.ground_step((1, 1), goal, 1));
                assert_eq!(shared.ground_path.route, detailed.ground_path.route);
                assert_eq!(
                    shared.ground_path.next_floor,
                    detailed.ground_path.next_floor
                );
                assert_eq!(
                    shared.following_ground_step(),
                    detailed.following_ground_step()
                );
                if mode == MOBILITY_LAND {
                    assert_ne!(step, Some((2, 2)));
                } else if goal == (2, 2) {
                    assert_eq!(step, Some((2, 2)));
                }
            }
        }
    }

    #[test]
    fn vehicle_probes_preserve_each_cost_and_parent_on_level_ground() {
        use crate::battle::{LocomotorKind, Order, vehicle_column::Probe};

        let mut shared = field();
        let mut detailed = field();
        for b in [&mut shared, &mut detailed] {
            for id in [1, 2] {
                assert!(b.configure_locomotor(id, LocomotorKind::Drive));
                assert!(b.configure_motion(id, 65));
            }
            assert!(b.level_neighbours(1, 1));
            b.agents[0].order = Order::Move { x: 62, y: 41 };
        }
        detailed.ground_path.floors.0.fill(Floor::Detailed);

        // A friendly vehicle occupies the first diagonal, then starts
        // moving the same way. The terrain is unchanged between probes.
        for moving in [false, true] {
            for probe in [
                Probe::Entry(0),
                Probe::Firing(0),
                Probe::Move(0),
                Probe::Passing,
                Probe::Clearance(0),
                Probe::Overtake {
                    ui: 0,
                    oi: 1,
                    span: 8,
                },
            ] {
                let search = |b: &mut Battle| {
                    b.agents[1].order = if moving {
                        Order::Move { x: 63, y: 42 }
                    } else {
                        Order::Idle
                    };
                    b.column_probe = Some(probe);
                    let mover = b.ground_mover_facts(1, MOBILITY_LAND);
                    b.ground_path.begin_facts(b.cell_count(), true);
                    b.ground_path.route = None;
                    b.expand_ground_route((1, 1), (62, 41), &mover, false, None, None)
                };
                let first = search(&mut shared);
                assert!(first.is_some());
                assert_eq!(first, search(&mut detailed));
                let (a, b) = (&shared.ground_path, &detailed.ground_path);
                assert!(a.route.is_some());
                assert_eq!(a.route, b.route);
                assert_eq!(a.seen, b.seen);
                assert_eq!(a.g, b.g);
                assert_eq!(a.parent, b.parent);
            }
        }
    }
}
