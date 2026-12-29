//! A gun leads the current drive heading once. Its shell then travels
//! ballistically, with a fixed launch cell and a live contact test.
use super::super::turret::DriveTurn;
use super::{Ballistics, Battle, Flight, ImpactCollision, arc, guidance, scatter};

#[derive(Clone, Copy)]
pub(super) struct DriveTarget {
    id: u32,
    position: [i32; 3],
    heading: u16,
    pace: Option<u16>,
}

#[derive(Clone, Copy)]
pub(super) struct Travel {
    pub launched: u32,
    pub fractional_z: bool,
    pub inaccurate: bool,
    pub drop_facing: Option<u8>,
    pub vertical_speed: Option<core::num::NonZeroU16>,
}

impl Flight {
    pub(super) fn live_shell(&self) -> bool {
        self.shell.is_some_and(|s| s.lead.is_some())
    }
}

impl Battle {
    fn drive_target(&self, i: usize) -> Option<DriveTarget> {
        let a = &self.agents[i];
        let pivot = a.body.and_then(|b| b.drive_heading());
        if (a.move_cooldown == 0 && pivot.is_none()) || !self.is_ground_drive(i) {
            return None;
        }
        let heading = pivot.or_else(|| {
            let yaw = a
                .body
                .map(|b| b.yaw32)
                .or_else(|| a.turret.map(|t| t.body_yaw32))?;
            Some(DriveTurn::heading(yaw))
        })?;
        let m = &a.motion;
        // Read the same crossing as the position. The destination can be
        // reserved long before arrival, when next-leg momentum is already zero.
        let pace = if m.sail.underway() {
            let base = (a.spec?.speed.min(100) * 256 / 100).min(255);
            m.sail
                .ground_speed(self.veteran_speed_at(i).apply_u16(base))
        } else if m.track_clock && a.move_cooldown != 0 {
            Some(m.track.speed())
        } else if m.pace != 0 {
            Some(if m.track_clock {
                m.pace
            } else {
                (m.pace.min(100) * 256 / 100).min(255)
            })
        } else {
            None
        };
        Some(DriveTarget {
            id: self.units[i].id,
            position: self.surface_position_at(i).0,
            heading,
            pace,
        })
    }

    pub(in crate::battle) fn remember_drive_target(&mut self, i: usize) {
        if let Some(target) = self.drive_target(i) {
            self.projectiles.drive_targets.push(target);
        }
    }

    pub(in crate::battle) fn finish_drive_aim(&mut self) {
        self.projectiles.drive_targets.clear();
    }

    // The movement and combat passes are batched, but the earlier actor
    // sees a later vehicle before it has spent this tick's drive budget.
    fn visible_drive(&self, ai: usize, ti: usize) -> Option<DriveTarget> {
        // The roster is sorted for lookup. Map placement and reinsertion
        // can give the two actors a different order in the simulation.
        if self.sight_visit_order(ai) >= self.sight_visit_order(ti) {
            return self.drive_target(ti);
        }
        self.opening_drive(ti)
    }

    fn opening_drive(&self, ti: usize) -> Option<DriveTarget> {
        let prior = &self.projectiles.drive_targets;
        let index = prior
            .binary_search_by_key(&self.units[ti].id, |p| p.id)
            .ok()?;
        Some(prior[index])
    }

    /// A sentry checks the same crossing sample as its weapon, including
    /// the step that brings a later mover across a search ring.
    pub(in crate::battle) fn earlier_contact_position(
        &self,
        ai: usize,
        ti: usize,
    ) -> Option<[i32; 3]> {
        if self.sight_visit_order(ai) >= self.sight_visit_order(ti) {
            return None;
        }
        self.opening_drive(ti).map(|p| p.position)
    }

    pub(in crate::battle) fn fire_target_position(&self, ai: usize, ti: usize) -> [i32; 3] {
        self.visible_drive(ai, ti)
            .map_or_else(|| self.missile_target(Some(ti), 0, 0), |p| p.position)
    }

    /// A vehicle starting from rest has no opening drive sample. Its first
    /// reservation belongs to its own visit, after an earlier gun has fired.
    /// A continuous crossing or pivot already has a velocity sample for lead.
    pub(super) fn pre_departure_cell(&self, ai: usize, ti: usize) -> Option<[i32; 2]> {
        let target = &self.agents[ti];
        let m = &target.motion;
        (m.track_clock
            && m.track.paid_on_entry
            && target.move_cooldown != 0
            && target.move_cooldown.checked_add(1) == Some(m.stride)
            && self.sight_visit_order(ai) < self.sight_visit_order(ti)
            && self.opening_drive(ti).is_none())
        .then_some([i32::from(m.from_x), i32::from(m.from_y)])
    }

