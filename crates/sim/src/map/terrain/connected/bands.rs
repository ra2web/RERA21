//! Each band owns its labels and writes directly into the final plane.
//! Only the component tables and edges across row boundaries are shared.

use super::{EdgeLink, Grid, IslandKey, WallPass, compact, join, remap};
use alloc::vec::Vec;

#[derive(Clone, Debug, Default)]
pub(in crate::map::terrain) struct Band {
    start: usize,
    end: usize,
    parents: Vec<usize>,
}

impl Band {
    pub(super) fn scan(
        &mut self,
        grid: &Grid,
        key: IslandKey<WallPass>,
        start: usize,
        nodes: &mut [[u16; 2]],
    ) {
        self.start = start;
        self.end = start + nodes.len();
        self.parents.clear();
        if !grid.label_rows(key, start, nodes, &mut self.parents) {
            // Every successful scan has at least the blocked label.
            self.parents.clear();
        }
    }
}

impl Grid {
    pub(super) fn stitch_bands(
        &self,
        nodes: &mut [[u16; 2]],
        bands: &mut [Band],
        parents: &mut Vec<usize>,
    ) -> bool {
        // Local roots already follow first-cell order. Assign a disjoint
        // interval to each band before considering any cross-band edges.
        let mut roots = 0;
        for band in &mut *bands {
            if band.parents.is_empty() {
                return false;
            }
            roots = compact(&mut band.parents, roots);
            if roots > usize::from(u16::MAX) {
                return false;
            }
        }
        parents.extend(0..=roots);
        let width = usize::from(self.width);
        for pair in bands.windows(2) {
            let (top, bottom) = (&pair[0], &pair[1]);
            let row = bottom.start;
            let y = (row / width) as i32;
            for x in 0..width {
                for upper in [false, true] {
                    let current = nodes[row + x][usize::from(upper)];
                    if current == 0 {
                        continue;
                    }
                    let a = bottom.parents[usize::from(current)] as u16;
                    for nx in x.saturating_sub(1)..(x + 2).min(width) {
                        let prev = row - width + nx;
                        for deck in [false, true] {
                            let prior = nodes[prev][usize::from(deck)];
                            if prior != 0
                                && Self::cell_edge(
                                    &self.cells[row + x],
                                    (x as i32, y),
                                    upper,
                                    &self.cells[prev],
                                    (nx as i32, y - 1),
                                    deck,
                                ) != EdgeLink::Blocked
                            {
                                let b = top.parents[usize::from(prior)] as u16;
                                join(a, b, parents);
                            }
                        }
                    }
                }
            }
        }
        compact(parents, 0);
        for band in bands {
            let mut changed = false;
            for (i, label) in band.parents.iter_mut().enumerate() {
                *label = parents[*label];
                changed |= i != *label;
            }
            if changed {
                remap(&mut nodes[band.start..band.end], &band.parents);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::terrain::{BridgeDeck, LandKind, SpeedClass};
    use alloc::vec;

    #[test]
    fn seams_preserve_exact_scan_numbers_across_heights_and_layers() {
        let mut grid = Grid::default();
        grid.resize(37, 31);
        let mut seed = 23u32;
        for cell in grid.cells_mut() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            cell.terrain = [1, 1, 7, 10, 9][(seed as usize >> 12) % 5];
            cell.wall = seed & 7 == 2;
            cell.wall_crushable = cell.wall && seed & 8 == 0;
            cell.land = if cell.wall {
                LandKind::Wall
            } else {
                LandKind::from_terrain_byte(cell.terrain)
            };
            cell.z = (seed >> 30) as u8;
            if seed & 16 != 0 {
                cell.bridge = if seed & 32 == 0 {
                    BridgeDeck::High
                } else {
                    BridgeDeck::Low
                };
                cell.bridge_land = Some(LandKind::Road);
                cell.bridge_elev = ((seed >> 6) & 3) as u8;
                cell.bridge_along_x = Some(seed & 256 == 0);
            }
        }
        let mut scratch = Vec::new();
        let mut bands = Vec::new();
        let mut plane = vec![[0; 2]; grid.cell_count()];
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
                let mut expected = vec![0; grid.cell_count() * 2];
                grid.flood_islands(key, &mut expected, &mut scratch);
                for rows in [1, 2, 3, 7, 12, 16, 30] {
                    let cells = usize::from(grid.width()) * rows;
                    bands.resize_with(plane.len().div_ceil(cells), Band::default);
                    // Completion order must have no bearing on the merge.
                    for (i, part) in plane.chunks_mut(cells).enumerate().rev() {
                        bands[i].scan(&grid, key, i * cells, part);
                    }
                    scratch.clear();
                    assert!(grid.stitch_bands(&mut plane, &mut bands, &mut scratch));
                    assert_eq!(plane.as_flattened(), expected, "{key:?}, {rows} rows");
                }
            }
        }
    }
}
