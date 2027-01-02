//! Flat ground sectors and retained routes. Static terrain determines
//! the corridor. Dynamic occupation still decides which edges can be used.
mod shortcut;

use super::{Battle, MoverFacts, NEIGH8, unpack_deck};
use crate::battle::{Order, vehicle_column::Probe};
use alloc::vec::Vec;

type Point = (i32, i32);

/// In a uniform region an axial edge costs slightly less than a diagonal.
/// Expand the cheaper edges first and keep the minimum number of diagonals.
/// A straight prefix and a diagonal suffix represent this route in O(1).
#[derive(Clone, Copy)]
struct Sectors {
    start: Point,
    delta: Point,
    length: i32,
}

impl Sectors {
    fn new(start: Point, goal: Point, size: i32) -> Self {
        let start = (start.0 / size, start.1 / size);
        let delta = (goal.0 / size - start.0, goal.1 / size - start.1);
        Self {
            start,
            delta,
            length: delta.0.abs().max(delta.1.abs()),
        }
    }

    fn at(self, i: i32) -> Point {
        let axis = |delta: i32| delta.signum() * (delta.abs() - (self.length - i)).max(0);
        (
            self.start.0 + axis(self.delta.0),
            self.start.1 + axis(self.delta.1),
        )
    }
}

/// Refine a uniform route one level at a time. Diagonally neighbouring
/// parents share a single child-to-child crossing. Between those crossings
/// use the fewest diagonals and prefer the straight prefix.
#[derive(Default)]
pub(super) struct SectorChain {
    /// Only sector geometry is shared. Each mover validates the terrain
    /// and resolves its own cell path, including its exact endpoints.
    endpoints: Option<(Point, Point)>,
    outer: Vec<Point>,
    inner: Vec<Point>,
    /// Cell-level refinement for one walk. Reuse across movers and failed attempts.
    walk: Vec<Point>,
}

fn connect(points: &mut Vec<Point>, to: Point) {
    let from = *points.last().unwrap();
    let run = Sectors::new(from, to, 1);
    points.extend((1..=run.length).map(|i| run.at(i)));
}

fn refine(parents: &[Point], path: &mut Vec<Point>, start: Point, end: Point) -> bool {
    path.clear();
    path.push(start);
    for pair in parents.windows(2) {
        let [(x, y), (nx, ny)] = [pair[0], pair[1]];
        if x == nx || y == ny {
            continue;
        }
        connect(path, (2 * x + i32::from(nx > x), 2 * y + i32::from(ny > y)));
        path.push((2 * nx + i32::from(nx < x), 2 * ny + i32::from(ny < y)));
    }
    connect(path, end);
    // A candidate that cuts a corner outside the parent chain must be
    // re-evaluated by the unrestricted search.
    let mut remaining = parents.iter().copied();
    let mut parent = remaining.next();
    for &(x, y) in path.iter() {
        let zone = Some((x / 2, y / 2));
        if parent != zone {
            parent = remaining.next();
            if parent != zone {
                return false;
            }
        }
    }
    remaining.next().is_none()
}

impl SectorChain {
    fn plan(&mut self, start: Point, end: Point) -> bool {
        let endpoints = ((start.0 / 2, start.1 / 2), (end.0 / 2, end.1 / 2));
        if self.endpoints == Some(endpoints) {
            return true;
        }
        self.endpoints = None;
        let coarse = Sectors::new(start, end, 8);
        self.inner.clear();
        self.inner.extend((0..=coarse.length).map(|i| coarse.at(i)));
        let refined = refine(
            &self.inner,
            &mut self.outer,
            (start.0 / 4, start.1 / 4),
            (end.0 / 4, end.1 / 4),
        ) && refine(&self.outer, &mut self.inner, endpoints.0, endpoints.1);
        if !refined {
            return false;
        }
        // A monotone route advances by one or two Manhattan ranks per
        // stride. Reuse the parent scratch space for direct membership
        // queries. The missing rank on a diagonal is not part of the lane.
        self.outer.clear();
        for &point in &self.inner {
            let rank = self.rank(point);
            if rank < self.outer.len() {
                return false;
            }
            // A diagonal fills the gap with the following point. It has a
            // different rank, so an exact comparison can never match there.
            self.outer.resize(rank + 1, point);
        }
        self.endpoints = Some(endpoints);
        true
    }

