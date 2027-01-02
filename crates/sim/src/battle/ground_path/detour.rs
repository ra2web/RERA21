//! Bounded path prefixes belong to one mover, never to a formation.
//! Keep only the next directions of a march or bridge crossing.
//! Each stride still checks occupancy, reservations and height.

use super::{Battle, MoverFacts, Order, SpeedClass, WallPass, unpack_deck};
use crate::battle::maneuvers::Maneuver;
use alloc::{collections::VecDeque, vec::Vec};

type Point = (i32, i32);
const PREFIX: usize = 32;
/// Directions held by a walking unit, excluding its current cell.
const WALK_DIRECTIONS: usize = 24;
const MIN_DISTANCE: u32 = 16;
pub(super) const MIN_EXPANDED: usize = 1024;
/// A completed foot search has no turn or vehicle-lane state to retain.
/// Keep repeated long marches even when the terrain has few obstacles.
pub(super) const MIN_MARCH_EXPANDED: usize = 256;
pub(super) const MIN_EXTRA_COST: u32 = 8 * super::CELL_COST;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Drive,
    Crossing,
    March,
}

/// Wall additions can be frequent in unrelated parts of the map. Record the
/// sectors of the *whole* route, including the tail beyond the walk prefix.
/// A hit conservatively discards the plan, even for a neighbouring cell.
/// Removals always discard: a gap outside these sectors may open a shortcut.
struct March {
    owner: (u8, Option<u32>),
    sectors: Vec<u32>,
}

impl March {
    fn sector((x, y): Point) -> u32 {
        // Bound terrain coordinates fit in u16. Cover 16×16 cells per sector.
        ((y as u32 >> 4) << 16) | (x as u32 >> 4)
    }
}

pub(super) struct Plan {
    goal: usize,
    /// A driver that replans around moving traffic may change course
    /// again only after the path retry interval.
    pass_retry: Option<u32>,
    gated: bool,
    speed: SpeedClass,
    walls: WallPass,
    // Current cell followed by upcoming cells, in travel order. For a
    // walk each cell includes the layer selected during the search.
    cells: VecDeque<u32>,
    walk: Option<Walk>,
    march: Option<March>,
}

#[derive(Clone, Copy)]
struct Walk {
    through: u32,
    // Keep the cost of the full approach for the obstacle queue. Deduct a
    // stride only after its destination has actually been reserved.
    remaining: u32,
    stride: u32,
}

impl Plan {
    pub(super) fn keep_after_wall_edit(&self, x: i32, y: i32, opened: bool) -> bool {
        // Removals can open a shorter route outside the recorded sectors.
        // Additions only matter when they hit the march's own corridor.
        !opened
            && self
                .march
                .as_ref()
                .is_some_and(|walk| !walk.sectors.contains(&March::sector((x, y))))
    }
}

impl Battle {
    /// A fixed obstacle can seal the only passage far beyond the prefix.
    /// A newly opened passage can also shorten an otherwise valid route.
    /// Wall overlays use their own sector check. Traffic is checked per step.
    pub(in crate::battle) fn discard_marches(&mut self) {
        self.ground_path
            .detours
            .retain(|_, plan| plan.march.is_none());
    }

    /// Adding solid cells cannot open a shortcut. Compare the entire route
    /// with the new footprint, including sites that span several sectors.
    /// A removal, a newly usable entrance or a gate change can open a
    /// different path and must use the general invalidation instead.
    pub(in crate::battle) fn block_marches(&mut self, x: i32, y: i32, w: i32, h: i32) {
        let low = March::sector((x, y));
        let high = March::sector((x + (w - 1), y + (h - 1)));
        let columns = (low & 0xffff)..=(high & 0xffff);
        let rows = (low >> 16)..=(high >> 16);
        self.ground_path.detours.retain(|_, plan| {
            plan.march.as_ref().is_none_or(|walk| {
                !walk.sectors.iter().any(|sector| {
                    rows.contains(&(sector >> 16)) && columns.contains(&(sector & 0xffff))
                })
            })
        });
    }

    pub(in crate::battle) fn invalidate_structure_paths(&mut self) {
        self.flow.invalidate();
        self.discard_marches();
    }

