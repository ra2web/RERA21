//! Row-major connected components of the two-level terrain graph.
//! Components keep their first cell as representative, so numbering is
//! independent of when two previously separate runs eventually join.

use super::{
    EdgeLink, Grid, ISLAND_NEIGH8, IslandBank, IslandKey, IslandSlot, WallPass, pack_deck,
};
use alloc::vec::Vec;

mod bands;
pub(super) use bands::Band;

const PARALLEL_CELLS: usize = 256 * 256;

fn root(mut label: usize, parents: &mut [usize]) -> usize {
    while parents[label] != label {
        parents[label] = parents[parents[label]];
        label = parents[label];
    }
    label
}

fn join(a: u16, b: u16, parents: &mut [usize]) -> u16 {
    if a == 0 {
        return b;
    }
    let a = root(usize::from(a), parents);
    let b = root(usize::from(b), parents);
    parents[a.max(b)] = a.min(b);
    a.min(b) as u16
}

impl IslandBank {
    /// Called immediately after a single wall edit. Even a repaired plane
    /// stays hidden from read-only checks until requested on this version.
    pub(crate) fn wall_changed(&mut self, grid: &Grid, x: i32, y: i32) {
        let generation = grid.generation();
        let previous = generation.wrapping_sub(1);
        for slot in &mut self.slots {
            slot.ready = false;
            slot.generation = (slot.generation == Some(previous) && slot.patch_wall(grid, x, y))
                .then_some(generation);
        }
        self.active = 0;
    }
}

impl IslandSlot {
    fn patch_wall(&mut self, grid: &Grid, x: i32, y: i32) -> bool {
        let Some(i) = grid.index(x, y) else {
            return false;
        };
        let cell = &grid.cells[i];
        let key = self.key;
        for upper in [false, true] {
            let node = pack_deck(i, upper);
            let open = (!upper || cell.has_bridge())
                && grid.cell_speed(cell, key.speed, key.infantry, upper, key.crush_walls) != 0;
            if open == (self.ids[node] != 0) {
                continue;
            }
            let Some(label) = self.connected_ring(grid, (x, y), upper, node) else {
                return false;
            };
            self.ids[node] = if open { label } else { 0 };
        }
        true
    }

    /// A wall changes admission but never the heights or edges. If all
    /// neighbours of this node connect without it, toggling it cannot
    /// split or merge components. An earlier neighbour also proves that
    /// the first node of the component (and thus its number) is unchanged.
    /// Otherwise a fresh labelling is required for this movement profile.
    fn connected_ring(
        &self,
        grid: &Grid,
        here: (i32, i32),
        upper: bool,
        node: usize,
    ) -> Option<u16> {
        let mut ring = [((0, 0), false); ISLAND_NEIGH8.len() * 2];
        let mut len = 0;
        let mut earlier = None;
        for (dx, dy) in ISLAND_NEIGH8 {
            let pos = (here.0 + dx, here.1 + dy);
            let Some(i) = grid.index(pos.0, pos.1) else {
                continue;
            };
            for deck in [false, true] {
                let next = pack_deck(i, deck);
                if self.ids[next] == 0 || grid.edge_ok(here, upper, pos, deck) == EdgeLink::Blocked
                {
                    continue;
                }
                if next < node {
                    earlier = Some(self.ids[next]);
                }
                ring[len] = (pos, deck);
                len += 1;
            }
        }
        let label = earlier?;
        // Partition the ring in place into reached and unvisited nodes.
        // The two levels in a single cell never join directly.
        let mut reached = 1;
        for from in 0..len {
            if reached == len {
                return Some(label);
            }
            if from == reached {
                return None;
            }
            let (a, upper_a) = ring[from];
            let unseen = reached..len;
            for to in unseen {
                let (b, upper_b) = ring[to];
                if a.0.abs_diff(b.0).max(a.1.abs_diff(b.1)) == 1
                    && grid.edge_ok(a, upper_a, b, upper_b) != EdgeLink::Blocked
                {
                    ring.swap(to, reached);
                    reached += 1;
                }
            }
        }
        Some(label)
    }
}

impl Grid {
    pub(super) fn label_islands(
        &self,
        key: IslandKey<WallPass>,
        ids: &mut [u16],
        parents: &mut Vec<usize>,
        bands: &mut Vec<Band>,
    ) -> bool {
        let (nodes, remainder) = ids.as_chunks_mut::<2>();
        debug_assert!(remainder.is_empty());
        if nodes.is_empty() {
            return true;
        }
        if nodes.len() >= PARALLEL_CELLS
            && rera21_parallel::try_split_rows(
                nodes,
                usize::from(self.width),
                bands,
                |start, part, band| {
                    band.scan(self, key, start, part);
                },
            )
        {
            return self.stitch_bands(nodes, bands, parents);
        }
        if !self.label_rows(key, 0, nodes, parents) {
            return false;
        }
        if compact(parents, 0) + 1 != parents.len() {
            remap(nodes, parents);
        }
        true
    }

