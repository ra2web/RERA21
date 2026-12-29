//! Monotone (Manhattan-decreasing) first-step shortcut before path BFS.
//! Greedy NESW walk; failure falls back to the existing BFS.
//! Also: reverse sealed-goal probe before large-map BFS.
//! Near Move formation fallback: local empty-cell retarget (`nearby_slot`).
//! Octile clear-line (cardinal / pure-diagonal) mirrors NativePathFinishing
//! straighten for open corridors.
//! Same-layer occupancy via [`Battle::layer_mark`] (shared with [`super::flow`]).
//! Cell-step deltas feed drive facing (`prepare_drive_step`) before commit.

use super::{Battle, chebyshev, neighbors4};

/// Delta from `from` to committed next cell — input to hull drive facing.
#[inline]
pub(super) fn cell_step_delta(from: (i32, i32), to: (i32, i32)) -> (i32, i32) {
    (to.0 - from.0, to.1 - from.1)
}

/// Outcome of [`Battle::path_wrap`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PathWrapResult {
    /// Already on the goal cell.
    Arrived,
    /// Take this adjacent first step.
    Step((i32, i32)),
    /// Formation sealed the goal; retarget Move to this empty cell.
    Retarget((i32, i32)),
    /// Goal component is sealed — settle / stop retrying far path.
    Blocked,
    /// Not sealed; caller should continue with BFS / ground_step.
    Continue,
}

impl Battle {
    /// Same-layer occupancy block for path helpers (`sealed_goal` / monotone / nearby / flow).
    ///
    /// Only the mover's layer is consulted: fly ignores ground buildings and ground movers;
    /// ground ignores air. Self id is always allowed. Same layer stays mutually exclusive.
    #[inline]
    pub(super) fn route_layer_blocked(&self, cell: usize, mode: u8, id: u32) -> bool {
        let occ = self.layer_mark(cell, mode);
        if occ == 0 {
            return false;
        }
        let oi = (occ as usize).saturating_sub(1);
        if let Some(probe) = self.column_probe {
            use super::vehicle_column::Probe;
            let clear = match probe {
                Probe::Entry(ui) => self.units[ui].id == id && self.column_traffic(ui, oi),
                Probe::Firing(ui) => self.units[ui].id == id && self.firing_traffic(ui, oi),
            };
            if clear {
                return false;
            }
        }
        oi >= self.units.len()
            || (self.units[oi].id != id
                && !self.gate_route(oi, id)
                && !self.vehicle_lane(oi, cell, id)
                && !self
                    .index_of(id)
                    .is_some_and(|ui| self.can_crush_cell(ui, cell, false)))
    }

    /// Reverse walkability probe from `goal` toward `start`.
    ///
    /// Explores at most 64 walkable cells (no parent links). Returns `true` only
    /// when the goal's connected component is fully exhausted without reaching
    /// `start` — proven sealed. Budget hit or finding `start` returns `false`
    /// so the caller keeps the ordinary BFS.
    pub(super) fn sealed_goal(&mut self, start: usize, goal: usize, id: u32) -> bool {
        if start == goal {
            return false;
        }
        let mode = self.mobility_of(id);
        self.bfs_stamp = self.bfs_stamp.wrapping_add(1);
        if self.bfs_stamp == 0 {
            self.bfs_seen.fill(0);
            self.bfs_stamp = 1;
        }
        let stamp = self.bfs_stamp;
        self.bfs_queue.clear();
        self.bfs_seen[goal] = stamp;
        self.bfs_queue.push_back(goal as i32);
        let mut visited: u32 = 1;

        while let Some(cur) = self.bfs_queue.pop_front() {
            let cur_u = cur as usize;
            if cur_u == start {
                return false;
            }
            let (cx, cy) = self.cell_xy(cur_u);
            for (nx, ny) in neighbors4(cx, cy) {
                if !self.terrain_passable(nx, ny, mode) {
                    continue;
                }
                let Some(ni) = self.cell_index(nx, ny) else {
                    continue;
                };
                if self.bfs_seen[ni] == stamp {
                    continue;
                }
                if self.route_layer_blocked(ni, mode, id) {
                    continue;
                }
                if visited >= 64 {
                    // Component still growing — cannot prove sealed.
                    return false;
                }
                self.bfs_seen[ni] = stamp;
                self.bfs_queue.push_back(ni as i32);
                visited += 1;
            }
        }
        // Exhausted goal's small component without meeting start.
        true
    }