    pub(super) fn foundation_launch(
        &self,
        ai: usize,
        target: [i32; 3],
        gun: Ballistics,
        yaw: u16,
        hull: u16,
    ) -> Option<(arc::Shell, u16, [i32; 2])> {
        let origin = self.shell_origin(ai, gun.mount, yaw, hull);
        let delta = |i: usize| i64::from(target[i]) - i64::from(origin[i]);
        let (ticks, step, fractional_z) =
            arc::solve_sampled(delta(0), delta(1), delta(2), i64::from(gun.gravity));
        (step[3] > 0).then_some((
            arc::Shell {
                position: origin,
                step,
                lead: Some(Travel {
                    launched: self.tick,
                    fractional_z,
                    inaccurate: false,
                    drop_facing: None,
                    vertical_speed: None,
                }),
            },
            ticks.max(1),
            cell(target),
        ))
    }

    pub(super) fn drive_launch(
        &self,
        ai: usize,
        ti: usize,
        gun: Ballistics,
        yaw: u16,
        hull: u16,
    ) -> Option<(arc::Shell, u16, [i32; 2])> {
        if gun.turn != 0 || !self.is_ground_drive(ai) || !self.is_ground_drive(ti) {
            return None;
        }
        let target = self.visible_drive(ai, ti)?;
        let speed = if let Some(pace) = target.pace {
            pace
        } else {
            // Pivoting between strides resets the track budget, but does
            // not cancel the drive or change the vehicle's rated speed.
            let base = (self.agents[ti].spec?.speed.min(100) * 256 / 100).min(255);
            self.veteran_speed_at(ti).apply_u16(base)
        };
        let centre = self.surface_position_at(ai).0;
        let origin = self.shell_origin(ai, gun.mount, yaw, hull);
        let (ticks, step, fractional_z) = launch(
            centre,
            origin,
            target.position,
            target.heading,
            speed,
            gun.gravity,
        );
        (step[3] > 0).then_some((
            arc::Shell {
                position: origin,
                step,
                lead: Some(Travel {
                    launched: self.tick,
                    fractional_z,
                    inaccurate: false,
                    drop_facing: None,
                    vertical_speed: None,
                }),
            },
            ticks.max(1),
            cell(target.position),
        ))
    }

    pub(super) fn shell_floor(&self, p: [i32; 3]) -> i32 {
        let [x, y] = cell(p);
        self.terrain_grid()
            .and_then(|grid| grid.get(x, y))
            .map_or(0, |tile| {
                tile.surface_z(false, p[0] - x * 256, p[1] - y * 256)
            })
    }

    /// A released bomb no longer tracks the ordered target. The visit after
    /// crossing the local surface resolves impact. The estimate is for the
    /// presentation clock only; holds and bridge contacts use live samples.
    pub(super) fn vertical_launch(
        &self,
        origin: [i32; 3],
        acceleration: u16,
        threshold: u16,
        launch: super::guidance::DropVector,
        inaccurate: bool,
    ) -> (arc::Shell, u16) {
        let initial = launch.speed;
        let floor = self.shell_floor(origin);
        let distance = origin[2].saturating_sub(floor).max(0) as u32 + 1;
        let acceleration = acceleration.min(255);
        // Speed is tested before applying the full acceleration increment.
        // Keep the first attained speed at or above the threshold. A profile
        // with no bound threshold can accelerate for the entire descent.
        let speed = if acceleration == 0 {
            1
        } else if threshold == 0 {
            u16::MAX
        } else {
            threshold
                .saturating_sub(initial)
                .div_ceil(acceleration)
                .saturating_mul(acceleration)
                .saturating_add(initial)
        };
        let mut estimate = super::flight_ticks(distance, speed, 0, acceleration << 8);
        // The launch vector contributes at most one unit per step and
        // cannot bring the crossing forward by more than one visit.
        if initial > 0 && acceleration > 0 && estimate > 1 {
            let n = u64::from(estimate - 1);
            let ramp = n.min(u64::from((speed - initial) / acceleration));
            let reach = ramp * u64::from(initial)
                + ramp * (ramp + 1) / 2 * u64::from(acceleration)
                + (n - ramp) * u64::from(speed);
            estimate -= u16::from(reach >= u64::from(distance));
        }
        (
            arc::Shell {
                position: origin,
                step: [
                    0,
                    0,
                    -i32::from(initial.max(u16::from(acceleration == 0))),
                    i32::from(acceleration),
                ],
                lead: Some(Travel {
                    launched: self.tick,
                    fractional_z: false,
                    inaccurate,
                    vertical_speed: core::num::NonZeroU16::new(speed),
                    drop_facing: launch.facing,
                }),
            },
            estimate,
        )
    }

