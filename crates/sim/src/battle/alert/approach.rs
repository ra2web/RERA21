//! Fire and repair keep a navigation cell separately from the weapon target.

use crate::battle::{Battle, KIND_BASE, Order, airfield::steering, chebyshev, range_square};
use crate::map::terrain::CellLevel;

type Cell = (i32, i32);

// Try the ray toward the vehicle first, then fan out in 1/256 turns.
const SPREAD: [u8; 13] = [0, 1, 2, 3, 4, 5, 6, 8, 16, 24, 32, 48, 64];
const NEIGHBORS: [Cell; 8] = [
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
];

fn cell_at(x: i32, y: i32) -> Cell {
    ((x + 128).div_euclid(256), (y + 128).div_euclid(256))
}

/// Scan each column's two ends, then the two sides without repeating corners.
fn perimeter((x, y): Cell, r: i32) -> impl Iterator<Item = Cell> {
    (-r..=r)
        .flat_map(move |dx| [(x + dx, y - r), (x + dx, y + r)])
        .chain((1 - r..r).flat_map(move |dy| [(x - r, y + dy), (x + r, y + dy)]))
}

impl Battle {
    /// Entering weapon range is not an arrival. A drive mission can keep its
    /// existing firing position, but may not start a new approach in range.
    pub(in crate::battle) fn pending_hunt_drive(
        &mut self,
        ai: usize,
        ti: usize,
        previous: Option<(u16, u16)>,
    ) -> Option<(u16, u16)> {
        let (x, y) = previous?;
        let point = (i32::from(x), i32::from(y));
        let unit = self.units[ai];
        // In range, a launch already lined up at this crossing takes
        // precedence over steering around the very target it will hit.
        if self.agents[ai].cooldown == 0
            && self.agents[ai]
                .ballistics
                .iter()
                .any(|gun| gun.limbo_launch)
            && self.tracked_weapon(ai, ti).is_some_and(|(slot, _)| {
                self.agents[ai].ballistics[usize::from(slot)].limbo_launch
                    && self.body_may_fire(ai, ti)
            })
        {
            return None;
        }
        (point != (unit.x, unit.y)
            && self.is_ground_drive(ai)
            && (self.timed_ground_hunter(ai)
                || (matches!(self.agents[ai].order, Order::Guard { .. })
                    && self.guard_plans_drive(ai, ti))
                || (self.is_area_watch(ai) && self.agents[ti].move_cooldown != 0))
            && self.hunt_cell_open(ai, point)
            && self.fires_from_cell(ai, ti, point))
        .then_some((x, y))
    }

    pub(super) fn hunt_approach(
        &mut self,
        ai: usize,
        ti: usize,
        previous: Option<(u16, u16)>,
        reset: u32,
    ) -> Option<(u16, u16)> {
        let (a, t) = (self.units[ai], self.units[ti]);
        let d = chebyshev(a.x, a.y, t.x, t.y);
        if self.in_attack_range(ai, ti, d) {
            return self.pending_hunt_drive(ai, ti, previous);
        }
        if self.below_weapon_minimum(ai, ti, d) {
            return None;
        }
        self.firing_approach(ai, ti, previous, reset)
    }

