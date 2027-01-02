//! Variable-speed drive. The path reserves the next cell, while the hull moves
//! over the track in individual simulation steps. Retargeting can change the
//! braking distance immediately, but cannot discard the current crossing.
use super::{Battle, KIND_TANK, LocomotorKind, MOBILITY_WATER, Order, drive::Bend};

const SAMPLE: i32 = 7;
const SEA_FULL: u64 = 1 << 30;
const DRIVE_FULL: u64 = 1 << 53;
// The approach floor is a 24-bit significant value in [1/4, 1/2).
const MIN_APPROACH: u64 = ((3 * (1u64 << 25) + 5) / 10) << 28;

/// Per-type sailing parameters. Preserve millionths until the drive has
/// applied its base speed to the braking rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShipRules {
    accelerates: bool,
    brake_on_walls: bool,
    acceleration_ppm: u32,
    braking_ppm: u32,
    slowdown: u32,
}

impl ShipRules {
    pub fn new(accelerates: bool, acceleration_ppm: u32, braking_ppm: u32, slowdown: u32) -> Self {
        Self {
            accelerates,
            brake_on_walls: false,
            acceleration_ppm: acceleration_ppm.min(1_000_000),
            braking_ppm: braking_ppm.min(1_000_000),
            slowdown,
        }
    }

    /// Ordinary crushers in the base game slow down while climbing a wall.
    pub fn with_wall_braking(mut self, enabled: bool) -> Self {
        self.brake_on_walls = enabled;
        self
    }
}