    /// Clear cardinal or pure-diagonal corridor → first step.
    ///
    /// Matches NativePathFinishing straighten / Terrain open-run short-circuit:
    /// every cell must pass terrain + same-layer occupancy; when a detailed grid
    /// is bound, every step must also be full-speed (uneven land forces A*).
    pub(super) fn octile_clear_step(
        &self,
        start: (i32, i32),
        goal: (i32, i32),
        id: u32,
    ) -> Option<(i32, i32)> {
        if !self.in_bounds(goal.0, goal.1) {
            return None;
        }
        let dx = goal.0 - start.0;
        let dy = goal.1 - start.1;
        if dx == 0 && dy == 0 {
            return None;
        }
        if dx != 0 && dy != 0 && dx.abs() != dy.abs() {
            return None;
        }
        let sx = dx.signum();
        let sy = dy.signum();
        let mode = self.mobility_of(id);
        let mut x = start.0;
        let mut y = start.1;
        let mut first: Option<(i32, i32)> = None;
        loop {
            let nx = x + sx;
            let ny = y + sy;
            if !self.monotone_cell_ok(nx, ny, mode, id) {
                return None;
            }
            if let Some(grid) = self.terrain_grid() {
                let mover = self.ground_mover_at(id, self.mobility_of(id), self.index_of(id));
                let speed = grid.passable_speed(
                    nx,
                    ny,
                    mover.speed,
                    mover.infantry,
                    false,
                    mover.crush_walls,
                );
                if speed != 1000 {
                    return None;
                }
            }
            if first.is_none() {
                first = Some((nx, ny));
            }
            x = nx;
            y = ny;
            if x == goal.0 && y == goal.1 {
                return first;
            }
        }
    }

    /// Greedy NESW monotone walk from `start` to `goal`.
    ///
    /// Each step must cut Manhattan distance by one and pass terrain + same-layer
    /// occupancy (self allowed, others blocked). On a full feasible walk, returns
    /// the first step; otherwise `None` so the caller can keep BFS.
    pub(super) fn monotone_step(
        &self,
        start: (i32, i32),
        goal: (i32, i32),
        id: u32,
    ) -> Option<(i32, i32)> {
        if !self.in_bounds(goal.0, goal.1) {
            return None;
        }
        if start.0 == goal.0 && start.1 == goal.1 {
            return None;
        }
        let mode = self.mobility_of(id);
        let (mut x, mut y) = start;
        let mut first: Option<(i32, i32)> = None;
        let limit = (goal.0 - start.0)
            .abs()
            .saturating_add((goal.1 - start.1).abs());
        for _ in 0..limit {
            if x == goal.0 && y == goal.1 {
                return first;
            }
            let before = (goal.0 - x).abs().saturating_add((goal.1 - y).abs());
            let mut chosen: Option<(i32, i32)> = None;
            // Stable neighbor order: N, E, S, W.
            for (nx, ny) in [(x, y - 1), (x + 1, y), (x, y + 1), (x - 1, y)] {
                let after = (goal.0 - nx).abs().saturating_add((goal.1 - ny).abs());
                if after.saturating_add(1) != before {
                    continue;
                }
                if !self.monotone_cell_ok(nx, ny, mode, id) {
                    continue;
                }
                chosen = Some((nx, ny));
                break;
            }
            let (nx, ny) = chosen?;
            if first.is_none() {
                first = Some((nx, ny));
            }
            x = nx;
            y = ny;
        }
        if x == goal.0 && y == goal.1 {
            first
        } else {
            None
        }
    }

    #[inline]
    fn monotone_cell_ok(&self, x: i32, y: i32, mode: u8, id: u32) -> bool {
        let Some(i) = self.cell_index(x, y) else {
            return false;
        };
        let mover = self.ground_mover_at(id, mode, self.index_of(id));
        self.ground_surface_allows(i, mode, mover.speed)
            && self.terrain_grid().is_none_or(|grid| {
                grid.passable_speed(x, y, mover.speed, mover.infantry, false, mover.crush_walls)
                    != 0
            })
            && !self.route_layer_blocked(i, mode, id)
    }