    /// Called at a free movement boundary, after each mission's target,
    /// minimum range, and live contact checks. A reserved cell alone does
    /// not end the approach. A paid stride follows the normal drive clock.
    pub(in crate::battle) fn ordered_firing_destination(
        &mut self,
        ai: usize,
        ti: usize,
    ) -> Option<Cell> {
        let t = self.units[ti];
        // A sentry needs a separate destination even with a continuous
        // weapon range. The occupied victim is not the end of its route.
        let sentry = matches!(self.agents[ai].order, Order::Guard { .. }) && self.is_area_watch(ai);
        let walking = self.is_walking_infantry(ai)
            && (sentry
                || self.agents[ai].close_range
                || (t.kind == KIND_BASE && self.pursuing_order(ai))
                || self.tracked_weapon(ai, ti).is_some_and(|(slot, _)| {
                    self.agents[ai].ballistics[usize::from(slot)].cell_rangefinding
                })
                || self.can_leave_underpass(ai, ti));
        // A ship needs a firing cell to approach a foundation along its
        // centre line, or to brake at a sentry's chosen firing position.
        // Direct pursuit of moving hulls keeps tracking the hull itself.
        let drive = if self.is_water_target(ti) {
            (t.kind == KIND_BASE || sentry)
                && self.agents[ai].mobility == crate::battle::MOBILITY_WATER
                && self.is_ship_drive(ai)
        } else {
            self.is_ground_drive(ai)
        };
        if (!drive && !walking)
            || self.agents[ai].worker
            || self.agents[ai].spec.is_none()
            || self.air_target(ti)
            || self.agents[ti].mobility == crate::battle::MOBILITY_FLY
        {
            // Direct pursuit on foot follows the contact's cell. Remember
            // that route across a loss without steering ordinary infantry
            // toward a different firing position while the target is alive.
            let point = self.firing_step(ai, ti).unwrap_or((t.x, t.y));
            self.agents[ai].firing_goal = if self.land_hunter(ai) && self.is_walking_infantry(ai) {
                Some((point.0.try_into().ok()?, point.1.try_into().ok()?))
            } else {
                None
            };
            return Some(point);
        }
        let prior = self.agents[ai]
            .firing_goal
            .filter(|&(x, y)| (i32::from(x), i32::from(y)) != (self.units[ai].x, self.units[ai].y));
        let next = self.firing_approach(ai, ti, prior, self.approach_reset);
        // A crossing can occupy the sentry's destination for a single
        // stride. Route to an open neighbour without replacing that
        // destination. The next visit rechecks the original cell.
        let crossing = sentry
            && drive
            && self.agents[ti].move_cooldown != 0
            && prior.is_some_and(|(x, y)| (i32::from(x), i32::from(y)) == (t.x, t.y))
            && self.is_ground_drive(ti)
            && self.unit_on_bridge(t.id) == self.unit_on_bridge(self.units[ai].id);
        if !crossing || next.is_none() {
            self.agents[ai].firing_goal = next;
        }
        next.map(|(x, y)| (i32::from(x), i32::from(y)))
    }

    pub(in crate::battle) fn firing_approach(
        &mut self,
        ai: usize,
        ti: usize,
        previous: Option<(u16, u16)>,
        reset: u32,
    ) -> Option<(u16, u16)> {
        let t = self.units[ti];
        let (slot, weapon) = self.tracked_weapon(ai, ti)?;
        let range = weapon.range_256;
        if range <= 0 || range == i32::MAX {
            return self.firing_step(ai, ti).map(|(x, y)| (x as u16, y as u16));
        }
        let gun = self.agents[ai].ballistics[usize::from(slot)];
        let mut centre = self.fire_target_position(ai, ti);
        let radius = if range >= 512 { range - 128 } else { range };
        let allowance = if t.kind == KIND_BASE {
            let (w, h) = self.structure_size(t.id).unwrap_or((1, 1));
            centre[0] += (w - 1) * 128;
            centre[1] += (h - 1) * 128;
            (w + h) * 64
        } else {
            0
        };
        if let Some((x, y)) = previous {
            let point = (i32::from(x), i32::from(y));
            if let Some((origin, _)) = self.hunt_surface(ai, point) {
                let threshold = u64::from(reset) * radius as u64;
                let reach = self.vehicle_reach_from(ai, ti, origin);
                if self.hunt_cell_open(ai, point)
                    && !reach.below_minimum(gun.minimum_256)
                    && (!self.agents[ai].close_range
                        || self.hunt_firing_cell(ai, Some(ti), centre, point, range, gun))
                    && Self::hunt_separation(origin, centre) <= threshold
                {
                    return previous;
                }
            }
        }
        let origin = self.surface_position_at(ai).0;
        let (x, y) = self.seek_hunt_cell(
            ai,
            Some(ti),
            (origin, centre),
            radius.saturating_add(allowance),
            range,
            gun,
        )?;
        Some((x.try_into().ok()?, y.try_into().ok()?))
    }

    fn hunt_separation(origin: [i32; 3], target: [i32; 3]) -> u64 {
        let square = origin.into_iter().zip(target).fold(0u64, |sum, (a, b)| {
            sum.saturating_add(u64::from(a.abs_diff(b)).pow(2))
        });
        range_square(square).isqrt()
    }