    /// Scan a complete set of rows. The top edge of this band is the
    /// only place where predecessors are deferred to the seam pass.
    fn label_rows(
        &self,
        key: IslandKey<WallPass>,
        start: usize,
        nodes: &mut [[u16; 2]],
        parents: &mut Vec<usize>,
    ) -> bool {
        let cells = &self.cells[start..start + nodes.len()];
        for (node, cell) in nodes.iter_mut().zip(cells) {
            let pass =
                |upper| self.cell_speed(cell, key.speed, key.infantry, upper, key.crush_walls) != 0;
            *node = [
                u16::from(pass(false)),
                u16::from(cell.has_bridge() && pass(true)),
            ];
        }
        parents.push(0);
        let width = usize::from(self.width);
        for y in 0..nodes.len() / width {
            for x in 0..width {
                let cell = y * width + x;
                if nodes[cell] == [0, 0] {
                    continue;
                }
                let here = (x as i32, y as i32);
                // Inside a single ground component the west edge supplies
                // the label, and all three preceding neighbours on the row
                // above would skip the join. Require the exact provisional
                // label on every floor and no passable upper layer.
                if x > 0 && x + 1 < width && y > 0 && nodes[cell][1] == 0 {
                    let west = nodes[cell - 1];
                    let above = cell - width;
                    if west[0] != 0
                        && west[1] == 0
                        && nodes[above - 1..=above + 1] == [west; 3]
                        && matches!(
                            Self::cell_edge(
                                &cells[cell],
                                here,
                                false,
                                &cells[cell - 1],
                                (here.0 - 1, here.1),
                                false,
                            ),
                            EdgeLink::Open { .. }
                        )
                    {
                        nodes[cell] = west;
                        continue;
                    }
                }
                for upper in [false, true] {
                    if nodes[cell][usize::from(upper)] == 0 {
                        continue;
                    }
                    let mut label = 0;
                    // Each edge is undirected and each preceding neighbour
                    // has already been checked for standability on both decks.
                    let mut visit = |prev: usize, at: (i32, i32)| {
                        for deck in [false, true] {
                            let other = nodes[prev][usize::from(deck)];
                            if other != 0
                                && other != label
                                && matches!(
                                    Self::cell_edge(
                                        &cells[cell],
                                        here,
                                        upper,
                                        &cells[prev],
                                        at,
                                        deck,
                                    ),
                                    EdgeLink::Open { .. }
                                )
                            {
                                label = join(label, other, parents);
                            }
                        }
                    };
                    if x > 0 {
                        visit(cell - 1, (here.0 - 1, here.1));
                    }
                    if y > 0 {
                        let above = cell - width;
                        visit(above, (here.0, here.1 - 1));
                        if x > 0 {
                            visit(above - 1, (here.0 - 1, here.1 - 1));
                        }
                        if x + 1 < width {
                            visit(above + 1, (here.0 + 1, here.1 - 1));
                        }
                    }
                    if label == 0 {
                        let Ok(next) = u16::try_from(parents.len()) else {
                            return false;
                        };
                        label = next;
                        parents.push(usize::from(label));
                    }
                    nodes[cell][usize::from(upper)] = label;
                }
            }
        }
        true
    }
}

// Each non-root parent precedes its children. Resolve and compact in one
// pass, placing the roots immediately after any preceding bands.
fn compact(parents: &mut [usize], mut count: usize) -> usize {
    for i in 1..parents.len() {
        let parent = parents[i];
        if parent == i {
            count += 1;
            parents[i] = count;
        } else {
            parents[i] = parents[parent];
        }
    }
    count
}