    /// Path wrap-up before giving up a sealed near Move.
    ///
    /// Order: octile clear-line (cardinal / pure-diagonal) → monotone shortcut →
    /// terrain-sealed pocket → formation `nearby_slot` → occupancy `sealed_goal`
    /// → Continue for ordinary BFS / ground_step.
    /// Terrain seals must beat nearby retargets: an empty cell closer to a
    /// wall-sealed goal is not a formation slot.
    pub(super) fn path_wrap(
        &mut self,
        start: (i32, i32),
        goal: (i32, i32),
        id: u32,
    ) -> PathWrapResult {
        if start == goal {
            return PathWrapResult::Arrived;
        }
        if let Some(step) = self.octile_clear_step(start, goal, id) {
            return PathWrapResult::Step(step);
        }
        if let Some(step) = self.monotone_step(start, goal, id) {
            return PathWrapResult::Step(step);
        }
        let Some(si) = self.cell_index(start.0, start.1) else {
            return PathWrapResult::Blocked;
        };
        let Some(gi) = self.cell_index(goal.0, goal.1) else {
            return PathWrapResult::Blocked;
        };
        let mode = self.mobility_of(id);
        if self.terrain_sealed_goal(si, gi, mode) {
            return PathWrapResult::Blocked;
        }
        let dist = chebyshev(start.0, start.1, goal.0, goal.1);
        if dist <= 7
            && let Some(slot) = self.nearby_slot(start, goal, id)
            && slot != start
        {
            return PathWrapResult::Retarget(slot);
        }
        if self.sealed_goal(si, gi, id) {
            return PathWrapResult::Blocked;
        }
        PathWrapResult::Continue
    }

    /// Reverse terrain-only probe (ignores occupancy). Proven sealed when the
    /// goal's walkable component is exhausted within 64 cells without meeting
    /// `start` — walls / water islands, not formation.
    fn terrain_sealed_goal(&mut self, start: usize, goal: usize, mode: u8) -> bool {
        if start == goal {
            return false;
        }
        self.bfs_stamp = self.bfs_stamp.wrapping_add(1);
        if self.bfs_stamp == 0 {
            self.bfs_seen.fill(0);
            self.bfs_stamp = 1;
        }
        let stamp = self.bfs_stamp;
        self.bfs_queue.clear();
        self.bfs_seen[goal] = stamp;
        self.bfs_queue.push_back(goal as i32);
        let mut visited: u32 = 1;
        while let Some(cur) = self.bfs_queue.pop_front() {
            let cur_u = cur as usize;
            if cur_u == start {
                return false;
            }
            let (cx, cy) = self.cell_xy(cur_u);
            for (nx, ny) in neighbors4(cx, cy) {
                if !self.terrain_passable(nx, ny, mode) {
                    continue;
                }
                let Some(ni) = self.cell_index(nx, ny) else {
                    continue;
                };
                if self.bfs_seen[ni] == stamp {
                    continue;
                }
                if visited >= 64 {
                    return false;
                }
                self.bfs_seen[ni] = stamp;
                self.bfs_queue.push_back(ni as i32);
                visited += 1;
            }
        }
        true
    }

