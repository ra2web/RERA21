//! Once a long march is in flight, let a helper investigate one later
//! marcher in the same visit pass. The normal visit order owns all choices.
//! A result is usable only if every observation is still true at that visit.
use super::{
    Battle, BinaryHeap, CELL_COST, MoverFacts, NEIGH8, Open, Order, Vec, floor, pack_deck,
    remaining_cost, unpack_deck,
};
use core::mem::{swap, take};

type Point = (i32, i32);
pub(super) const PAIR_AT: usize = 1024;
const LOOKAHEAD: usize = 128;
const MAX_RECORDS: usize = 16 * 1024;

#[derive(Default)]
pub(super) struct Batch {
    active: bool,
    next: Option<Query>,
    draft: Draft,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Query {
    ui: usize,
    start: Point,
    goal: Point,
    mover: MoverFacts,
    gated: bool,
    generation: u32,
    walls: u64,
}

impl Batch {
    pub(super) fn invalidate(&mut self) {
        self.next = None;
    }
}

impl Battle {
    pub(in crate::battle) fn begin_march_batch(&mut self) {
        self.ground_path.batch.active = self.ground_path.terrain.is_some()
            && self.cell_count() >= super::SEALED_MAP_CELLS
            && rera21_parallel::split_roster(2 * PAIR_AT);
    }

    pub(in crate::battle) fn end_march_batch(&mut self) {
        self.ground_path.batch.active = false;
        self.ground_path.batch.invalidate();
    }

    fn march_query(
        &self,
        ui: usize,
        start: Point,
        goal: Point,
        mover: MoverFacts,
    ) -> Option<Query> {
        if !self.march_order(start, goal, &mover) {
            return None;
        }
        Some(Query {
            ui,
            start,
            goal,
            mover,
            gated: self.path_playable_gate,
            generation: self.terrain_grid()?.generation(),
            walls: self.flow.wall_revision,
        })
    }

    fn later_march(&self, ui: usize) -> Option<Query> {
        let u = self.units[ui];
        let a = &self.agents[ui];
        let Order::Move { x, y } = a.order else {
            return None;
        };
        let start = (u.x, u.y);
        let goal = (x, y);
        let dx = x.abs_diff(u.x);
        let dy = y.abs_diff(u.y);
        if dx.max(dy) < 48
            || dx == dy
            || dx.min(dy) == 0
            || u.hp <= 0
            || a.walk_visited
            || a.move_cooldown != 0
            || (self.tick != 0 && a.motion.walk_arrival == self.tick)
            || self.ground_path.detours.contains_key(&u.id)
            || self.ground_path.routes.contains_key(&u.id)
            || !self.is_walking_infantry(ui)
            || self.unit_on_bridge(u.id)
            || self.offline_at(ui)
            || self.chrono_frozen(ui)
            || self.needs_deck(ui, goal)
            || !self.in_bounds(u.x, u.y)
        {
            return None;
        }
        let mut mover = self.ground_mover_at(u.id, a.mobility, Some(ui));
        mover.strict_goal |= self.follows_order(ui);
        let query = self.march_query(ui, start, goal, mover)?;
        self.ground_cell_ok_at(self.cell_index(x, y)?, false, &mover)
            .then_some(query)
    }

    pub(super) fn pair_march(
        &mut self,
        start: Point,
        goal: Point,
        mover: &MoverFacts,
        best_h: &mut u32,
        best_node: &mut usize,
    ) -> usize {
        if !self.ground_path.batch.active || self.ground_path.heap.is_empty() {
            return 0;
        }
        let Some(ui) = self.index_of(mover.id) else {
            return 0;
        };
        if self.ground_path.batch.next.is_some_and(|q| q.ui > ui)
            || self.march_query(ui, start, goal, *mover).is_none()
        {
            return 0;
        }
        // Direct walking orders and general movement have separate visit passes.
        let walking =
            |i: usize| self.agents[i].maneuver == crate::battle::maneuvers::Maneuver::WalkMove;
        let pass = walking(ui);
        let Some(next) = (ui + 1..self.units.len())
            .take(LOOKAHEAD)
            .filter(|&i| walking(i) == pass)
            .find_map(|i| self.later_march(i))
        else {
            return 0;
        };

        // Only detach the live frontier. The grid, units and reservations are
        // immutable for both searches and remain in place.
        let mut live = Live::default();
        live.exchange(&mut self.ground_path);
        let mut draft = take(&mut self.ground_path.batch.draft);
        let field = &*self;
        let (steps, reached) = rera21_parallel::join(
            2 * PAIR_AT,
            || advance(field, &mut live, goal, mover, best_h, best_node).0,
            || draft.search(field, &next),
        );
        live.exchange(&mut self.ground_path);
        self.ground_path.batch.draft = draft;
        self.ground_path.batch.next = reached.then_some(next);
        steps
    }

