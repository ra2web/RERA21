//! Where an order leads when its cell cannot be reached.
//!
//! The ground that is connected for a movement class forms a zone. Structures
//! and other units never divide it. A cell in the unit's own zone is accepted
//! as it is. For any other cell the unit takes the nearest free cell of its
//! own zone at the level of the order. Without such a cell there is no order.
//!
//! A hostile structure is no wall for an armed unit that follows an order of
//! the player. If the best way crosses one, the unit destroys it and moves on.
//! The ways are compared as if the unit were alone on the map, so traffic at a
//! gap never causes an attack.
use super::{
    Battle, CELL_COST, IslandKey, MOBILITY_FLY, MOBILITY_WATER, MoverFacts, Order, TerrainGrid,
    WallPass, remaining_cost, terrain_cost, unpack_deck,
};
use crate::battle::{
    ExplicitFire, KIND_BASE,
    maneuvers::{BreachResume, Maneuver},
    motion::loco::LocomotorKind,
};
use alloc::vec::Vec;
use allowance::Allowance;

mod allowance;

type Cell = (i32, i32);

/// Steps until a unit that found no way through a queue looks again.
const QUEUE_STEPS: u32 = 15;

/// Speed in thousandths that prices one cell of a hostile structure at twenty
/// cells of open ground, and a little more, so that an equal way around wins.
const BREACH_SPEED: u16 = 49;

/// Units of one class in one zone get the same answer for one order.
#[derive(Clone, Copy, PartialEq, Eq)]
struct GoalClass {
    mode: u8,
    key: IslandKey<WallPass>,
    zone: u16,
}

#[derive(Default)]
pub(in crate::battle) struct GoalSearch {
    found: Vec<(GoalClass, Option<Cell>)>,
}

/// Hostile structure on the way of a unit.
#[derive(Clone, Copy, Debug)]
pub(super) struct Contact {
    pub(super) id: u32,
    /// Where the way meets the structure.
    pub(super) cell: Cell,
    /// Cost of the best known way to that cell.
    cost: u32,
    /// Cost of the way from there to the goal.
    rest: u32,
}

impl Contact {
    /// A unit makes no long detour to the far side of the structure because
    /// others stand in front of it. It queues.
    pub(super) fn limit(&self) -> u32 {
        self.cost.saturating_add(terrain_cost(BREACH_SPEED))
    }
}

/// A move that the player ordered.
#[derive(Clone, Debug, Default)]
pub(in crate::battle) struct Way {
    pub(super) goal: Option<Cell>,
    /// A stalled vehicle may be followed only until this deadline. A new
    /// order or a successful step starts a fresh wait.
    pub(in crate::battle) traffic_until: Option<core::num::NonZeroU32>,
    /// First edge of a two-cell arrival while the chassis is pivoting.
    pub(in crate::battle) arrival_turn: Option<(i8, i8)>,
    /// The move specifies the top road of a span, not its underpass.
    pub(in crate::battle) road: bool,
    /// Group membership at order admission, independent of later selection changes.
    pub(in crate::battle) group_walk: bool,
    allowance: Allowance,
    /// Revision of the structures and place of the unit at the latest look at
    /// the way.
    checked: Option<(u64, Cell)>,
    /// What the unit has to destroy first.
    obstacle: Option<Contact>,
    /// Place of a unit in the queue that has found no step, and the step of its
    /// next search.
    queued: Option<(Cell, u32)>,
}

impl MoverFacts {
    /// The same mover with the choice among all structures.
    pub(super) fn any_breach(&self) -> Self {
        Self {
            through: 0,
            ..*self
        }
    }

    fn zone_key(&self) -> IslandKey<WallPass> {
        IslandKey {
            speed: self.speed,
            infantry: self.infantry,
            crush_walls: self.zone_walls,
        }
    }
}