    pub(super) fn has_march(&self, id: u32) -> bool {
        self.ground_path
            .detours
            .get(&id)
            .is_some_and(|p| p.march.is_some())
    }

    /// Only the exact move leg of a walking unit. Combat, special approaches,
    /// boarding, crossing a structure and temporary substitute goals replan.
    pub(super) fn march_order(&self, start: Point, goal: Point, mover: &MoverFacts) -> bool {
        if mover.walker.is_none()
            || mover.mode != super::MOBILITY_LAND
            || mover.lone
            || mover.deck_goal
            || mover.facility != 0
            || mover.breach != 0
            || mover.through != 0
            || self.column_probe.is_some()
        {
            return false;
        }
        let Some(i) = self.index_of(mover.id) else {
            return false;
        };
        let agent = &self.agents[i];
        (self.units[i].x, self.units[i].y) == start
            && matches!(agent.order, Order::Move { x, y } if (x, y) == goal)
            && (matches!(agent.maneuver, Maneuver::None | Maneuver::WalkMove)
                || matches!(agent.maneuver, Maneuver::Advance { x, y } if (x, y) == goal))
            && !agent.path_outside
            && !agent.worker
            && agent.facility_ingress.is_none()
            && agent.engineer_target.is_none()
            && agent.garrison_target.is_none()
            && !self.transport_pending_passenger(mover.id)
    }

    /// Plans affect later choices even if the next two cells remain free.
    /// Hash logical order only, independent of deque layout and allocation.
    pub(in crate::battle) fn stamp_detours(&self, mix: &mut impl FnMut(u32)) {
        let plans = &self.ground_path.detours;
        if plans.is_empty() {
            return;
        }
        mix(plans.len() as u32);
        for (&id, plan) in plans {
            mix(id);
            mix(plan.goal as u32);
            if let Some(retry) = plan.pass_retry {
                mix(u32::MAX - 1);
                mix(retry);
            }
            mix(u32::from(plan.gated));
            mix(plan.speed as u32);
            mix(plan.walls as u32);
            if let Some(march) = &plan.march {
                mix(u32::MAX - 3);
                mix(u32::from(march.owner.0));
                mix(u32::from(march.owner.1.is_some()));
                mix(march.owner.1.unwrap_or_default());
                mix(march.sectors.len() as u32);
                for &sector in &march.sectors {
                    mix(sector);
                }
            }
            if let Some(walk) = plan.walk {
                mix(u32::MAX);
                mix(walk.through);
                mix(walk.remaining);
                mix(walk.stride);
            }
            mix(plan.cells.len() as u32);
            for &cell in &plan.cells {
                mix(cell);
            }
        }
    }

    pub(in crate::battle) fn has_passing_detour(&self, id: u32) -> bool {
        self.ground_path
            .detours
            .get(&id)
            .is_some_and(|plan| plan.pass_retry.is_some())
    }

    pub(super) fn detour_move(&self, i: usize, start: Point, goal: Point) -> bool {
        let passing = self.probing_pass() || self.has_passing_detour(self.units[i].id);
        self.is_ground_drive(i)
            && (passing
                || (!self.is_ship_drive(i)
                    && start.0.abs_diff(goal.0).max(start.1.abs_diff(goal.1)) >= MIN_DISTANCE))
            && (self.units[i].x, self.units[i].y) == start
            && matches!(self.agents[i].order, Order::Move { x, y } if (x, y) == goal)
    }