    /// A falling round tests the ground stack under the *new* sample.
    /// Pick by cell-local centre before checking diplomacy. Contact uses
    /// the physical anchor, which can differ from a foundation's centre.
    fn drop_contact(&self, flight: &Flight, point: [i32; 3], x: i32, y: i32) -> Option<[i32; 3]> {
        let mut closest = None;
        self.visit_ground_marks(x, y, |i| {
            let [cx, cy, _] = self.object_center_256(i);
            let score = ((cx + 128) & 255).pow(2) + ((cy + 128) & 255).pow(2);
            if closest.is_none_or(|(best, _)| score < best) {
                closest = Some((score, i));
            }
        });
        let (_, i) = closest?;
        let unit = &self.units[i];
        if unit.id == flight.from_id || self.allied(flight.firer_side, unit.side) {
            return None;
        }
        let anchor = self.missile_target(Some(i), x, y);
        (scatter::distance(point, anchor) < 128).then_some(anchor)
    }

    /// Only a live target whose footprint contains the launch aim can
    /// turn the outer edge of that footprint into an earlier contact.
    pub(super) fn shell_reached_aim(
        &self,
        cell: (i32, i32),
        aim: (i32, i32),
        foundation: Option<usize>,
    ) -> bool {
        cell == aim
            || foundation.is_some_and(|i| {
                self.unit_covers_cell(i, cell.0, cell.1) && self.unit_covers_cell(i, aim.0, aim.1)
            })
    }

    /// The stored aim, the tracked object and the local surface are three
    /// different contact tests. Do not steer the shell after launch.
    pub(super) fn visit_live_shell(
        &self,
        flight: &mut Flight,
        before: arc::Shell,
        travel: Travel,
        crossing: Option<ImpactCollision>,
    ) -> guidance::Course {
        let shell = flight.shell.expect("integrated shell");
        let [x, y] = cell(shell.position);
        let mut point = shell.position;
        if let Some(side) = crossing {
            flight.collision = side;
        } else if travel.vertical_speed.is_some() {
            if !self.in_bounds(x, y) {
                return guidance::Course::Expired;
            }
            if let Some(anchor) = self.drop_contact(flight, point, x, y) {
                if !travel.inaccurate {
                    point = anchor;
                }
            } else {
                let floor = self.shell_floor(point);
                if before.position[2] >= floor {
                    return guidance::Course::Flying;
                }
                point[2] = floor;
                flight.collision = ImpactCollision::Ground;
            }
        } else {
            if !self.in_bounds(x, y) {
                return guidance::Course::Expired;
            }
            let floor = self.shell_floor(point);
            let live = self
                .index_of(flight.to_id)
                .filter(|&i| self.units[i].hp > 0);
            let foundation = live.filter(|&i| self.units[i].kind == super::super::KIND_BASE);
            let target = live.map(|i| {
                if foundation.is_some() {
                    self.object_center_256(i)
                } else {
                    self.missile_target(Some(i), x, y)
                }
            });
            // Aim at the centre, but test entry at the leading edge. Height
            // belongs to the sample before this integration step.
            let near = self.shell_reached_aim((x, y), (flight.aim_x, flight.aim_y), foundation)
                && before.position[2] - self.shell_floor(before.position) < 2 * 104;
            if near {
                point[2] = point[2].max(floor);
                if let Some(target) = target.filter(|&p| close_to_aim(point, p, before.step)) {
                    point = target;
                }
            } else if let Some(target) =
                target.filter(|&p| cell(p) == [x, y] && scatter::distance(point, p) < 128)
            {
                point = target;
            } else if point[2] <= floor - 4 * 104 {
                // Passing through the target plane alone does not detonate
                // a missed round. Keep flying to the ground penetration test.
                point[2] = floor;
                flight.collision = ImpactCollision::Ground;
            } else {
                return guidance::Course::Flying;
            }
        }
        flight.contact_point = Some(point);
        [flight.aim_x, flight.aim_y] = cell(point);
        flight.flight = self
            .tick
            .saturating_sub(travel.launched)
            .min(u32::from(u16::MAX)) as u16;
        guidance::Course::Impact
    }
}

fn close_to_aim(mut point: [i32; 3], target: [i32; 3], step: [i32; 4]) -> bool {
    // The near-cell test evaluates the midpoint in height, then divides
    // the integer distance by three before checking two velocity steps.
    point[2] = ((i64::from(point[2]) + i64::from(target[2])) / 2) as i32;
    let distance = u64::from(scatter::distance(point, target)) / 3;
    let speed_squared: u64 = step[..3]
        .iter()
        .map(|v| u64::from(v.unsigned_abs()).pow(2))
        .sum();
    distance <= 128 || distance * distance <= speed_squared.saturating_mul(4)
}