impl Battle {
    /// The zone that `ui` shares with the cell, in the plane left active.
    /// A surface click cannot be satisfied by a path below the road.
    /// Targets and transit checks may still use either level.
    fn shared_zone(
        &mut self,
        ui: usize,
        (x, y): Cell,
        key: IslandKey<WallPass>,
        surface_order: bool,
    ) -> Option<(u16, bool)> {
        let u = self.units[ui];
        let on_bridge = self.unit_on_bridge(u.id);
        let mode = self.agents[ui].mobility;
        let road = mode == MOBILITY_WATER
            || self.is_hovercraft(ui)
            || (surface_order && mode == crate::battle::MOBILITY_LAND);
        let grid = self.ground_path.terrain.as_ref()?;
        let road = road && grid.get(x, y)?.is_high_bridge();
        let width = grid.width();
        let plane = self.ground_path.islands.islands_for(grid, key);
        let zone = TerrainGrid::island_at(plane, width, u.x, u.y, on_bridge)?;
        let joins = |deck| TerrainGrid::island_at(plane, width, x, y, deck) == Some(zone);
        Some((zone, joins(true) || (!road && joins(false))))
    }

    /// Zone of the unit if the goal lies in it. The slots of a group stay there.
    pub(in crate::battle) fn goal_zone(&mut self, ui: usize, goal: Cell) -> Option<u16> {
        let mover = self.ground_mover_at(self.units[ui].id, self.agents[ui].mobility, Some(ui));
        self.shared_zone(ui, goal, mover.zone_key(), false)
            .and_then(|(zone, joined)| joined.then_some(zone))
    }

    /// Whether a slot belongs to the zone of the last [`Self::goal_zone`].
    pub(in crate::battle) fn slot_in_zone(&self, (x, y): Cell, deck: bool, zone: u16) -> bool {
        self.terrain_grid().is_none_or(|grid| {
            let plane = self.ground_path.islands.active();
            TerrainGrid::island_at(plane, grid.width(), x, y, deck) == Some(zone)
        })
    }

    /// The cell that an order to `goal` sends the unit to.
    pub(in crate::battle) fn reachable_goal(
        &mut self,
        ui: usize,
        goal: Cell,
        search: &mut GoalSearch,
        surface_order: bool,
    ) -> Option<Cell> {
        let Some((mover, zone)) = self.zone_apart_from(ui, goal, surface_order) else {
            return Some(goal);
        };
        let class = GoalClass {
            mode: mover.mode,
            key: mover.zone_key(),
            zone,
        };
        if let Some(&(_, cell)) = search.found.iter().find(|(key, _)| *key == class) {
            return cell;
        }
        // Orders arrive between steps, before the next tick increments the counter.
        let cell = self.nearest_in_zone(goal, &mover, zone, self.tick);
        search.found.push((class, cell));
        cell
    }

    /// Facts and zone of a unit that no way leads from to the cell. The plane
    /// of the zone stays active. Aircraft and teleporters go anywhere.
    fn zone_apart_from(
        &mut self,
        ui: usize,
        goal: Cell,
        surface_order: bool,
    ) -> Option<(MoverFacts, u16)> {
        let a = &self.agents[ui];
        if a.mobility == MOBILITY_FLY
            || a.motion.jet != 0
            || a.motion.kind == LocomotorKind::Chrono as u8
        {
            return None;
        }
        let mover = self.ground_mover_at(self.units[ui].id, a.mobility, Some(ui));
        let (zone, joined) = self.shared_zone(ui, goal, mover.zone_key(), surface_order)?;
        // Wall cells may be used in transit, but cannot be parking places.
        let wall = self.terrain_grid()?.get(goal.0, goal.1)?.wall;
        (!joined || wall).then_some((mover, zone))
    }

    /// The units that a move to the cell leads anywhere. The others keep their
    /// present work. A structure takes the cell as its rally point.
    pub fn units_with_a_way(&mut self, ids: &[u32], goal: (i32, i32)) -> Vec<u32> {
        let mut found = ids.to_vec();
        self.retain_units_with_a_way(&mut found, goal);
        found
    }

    pub(in crate::battle) fn retain_units_with_a_way(&mut self, ids: &mut Vec<u32>, goal: Cell) {
        let mut search = GoalSearch::default();
        ids.retain(|&id| {
            self.index_of(id).is_none_or(|ui| {
                self.units[ui].kind == KIND_BASE
                    || self.reachable_goal(ui, goal, &mut search, true).is_some()
            })
        });
    }