    pub(super) fn remember_detour(
        &mut self,
        start: usize,
        end: usize,
        mover: &MoverFacts,
        kind: Kind,
    ) {
        // A pass is planned at handoff and consumed on a later visit.
        // Single-layer searches link plain cells in the BFS scratch space;
        // layered searches link packed floor/deck nodes in the terrain graph.
        let walking = kind != Kind::Drive;
        let mut march = if kind == Kind::March {
            let Some(owner) = mover.walker else { return };
            Some(March {
                owner,
                sectors: Vec::new(),
            })
        } else {
            None
        };
        let grid = self.terrain_grid();
        let parents = if grid.is_some() {
            &self.ground_path.parent
        } else if walking {
            return;
        } else {
            &self.bfs_parent
        };
        let decode = |node| grid.map_or((node, false), |_| unpack_deck(node));
        let mut node = end;
        let prefix = if walking { WALK_DIRECTIONS } else { PREFIX };
        let mut cells = VecDeque::with_capacity(prefix + 1);
        let mut upper = false;
        // Parent pointers run backwards. Limit storage even on very long paths.
        loop {
            let (cell, deck) = decode(node);
            if kind != Kind::Crossing
                && (deck || grid.is_some_and(|g| g.cells()[cell].has_bridge()))
            {
                return;
            }
            if let Some(march) = &mut march {
                // Never cache a wall traversal whose price depends on ownership.
                if grid.is_some_and(|g| g.cells()[cell].wall) {
                    return;
                }
                let sector = March::sector(self.cell_xy(cell));
                if march.sectors.last() != Some(&sector) {
                    march.sectors.push(sector);
                }
            }
            upper |= deck;
            if cells.len() > prefix {
                cells.pop_back();
            }
            cells.push_front(if walking { node } else { cell } as u32);
            if node == start {
                break;
            }
            let Ok(parent) = usize::try_from(parents[node]) else {
                return;
            };
            node = parent;
        }
        let walk = if walking {
            if (kind == Kind::Crossing && !upper) || cells.len() < 2 {
                return;
            }
            Some(Walk {
                through: mover.through,
                remaining: self.ground_path.g[end],
                stride: self.ground_path.g[cells[1] as usize],
            })
        } else {
            None
        };
        // A successful search replaces the previous plan for this mover.
        // Never let a retained approach shadow a newer passing route.
        let goal = decode(end).0;
        self.ground_path.routes.remove(&mover.id);
        self.ground_path.detours.insert(
            mover.id,
            Plan {
                goal,
                pass_retry: self
                    .probing_pass()
                    .then(|| self.tick.saturating_add(self.path_delay)),
                gated: self.path_playable_gate,
                speed: mover.speed,
                walls: mover.crush_walls,
                cells,
                walk,
                march,
            },
        );
    }

    pub(in crate::battle) fn retry_blocked_pass(&mut self, id: u32) -> bool {
        if self
            .ground_path
            .detours
            .get(&id)
            .and_then(|plan| plan.pass_retry)
            .is_some_and(|retry| self.tick >= retry)
        {
            self.ground_path.discard_detour(id);
            return true;
        }
        false
    }

    /// A distant reservation must not divert a walker at the other bank.
    /// A local obstruction, a changed order or a broken span calls for a
    /// new search immediately. Wall additions away from a march are independent.
    pub(super) fn walk_plan_step(
        &mut self,
        start: Point,
        goal: Point,
        mover: &MoverFacts,
    ) -> Option<Point> {
        let plan = self.ground_path.detours.get(&mover.id)?;
        let mut walk = plan.walk?;
        if let Some(march) = &plan.march
            && (Some(march.owner) != mover.walker || !self.march_order(start, goal, mover))
        {
            return None;
        }
        let from = self.cell_index(start.0, start.1)?;
        let deck = self.unit_on_bridge(mover.id);
        let at = super::pack_deck(from, deck) as u32;
        let advanced = usize::from(plan.cells.front() != Some(&at));
        if advanced != 0 {
            walk.remaining = walk.remaining.checked_sub(walk.stride)?;
        }
        if plan.cells.get(advanced) != Some(&at)
            || plan.gated != self.path_playable_gate
            || plan.speed != mover.speed
            || plan.walls != mover.crush_walls
            || walk.through != mover.through
            || walk.remaining > mover.limit
            || self.cell_xy(plan.goal) != goal
        {
            return None;
        }
        let (next, upper) = unpack_deck(*plan.cells.get(advanced + 1)? as usize);
        if self.ground_edge_link_deck(from, next, deck, upper) != Some(upper) {
            return None;
        }
        let dest = self.cell_xy(next);
        let (ok, cost) = self.ground_cell_probe(next, dest, upper, mover);
        if !ok {
            return None;
        }
        // Reject a newly blocked turn before claiming its approach. More
        // distant traffic can clear before a later reservation is needed.
        if plan.march.is_some()
            && let Some(&after) = plan.cells.get(advanced + 2)
            && self.ground_edge_arrive(next, unpack_deck(after as usize).0, false, mover)
                != Some(false)
        {
            return None;
        }
        let offset = (dest.0 - start.0, dest.1 - start.1);
        let direction = super::NEIGH8.iter().position(|&d| d == offset)?;
        walk.stride = cost + direction as u32 + 1;
        let plan = self.ground_path.detours.get_mut(&mover.id)?;
        if advanced != 0 {
            plan.cells.pop_front();
        }
        plan.walk = Some(walk);
        self.ground_path.route = Some((super::pack_deck(plan.goal, false), walk.remaining));
        self.ground_path.last_arrive_bridge = upper;
        Some(dest)
    }