/// Round the speed product to 53 significant bits before dropping the
/// fractional part. Only rounding up to the next integer can affect a tick.
/// Use the spacing *below* the boundary, including at powers of two.
fn drive_payment(throttle: u64, top: u16) -> i32 {
    let product = u128::from(top) * u128::from(throttle);
    let whole = product >> 53;
    let half = if whole == 0 {
        0
    } else {
        1u128 << whole.ilog2()
    };
    ((product + half) >> 53) as i32
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Crossing,
    Handoff,
    Turning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Throttle {
    Cruise,
    Approach,
    // A cancelled route still owns its current track. The old approach
    // minimum becomes a ceiling while that last crossing is paid off.
    Coast,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Sailing {
    throttle: u64,
    /// Surface limit in the same fixed-point units as the throttle.
    limit: u64,
    balance: i32,
    distance: u16,
    curve_offset: (i16, i16),
    sample: u8,
    phase: Phase,
    climbing_wall: bool,
}

impl Sailing {
    pub(super) fn at_handoff(self) -> bool {
        self.phase == Phase::Handoff
    }

    pub(super) fn at_origin(self) -> bool {
        self.underway() && self.sample == 0
    }

    pub(super) fn underway(self) -> bool {
        self.phase == Phase::Crossing
    }

    /// Return the speed of this crossing, including a zero-speed first
    /// sample. Retained throttle at rest does not describe a moving target.
    pub(super) fn ground_speed(self, top: u16) -> Option<u16> {
        self.underway()
            .then(|| drive_payment(self.throttle, top).clamp(0, i32::from(u16::MAX)) as u16)
    }

    /// Reserving a track can precede the first positive movement payment.
    /// Once paid, even a repeated coordinate before a handoff is a drive visit.
    pub(super) fn animation_active(self) -> bool {
        self.underway() && (self.balance > 0 || self.sample != 0 || self.distance != 0)
    }

    pub(super) fn needs_update(self) -> bool {
        self.phase != Phase::Idle
    }

    fn offset(self, step: (i16, i16), bend: Option<Bend>) -> (i16, i16) {
        if bend.is_some() {
            return self.curve_offset;
        }
        let lag = self.distance as i16 - 256;
        (step.0 * lag, step.1 * lag)
    }

    // The middle diagonal sample still belongs to the departing cell.
    fn sample_distance(self, diagonal: bool) -> Option<u16> {
        match (diagonal, self.sample) {
            (true, 15) => Some(127),
            (true, 0..=30) => Some((u16::from(self.sample) + 1) * 8),
            (false, 0..=22) => Some((u16::from(self.sample) + 1) * 11),
            _ => None,
        }
    }

    fn pay(&mut self, rules: ShipRules, base: u16, top: u16, mode: Throttle, ground: bool) {
        let (acceleration, braking, floor) = if ground {
            // Q53 preserves the successive subtractions below full speed.
            // A wide intermediate also handles modified terrain and ranks.
            let fraction = |ppm: u32, scale: u16| {
                let raw = u128::from(ppm) * u128::from(scale) * u128::from(DRIVE_FULL);
                u64::try_from((raw + 500_000) / 1_000_000).unwrap_or(u64::MAX)
            };
            (
                fraction(rules.acceleration_ppm, 1),
                fraction(rules.braking_ppm, base),
                MIN_APPROACH,
            )
        } else {
            let fraction = |ppm: u32| (u64::from(ppm) * SEA_FULL + 500_000) / 1_000_000;
            (
                fraction(rules.acceleration_ppm),
                fraction(rules.braking_ppm) * u64::from(base),
                (SEA_FULL * 3).div_ceil(10),
            )
        };
        let limit = if mode == Throttle::Coast {
            self.limit.min(floor)
        } else {
            self.limit
        };
        self.throttle = if !rules.accelerates {
            limit
        } else if self.climbing_wall {
            self.limit.min(DRIVE_FULL.div_ceil(5))
        } else if mode == Throttle::Approach {
            self.throttle.saturating_sub(braking).max(floor.min(limit))
        } else if self.throttle < limit {
            (self.throttle + acceleration).min(limit)
        } else {
            self.throttle.saturating_sub(braking).max(limit)
        };
        // Crossing a cell center revisits throttle but earns no second
        // movement budget on the same tick.
        if self.phase != Phase::Handoff {
            let paid = if ground {
                drive_payment(self.throttle, top)
            } else {
                (u64::from(top) * self.throttle / SEA_FULL) as i32
            };
            self.balance = self.balance.saturating_add(paid);
        }
        self.phase = Phase::Crossing;
    }

    /// Report the last fully paid position before interpolating the remainder.
    fn advance_line(&mut self, diagonal: bool) -> u16 {
        while self.balance > SAMPLE {
            self.balance -= SAMPLE;
            let Some(point) = self.sample_distance(diagonal) else {
                let gap = i32::from(256 - self.distance) * if diagonal { 2 } else { 1 };
                self.balance += (11 - gap) * SAMPLE / 11;
                self.distance = 256;
                self.phase = Phase::Handoff;
                return self.distance;
            };
            self.distance = point;
            self.sample += 1;
        }
        let paid = self.distance;
        // Only the untravelled part of the next interval is interpolated.
        // A terminal point requires full payment, even across a short gap.
        if self.balance > 0
            && let Some(point) = self.sample_distance(diagonal)
        {
            self.distance += (i32::from(point - self.distance) * self.balance / SAMPLE) as u16;
        }
        paid
    }

    fn advance_bend(&mut self, bend: Bend, exiting: bool) {
        let end = bend.leg_end();
        while self.balance > SAMPLE {
            self.balance -= SAMPLE;
            self.sample += 1;
            let next = bend.offset(self.sample);
            if self.sample == end {
                if exiting {
                    let gap = i32::from(self.curve_offset.0.abs() + self.curve_offset.1.abs());
                    self.balance += (11 - gap) * SAMPLE / 11;
                }
                self.curve_offset = next;
                self.phase = Phase::Handoff;
                return;
            }
            self.curve_offset = next;
        }
        // The middle point transfers occupancy, but is not a stop. Only
        // the actual exit of the curve requires full payment.
        if self.balance > 0 && (!exiting || self.sample + 1 < end) {
            let (x, y) = bend.offset(self.sample + 1);
            let blend = |a: i16, b: i16| a + (b - a) * self.balance as i16 / SAMPLE as i16;
            self.curve_offset = (blend(self.curve_offset.0, x), blend(self.curve_offset.1, y));
        }
    }
}

impl Battle {
    pub(super) fn is_ship_drive(&self, i: usize) -> bool {
        let a = &self.agents[i];
        a.naval.ship.is_some()
            && (a.mobility == MOBILITY_WATER || self.is_ground_drive(i))
            && a.motion.kind == LocomotorKind::Drive as u8
            && a.motion.scale != 0
            && self.units[i].kind == KIND_TANK
            && a.spec.is_some_and(|s| s.speed > 0)
    }

    pub(super) fn sentry_ship_goal(&self, i: usize) -> Option<(i32, i32)> {
        let a = &self.agents[i];
        let (x, y) = a.firing_goal?;
        (a.mobility == MOBILITY_WATER
            && matches!(a.order, Order::Guard { .. })
            && self.is_area_watch(i))
        .then_some((i32::from(x), i32::from(y)))
    }

    fn ship_step(&self, i: usize) -> (i16, i16) {
        let m = &self.agents[i].motion;
        let u = &self.units[i];
        (
            (u.x - i32::from(m.from_x)).signum() as i16,
            (u.y - i32::from(m.from_y)).signum() as i16,
        )
    }

    fn ship_in_approach(&self, i: usize, offset: (i16, i16), range: u32) -> bool {
        if range == 0 {
            return false;
        }
        let u = &self.units[i];
        let agent = &self.agents[i];
        let contact = |target| {
            self.index_of(target)
                .map_or((u.x, u.y), |t| (self.units[t].x, self.units[t].y))
        };
        let goal = match agent.order {
            Order::Move { x, y } => (x, y),
            // Bombardment stops at the firing position short of the target.
            Order::AttackGround { x, y, .. } => agent
                .firing_goal
                .map_or((x, y), |(gx, gy)| (i32::from(gx), i32::from(gy))),
            Order::Attack { target } | Order::Repair { target } => contact(target),
            // Only area sentries pursue a contact. A passive contact during
            // a scatter belongs to the gun while the hull finishes its cell.
            Order::Guard { target } if self.is_area_watch(i) => {
                self.sentry_ship_goal(i).unwrap_or_else(|| contact(target))
            }
            _ => (u.x, u.y),
        };
        let dx = ((i64::from(u.x) - i64::from(goal.0)) * 256 + i64::from(offset.0)).unsigned_abs();
        let dy = ((i64::from(u.y) - i64::from(goal.1)) * 256 + i64::from(offset.1)).unsigned_abs();
        let r = u64::from(range);
        if dx >= r || dy >= r {
            return false;
        }
        let z = self.floor_at_offset(i, offset).0;
        let end = self
            .terrain_grid()
            .and_then(|g| g.get(goal.0, goal.1))
            .map_or(z, |cell| {
                let deck = cell.is_high_bridge()
                    && (agent.motion.flags & super::FLAG_ON_BRIDGE != 0
                        || self.needs_deck(i, goal));
                cell.surface_z(deck, 0, 0)
            });
        let dz = u64::from(z.abs_diff(end));
        (dx * dx).saturating_add(dy * dy).saturating_add(dz * dz) < r * r
    }

    fn ship_tick(&self, i: usize, mut sail: Sailing) -> Sailing {
        let a = &self.agents[i];
        let Some(rules) = a.naval.ship else {
            return Sailing::default();
        };
        let step = self.ship_step(i);
        let raw = a.spec.map_or(0, |s| s.speed);
        let base = (raw.min(100) * 256 / 100).min(255);
        let top = self.veteran_speed_at(i).apply_u16(base);
        let track = a.motion.track;
        let ground = self.is_ground_drive(i);
        let mode = if ground && matches!(a.order, Order::Idle) {
            Throttle::Coast
        } else if rules.accelerates
            && self.ship_in_approach(i, sail.offset(step, track.bend), rules.slowdown)
        {
            Throttle::Approach
        } else {
            Throttle::Cruise
        };
        sail.pay(rules, base, top, mode, ground);
        if let Some(bend) = track.bend {
            sail.advance_bend(bend, track.exiting());
        } else {
            let old = sail.distance;
            let paid = sail.advance_line(step.0 != 0 && step.1 != 0);
            if rules.brake_on_walls && a.motion.crush_layer == Some(false) {
                // Only a whole track sample entering the wall engages the
                // climb. If interpolation already crossed the boundary,
                // the next sample stays in the same cell.
                let boundary = if step.0 < 0 || step.1 < 0 { 129 } else { 128 };
                let u = &self.units[i];
                if old < boundary && paid >= boundary && self.can_crush_wall_at(i, u.x, u.y) {
                    sail.climbing_wall = true;
                }
            }
        }
        sail
    }

    /// The controller leases the destination for one tick at a time. Speed
    /// and the remaining distance are live values, so a fixed duration for
    /// the whole crossing would become stale on a replacement order.
    pub(super) fn start_ship(&mut self, i: usize) -> u16 {
        if self.is_ground_drive(i) {
            self.consume_ground_step(i);
        }
        let mut sail = self.agents[i].motion.sail;
        let track = self.agents[i].motion.track;
        if let Some(bend) = track.bend.filter(|_| track.exiting()) {
            // Still on the same curve. Change the origin of the offsets
            // and spend the remaining balance without throttling twice.
            sail.curve_offset = bend.offset(sail.sample);
            sail.phase = Phase::Crossing;
            sail.advance_bend(bend, true);
        } else {
            sail.sample = 0;
            sail.distance = 0;
            sail.climbing_wall = false;
            sail.curve_offset = track.bend.map_or((0, 0), |bend| bend.offset(0));
            sail.limit = if self.is_ground_drive(i) {
                let (rate, scale) = self.drive_surface_ratio(i);
                (u128::from(rate) * u128::from(DRIVE_FULL) / u128::from(scale)) as u64
            } else {
                u64::from(self.drive_track_pace(i, 1000)) * SEA_FULL / 1000
            };
            sail = self.ship_tick(i, sail);
        }
        if let Some(bend) = track.bend {
            self.set_rolling_heading(i, bend.heading(sail.sample));
        }
        let m = &mut self.agents[i].motion;
        m.sail = sail;
        m.stride = u16::from(sail.underway());
        m.stride
    }

    /// Return true while the current crossing still owns the move. At a
    /// center let the normal path finder admit the next cell on this tick.
    pub(super) fn advance_ship(&mut self, i: usize) -> bool {
        let previous = self.agents[i].motion.sail;
        if !self.is_ship_drive(i) {
            self.agents[i].motion.sail = Sailing::default();
            return false;
        }
        if !previous.underway() {
            // A center handoff that entered a physical turn keeps the
            // engine running. Only the old track's balance is discarded.
            // A stop cancels the turn even if a new order immediately follows.
            let a = &mut self.agents[i];
            a.motion.sail = if matches!(a.order, Order::Move { .. })
                && a.body.is_some_and(|body| body.turning && !body.scripted)
            {
                Sailing {
                    phase: Phase::Turning,
                    throttle: previous.throttle,
                    ..Sailing::default()
                }
            } else {
                Sailing::default()
            };
            return false;
        }
        let mut sail = self.ship_tick(i, previous);
        if let Some(bend) = self.agents[i].motion.track.bend {
            self.set_rolling_heading(i, bend.heading(sail.sample));
        }
        let a = &mut self.agents[i];
        // At rest the worker retains its final throttle, even if the player
        // cancelled the route. Only the completed track loses its credit.
        if sail.phase == Phase::Handoff
            && a.worker
            && a.mobility != MOBILITY_WATER
            && (!a.motion.track.bending() || a.motion.track.exiting())
            && (matches!(a.order, Order::Idle)
                || matches!(a.order, Order::Move { x, y } if (x, y) == (self.units[i].x, self.units[i].y)))
        {
            sail = Sailing {
                throttle: sail.throttle,
                ..Sailing::default()
            };
        }
        a.motion.sail = sail;
        a.move_cooldown = u16::from(sail.underway());
        a.motion.stride = if sail.underway() {
            a.motion.stride.saturating_add(1)
        } else {
            0
        };
        if !sail.underway() {
            self.check_cloaked_entry(i);
        }
        sail.underway()
    }

    /// A recall taking over an interrupted drive starts a new drive cycle.
    /// Never cut short a paid crossing or disturb a newer movement order.
    pub fn finish_worker_drive_for_recall(&mut self, id: u32) {
        let Some(i) = self.index_of(id) else { return };
        let a = &mut self.agents[i];
        if a.worker && matches!(a.order, Order::Idle) && a.motion.sail.phase == Phase::Idle {
            a.motion.sail.throttle = 0;
        }
    }

    pub(super) fn ship_samples(&self, i: usize) -> Option<[(i16, i16); 2]> {
        let sail = self.agents[i].motion.sail;
        if !sail.underway() || !self.is_ship_drive(i) {
            return None;
        }
        let step = self.ship_step(i);
        let bend = self.agents[i].motion.track.bend;
        Some([
            sail.offset(step, bend),
            self.ship_tick(i, sail).offset(step, bend),
        ])
    }
}

#[cfg(test)]
mod tests;