    fn nearest_in_zone(
        &mut self,
        goal: Cell,
        mover: &MoverFacts,
        zone: u16,
        frame: u32,
    ) -> Option<Cell> {
        self.ensure_occupancy();
        let grid = self.terrain_grid()?;
        let plane = self.ground_path.islands.active();
        let tile = grid.get(goal.0, goal.1)?;
        let level = tile.height(tile.is_high_bridge());
        self.nearby_ground_for(goal, mover, Some(level), 0, frame, |cell, x, y| {
            let deck = grid.cells()[cell].has_bridge();
            if !deck && grid.cells()[cell].wall {
                return None;
            }
            let upper = deck && self.high_deck_at(cell);
            let free = if upper {
                self.deck_mark(cell, true) == 0
            } else {
                self.layer_mark(cell, mover.mode) == 0
            };
            (free && TerrainGrid::island_at(plane, grid.width(), x, y, deck) == Some(zone))
                .then_some(deck)
        })
    }

    /// End an attack on a target that no cell of the unit's zone has in reach.
    /// The unit goes to the place nearest to the target and stays there.
    pub(in crate::battle) fn abandon_unreachable(&mut self, ui: usize, ti: usize) -> bool {
        let a = &self.agents[ui];
        if a.worker
            || a.retaliate
            || !self.player_controls_at(ui)
            || self.infantry_holds_ground_at(ui)
            || self.agents[ti].mobility == MOBILITY_FLY
        {
            return false;
        }
        let Some((_, weapon)) = self.tracked_weapon(ui, ti) else {
            return false;
        };
        let range = weapon.range_256;
        if range <= 0 || range / 256 >= self.width.max(self.height) {
            return false;
        }
        let t = self.units[ti];
        let Some((mover, zone)) = self.zone_apart_from(ui, (t.x, t.y), false) else {
            return false;
        };
        let (w, h) = self.footprint(t.id).map_or((1, 1), |f| (f.w, f.h));
        // Twice the distance in cells, so that the middle of an even
        // foundation is a whole number.
        let reach = i64::from(2 * range + (w + h) * 128).pow(2);
        let (cx, cy) = (2 * t.x + w - 1, 2 * t.y + h - 1);
        let span = (range + (w + h) * 64) / 256 + 1;
        let near = (cy / 2 - span..=cy / 2 + span)
            .flat_map(|y| (cx / 2 - span..=cx / 2 + span).map(move |x| (x, y)))
            .any(|(x, y)| {
                let square = |d: i32| i64::from(d * 256).pow(2);
                square(2 * x - cx) + square(2 * y - cy) <= reach
                    && [false, true]
                        .into_iter()
                        .any(|deck| self.slot_in_zone((x, y), deck, zone))
            });
        if near {
            return false;
        }
        // The attack visit runs inside the step, after its counter advanced.
        let goal = self.nearest_in_zone((t.x, t.y), &mover, zone, self.tick.saturating_sub(1));
        let agent = &mut self.agents[ui];
        agent.order = goal.map_or(Order::Idle, |(x, y)| Order::Move { x, y });
        agent.explicit_fire = None;
        agent.firing_goal = None;
        self.start_move_maneuver(ui, true);
        self.mark_way(ui, (t.x, t.y));
        true
    }

    /// Note the move to the cell that the player has just named. The same cell
    /// again is the same order.
    pub(in crate::battle) fn mark_way(&mut self, ui: usize, ordered: Cell) {
        let goal = match self.agents[ui].order {
            Order::Move { x, y } => Some((x, y)),
            _ => None,
        };
        let way = core::mem::take(&mut self.agents[ui].way);
        self.agents[ui].way = Way {
            goal,
            allowance: way.allowance.for_order(ordered),
            ..Way::default()
        };
        self.renew_way(ui);
    }

    /// Look at the way again, because the unit has left it for a while.
    pub(in crate::battle) fn renew_way(&mut self, ui: usize) {
        let tick = self.tick;
        let way = &mut self.agents[ui].way;
        way.arrival_turn = None;
        way.checked = None;
        way.obstacle = None;
        way.queued = None;
        way.allowance.resume(tick);
    }

    /// A ground order can include a worker driven by hand. A passenger,
    /// service approach or scripted repositioning has its own controller.
    pub(in crate::battle) fn directed_move(&self, ui: usize) -> bool {
        let a = &self.agents[ui];
        let id = self.units[ui].id;
        matches!(a.order, Order::Move { x, y } if a.way.goal == Some((x, y)))
            && self.player_controls_at(ui)
            && !a.path_outside
            && matches!(
                a.maneuver,
                Maneuver::None | Maneuver::WalkMove | Maneuver::Advance { .. }
            )
            && a.engineer_target.is_none()
            && a.garrison_target.is_none()
            && a.facility_ingress.is_none()
            && !self.entry_pending_unit(id)
            && !self.transport_pending_passenger(id)
    }

