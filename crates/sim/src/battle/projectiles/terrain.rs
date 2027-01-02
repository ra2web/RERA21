//! Resolve the line of fire before committing a shot. Range and pursuit
//! share this decision, so a blocked weapon can seek a clear firing cell.
use super::{Ballistics, Battle, lead};
use crate::battle::KIND_BASE;
use crate::map::terrain::{Cell, Grid};

fn walls_obstruct(origin: &Cell, target: Option<&Cell>) -> bool {
    target.is_some_and(|cell| cell.z >= origin.z)
}

/// Cells between the shooter and the target, one sample for each cell of the
/// longer axis. Both points are exact positions in leptons: a soldier in a
/// corner of a cell can see past the end of a wall that hides the target from
/// the other corners. This decides whether a unit may fire.
fn intermediate_cells(from: [i32; 3], to: [i32; 3]) -> impl Iterator<Item = [i32; 2]> {
    let ([ax, ay], [tx, ty]) = (lead::cell(from), lead::cell(to));
    let steps = (tx - ax).abs().max((ty - ay).abs()).max(1);
    let (dx, dy) = ((to[0] - from[0]) / steps, (to[1] - from[1]) / steps);
    (1..steps).map(move |i| lead::cell([from[0] + i * dx, from[1] + i * dy, 0]))
}

fn living_wall(grid: &Grid, [x, y]: [i32; 2]) -> bool {
    grid.get(x, y)
        .is_some_and(|cell| cell.wall && cell.wall_hp > 0)
}

impl Battle {
    pub(in crate::battle) fn has_clear_shot(&self, ai: usize, ti: usize, gun: Ballistics) -> bool {
        if !gun.subject_to_cliffs && !gun.subject_to_walls {
            return true;
        }
        let from = self.weapon_origin(ai, gun.cell_rangefinding);
        self.clear_from(ai, from, self.unit_on_bridge(self.units[ai].id), ti, gun)
    }

    /// A walking sentry can notice a unit within range on the roadway
    /// overhead, but has to step out from under it before firing.
    pub(in crate::battle) fn can_leave_underpass(&self, ai: usize, ti: usize) -> bool {
        let a = self.units[ai];
        if self.agents[ti].motion.flags & super::super::FLAG_ON_BRIDGE == 0
            || !self.is_walking_infantry(ai)
            || self.is_braced(ai)
            || self.is_sticky_watch(ai)
            || self.unit_on_bridge(a.id)
            || !self
                .terrain_grid()
                .and_then(|grid| grid.get(a.x, a.y))
                .is_some_and(|cell| cell.is_high_bridge())
        {
            return false;
        }
        self.tracked_weapon(ai, ti).is_some_and(|(slot, weapon)| {
            let gun = self.agents[ai].ballistics[usize::from(slot)];
            gun.subject_to_cliffs
                && self.weapon_reach(ai, ti, gun.cell_rangefinding).allows_gun(
                    weapon.range_256,
                    &gun,
                    &self.elevation,
                )
        })
    }

    /// Pursuit normally follows the path to the victim. If a weapon is
    /// already within reach but obstructed, stop at a reachable adjacent
    /// firing position instead of driving through it to attack at point blank.
    pub(in crate::battle) fn firing_step(&self, ai: usize, ti: usize) -> Option<(i32, i32)> {
        if !self.is_ground_drive(ai) {
            return None;
        }
        let a = self.units[ai];
        let t = self.units[ti];
        let (slot, weapon) = self.tracked_weapon(ai, ti)?;
        let gun = self.agents[ai].ballistics[usize::from(slot)];
        if !gun.subject_to_cliffs
            || !self.weapon_reach(ai, ti, gun.cell_rangefinding).allows_gun(
                weapon.range_256,
                &gun,
                &self.elevation,
            )
            || self.has_clear_shot(ai, ti, gun)
        {
            return None;
        }
        let from = self.cell_index(a.x, a.y)?;
        let deck = self.unit_on_bridge(a.id);
        let grid = self.terrain_grid()?;
        let mut best = None;
        for (dx, dy) in [
            (0, -1),
            (1, 0),
            (0, 1),
            (-1, 0),
            (-1, -1),
            (1, -1),
            (1, 1),
            (-1, 1),
        ] {
            let (x, y) = (a.x + dx, a.y + dy);
            let Some(to) = self.cell_index(x, y) else {
                continue;
            };
            let cell = &grid.cells()[to];
            let upper = deck && cell.has_bridge();
            let origin = [x * 256, y * 256, cell.surface_z(upper, 0, 0)];
            if !self.cell_playable(x, y)
                || !self.vehicle_reach_from(ai, ti, origin).allows_gun(
                    weapon.range_256,
                    &gun,
                    &self.elevation,
                )
                || !self.ground_edge_ok(from, to, self.agents[ai].mobility, a.id)
                || !self.clear_from(ai, origin, upper, ti, gun)
            {
                continue;
            }
            let rank = (dx * dx + dy * dy, (x - t.x).abs() + (y - t.y).abs());
            if best.is_none_or(|(prior, _)| rank < prior) {
                best = Some((rank, (x, y)));
            }
        }
        best.map(|(_, cell)| cell)
    }

    /// The next grid cell is reserved before its centre is reached. When
    /// leaving cover, the reservation alone must not grant a line of fire.
    pub(in crate::battle) fn entering_firing_position(&self, ai: usize, ti: usize) -> bool {
        let a = &self.agents[ai];
        if a.move_cooldown == 0 || !self.is_ground_drive(ai) {
            return false;
        }
        let Some((slot, _)) = self.tracked_weapon(ai, ti) else {
            return false;
        };
        let gun = a.ballistics[usize::from(slot)];
        let m = &a.motion;
        gun.subject_to_cliffs
            && !self.clear_from(
                ai,
                [i32::from(m.from_x) * 256, i32::from(m.from_y) * 256, 0],
                m.from_bridge,
                ti,
                gun,
            )
    }