    /// Apply a [`PathWrapResult`] to a living unit's Move order.
    ///
    /// - [`PathWrapResult::Arrived`] / [`PathWrapResult::Blocked`]: idle + clear loco progress.
    /// - [`PathWrapResult::Retarget`]: rewrite Move destination (command continuation).
    /// - [`PathWrapResult::Step`] / [`Continue`]: no order change (caller takes the step).
    ///
    /// Real entry for path completion / interrupt hand-off without editing `battle.rs`.
    pub fn apply_path_wrap(&mut self, id: u32, wrap: PathWrapResult) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        match wrap {
            PathWrapResult::Arrived | PathWrapResult::Blocked => {
                self.agents[i].order = super::Order::Idle;
                self.agents[i].path_outside = false;
                if matches!(wrap, PathWrapResult::Blocked) {
                    self.agents[i].motion.carry = 0;
                }
                self.agents[i].motion.wp = 0;
                self.clear_maneuver(i);
                true
            }
            PathWrapResult::Retarget((x, y)) => {
                self.agents[i].order = super::Order::Move { x, y };
                self.agents[i].retaliate = false;
                true
            }
            PathWrapResult::Step(_) | PathWrapResult::Continue => true,
        }
    }

    /// Path-complete probe: wrap then apply. Returns the wrap outcome.
    pub fn finish_move_path(&mut self, id: u32, goal: (i32, i32)) -> Option<PathWrapResult> {
        let i = self.index_of(id)?;
        if self.units[i].hp <= 0 {
            return None;
        }
        let start = (self.units[i].x, self.units[i].y);
        let wrap = self.path_wrap(start, goal, id);
        let _ = self.apply_path_wrap(id, wrap);
        Some(wrap)
    }

    /// Local empty-cell retarget when a near Move is sealed by unit formation.
    ///
    /// Four-neighbour BFS from `start` within Chebyshev radius 7, reusing
    /// `bfs_queue` / `bfs_seen` + stamp. Only current terrain + same-layer walkability.
    /// Returns a reachable **empty** cell (not the first step) that strictly
    /// improves `(chebyshev, manhattan)` toward `goal` vs `start`; among ties,
    /// earliest BFS order wins. Walls / no improvement → `None`.
    ///
    /// Real entry: `resolve_movement` calls this for near sealed Moves (formation
    /// wrap-up). Combined with [`Self::monotone_step`] / [`Self::sealed_goal`] in
    /// `next_step_ungated` — see also [`Self::path_wrap`].
    pub(super) fn nearby_slot(
        &mut self,
        start: (i32, i32),
        goal: (i32, i32),
        id: u32,
    ) -> Option<(i32, i32)> {
        let si = self.cell_index(start.0, start.1)?;
        let mode = self.mobility_of(id);
        // Overlay walls live in the detailed grid, outside the coarse blocked
        // mask. Use the same surface check as infantry destination selection
        // throughout the flood, so a fence cannot also lead to a slot behind it.
        let foot = self
            .index_of(id)
            .filter(|&ui| {
                mode == super::MOBILITY_LAND
                    && self.units[ui].kind == super::KIND_INFANTRY
                    && self.terrain_grid().is_some()
            })
            .map(|ui| (ui, self.ground_mover_at(id, mode, Some(ui))));
        let start_key = (
            chebyshev(start.0, start.1, goal.0, goal.1),
            (goal.0 - start.0)
                .abs()
                .saturating_add((goal.1 - start.1).abs()),
        );

        self.bfs_stamp = self.bfs_stamp.wrapping_add(1);
        if self.bfs_stamp == 0 {
            self.bfs_seen.fill(0);
            self.bfs_stamp = 1;
        }
        let stamp = self.bfs_stamp;
        self.bfs_queue.clear();
        self.bfs_seen[si] = stamp;
        self.bfs_queue.push_back(si as i32);

        // Best improving empty cell; equal keys keep the earlier BFS visit.
        let mut best: Option<(i32, i32)> = None;
        let mut best_key = start_key;

        while let Some(cur) = self.bfs_queue.pop_front() {
            let (cx, cy) = self.cell_xy(cur as usize);
            if (cx, cy) != start {
                let ci = cur as usize;
                if self.layer_mark(ci, mode) == 0 {
                    let key = (
                        chebyshev(cx, cy, goal.0, goal.1),
                        (goal.0 - cx).abs().saturating_add((goal.1 - cy).abs()),
                    );
                    if key < start_key && (best.is_none() || key < best_key) {
                        best = Some((cx, cy));
                        best_key = key;
                    }
                }
            }
            for (nx, ny) in neighbors4(cx, cy) {
                if chebyshev(nx, ny, start.0, start.1) > 7 {
                    continue;
                }
                if !self.terrain_passable(nx, ny, mode) {
                    continue;
                }
                let Some(ni) = self.cell_index(nx, ny) else {
                    continue;
                };
                if self.bfs_seen[ni] == stamp {
                    continue;
                }
                if self.route_layer_blocked(ni, mode, id) {
                    continue;
                }
                if foot.is_some() && self.move_surface_at(nx, ny, mode, foot).is_none() {
                    continue;
                }
                self.bfs_seen[ni] = stamp;
                self.bfs_queue.push_back(ni as i32);
            }
        }
        best
    }
}

#[cfg(test)]
mod tests;