    fn hunt_surface(&self, ai: usize, (x, y): Cell) -> Option<([i32; 3], bool)> {
        let mode = if self.hover_patrol(ai) || self.needs_clear_hover(ai) {
            crate::battle::MOBILITY_FLY
        } else {
            self.agents[ai].mobility
        };
        let (cell, deck) = self.move_surface(x, y, mode, Some(self.units[ai].id))?;
        let z = self
            .terrain_grid()
            .map_or(0, |grid| grid.cells()[cell].surface_z(deck, 0, 0));
        Some(([x * 256, y * 256, z], deck))
    }

    /// Occupied firing cells can still provide the centre for a nearby search.
    /// Use the pathfinder's connectivity cache here. The moving vehicle runs
    /// the regular edge search and rechecks occupancy when committing a step.
    pub(in crate::battle) fn hunt_cell_open(&mut self, ai: usize, (x, y): Cell) -> bool {
        let a = self.units[ai];
        let clear_hover = self.needs_clear_hover(ai);
        if self.hover_patrol(ai) || clear_hover {
            return self.cell_playable(x, y)
                && self.spawn_cell_open_ready(x, y, crate::battle::MOBILITY_FLY)
                && (!clear_hover || self.hover_ground_open(ai, x, y));
        }
        let Some((cell, deck)) = self.move_surface(x, y, self.agents[ai].mobility, Some(a.id))
        else {
            return false;
        };
        let upper = deck && self.high_deck_at(cell);
        let mark = self.deck_mark(cell, upper);
        if !self.cell_playable(x, y)
            || (mark != 0
                && mark != ai as u32 + 1
                && !(self.agents[ai].close_range
                    && self.is_walking_infantry(ai)
                    && self.walk_cell_open(cell, upper, a.id, a.side)))
        {
            return false;
        }
        self.terrain_grid().is_none()
            || self.same_island(
                CellLevel {
                    x: a.x,
                    y: a.y,
                    bridge: self.unit_on_bridge(a.id),
                },
                CellLevel { x, y, bridge: deck },
                a.id,
            )
    }

    pub(in crate::battle) fn seek_ground_firing_cell(
        &mut self,
        ai: usize,
        target: [i32; 3],
        range: i32,
        gun: crate::battle::Ballistics,
    ) -> Option<Cell> {
        let a = self.units[ai];
        if let Some((x, y)) = self.agents[ai].firing_goal {
            let p = (i32::from(x), i32::from(y));
            if p != (a.x, a.y)
                && self.hunt_cell_open(ai, p)
                && self.hunt_firing_cell(ai, None, target, p, range, gun)
            {
                return Some(p);
            }
        }
        let origin = self.surface_position_at(ai).0;
        let radius = if range >= 512 { range - 128 } else { range };
        let next = self.seek_hunt_cell(ai, None, (origin, target), radius, range, gun);
        self.agents[ai].firing_goal =
            next.and_then(|(x, y)| Some((x.try_into().ok()?, y.try_into().ok()?)));
        next
    }