    /// Workers keep their own approach and never initiate a breach.
    pub(in crate::battle) fn follows_order(&self, ui: usize) -> bool {
        !self.agents[ui].worker && self.directed_move(ui)
    }

    /// Only a player's approach may interrupt its attack to clear a path.
    /// A guard, a retaliation and a scripted objective keep their own orders.
    pub(in crate::battle) fn pursuing_order(&self, ui: usize) -> bool {
        let a = &self.agents[ui];
        matches!(a.order, Order::Attack { .. } | Order::AttackGround { .. })
            && matches!(
                a.explicit_fire,
                Some(ExplicitFire::Player | ExplicitFire::Shared | ExplicitFire::Forced(_))
            )
            && a.maneuver == Maneuver::None
            && !a.retaliate
            && !a.worker
            && self.player_controls_at(ui)
    }

    /// Whether the unit destroys a hostile structure that closes its way. A
    /// weapon with a minimum range has to back off first, so its carrier
    /// needs a drive that looks for a firing place.
    pub(super) fn may_breach(&self, ui: usize) -> bool {
        (self.follows_order(ui) || self.pursuing_order(ui))
            && self.has_weapon(ui)
            && (self.is_ground_drive(ui)
                || self.is_ship_drive(ui)
                || self.agents[ui]
                    .ballistics
                    .iter()
                    .all(|gun| gun.minimum_256 == 0))
    }

    pub(in crate::battle) fn breaches(&self, ui: usize) -> bool {
        matches!(self.agents[ui].maneuver, Maneuver::Breach { .. })
    }

    /// The structure that the way of the present order is known to cross.
    pub(super) fn known_obstacle(&self, ui: usize) -> Option<Contact> {
        let way = &self.agents[ui].way;
        way.checked
            .filter(|&(revision, _)| revision == self.flow.wall_revision)
            .and(way.obstacle)
            .filter(|contact| self.index_of(contact.id).is_some())
    }

    pub(in crate::battle) fn waits_at_structure(&self, ui: usize) -> bool {
        self.known_obstacle(ui).is_some()
    }

    /// The unit has found a way of this cost to the obstacle.
    pub(super) fn approach_contact(&mut self, ui: usize, cost: u32) {
        if let Some(contact) = &mut self.agents[ui].way.obstacle {
            contact.cost = contact.cost.min(cost);
        }
    }

    /// Find out whether the best way to the goal crosses a hostile structure.
    /// The latest search went around all of them. Its route decides the matter
    /// if it is short enough. Otherwise compare the ways without traffic, so
    /// that a queue at a gap waits and does not shoot the wall down.
    pub(super) fn find_obstacle(
        &mut self,
        ui: usize,
        start: Cell,
        goal: Cell,
        routed: bool,
    ) -> Option<Contact> {
        let revision = self.flow.wall_revision;
        let way = &self.agents[ui].way;
        if let Some((checked, from)) = way.checked
            && checked == revision
            && (routed || from == start)
        {
            return None;
        }
        let limit = remaining_cost(start, goal) + terrain_cost(BREACH_SPEED) - CELL_COST;
        let short = routed
            && self
                .ground_path
                .route
                .is_some_and(|(_, cost)| cost <= limit);
        let found = if short {
            None
        } else {
            self.lone_obstacle(ui, start, goal)
        };
        self.agents[ui].way.checked = Some((revision, start));
        self.agents[ui].way.obstacle = found;
        found
    }