    /// Whether `ai` could hit `ti` from the point `from`. Height does not matter here.
    pub(in crate::battle) fn clear_from(
        &self,
        ai: usize,
        from: [i32; 3],
        deck: bool,
        ti: usize,
        gun: Ballistics,
    ) -> bool {
        let to = self.shot_target(ai, ti);
        self.clear_to_layer(
            from,
            deck,
            (to, self.unit_on_bridge(self.units[ti].id)),
            gun,
        )
    }

    pub(in crate::battle) fn clear_to_cell(
        &self,
        from: [i32; 3],
        deck: bool,
        (tx, ty): (i32, i32),
        gun: Ballistics,
    ) -> bool {
        self.clear_to_layer(from, deck, ([tx * 256, ty * 256, 0], true), gun)
    }

    /// End of the line of fire: the centre of a building, or the exact
    /// position of any other unit.
    pub(super) fn shot_target(&self, ai: usize, ti: usize) -> [i32; 3] {
        if self.units[ti].kind == KIND_BASE {
            self.object_center_256(ti)
        } else {
            self.fire_target_position(ai, ti)
        }
    }

    /// The wall that a round hits. An invisible round has no `pace`: it is at
    /// its target at once, so nothing on the way can stop it. Any other round
    /// meets the first wall on its line, step by step. It can touch a corner
    /// that the check before the shot does not see. A downhill shot clears the
    /// walls on the way. The target itself can be a wall.
    pub(super) fn wall_contact(
        &self,
        from: [i32; 3],
        to: [i32; 3],
        pace: Option<u16>,
    ) -> Option<[i32; 2]> {
        let grid = self.terrain_grid()?;
        let (a, t) = (lead::cell(from), lead::cell(to));
        if a == t {
            return None;
        }
        if let Some(pace) = pace
            && walls_obstruct(grid.get(a[0], a[1])?, grid.get(t[0], t[1]))
        {
            let (dx, dy) = (i64::from(to[0] - from[0]), i64::from(to[1] - from[1]));
            let length = (dx * dx + dy * dy).unsigned_abs().isqrt() as i64;
            let steps = (length / i64::from(pace.max(1))).max(1);
            let hit = (1..steps)
                .map(|i| {
                    let along = |d: i64| (d * i).div_euclid(steps) as i32;
                    lead::cell([from[0] + along(dx), from[1] + along(dy), 0])
                })
                .find(|&cell| living_wall(grid, cell));
            if hit.is_some() {
                return hit;
            }
        }
        living_wall(grid, t).then_some(t)
    }

    fn clear_to_layer(
        &self,
        from: [i32; 3],
        deck: bool,
        (to, target_deck): ([i32; 3], bool),
        gun: Ballistics,
    ) -> bool {
        let Some(grid) = self.terrain_grid() else {
            return true;
        };
        let ([ax, ay], target) = (lead::cell(from), lead::cell(to));
        let [tx, ty] = target;
        let Some(origin) = grid.get(ax, ay) else {
            return true;
        };
        // A round fired from the underpass cannot travel through the
        // roadway overhead, even for two units in the same map cell.
        if gun.subject_to_cliffs
            && !deck
            && target_deck
            && origin.is_high_bridge()
            && grid.get(tx, ty).is_some_and(|cell| cell.is_high_bridge())
        {
            return false;
        }
        let source = origin.height(deck);
        let walls = gun.subject_to_walls && walls_obstruct(origin, grid.get(tx, ty));
        let mut last = source;
        for [x, y] in intermediate_cells(from, to) {
            let Some(cell) = grid.get(x, y) else { continue };
            if gun.subject_to_cliffs {
                let anchor = cell.is_high_bridge()
                    && self
                        .field_bridge_overlay(x, y)
                        .is_some_and(|(_, _, live)| live);
                let level = cell.height(anchor);
                if level > source && level.saturating_sub(last) >= 4 {
                    return false;
                }
                last = level;
            }
            if walls
                && [x, y] != target
                && cell.wall
                && cell.wall_hp > 0
                && !gun.wall
                && !gun.wall_absolute
            {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battle::{KIND_TANK, SIDE_ENEMY, SIDE_PLAYER, Unit};
    use crate::map::terrain::Grid;
    use alloc::vec;

    #[test]
    fn rising_cliff_rejects_only_obstructed_projectiles() {
        let tank = |id, side, x| Unit {
            id,
            side,
            kind: KIND_TANK,
            x,
            y: 0,
            hp: 100,
        };
        let mut b = Battle::new(
            6,
            1,
            vec![tank(1, SIDE_PLAYER, 5), tank(2, SIDE_ENEMY, 0)],
            vec![false; 6],
        );
        let mut grid = Grid::default();
        grid.resize(6, 1);
        for (x, level) in [6, 6, 6, 2, 2, 2].into_iter().enumerate() {
            grid.cells_mut()[x].z = level;
        }
        assert!(b.bind_terrain(grid));
        let gun = Ballistics {
            subject_to_cliffs: true,
            ..Ballistics::default()
        };
        assert!(!b.has_clear_shot(0, 1, gun));
        assert!(b.has_clear_shot(1, 0, gun));
        assert!(b.has_clear_shot(0, 1, Ballistics::default()));
        for (x, level) in [6, 5, 4, 3, 2, 2].into_iter().enumerate() {
            b.terrain_grid_mut().unwrap().cell_mut(x).unwrap().z = level;
        }
        assert!(b.has_clear_shot(0, 1, gun));
    }
}