    fn seek_hunt_cell(
        &mut self,
        ai: usize,
        ti: Option<usize>,
        ray: ([i32; 3], [i32; 3]),
        radius: i32,
        range: i32,
        gun: crate::battle::Ballistics,
    ) -> Option<Cell> {
        let ([ax, ay, _], [cx, cy, _]) = ray;
        let direction = steering::bearing(ax - cx, ay - cy).wrapping_add(128) & !255;
        let mut fallback = cell_at(cx, cy);
        // Subtract 1.1 cells on foot or 0.7 cells in a vehicle before
        // truncation. A short-range flyer can occupy the air column
        // directly above its victim. Ground movement needs a free cell.
        let inset = if self.units[ai].kind == crate::battle::KIND_INFANTRY {
            282
        } else {
            180
        };
        let mut radius = if radius >= inset {
            let inner = radius - inset;
            if self.hover_patrol(ai) {
                inner
            } else {
                inner.max(256)
            }
        } else {
            0
        };
        // CloseRange reserves a position on the near side even when the
        // infantry margin consumed the entire radius. Only the search ring
        // grows to 1.3 cells. The selected weapon still checks every shot.
        if ti.is_some() && self.agents[ai].close_range && self.is_walking_infantry(ai) {
            radius = radius.max(13 * 256 / 10);
        }
        let extent = self.width.saturating_add(self.height).saturating_mul(256);
        if radius > extent {
            radius -= ((radius - extent) / 256) * 256;
        }
        while radius > 204 {
            for spread in SPREAD {
                let angle = u16::from(spread) << 8;
                for heading in [direction.wrapping_add(angle), direction.wrapping_sub(angle)] {
                    let (dx, dy) = steering::displacement(heading, radius);
                    let candidate = cell_at(cx + dx, cy + dy);
                    if self.hunt_firing_cell(ai, ti, ray.1, candidate, range, gun) {
                        fallback = candidate;
                        if self.hunt_cell_open(ai, candidate) {
                            return Some(candidate);
                        }
                        // A moving victim can already own the next approach cell.
                        // Try the near side of that reservation along the approach
                        // ray before stepping off it. Never enter the occupied cell.
                        if let Some(ti) = ti
                            && self.agents[ti].move_cooldown != 0
                            && (self.units[ti].x, self.units[ti].y) == candidate
                            && self.is_ground_drive(ai)
                        {
                            let (sx, sy) = steering::displacement(heading, 256);
                            let near = cell_at(candidate.0 * 256 + sx, candidate.1 * 256 + sy);
                            if self.hunt_cell_open(ai, near)
                                && self.hunt_firing_cell(ai, Some(ti), ray.1, near, range, gun)
                            {
                                return Some(near);
                            }
                        }
                        for (nx, ny) in NEIGHBORS {
                            let point = (candidate.0 + nx, candidate.1 + ny);
                            if self.hunt_cell_open(ai, point)
                                && self.hunt_firing_cell(ai, ti, ray.1, point, range, gun)
                            {
                                return Some(point);
                            }
                        }
                    }
                    if spread == 0 {
                        break;
                    }
                }
            }
            radius -= 256;
        }
        self.hunt_nearby(ai, fallback)
    }

    fn hunt_firing_cell(
        &self,
        ai: usize,
        ti: Option<usize>,
        target: [i32; 3],
        point: Cell,
        range: i32,
        gun: crate::battle::Ballistics,
    ) -> bool {
        let Some((origin, deck)) = self.hunt_surface(ai, point) else {
            return false;
        };
        let Some(ti) = ti else {
            return self
                .ground_weapon_reach_from(origin, target, self.air_target(ai))
                .allows_gun(range, &gun, &self.elevation)
                && (!(gun.subject_to_cliffs || gun.subject_to_walls)
                    || self.clear_to_cell(origin, deck, cell_at(target[0], target[1]), gun));
        };
        let reaches = if self.agents[ai].close_range
            && !gun.cell_rangefinding
            && self.is_walking_infantry(ai)
        {
            self.close_firing_spot(ai, ti, point, deck, range, &gun)
                .is_some()
        } else {
            self.vehicle_reach_from(ai, ti, origin)
                .allows_gun(range, &gun, &self.elevation)
        };
        reaches
            && (!(gun.subject_to_cliffs || gun.subject_to_walls)
                || self.clear_from(ai, origin, deck, ti, gun))
    }

    /// Whether `ui` could fire at `ti` from another cell with the weapon that
    /// it uses for this target.
    pub(in crate::battle) fn fires_from_cell(&self, ui: usize, ti: usize, point: Cell) -> bool {
        self.tracked_weapon(ui, ti).is_some_and(|(slot, weapon)| {
            let gun = self.agents[ui].ballistics[usize::from(slot)];
            let target = self.fire_target_position(ui, ti);
            self.hunt_firing_cell(ui, Some(ti), target, point, weapon.range_256, gun)
        })
    }

    pub(in crate::battle) fn hunt_nearby(&mut self, ai: usize, centre: Cell) -> Option<Cell> {
        if self.hunt_cell_open(ai, centre) {
            return Some(centre);
        }
        // The local search records up to 24 placements across 32 rings.
        // Choosing by frame here leaves the shared scenario sequence intact.
        let mut candidates = [(0, 0); 24];
        for r in 1..32.min(self.width + self.height) {
            let mut n = 0;
            for point in perimeter(centre, r) {
                if self.hunt_cell_open(ai, point) {
                    candidates[n] = point;
                    n += 1;
                    if n == candidates.len() {
                        break;
                    }
                }
            }
            if n > 0 {
                return Some(candidates[self.tick.saturating_sub(1) as usize % n]);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests;