    pub(super) fn accept_march(
        &mut self,
        start: Point,
        goal: Point,
        mover: &MoverFacts,
    ) -> Option<usize> {
        let expected = self.ground_path.batch.next?;
        if expected.mover.id != mover.id {
            return None;
        }
        self.ground_path.batch.next = None;
        if self.march_query(self.index_of(mover.id)?, start, goal, *mover)? != expected {
            return None;
        }
        // An earlier unit can vacate a cheaper alternative even when the
        // entire chosen path is clear. Include every rejected destination.
        let draft = &self.ground_path.batch.draft;
        for read in draft.records.iter().skip(1) {
            let cell = read.cell as usize;
            if self.ground_cell_probe(cell, self.cell_xy(cell), false, mover)
                != (read.g != 0, read.cost)
            {
                return None;
            }
        }
        let end = self.cell_index(goal.0, goal.1)?;
        let path = &mut self.ground_path;
        let mut cell = end;
        loop {
            let node = pack_deck(cell, false);
            let read = path.batch.draft.record(cell)?;
            path.g[node] = read.g;
            path.parent[node] = read.parent;
            path.seen[node] = path.stamp;
            if read.parent < 0 {
                break;
            }
            path.fact_cost[node] = read.cost;
            cell = unpack_deck(read.parent as usize).0;
        }
        Some(path.batch.draft.expanded)
    }
}

/// Walking on a level sector has a single destination node per cell. All
/// three storage views below use this one relaxation and priority order.
pub(super) trait Frontier {
    fn score(&self, node: usize) -> Option<(u32, u32)>;
    fn store(&mut self, node: usize, parent: i32, g: u32, cost: u32);
    fn heap(&mut self) -> &mut BinaryHeap<Open>;
    fn levels(&mut self) -> &mut floor::Sectors;
    fn full(&self, _steps: usize) -> bool {
        false
    }
    fn cost_overflow(&mut self) {}
}

pub(super) trait Lane {
    fn field(&self) -> &Battle;
    fn labels(&mut self) -> &mut impl Frontier;
    fn probe(&mut self, cell: usize, xy: Point, mover: &MoverFacts) -> (bool, u32);
}

impl Lane for Battle {
    fn field(&self) -> &Battle {
        self
    }
    fn labels(&mut self) -> &mut impl Frontier {
        &mut self.ground_path
    }
    fn probe(&mut self, cell: usize, xy: Point, mover: &MoverFacts) -> (bool, u32) {
        self.ground_fact_get_at(cell, xy, false, mover)
    }
}

struct Snapshot<'a, F>(&'a Battle, &'a mut F);

impl<F: Frontier> Lane for Snapshot<'_, F> {
    fn field(&self) -> &Battle {
        self.0
    }
    fn labels(&mut self) -> &mut impl Frontier {
        self.1
    }
    fn probe(&mut self, cell: usize, xy: Point, mover: &MoverFacts) -> (bool, u32) {
        self.0.ground_cell_probe(cell, xy, false, mover)
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub(super) fn expand_level(
    lane: &mut impl Lane,
    mover: &MoverFacts,
    goal: Point,
    (cx, cy): Point,
    cur: usize,
    g: u32,
    best_h: &mut u32,
    best_node: &mut usize,
) {
    let passing = lane.field().probing_pass() && !lane.field().probing_overtake();
    for (direction, &(ox, oy)) in NEIGH8.iter().enumerate() {
        let xy = (cx + ox, cy + oy);
        let Some(ni) = lane.field().cell_index(xy.0, xy.1) else {
            continue;
        };
        let node = pack_deck(ni, false);
        let bias = direction as u32 + 1;
        let (ng, cost) = if let Some((old, cost)) = lane.labels().score(node) {
            if old <= g {
                continue;
            }
            let candidate = g.saturating_add(cost + bias);
            if candidate >= old {
                continue;
            }
            (candidate, cost)
        } else {
            let (open, cost) = lane.probe(ni, xy, mover);
            if !open {
                lane.labels().store(node, -1, 0, cost);
                continue;
            }
            let Some(ng) = g.checked_add(cost + bias) else {
                // The live search can retry through a cheaper incoming edge.
                // A draft without this observation cannot be published.
                lane.labels().cost_overflow();
                continue;
            };
            (ng, cost)
        };
        let h = if passing {
            xy.0.abs_diff(goal.0)
                .max(xy.1.abs_diff(goal.1))
                .saturating_mul(CELL_COST)
        } else {
            remaining_cost(xy, goal)
        };
        if h < *best_h {
            *best_h = h;
            *best_node = node;
        }
        let labels = lane.labels();
        labels.store(node, cur as i32, ng, cost);
        labels
            .heap()
            .push(Open::new(ng.saturating_add(h), ng, node as u32));
    }
}

/// Leave the first detailed edge, goal, or cost limit on the live heap for
/// the ordinary loop. The helper cannot publish a partial route.
fn advance(
    field: &Battle,
    labels: &mut impl Frontier,
    goal: Point,
    mover: &MoverFacts,
    best_h: &mut u32,
    best_node: &mut usize,
) -> (usize, bool) {
    let grid = field.terrain_grid().expect("bound ground search");
    let mut steps = 0;
    while let Some(open) = labels.heap().peek().copied() {
        let (g, node) = open.cost_and_node();
        let (cell, deck) = unpack_deck(node);
        if deck || open.total() > mover.limit || labels.full(steps) {
            break;
        }
        if labels.score(node).is_none_or(|s| s.0 != g) {
            labels.heap().pop();
            continue;
        }
        let xy = field.cell_xy(cell);
        if xy == goal {
            return (steps, true);
        }
        if !labels.levels().level(grid, xy.0, xy.1) {
            break;
        }
        labels.heap().pop();
        steps += 1;
        expand_level(
            &mut Snapshot(field, labels),
            mover,
            goal,
            xy,
            node,
            g,
            best_h,
            best_node,
        );
    }
    (steps, false)
}

#[derive(Default)]
struct Live {
    heap: BinaryHeap<Open>,
    seen: Vec<u32>,
    stamp: u32,
    g: Vec<u32>,
    parent: Vec<i32>,
    fact_cost: Vec<u32>,
    floors: floor::Sectors,
}

impl Live {
    fn exchange(&mut self, path: &mut super::Scratch) {
        swap(&mut self.heap, &mut path.heap);
        swap(&mut self.seen, &mut path.seen);
        swap(&mut self.stamp, &mut path.stamp);
        swap(&mut self.g, &mut path.g);
        swap(&mut self.parent, &mut path.parent);
        swap(&mut self.fact_cost, &mut path.fact_cost);
        swap(&mut self.floors, &mut path.floors);
    }
}

macro_rules! dense {
    ($state:ty) => {
        impl Frontier for $state {
            #[inline]
            fn score(&self, node: usize) -> Option<(u32, u32)> {
                (self.seen[node] == self.stamp).then(|| (self.g[node], self.fact_cost[node]))
            }
            #[inline]
            fn store(&mut self, node: usize, parent: i32, g: u32, cost: u32) {
                self.seen[node] = self.stamp;
                // Rejected destinations have no incoming edge. As in the
                // detailed search, only a successful relaxation writes it.
                if parent >= 0 {
                    self.parent[node] = parent;
                }
                self.g[node] = g;
                self.fact_cost[node] = cost;
            }
            fn heap(&mut self) -> &mut BinaryHeap<Open> {
                &mut self.heap
            }
            fn levels(&mut self) -> &mut floor::Sectors {
                &mut self.floors
            }
        }
    };
}
dense!(super::Scratch);
dense!(Live);

/// One narrow offset per map cell. Scores, parents and observations are
/// allocated only for visited cells and reused across successive visits.
#[derive(Default)]
struct Draft {
    heap: BinaryHeap<Open>,
    floors: floor::Sectors,
    slots: Vec<u16>,
    records: Vec<Record>,
    expanded: usize,
    incomplete: bool,
}

struct Record {
    cell: u32,
    parent: i32,
    g: u32,
    cost: u32,
}

impl Draft {
    fn record(&self, cell: usize) -> Option<&Record> {
        self.records.get(self.slots[cell].checked_sub(1)? as usize)
    }

    fn search(&mut self, field: &Battle, query: &Query) -> bool {
        for record in self.records.drain(..) {
            self.slots[record.cell as usize] = 0;
        }
        self.slots.resize(field.cell_count(), 0);
        self.incomplete = false;
        self.heap.clear();
        self.floors.clear();
        let cell = field
            .cell_index(query.start.0, query.start.1)
            .expect("validated start");
        let node = pack_deck(cell, false);
        let mut best_h = remaining_cost(query.start, query.goal);
        let mut best = node;
        self.store(node, -1, 0, 0);
        self.heap.push(Open::new(best_h, 0, node as u32));
        let (steps, found) = advance(
            field,
            self,
            query.goal,
            &query.mover,
            &mut best_h,
            &mut best,
        );
        self.expanded = steps;
        found
    }
}

impl Frontier for Draft {
    fn score(&self, node: usize) -> Option<(u32, u32)> {
        self.record(unpack_deck(node).0).map(|r| (r.g, r.cost))
    }

    fn store(&mut self, node: usize, parent: i32, g: u32, cost: u32) {
        let cell = unpack_deck(node).0;
        let slot = &mut self.slots[cell];
        if *slot == 0 {
            self.records.push(Record {
                cell: cell as u32,
                parent,
                g,
                cost,
            });
            *slot = self.records.len() as u16;
        } else {
            let record = &mut self.records[*slot as usize - 1];
            record.g = g;
            record.parent = parent;
        }
    }

    fn heap(&mut self) -> &mut BinaryHeap<Open> {
        &mut self.heap
    }
    fn levels(&mut self) -> &mut floor::Sectors {
        &mut self.floors
    }
    fn full(&self, steps: usize) -> bool {
        self.incomplete || steps >= MAX_RECORDS || self.records.len() > MAX_RECORDS - NEIGH8.len()
    }
    fn cost_overflow(&mut self) {
        self.incomplete = true;
    }
}

#[cfg(test)]
mod tests;