    /// The next step towards the obstacle, which is none while others stand
    /// between. The whole result is none if the way no longer leads there, or
    /// if the unit goes around from now on.
    /// A search in a queue covers the whole surroundings, so a unit that stays
    /// where it is repeats it only now and then.
    pub(super) fn queue_step(
        &mut self,
        ui: usize,
        mut contact: Contact,
        start: Cell,
        goal: Cell,
    ) -> Option<Option<Cell>> {
        let queued = self.agents[ui].way.queued;
        let stays = queued.is_some_and(|(place, _)| place == start);
        if stays && queued.is_some_and(|(_, next)| self.tick < next) {
            return Some(None);
        }
        let mut step = self.breach_step(ui, contact, start);
        if step.is_none() && self.ground_path.obstacle.is_none() && !stays {
            // The unit may be farther away than at the latest look. Do not
            // follow a part of a route before the cost from here is known.
            let now = self.lone_obstacle(ui, start, goal);
            self.agents[ui].way.obstacle = now;
            let known = core::mem::replace(&mut contact, now?);
            if contact.cost > known.cost || contact.id != known.id {
                step = self.breach_step(ui, contact, start);
            }
        }
        if self.ground_path.obstacle.is_some() {
            return Some(None);
        }
        let live = self.ground_path.route.filter(|_| step.is_some());
        let left = live.map_or(contact.cost, |(_, cost)| cost) + contact.rest;
        if self.leaves_queue(ui, contact.id, start, goal, (left, live.is_some())) {
            return None;
        }
        self.agents[ui].way.queued = step.is_none().then_some((start, self.tick + QUEUE_STEPS));
        Some(step)
    }

    /// Whether a way leads to the goal if the unit is alone on the map.
    /// `route` holds it afterwards. The other results of the latest search
    /// survive.
    fn lone_way(&mut self, ui: usize, start: Cell, goal: Cell, breach: u32) -> bool {
        let latest = (
            self.ground_path.following,
            self.ground_path.next_floor,
            self.ground_path.last_arrive_bridge,
        );
        let mover = MoverFacts {
            lone: true,
            strict_goal: true,
            deck_goal: self.needs_deck(ui, goal),
            breach,
            ..self.route_mover(ui)
        };
        let dual = self.ground_path.terrain.is_some();
        self.ground_path.begin_facts(self.cell_count(), dual);
        self.ground_path.route = None;
        self.ground_astar_step(start, goal, &mover, false, None);
        (
            self.ground_path.following,
            self.ground_path.next_floor,
            self.ground_path.last_arrive_bridge,
        ) = latest;
        self.ground_path.route.is_some()
    }

    /// First hostile structure on the best way of a unit that is alone on the
    /// map.
    fn lone_obstacle(&mut self, ui: usize, start: Cell, goal: Cell) -> Option<Contact> {
        let mover = self.route_mover(ui);
        self.lone_way(ui, start, goal, mover.breach);
        let dual = self.ground_path.terrain.is_some();
        let parents = if dual {
            &self.ground_path.parent
        } else {
            &self.bfs_parent
        };
        let (end, total) = self.ground_path.route?;
        let mut first = None;
        let mut node = end as i32;
        while node >= 0 && parents[node as usize] >= 0 {
            let at = node as usize;
            let (cell, deck) = if dual { unpack_deck(at) } else { (at, false) };
            if !deck && let Some(ti) = self.obstacle_at(cell, &mover) {
                let cost = self.ground_path.g[at];
                first = Some(Contact {
                    id: self.units[ti].id,
                    cell: self.cell_xy(cell),
                    cost,
                    rest: total - cost,
                });
            }
            node = parents[at];
        }
        first
    }

    /// Whether a structure holds the cell, and not a unit that can move on.
    pub(super) fn fixed_mark(&self, cell: usize, on_bridge: bool, mover: &MoverFacts) -> bool {
        let mark = if on_bridge && self.high_deck_at(cell) {
            self.deck_mark(cell, true)
        } else {
            self.layer_mark(cell, mover.mode)
        };
        mark.checked_sub(1)
            .and_then(|index| self.units.get(index as usize))
            .is_some_and(|holder| holder.kind == KIND_BASE)
    }

    /// Hostile structure that closes an otherwise passable ground cell.
    fn breach_target(&self, cell: usize, mover: &MoverFacts) -> Option<usize> {
        let ui = mover.breach.checked_sub(1)? as usize;
        let ti = self.layer_mark(cell, mover.mode).checked_sub(1)? as usize;
        let target = self.units.get(ti)?;
        (target.kind == KIND_BASE
            && target.hp > 0
            && (mover.through == 0 || mover.through as usize == ti + 1)
            && !self.is_bridge_hut(ti)
            && !self.declared_ally(ui, ti))
        .then_some(ti)
    }

    /// A cell that only a hostile structure closes counts as slow ground.
    #[inline]
    pub(super) fn open_or_breach(
        &self,
        cell: usize,
        on_bridge: bool,
        mover: &MoverFacts,
        (open, speed): (bool, u16),
    ) -> (bool, u16) {
        if !open
            && speed != 0
            && mover.breach != 0
            && !on_bridge
            && self.breach_target(cell, mover).is_some()
        {
            return (true, BREACH_SPEED);
        }
        (open, speed)
    }

