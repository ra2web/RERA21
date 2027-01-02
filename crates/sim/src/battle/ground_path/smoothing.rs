//! Straighten matched diagonal runs on a retained, destination-first drive route.
use super::{Battle, MoverFacts};

type Step = (i32, i32);

impl Battle {
    pub(super) fn straighten_ground_route(&self, route: &mut [u32], mover: &MoverFacts) {
        let count = self.cell_count();
        if route.len() < 3 || route.iter().any(|&cell| cell as usize >= count) {
            return;
        }

        // Stop a run at any change of layer. Retained cell indices alone
        // cannot tell which deck the original path used at a crossing.
        let grid = self.terrain_grid();
        let diagonal = |path: &[u32], i: usize| -> Option<Step> {
            let from = path[i] as usize;
            let to = path[i.checked_sub(1)?] as usize;
            if grid.is_some_and(|g| g.cells()[from].has_bridge() || g.cells()[to].has_bridge()) {
                return None;
            }
            let (x, y) = self.cell_xy(from);
            let (u, v) = self.cell_xy(to);
            (x.abs_diff(u) == 1 && y.abs_diff(v) == 1).then_some((u - x, v - y))
        };

        let mut start = route.len() - 1;
        while start >= 2 {
            let Some(a) = diagonal(route, start) else {
                start -= 1;
                continue;
            };
            let mut turn = start - 1;
            while diagonal(route, turn) == Some(a) {
                turn -= 1;
            }
            let Some(b) = diagonal(route, turn) else {
                start = turn;
                continue;
            };
            if a.0 * b.0 + a.1 * b.1 != 0 {
                start = turn;
                continue;
            }
            let mut end = turn - 1;
            while diagonal(route, end) == Some(b) {
                end -= 1;
            }

            // Match the suffix of the first run with the prefix of the
            // second. If blocked, move both endpoints one step inward.
            let axis = ((a.0 + b.0) / 2, (a.1 + b.1) / 2);
            let mut pairs = (start - turn).min(turn - end);
            while pairs > 0 {
                let span = &mut route[turn - pairs..=turn + pairs];
                if self.try_straight_span(span, axis, mover) {
                    break;
                }
                pairs -= 1;
            }
            // Any unpaired tail can still meet the next diagonal run.
            start = turn - pairs;
        }
    }

    fn try_straight_span(&self, span: &mut [u32], (dx, dy): Step, mover: &MoverFacts) -> bool {
        let last = span.len() - 1;
        let mut from = span[last] as usize;
        let (x, y) = self.cell_xy(from);
        let line = (1..=last).map(|i| (x + dx * i as i32, y + dy * i as i32));
        let grid = self.terrain_grid();
        for (u, v) in line.clone() {
            let Some(to) = self.cell_index(u, v) else {
                return false;
            };
            if grid.is_some_and(|g| {
                let tile = &g.cells()[to];
                tile.has_bridge() || (tile.wall && self.friendly_wall((u, v), mover))
            }) || self.ground_edge_arrive(from, to, false, mover) != Some(false)
            {
                return false;
            }
            from = to;
        }

        // Commit only after validating every edge, including the exit.
        // Endpoints and the number of reserved steps never change.
        if from != span[0] as usize {
            return false;
        }
        for (cell, (u, v)) in span[1..last].iter_mut().rev().zip(line) {
            *cell = (v as usize * self.width as usize + u as usize) as u32;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Battle, Step};
    use crate::battle::{KIND_TANK, MOBILITY_LAND, SIDE_PLAYER, Unit};
    use crate::map::terrain::{BridgeDeck, Grid};
    use alloc::vec;
    use alloc::vec::Vec;

    const N: Step = (0, -1);
    const E: Step = (1, 0);
    const S: Step = (0, 1);
    const NE: Step = (1, -1);
    const SE: Step = (1, 1);
    const SW: Step = (-1, 1);
    const NW: Step = (-1, -1);

    fn field(blocker: Option<Step>) -> Battle {
        let tank = |id, (x, y)| Unit {
            id,
            x,
            y,
            side: SIDE_PLAYER,
            hp: 100,
            kind: KIND_TANK,
        };
        let mut units = vec![tank(1, (5, 5))];
        if let Some(p) = blocker {
            units.push(tank(2, p));
        }
        Battle::new(12, 12, units, vec![false; 144])
    }

    fn route(b: &Battle, steps: &[Step]) -> Vec<u32> {
        let (mut x, mut y) = (5, 5);
        let mut cells = vec![b.cell_index(x, y).unwrap() as u32];
        for &(dx, dy) in steps {
            x += dx;
            y += dy;
            cells.push(b.cell_index(x, y).unwrap() as u32);
        }
        cells.reverse();
        cells
    }

    fn check(b: &Battle, input: &[Step], expected: &[Step]) {
        let mut path = route(b, input);
        b.straighten_ground_route(&mut path, &b.ground_mover_facts(1, MOBILITY_LAND));
        assert_eq!(path, route(b, expected), "input {input:?}");
    }

    #[test]
    fn pairs_whole_runs_and_keeps_the_longer_tail_or_prefix() {
        let b = field(None);
        check(&b, &[NW, NW, NE, NE], &[N; 4]);
        check(&b, &[SE, SE, SE, SW, SW], &[SE, S, S, S, S]);
        check(&b, &[NE, NE, SE, SE, SE], &[E, E, E, E, SE]);
        check(&b, &[SE, SW, SW, SE], &[S; 4]);
        check(&b, &[SE, SW, S, SE, S], &[S, S, S, SE, S]);
        for input in [&[N, E][..], &[SE, NW], &[SE, S, SW], &[NE, NE, N, N]] {
            check(&b, input, input);
        }
    }

    #[test]
    fn retries_a_smaller_symmetric_span_and_never_writes_a_partial_line() {
        let input = [SE, SE, SW, SW];
        check(&field(Some((5, 7))), &[SE, SW], &[SE, SW]);
        // A blocker near the end invalidates the long chord, not the short one.
        check(&field(Some((5, 8))), &input, &[SE, S, S, SW]);
        // The two chords use different cells. An interior obstacle on the
        // shorter chord must not prevent a clear full-length replacement.
        check(&field(Some((6, 7))), &input, &[S; 4]);
        let mut b = field(Some((5, 8)));
        let mut open = vec![true; b.cell_count()];
        open[b.cell_index(6, 7).unwrap()] = false;
        assert!(b.set_playable(open));
        b.with_path_playable_gate(true, |game| check(game, &input, &input));
        check(&b, &input, &[SE, S, S, SW]);
    }

    #[test]
    fn preserves_crossings_and_rejects_invalid_cells() {
        for (x, y) in [(5, 6), (6, 6)] {
            let mut b = field(None);
            let mut grid = Grid::default();
            grid.resize(12, 12);
            assert!(grid.set_bridge(x, y, BridgeDeck::High, 4, None));
            assert!(b.bind_terrain(grid));
            check(&b, &[SE, SW], &[SE, SW]);
        }
        let b = field(None);
        let mut invalid = route(&b, &[SE, SW]);
        invalid[1] = u32::MAX;
        let original = invalid.clone();
        b.straighten_ground_route(&mut invalid, &b.ground_mover_facts(1, MOBILITY_LAND));
        assert_eq!(invalid, original);
    }
}