fn remap(nodes: &mut [[u16; 2]], labels: &[usize]) {
    for label in nodes.as_flattened_mut() {
        *label = labels[usize::from(*label)] as u16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::terrain::{BridgeDeck, LandKind, SpeedClass};
    use alloc::vec;

    fn compare(grid: &Grid, speed: SpeedClass, infantry: bool, crush_walls: WallPass) {
        let mut expected = vec![0; grid.cell_count() * 2];
        let mut actual = vec![u16::MAX; expected.len()];
        let mut scratch = vec![usize::MAX];
        grid.flood_islands(
            IslandKey {
                speed,
                infantry,
                crush_walls,
            },
            &mut expected,
            &mut scratch,
        );
        grid.rebuild_islands(speed, infantry, crush_walls, &mut actual, &mut scratch);
        assert_eq!(expected, actual);
        assert!(scratch.is_empty());
    }

    #[test]
    fn island_numbers_match_a_flood_across_layers_and_movement_classes() {
        let mut seed = 19u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 16
        };
        for (w, h) in [(0, 0), (1, 1), (1, 41), (37, 1), (17, 13), (33, 48)] {
            let mut grid = Grid::default();
            grid.resize(w, h);
            for cell in grid.cells_mut() {
                cell.terrain = [1, 9, 1, 10, 12, 15][next() as usize % 6];
                cell.wall = next() % 11 == 1;
                cell.wall_crushable = cell.wall && next() & 1 == 1;
                cell.land = if cell.wall {
                    LandKind::Wall
                } else {
                    LandKind::from_terrain_byte(cell.terrain)
                };
                cell.terrain_object = next() % 9 == 1;
                cell.occupy_bits = if next() & 1 == 0 { 4 } else { 31 };
                cell.z = (next() % 4) as u8;
                cell.bridge = match next() % 7 {
                    0 => BridgeDeck::Low,
                    1 | 2 => BridgeDeck::High,
                    _ => BridgeDeck::None,
                };
                if cell.has_bridge() {
                    cell.bridge_elev = (next() % 3) as u8;
                    cell.bridge_land = Some(LandKind::Road);
                    cell.bridge_along_x = Some(next() & 1 == 0);
                }
            }
            for speed in [
                SpeedClass::Foot,
                SpeedClass::Track,
                SpeedClass::Float,
                SpeedClass::FloatBeach,
                SpeedClass::Hover,
                SpeedClass::Winged,
            ] {
                for pass in [WallPass::Blocked, WallPass::Crushable, WallPass::All] {
                    compare(&grid, speed, speed == SpeedClass::Foot, pass);
                }
            }
        }
    }

    #[test]
    fn uniform_runs_preserve_labels_at_cliffs_gaps_and_deck_changes() {
        let mut grid = Grid::default();
        grid.resize(87, 29);
        for y in 0..29 {
            grid.get_mut(33, y).unwrap().land = LandKind::Rock;
        }
        let check = |grid: &Grid| {
            compare(grid, SpeedClass::Track, false, WallPass::Blocked);
            compare(grid, SpeedClass::Foot, true, WallPass::Blocked);
        };
        check(&grid);
        // The four preceding labels agree, but the west edge to this
        // isolated plateau is closed. The last row joins the two banks.
        grid.get_mut(16, 8).unwrap().z = 3;
        grid.get_mut(33, 28).unwrap().land = LandKind::Clear;
        check(&grid);
        // A second layer can connect two elevated islands even though
        // the ground under it belongs to a different component.
        grid.get_mut(24, 8).unwrap().z = 3;
        for x in 17..24 {
            let cell = grid.get_mut(x, 8).unwrap();
            cell.bridge = BridgeDeck::High;
            cell.bridge_elev = 3;
            cell.bridge_land = Some(LandKind::Road);
            cell.bridge_along_x = Some(true);
        }
        check(&grid);
        *grid.get_mut(20, 8).unwrap() = Default::default();
        check(&grid);
    }

    #[test]
    fn large_split_planes_preserve_bridge_links_and_first_cell_labels() {
        let mut grid = Grid::default();
        grid.resize(277, 263);
        for (i, cell) in grid.cells_mut().iter_mut().enumerate() {
            let (x, y) = (i % 277, i / 277);
            if x.is_multiple_of(17) && !y.is_multiple_of(53) {
                cell.land = LandKind::Rock;
            }
            if (119..144).contains(&y) {
                cell.land = LandKind::Water;
                if x % 47 == 1 {
                    cell.bridge = BridgeDeck::High;
                    cell.bridge_along_x = Some(false);
                    cell.bridge_land = Some(LandKind::Road);
                    cell.bridge_elev = 2;
                }
            } else if x % 47 == 1 && matches!(y, 118 | 144) {
                cell.z = 2;
            } else if x % 29 == 2 {
                cell.terrain_object = true;
                cell.occupy_bits = 4;
            }
        }
        for speed in [SpeedClass::Track, SpeedClass::Float, SpeedClass::Foot] {
            compare(&grid, speed, speed == SpeedClass::Foot, WallPass::Blocked);
        }
    }

    #[test]
    fn fragmented_islands_keep_numbering_past_label_exhaustion() {
        let mut grid = Grid::default();
        grid.resize(513, 513);
        for (i, cell) in grid.cells_mut().iter_mut().enumerate() {
            if ((i % 513) | (i / 513)) & 1 != 0 {
                cell.land = LandKind::Rock;
            }
        }
        compare(&grid, SpeedClass::Track, false, WallPass::Blocked);
    }
}