    fn rank(&self, p: Point) -> usize {
        let from = self.inner[0];
        (from.0.abs_diff(p.0) + from.1.abs_diff(p.1)) as usize
    }

    fn contains(&self, p: Point) -> bool {
        self.outer.get(self.rank(p)) == Some(&p)
    }
}

#[cfg(test)]
mod chain_tests {
    use super::SectorChain;

    #[test]
    fn shared_sectors_do_not_reuse_an_individuals_cell_route() {
        let mut chain = SectorChain::default();
        for start in [(4, 4), (5, 5), (4, 5), (5, 4)] {
            for end in [(12, 16), (13, 17), (13, 16), (12, 17)] {
                assert!(chain.plan(start, end));
                let mut independent = SectorChain::default();
                assert!(independent.plan(start, end));
                assert_eq!(chain.inner, independent.inner);
                assert_eq!(chain.outer, independent.outer);
                let refined = super::refine(&chain.inner, &mut chain.walk, start, end);
                assert_eq!(chain.walk.first(), Some(&start));
                assert_eq!(chain.walk.last(), Some(&end));
                assert_eq!(
                    refined,
                    super::refine(&independent.inner, &mut independent.walk, start, end)
                );
                assert_eq!(chain.walk, independent.walk);
            }
            // Failed refinements overwrite scratch but must not keep the old key.
            assert!(!chain.plan((-8, 0), (0, 8)));
            assert!(chain.endpoints.is_none());
        }
    }