    pub(super) fn detour_step(
        &mut self,
        start: Point,
        goal: Point,
        mover: &MoverFacts,
    ) -> Option<Point> {
        let from = self.cell_index(start.0, start.1)?;
        let target = self.cell_index(goal.0, goal.1)?;
        let plan = self.ground_path.detours.get_mut(&mover.id)?;
        // A turn can keep the current cell for multiple updates. A committed
        // bend can also reserve two consecutive cells between search calls.
        for _ in 0..2 {
            if plan.cells.front().copied() == Some(from as u32) {
                break;
            }
            plan.cells.pop_front();
        }
        let usable = plan.walk.is_none()
            && plan.goal == target
            && plan.gated == self.path_playable_gate
            && plan.speed == mover.speed
            && plan.walls == mover.crush_walls
            && plan.cells.front().copied() == Some(from as u32)
            && plan.cells.len() >= 3;
        if !usable {
            self.ground_path.detours.remove(&mover.id);
            return None;
        }
        let (mut first, mut second) = (plan.cells[1] as usize, plan.cells[2] as usize);
        let third = plan.cells.get(3).copied().map(|c| c as usize);
        if self.unit_on_bridge(mover.id) || !self.ground_cell_ok_at(target, false, mover) {
            self.ground_path.detours.remove(&mover.id);
            return None;
        }
        if self.ground_edge_arrive(from, first, false, mover) != Some(false) {
            let Some(alt) = self.alternate_middle(from, first, second, mover) else {
                self.ground_path.detours.remove(&mover.id);
                return None;
            };
            self.ground_path.detours.get_mut(&mover.id)?.cells[1] = alt as u32;
            first = alt;
        } else if self.ground_edge_arrive(first, second, false, mover) != Some(false) {
            let Some(alt) = third
                .and_then(|to| self.alternate_middle(first, second, to, mover))
                .filter(|&v| v != from)
            else {
                self.ground_path.detours.remove(&mover.id);
                return None;
            };
            self.ground_path.detours.get_mut(&mover.id)?.cells[2] = alt as u32;
            second = alt;
        }
        self.ground_path.last_arrive_bridge = false;
        self.ground_lookahead(from, first, second);
        Some(self.cell_xy(first))
    }

    // A vehicle temporarily claimed one cell. Keep the same two-edge span
    // only if another full-speed ground square can join its endpoints.
    fn alternate_middle(
        &self,
        from: usize,
        blocked: usize,
        to: usize,
        mover: &MoverFacts,
    ) -> Option<usize> {
        let (x, y) = self.cell_xy(from);
        let (gx, gy) = self.cell_xy(to);
        let grid = self.terrain_grid();
        super::NEIGH8.iter().find_map(|&(dx, dy)| {
            let (nx, ny) = (x + dx, y + dy);
            if gx.abs_diff(nx).max(gy.abs_diff(ny)) != 1 {
                return None;
            }
            let cell = self.cell_index(nx, ny)?;
            if cell == blocked
                || grid.is_some_and(|g| {
                    g.cells()[cell].has_bridge()
                        || g.cells()[cell].wall
                        || g.passable_speed(nx, ny, mover.speed, false, false, mover.crush_walls)
                            < 1000
                })
            {
                return None;
            }
            (self.ground_edge_arrive(from, cell, false, mover) == Some(false)
                && self.ground_edge_arrive(cell, to, false, mover) == Some(false))
            .then_some(cell)
        })
    }
}

#[cfg(test)]
mod tests;