    /// The structure that a route crosses at this cell, if the cell is closed.
    pub(super) fn obstacle_at(&self, cell: usize, mover: &MoverFacts) -> Option<usize> {
        let ti = self.breach_target(cell, mover)?;
        let plain = MoverFacts {
            breach: 0,
            ..*mover
        };
        (!self.ground_cell_ok_at(cell, false, &plain)).then_some(ti)
    }

    pub(in crate::battle) fn end_order(&mut self, ui: usize) {
        self.agents[ui].order = Order::Idle;
        self.agents[ui].path_outside = false;
        self.clear_maneuver(ui);
    }

    /// Interrupt navigation to destroy the structure in front of the unit.
    pub(in crate::battle) fn attack_obstacle(&mut self, ui: usize, ti: usize, (x, y): Cell) {
        let a = &self.agents[ui];
        let resume = match (a.order, a.explicit_fire) {
            (Order::Move { .. }, _) => BreachResume::Move {
                advance: matches!(a.maneuver, Maneuver::Advance { .. }),
            },
            (Order::AttackGround { x, y, scenery }, Some(ExplicitFire::Player)) => {
                BreachResume::Ground { x, y, scenery }
            }
            (Order::Attack { target }, Some(designation)) if target != self.units[ti].id => {
                BreachResume::Attack {
                    objective: target,
                    designation,
                }
            }
            _ => return,
        };
        if !self.can_engage_target(ui, ti) {
            self.end_order(ui);
            return;
        }
        let target = self.units[ti].id;
        self.agents[ui].motion.end_run();
        self.assign_explicit_attack(ui, target);
        if !self.hostile_contact(ui, ti) {
            self.agents[ui].explicit_fire = Some(ExplicitFire::Objective);
        }
        self.agents[ui].maneuver = Maneuver::Breach {
            target,
            x,
            y,
            resume,
        };
    }

    /// The interrupted move goes on as soon as the attack is over. A contact
    /// that the unit has picked up meanwhile does not hold it back.
    pub(in crate::battle) fn update_breach(
        &mut self,
        ui: usize,
        target: u32,
        goal: Cell,
        resume: BreachResume,
    ) {
        if let BreachResume::Attack {
            objective,
            designation,
        } = resume
            && (!self.player_controls_at(ui)
                || !self.index_of(objective).is_some_and(|ti| {
                    self.units[ti].has_combat_position()
                        && match designation {
                            ExplicitFire::Forced(side) => self.units[ti].side == side,
                            _ => self.hostile_contact(ui, ti),
                        }
                }))
        {
            self.end_order(ui);
            return;
        }
        if let BreachResume::Ground { x, y, scenery } = resume
            && (!self.player_controls_at(ui) || (scenery && !self.has_scenery(x, y)))
        {
            self.end_order(ui);
            return;
        }
        let gives_up = self.leaves_attack(ui, target, goal);
        match self.agents[ui].order {
            Order::Attack { target: id } if id == target && !gives_up => {}
            Order::Idle | Order::Guard { .. } | Order::Attack { .. } => match resume {
                BreachResume::Move { advance } => self.resume_move(ui, goal, advance),
                BreachResume::Ground { x, y, scenery } => {
                    self.assign_attack_order(ui, Order::AttackGround { x, y, scenery });
                    self.agents[ui].explicit_fire = Some(ExplicitFire::Player);
                    self.renew_way(ui);
                }
                BreachResume::Attack {
                    objective,
                    designation,
                } => {
                    self.assign_explicit_attack(ui, objective);
                    self.agents[ui].explicit_fire = Some(designation);
                    self.renew_way(ui);
                }
            },
            _ => self.agents[ui].maneuver = Maneuver::None,
        }
    }

    fn resume_move(&mut self, ui: usize, (x, y): Cell, advance: bool) {
        let agent = &mut self.agents[ui];
        agent.order = Order::Move { x, y };
        agent.explicit_fire = None;
        agent.retaliate = false;
        self.start_move_maneuver(ui, true);
        self.renew_way(ui);
        if advance {
            self.agents[ui].maneuver = Maneuver::Advance { x, y };
        }
    }
}

#[cfg(test)]
mod tests;