    #[test]
    fn sector_membership_matches_the_refined_chain_across_replans() {
        let mut chain = SectorChain::default();
        // This crossing leaves its parent chain. Reuse the same scratch on success.
        assert!(!chain.plan((-8, 0), (0, 8)));
        let endpoints = [0, 15, 31, 16, 7, 8, 23, 24];
        for x in endpoints {
            for y in endpoints {
                assert!(chain.plan((15, 15), (x, y)));
                // Include diagonal gaps, equal-distance neighbours and one outer ring.
                for sx in -1..=16 {
                    for sy in -1..=16 {
                        let p = (sx, sy);
                        assert_eq!(chain.contains(p), chain.inner.contains(&p), "{x} {y} {p:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn child_route_obeys_the_corner_between_parents_in_every_orientation() {
        let mut chain = SectorChain::default();
        for transpose in [false, true] {
            for left in [false, true] {
                for up in [false, true] {
                    let map = |x, y, mask| {
                        let a = if left { mask - x } else { x };
                        let b = if up { mask - y } else { y };
                        if transpose { (b, a) } else { (a, b) }
                    };
                    assert!(chain.plan(map(5, 4, 31), map(13, 17, 31)));
                    let expected = [
                        (2, 2),
                        (2, 3),
                        (2, 4),
                        (2, 5),
                        (2, 6),
                        (3, 7),
                        (4, 8),
                        (5, 8),
                        (6, 8),
                    ]
                    .map(|(x, y)| map(x, y, 15));
                    assert_eq!(chain.inner, expected);
                    assert!(expected.into_iter().all(|p| chain.contains(p)));
                    assert!(!chain.contains(map(4, 7, 15)));
                }
            }
        }
    }
}

/// Two orders can share endpoints but require different path policies.
pub(super) struct RetainedRoute {
    cells: Vec<u32>,
    lane_assist: bool,
    traffic: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Corridor {
    floor: u8,
    speed: u16,
}

impl Battle {
    fn route_floor(&self, (x, y): Point, i: usize, mover: &MoverFacts) -> Option<(u8, u16)> {
        if !self.ground_surface_allows(i, mover.mode, mover.speed) {
            return None;
        }
        let Some(grid) = self.terrain_grid() else {
            return Some((self.ground_levels.get(i).copied().unwrap_or(0), 1000));
        };
        let c = &grid.cells()[i];
        if c.has_bridge()
            || c.ramp != 0
            || c.terrain_object
            || (c.wall && self.friendly_wall((x, y), mover))
        {
            return None;
        }
        let speed =
            grid.passable_speed(x, y, mover.speed, mover.infantry, false, mover.crush_walls);
        (speed > 0).then_some((c.z, speed))
    }

    /// Only take the direct sector route when each fine sector is connected,
    /// uniform, and admitted by both coarser levels. Split regions, mixed
    /// terrain or changes of deck need the unrestricted terrain search.
    pub(super) fn flat_corridor(
        &mut self,
        start: Point,
        goal: Point,
        mover: &MoverFacts,
    ) -> Option<Corridor> {
        let (floor, speed) = self.route_floor(start, self.cell_index(start.0, start.1)?, mover)?;
        if !self.ground_path.sectors.plan(start, goal) {
            return None;
        }
        for &(sx, sy) in &self.ground_path.sectors.inner {
            for y in 2 * sy..2 * sy + 2 {
                for x in 2 * sx..2 * sx + 2 {
                    let cell = self.cell_index(x, y)?;
                    if self.route_floor((x, y), cell, mover)? != (floor, speed) {
                        return None;
                    }
                }
            }
        }
        Some(Corridor { floor, speed })
    }

    pub(super) fn in_corridor(
        &self,
        lane: Corridor,
        (x, y): Point,
        i: usize,
        mover: &MoverFacts,
    ) -> bool {
        if self.ground_path.sectors.contains((x / 2, y / 2)) {
            return true;
        }
        // A reservation blocks a stride, but it is the registered position
        // which opens neighbouring sectors. A moving unit may still be
        // in the cell behind the reserved head.
        (!self.probing_pass() || self.probing_overtake())
            && self.near_corridor_object((x, y), mover)
            && self.route_floor((x, y), i, mover) == Some((lane.floor, lane.speed))
    }

    pub(super) fn near_corridor_object(&self, at: Point, mover: &MoverFacts) -> bool {
        let (x, y) = at;
        for &(dx, dy) in &NEIGH8 {
            let (u, v) = (x + dx, y + dy);
            let Some(cell) = self.cell_index(u, v) else {
                continue;
            };
            if self.touches_corridor(at, cell, (u, v), mover, true)
                || self.terrain_grid().is_some_and(|g| {
                    let tile = &g.cells()[cell];
                    tile.wall && !mover.crush_walls.permits(tile)
                })
                || self.borders_apron(cell, u, v)
            {
                return true;
            }
        }
        // A one-cell stride into the centre or two cells away can
        // originate in this ring. No unit-list scan is needed.
        for dx in -2i32..=2 {
            for dy in -2i32..=2 {
                if dx.abs().max(dy.abs()) == 1 {
                    continue;
                }
                let head = (x + dx, y + dy);
                if let Some(cell) = self.cell_index(head.0, head.1)
                    && self.touches_corridor(at, cell, head, mover, false)
                {
                    return true;
                }
            }
        }
        false
    }

    fn touches_corridor(
        &self,
        at: Point,
        cell: usize,
        head: Point,
        mover: &MoverFacts,
        adjacent: bool,
    ) -> bool {
        let Some(mark) = self.layer_mark(cell, mover.mode).checked_sub(1) else {
            return false;
        };
        let ui = mark as usize;
        let near = |index: usize| {
            let Some(&unit) = self.units.get(index) else {
                return false;
            };
            if unit.hp <= 0 {
                return false;
            }
            if self.agents[index].move_cooldown == 0 || unit.kind == crate::battle::KIND_BASE {
                return adjacent;
            }
            // Walkers update adjacency on arrival. Passing the halfway
            // point of a stride does not yet transfer that registration.
            let pos = if self.is_walking_infantry(index) {
                let m = &self.agents[index].motion;
                (i32::from(m.from_x), i32::from(m.from_y))
            } else if matches!(self.column_probe, Some(Probe::Move(ui)) if index > ui)
                && let Some(pos) = self.pending_drive_cell(index)
            {
                pos
            } else {
                let ([px, py, _], _) = self.surface_position_at(index);
                ((px + 128).div_euclid(256), (py + 128).div_euclid(256))
            };
            let (dx, dy) = (pos.0 - at.0, pos.1 - at.1);
            dx.abs().max(dy.abs()) == 1
        };
        near(ui)
            || self
                .occ_covered
                .get(&cell)
                .is_some_and(|&mark| mark > 0 && near(mark as usize - 1))
            || (self.mark_is_living_infantry(mark + 1)
                && self.occ_subs.sub_slots(head.0, head.1).is_some_and(|sub| {
                    sub.slots().iter().any(|&id| {
                        id != 0
                            && id != self.units[ui].id
                            && self.index_of(id).is_some_and(|other| {
                                let unit = self.units[other];
                                (unit.x, unit.y) == head && near(other)
                            })
                    })
                }))
    }

    /// A walkable apron is part of the structure for sector expansion.
    /// Its west neighbour always carries the solid footprint, so this
    /// lookup is local even on a map with many production buildings.
    fn borders_apron(&self, cell: usize, x: i32, y: i32) -> bool {
        if self.factory_aprons.is_empty() || x <= 0 {
            return false;
        }
        let Some(index) = self.occ[cell - 1].checked_sub(1) else {
            return false;
        };
        let u = &self.units[index as usize];
        u.kind == crate::battle::KIND_BASE && self.is_factory_apron_cell(u.id, x, y)
    }

    // Ordinary skirmish drives include both trips to resources and returns
    // to a refinery. Keep scripted movement and facility entry independent.
    fn uses_miner_lane_assist(&self, mover: &MoverFacts) -> bool {
        if !self.miner_lane_assist() || self.campaign || mover.infantry || mover.facility != 0 {
            return false;
        }
        let Some(i) = self.index_of(mover.id) else {
            return false;
        };
        let a = &self.agents[i];
        a.worker
            && self.is_ground_drive(i)
            && matches!(a.order, crate::battle::Order::Move { .. })
            && a.maneuver == crate::battle::maneuvers::Maneuver::None
            && !a.path_outside
            && !a.body.is_some_and(|body| body.scripted)
            && a.factory_producer.is_none()
            && a.facility_ingress.is_none()
            && a.garrison_target.is_none()
            && a.engineer_target.is_none()
    }

    /// Try the finest sector chain itself before searching around live units.
    /// Keep only monotone, minimum-stride walks entirely on the certified floor.
    pub(super) fn direct_walk(
        &mut self,
        start: Point,
        goal: Point,
        mover: &MoverFacts,
        lane: Corridor,
    ) -> Option<Point> {
        mover.walker?;
        if mover.mode != crate::battle::MOBILITY_LAND
            || mover.speed != super::SpeedClass::Foot
            || mover.facility != 0
            || mover.deck_goal
            || mover.lone
            || mover.breach != 0
            || mover.through != 0
            || mover.limit != u32::MAX
            || self.column_probe.is_some()
        {
            return None;
        }
        let ui = self.index_of(mover.id)?;
        let agent = &self.agents[ui];
        if agent.maneuver != crate::battle::maneuvers::Maneuver::WalkMove
            || agent.body.is_some_and(|body| body.scripted)
            || !agent.way.group_walk
            || !self.follows_order(ui)
            || agent.way.goal != Some(goal)
            || (self.units[ui].x, self.units[ui].y) != start
        {
            return None;
        }
        let grid = self.terrain_grid()?;
        if i32::from(grid.width()) != self.width || i32::from(grid.height()) != self.height {
            return None;
        }
        let (dx, dy) = (goal.0 - start.0, goal.1 - start.1);
        if dx == 0 || dy == 0 || dx.abs() == dy.abs() {
            return None;
        }
        let sectors = &mut self.ground_path.sectors;
        if !refine(&sectors.inner, &mut sectors.walk, start, goal)
            || sectors.walk.len() != 1 + dx.abs().max(dy.abs()) as usize
        {
            return None;
        }

        // Check the same edges, occupation and infantry spots as the search.
        // A planned gate crossing can require waiting; leave it to the search.
        let mut from = self.cell_index(start.0, start.1)?;
        let mut prev = start;
        for i in 1..self.ground_path.sectors.walk.len() {
            let at = self.ground_path.sectors.walk[i];
            if (at.0 - prev.0) * dx < 0 || (at.1 - prev.1) * dy < 0 {
                return None;
            }
            let cell = self.cell_index(at.0, at.1)?;
            let mark = self.deck_mark(cell, false);
            if (mark != 0 && !self.mark_is_living_infantry(mark))
                || self.ground_edge_with_cost(from, cell, at, false, mover)
                    != Some((false, super::terrain_cost(lane.speed)))
            {
                return None;
            }
            from = cell;
            prev = at;
        }
        // Publish only the complete path. Each reservation rechecks its next edge.
        let cells = self
            .ground_path
            .sectors
            .walk
            .iter()
            .rev()
            .map(|&(x, y)| (y * self.width + x) as u32)
            .collect();
        self.ground_path.discard_detour(mover.id);
        self.ground_path.routes.insert(
            mover.id,
            RetainedRoute {
                cells,
                lane_assist: false,
                traffic: false,
            },
        );
        self.retained_ground_step(start, goal, mover)
    }

    /// Walk the parent chain once. Store the destination first so a
    /// successful reservation consumes one cell without shifting the tail.
    pub(super) fn retain_ground_route(
        &mut self,
        start: usize,
        end: usize,
        dual: bool,
        mover: &MoverFacts,
    ) -> Option<Point> {
        let mut node = end;
        let mut route = Vec::new();
        loop {
            let cell = if dual { unpack_deck(node).0 } else { node };
            route.push(cell as u32);
            if node == start {
                break;
            }
            let parent = if dual {
                self.ground_path.parent[node]
            } else {
                self.bfs_parent[node]
            };
            node = usize::try_from(parent).ok()?;
        }
        // Moving peers are traversable in the broad search. A replacement
        // edge still needs an actual opening before it can shorten a turn.
        let traffic = self.probing_ground_traffic();
        let probe = self.column_probe;
        if traffic {
            self.column_probe = None;
        }
        self.straighten_ground_route(&mut route, mover);
        let lane_assist = self.uses_miner_lane_assist(mover);
        self.shortcut_ground_route(&mut route, mover, lane_assist);
        self.column_probe = probe;
        let at = self.cell_xy(*route.last()? as usize);
        let goal = self.cell_xy(*route.first()? as usize);
        self.ground_path.discard_detour(mover.id);
        self.ground_path.routes.insert(
            mover.id,
            RetainedRoute {
                cells: route,
                lane_assist,
                traffic,
            },
        );
        self.retained_ground_step(at, goal, mover)
    }

    pub(super) fn retained_ground_step(
        &mut self,
        start: Point,
        goal: Point,
        mover: &MoverFacts,
    ) -> Option<Point> {
        let retained = self.ground_path.routes.get(&mover.id)?;
        if retained.lane_assist != self.uses_miner_lane_assist(mover) {
            self.ground_path.routes.remove(&mover.id);
            return None;
        }
        let route = &retained.cells;
        let mut back = route.iter().rev().map(|&v| v as usize);
        let from = back.next()?;
        let first = back.next()?;
        if self.cell_xy(from) != start
            || self.cell_xy(route[0] as usize) != goal
            || self.unit_on_bridge(mover.id)
            || self.ground_edge_arrive(from, first, false, mover) != Some(false)
        {
            self.ground_path.routes.remove(&mover.id);
            return None;
        }
        let at = self.cell_xy(first);
        self.ground_path.last_arrive_bridge = false;
        if !mover.infantry
            && let Some(second) = back.next()
        {
            let next = self.cell_xy(second);
            self.ground_path.next_floor = Some(next);
            let a = (at.0 - start.0, at.1 - start.1);
            let b = (next.0 - at.0, next.1 - at.1);
            if a != b
                && a.0 * b.0 + a.1 * b.1 >= 0
                && self.drive_floor_joins(from, first, a)
                && self.drive_floor_joins(first, second, b)
                && self.ground_edge_arrive(first, second, false, mover) == Some(false)
            {
                self.ground_path.following = Some(next);
            }
        }
        Some(at)
    }

    pub(super) fn probing_ground_traffic(&self) -> bool {
        matches!(self.column_probe, Some(Probe::Move(ui)) if self.fixed_ground_drive(ui))
    }

    pub(in crate::battle) fn has_traffic_route(&self, id: u32) -> bool {
        self.ground_path.routes.get(&id).is_some_and(|r| r.traffic)
    }

    pub(in crate::battle) fn traffic_step_to(&self, id: u32, cell: usize) -> bool {
        self.ground_path.routes.get(&id).is_some_and(|route| {
            route.traffic && route.cells.iter().rev().nth(1) == Some(&(cell as u32))
        })
    }

    pub(in crate::battle) fn stamp_traffic_routes(&self, mix: &mut impl FnMut(u32)) {
        for (&id, route) in &self.ground_path.routes {
            if route.traffic {
                mix(u32::MAX - 2);
                mix(id);
                mix(route.cells.len() as u32);
                for &cell in &route.cells {
                    mix(cell);
                }
            }
        }
    }

    /// At a blocked stride boundary, refine a clear line through the sector
    /// chain. Moving traffic participates in smoothing and may prevent the
    /// shortcut back onto the straight line. Keep the result across the wait.
    pub(in crate::battle) fn replan_traffic_handoff(
        &mut self,
        ui: usize,
        goal: Point,
        retry: bool,
    ) {
        let u = self.units[ui];
        let a = &self.agents[ui];
        // While the selected step stays blocked the rest of a retained
        // route can change. Recheck at the normal path interval without
        // extending the deadline for giving up on the traffic.
        let retry = retry
            || a.way.traffic_until.is_some_and(|until| {
                let waited = self
                    .blockage_path_delay
                    .max(1)
                    .saturating_sub(until.get().saturating_sub(self.tick));
                waited > 0
                    && waited.is_multiple_of(self.path_delay.max(1))
                    && self.has_traffic_route(u.id)
            });
        if self.tick == 0
            || (!retry && a.motion.track.handoff_tick != self.tick)
            || !self.fixed_ground_drive(ui)
            || self.unit_on_bridge(u.id)
            || self.ground_path.terrain.is_none()
            || self.ground_path.detours.contains_key(&u.id)
            || !matches!(a.order, Order::Move { x, y } if (x, y) == goal)
        {
            return;
        }
        let start = (u.x, u.y);
        let mover = self.ground_mover_at(u.id, a.mobility, Some(ui));
        let Some(corridor) = self.flat_corridor(start, goal, &mover) else {
            return;
        };
        // A retry needs a fresh route even when all cells of the direct
        // line still fit inside the sector chain.
        let direct = Sectors::new(start, goal, 1);
        if !retry
            && (1..direct.length).all(|step| {
                let (x, y) = direct.at(step);
                self.ground_path.sectors.contains((x / 2, y / 2))
            })
        {
            return;
        }
        self.column_probe = Some(Probe::Move(ui));
        self.ground_path.begin_facts(self.cell_count(), true);
        if retry || self.ground_clear_line(start, goal, &mover).is_some() {
            self.ground_astar_step(start, goal, &mover, false, Some(corridor));
        }
        self.column_probe = None;
    }

    pub(in crate::battle) fn consume_ground_step(&mut self, ui: usize) {
        let u = self.units[ui];
        let reserved = self.cell_index(u.x, u.y).map(|i| i as u32);
        if let Some(retained) = self.ground_path.routes.get_mut(&u.id) {
            let route = &mut retained.cells;
            route.pop();
            if route.len() <= 1 || route.last().copied() != reserved {
                self.ground_path.routes.remove(&u.id);
            }
        }
    }
}

#[cfg(test)]
mod adjacency_tests {
    use super::Battle;
    use crate::battle::motion::loco::LocomotorKind;
    use crate::battle::{KIND_INFANTRY, MOBILITY_LAND, SIDE_PLAYER, Unit, UnitSpec};
    use alloc::vec;

    #[test]
    fn minimum_walk_rechecks_occupied_edges_and_keeps_the_search_fallback() {
        use crate::battle::KIND_TANK;
        use crate::map::terrain::Grid;

        let start = (2, 2);
        let goal = (12, 10);
        let walker = Unit {
            id: 1,
            side: SIDE_PLAYER,
            kind: KIND_INFANTRY,
            hp: 100,
            x: start.0,
            y: start.1,
        };
        for blocked in [false, true] {
            let mut units = vec![walker, Unit { id: 2, ..walker }];
            if blocked {
                units.push(Unit {
                    id: 3,
                    x: 7,
                    y: 7,
                    kind: KIND_TANK,
                    ..walker
                });
            }
            let mut b = Battle::new(16, 16, units, vec![false; 256]);
            b.set_campaign(true);
            b.set_ground_move_ticks(14);
            let mut grid = Grid::default();
            grid.resize(16, 16);
            assert!(b.bind_terrain(grid));
            for id in [1, 2] {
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
            }
            b.seed_infantry_spots(&[(1, 2), (2, 3)]);
            if blocked {
                assert_eq!(b.order_move(&[3, 1, 2], goal.0, goal.1, false), 3);
                assert!(!b.agents[0].way.group_walk);
                assert!(!b.agents[1].way.group_walk);
            }
            assert_eq!(b.order_move(&[1, 1], goal.0, goal.1, false), 1);
            assert!(!b.agents[0].way.group_walk);
            assert_eq!(b.order_move(&[1, 2], goal.0, goal.1, false), 2);
            assert!(b.agents[0].way.group_walk);
            assert!(b.agents[1].way.group_walk);
            b.ensure_occupancy();
            let mover = b.ground_mover_facts(1, MOBILITY_LAND);
            let lane = b.flat_corridor(start, goal, &mover).unwrap();
            b.ground_path.begin_facts(b.cell_count(), true);
            let stamp = b.sync_stamp();
            let step = b.direct_walk(start, goal, &mover, lane);
            assert_eq!(b.sync_stamp(), stamp);
            if blocked {
                assert_eq!(step, None);
                assert!(!b.ground_path.routes.contains_key(&1));
                assert!(b.ground_step(start, goal, 1).is_some());
            } else {
                assert_eq!(step, Some((3, 3)));
                let route = &b.ground_path.routes[&1].cells;
                assert_eq!(route.len(), 11);
                assert_eq!(b.cell_xy(route[0] as usize), goal);
                assert_eq!(b.ground_step(start, goal, 1), step);
                // A new solo order can have exactly the same destination.
                assert!(b.ground_path.routes.contains_key(&1));
                assert_eq!(b.order_move(&[1], goal.0, goal.1, false), 1);
                assert!(!b.agents[0].way.group_walk);
                assert!(
                    !b.ground_path.routes.contains_key(&1),
                    "old formation route"
                );
                assert!(b.ground_step(start, goal, 1).is_some());
            }
        }
    }

    #[test]
    fn walkers_open_the_neighbours_of_their_last_landing_until_the_stride_finishes() {
        let walker = Unit {
            id: 1,
            side: SIDE_PLAYER,
            kind: KIND_INFANTRY,
            hp: 100,
            x: 4,
            y: 4,
        };
        let mut b = Battle::new(8, 8, vec![walker], vec![false; 64]);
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
        b.ensure_occupancy();
        assert!(b.is_walking_infantry(0));
        let mover = b.ground_mover_facts(1, MOBILITY_LAND);
        b.agents[0].motion.from_x = 4;
        b.agents[0].motion.from_y = 3;
        b.agents[0].move_cooldown = 1;
        assert!(b.near_corridor_object((4, 2), &mover));
        assert!(b.near_corridor_object((4, 4), &mover));
        assert!(!b.near_corridor_object((4, 5), &mover));
        b.agents[0].move_cooldown = 0;
        assert!(!b.near_corridor_object((4, 2), &mover));
        assert!(!b.near_corridor_object((4, 4), &mover));
        assert!(b.near_corridor_object((4, 5), &mover));
    }
}