pub(super) fn cell([x, y, _]: [i32; 3]) -> [i32; 2] {
    [x, y].map(|n| n.saturating_add(128).div_euclid(256))
}

fn launch(
    centre: [i32; 3],
    origin: [i32; 3],
    target: [i32; 3],
    heading: u16,
    pace: u16,
    gravity: u16,
) -> (u16, [i32; 4], bool) {
    let g = i64::from(gravity);
    let delta = |from: [i32; 3]| -> [i64; 3] {
        core::array::from_fn(|i| i64::from(target[i]) - i64::from(from[i]))
    };
    // Time to intercept uses the two objects' centres and 90% of the
    // nominal speed at that range. The muzzle speed is a separate query
    // against the unshifted horizontal range, even for a turning target.
    let range = guidance::length(delta(centre));
    let lead = (range * i64::from(pace) * 10)
        .checked_div(9 * arc::muzzle_speed(range, g))
        .unwrap_or(0);
    let [dx, dy, dz] = delta(origin);
    let speed = arc::muzzle_speed(guidance::length([dx, dy, 0]), g);
    let (sin, cos) = guidance::wave(heading as i16);
    let project = |component: i64| (component * lead).div_euclid(guidance::SCALE);
    let dx = dx + project(cos);
    let dy = dy + project(-sin);
    arc::trajectory(dx, dy, dz, g, guidance::length([dx, dy, 0]), speed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pre_move_target_sample_uses_object_visit_order_not_sorted_ids() {
        use crate::battle::{KIND_TANK, SIDE_PLAYER, Unit};
        use alloc::vec;
        let units = (1..=2)
            .map(|id| Unit {
                id,
                kind: KIND_TANK,
                side: SIDE_PLAYER,
                x: id as i32,
                y: 1,
                hp: 100,
            })
            .collect();
        let mut b = Battle::new(4, 4, units, vec![false; 16]);
        let prior = [16, 32, 0];
        for id in 1..=2 {
            b.projectiles.drive_targets.push(DriveTarget {
                id,
                position: prior,
                heading: 0,
                pace: None,
            });
        }
        assert_eq!(b.earlier_contact_position(0, 1), Some(prior));
        assert_eq!(b.earlier_contact_position(1, 0), None);
        assert_eq!(b.fire_target_position(0, 1), prior);
        assert_ne!(b.fire_target_position(1, 0), prior);
        b.start_object_visits(&[(2, 0), (1, 0)]);
        assert_ne!(b.fire_target_position(0, 1), prior);
        assert_eq!(b.fire_target_position(1, 0), prior);
        b.finish_drive_aim();
        assert_ne!(b.fire_target_position(1, 0), prior);
    }

    #[test]
    fn launch_uses_hull_heading_and_both_ranges_before_the_first_gravity_step() {
        // All coordinates are relative to the firer. The first vehicle is
        // turning in place; the second follows a bend. The straight tracks
        // differ only in target position, track speed and socket rotation.
        for (origin, target, heading, pace, first_step) in [
            ([150, 0, 100], [392, 0, 0], 16_384, 3, [40, 0, -2]),
            ([138, -57, 100], [1024, -512, 0], 38_230, 15, [77, -27, 14]),
            ([138, 57, 100], [1000, 532, 0], 32_000, 15, [59, 45, 31]),
            ([-57, -138, 100], [-150, -768, 0], 16_384, 15, [8, -64, 13]),
            (
                [-106, -105, 100],
                [-561, -768, 0],
                16_384,
                11,
                [-32, -67, 14],
            ),
            (
                [-106, -105, 100],
                [-556, -768, 0],
                16_384,
                15,
                [-27, -68, 13],
            ),
            ([106, -106, 100], [881, -768, 0], 16_384, 15, [61, -41, 36]),
            ([106, -106, 100], [834, -768, 0], 16_384, 15, [60, -42, 34]),
            (
                [-106, -105, 100],
                [-674, -768, 0],
                16_384,
                10,
                [-42, -64, 15],
            ),
            ([57, -138, 100], [284, -768, 0], 16_384, 10, [31, -57, 18]),
        ] {
            let (_, [vx, vy, vz, gravity], _) = launch([0; 3], origin, target, heading, pace, 6);
            assert_eq!([vx, vy, vz - gravity], first_step, "{target:?}");
        }
    }

    #[test]
    fn near_cell_snap_uses_half_height_and_the_larger_velocity_gate() {
        let step = [80, 0, 0, 6];
        assert!(close_to_aim([0, 0, 964], [0; 3], step));
        assert!(!close_to_aim([0, 0, 966], [0; 3], step));
        assert!(close_to_aim([386, 0, 0], [0; 3], [0; 4]));
        assert!(!close_to_aim([387, 0, 0], [0; 3], [0; 4]));
    }
}
