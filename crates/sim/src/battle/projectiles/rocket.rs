//! Launch rails regenerate independently of missiles in flight.
//! Ordinary rounds do not carry a flight controller.
use super::{
    Battle, Flight, MissileSample,
    guidance::{Course, SCALE, bearing, half_bin_wave, phase_angle, wave},
};
use crate::battle::turret::DriveTurn;
use crate::battle::{AIR_TARGET_HEIGHT, KIND_TANK, MOBILITY_FLY, Unit, UnitSpec};
use crate::map::terrain::Cell;
use alloc::vec::Vec;

mod aircraft;

/// Socket position, hull orientation and local ground height at release.
pub(super) struct LaunchPose {
    pub origin: [i32; 3],
    pub yaw: u16,
    pub floor: i32,
}

/// Pitch and turn rate are 8192ths of a revolution. Height and length are leptons.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RocketRules {
    /// One-based aircraft type in the session catalog, or zero when unlisted.
    pub type_key: u16,
    /// The child aircraft owns its armour and health independently of the hull.
    pub strength: i32,
    pub armor: u8,
    pub sight: u16,
    pub dont_score: bool,
    pub immune_psionics: bool,
    pub immune_psionic_weapons: bool,
    pub ignore_auto: bool,
    /// Vertical launchers use the ordinary height gate, even with a running motor.
    pub height_gated: bool,
    pub count: u8,
    pub pause: u16,
    pub tilt: u16,
    pub raise: i16,
    pub initial: i16,
    pub final_pitch: i16,
    pub turn: u16,
    /// Signed Q8 remainder after rounding the pitch step to a phase bin.
    pub turn_fraction: i8,
    /// Thousandths of the launcher's Q8 acceleration step. Keep the
    /// fractional impulse until after the motor has accumulated it.
    pub acceleration_fraction: i16,
    /// Aircraft yaw rate in 256ths of a turn per tick. Zero snaps to the new bearing.
    pub rot: u8,
    pub altitude: u16,
    pub body: u16,
    pub lazy: bool,
    /// Time before the spawn manager detaches the child. This can differ
    /// from the aerodynamic pause and tilt of the missile itself.
    pub release: u32,
    pub second_offset: [i16; 3],
    pub regen: u16,
    pub alternate: bool,
}

// The manager visits all children as one group. After the last launch it
// hands them off together, then replaces them on the same visit. Returning
// to idle and acquiring a new volley each take one manager update.
const MANAGER_PERIOD: u32 = 10;
const FIRST_FILL: u32 = 2 * MANAGER_PERIOD;
const MOTOR_SCALE: i32 = 256_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Aim {
    Target(u32),
    Ground(i32, i32),
}

pub(super) struct Rack {
    refill: u32,
    designate: u32,
    pending: Option<(u32, Aim)>,
    child_type: u16,
    reports: Vec<u16>,
    count: u8,
    launched: u8,
    alternate: bool,
}

impl Rack {
    fn new(kind: RocketRules, tick: u32) -> Self {
        // The first visit follows placement. Filling an empty rack takes
        // two visits, and its first target can be accepted on the fill visit.
        let refill = tick.saturating_add(1 + FIRST_FILL);
        Self {
            refill,
            designate: refill,
            pending: None,
            child_type: kind.type_key,
            reports: Vec::new(),
            count: kind.count,
            launched: kind.count,
            alternate: kind.alternate,
        }
    }

    fn used(&self, tick: u32) -> u8 {
        if tick >= self.refill {
            0
        } else {
            self.launched
        }
    }

    fn ready(&mut self, tick: u32, aim: Aim) -> Option<usize> {
        let next = self.used(tick);
        if next >= self.count {
            return None;
        }
        // Later sockets of a volley use the weapon's burst spacing.
        if next != 0 {
            return Some(usize::from(next));
        }
        let age = tick.checked_sub(self.designate)?;
        if !age.is_multiple_of(MANAGER_PERIOD) {
            return None;
        }
        // An order can be cancelled or redirected between manager visits.
        // Never release against a stale contact after a missed visit.
        let prior = self.pending.replace((tick, aim));
        prior
            .filter(|&(at, target)| tick - at == MANAGER_PERIOD && aim == target)
            .map(|_| 0)
    }

    fn fire(&mut self, index: usize, tick: u32, kind: RocketRules) {
        self.launched = index as u8 + 1;
        self.pending = None;
        let visits = |duration: u32| {
            duration
                .div_ceil(MANAGER_PERIOD)
                .saturating_mul(MANAGER_PERIOD)
        };
        self.refill = tick
            .saturating_add(visits(kind.release))
            .saturating_add(visits(u32::from(kind.regen)));
        self.designate = self.refill.saturating_add(MANAGER_PERIOD);
    }
}

/// In-flight ordnance outlives the launching slot and even the launcher.
/// Slot zero in a Flight means ordinary ordnance. Reuse storage without
/// enlarging every conventional projectile by a full rocket controller.
#[derive(Default)]
pub(super) struct Rockets {
    trail_clock: (u32, u32),
    takeoff_clock: (u32, u32),
    live: Vec<Rocket>,
    free: Vec<u32>,
    next_id: u32,
    refills: alloc::collections::BTreeSet<(u32, u32)>,
    departures: Vec<aircraft::Departure>,
}

impl Rockets {
    fn launch(&mut self, rocket: Rocket) -> u32 {
        if let Some(key) = self.free.pop() {
            self.live[(key - 1) as usize] = rocket;
            key
        } else {
            self.live.push(rocket);
            self.live.len() as u32
        }
    }
}

#[derive(Clone, Copy)]
struct Rocket {
    /// Stable roster id from tilt until detonation. Independent of rack reuse.
    aircraft: u32,
    report: u16,
    exit: Option<(i32, i32)>,
    /// On an airborne kill the airframe starts rolling, but its warhead
    /// still belongs to the motor until the next movement visit.
    crash_spin: Option<(i32, i32)>,
    last_lift: Option<u32>,
    last_trail: Option<u32>,
    kind: RocketRules,
    launched: u32,
    position: [i32; 3],
    target: [i32; 3],
    ceiling: i32,
    heading: u16,
    yaw: DriveTurn,
    pitch_q8: i32,
    speed: i32,
    cap: i32,
    acceleration: i32,
    cruise_distance: i32,
    diving: bool,
}

fn direction(phase_q8: i32) -> (i64, i64) {
    half_bin_wave(phase_q8 / 128)
}

impl RocketRules {
    // Only a pause can transition into a vertical lift. With no pause,
    // even a tube launcher proceeds directly to the ordinary tilt.
    fn lifts(self) -> bool {
        self.height_gated && self.pause != 0
    }

    // Vertical tubes begin to rise on the visit following the pause.
    fn tilt_start(self) -> u32 {
        u32::from(self.pause) + u32::from(self.lifts())
    }

    fn motor_start(self) -> u32 {
        self.tilt_start() + u32::from(self.tilt)
    }
}

impl Rocket {
    fn azimuth(&self) -> (i64, i64) {
        let (s, c) = wave(self.yaw.sample(self.heading) as i16);
        (c, -s)
    }

    fn direction(self) -> [i64; 3] {
        let (cy, sy) = self.azimuth();
        let (sz, cz) = direction(self.pitch_q8);
        [cy * cz / SCALE, sy * cz / SCALE, sz]
    }

    // The motor and the warhead project along the same axis. Quantize
    // horizontal reach first, then truncate the absolute world coordinates.
    fn along_axis(&self, length: i32) -> [i32; 3] {
        let (s, c) = direction(self.pitch_q8);
        let reach = c * i64::from(length) / SCALE;
        let (x, y) = self.azimuth();
        let offset = [x * reach, y * reach, s * i64::from(length)];
        core::array::from_fn(|axis| {
            let bias = if axis < 2 { 128 } else { 0 };
            let world = i64::from(self.position[axis]) + bias;
            ((world * SCALE + offset[axis]) / SCALE - bias) as i32
        })
    }

    fn nose(&self) -> [i32; 3] {
        self.along_axis(i32::from(self.kind.body))
    }

    fn motor_age(&self, tick: u32) -> Option<u32> {
        tick.checked_sub(self.launched)?
            .checked_sub(self.kind.motor_start())
    }

    // A skipped visit delays the next puff and starts a new interval.
    // Vertical lift ends one visit before the first powered displacement.
    fn exhaust(&mut self, tick: u32) {
        let age = tick.saturating_sub(self.launched);
        let ignition = u32::from(self.kind.pause) + u32::from(self.kind.tilt);
        let rising = self.kind.lifts();
        if rising && age <= ignition && self.last_lift.is_none_or(|t| tick.saturating_sub(t) >= 24)
            || !rising && age >= ignition && self.last_lift.is_none()
        {
            self.last_lift = Some(tick);
        }
        if age >= ignition && self.last_trail.is_none_or(|t| tick.saturating_sub(t) >= 3) {
            self.last_trail = Some(tick);
        }
    }

    // A tube produces a launch puff separately from the lift sequence.
    fn takeoff_puffs(&self, tick: u32) -> u8 {
        u8::from(self.last_lift == Some(tick))
            + u8::from(self.kind.height_gated && self.launched == tick)
    }

    fn sample(self, tick: u32, from: u32, slot: u8) -> MissileSample {
        // At vertical pitch the axial heading is independent of motion.
        // Preserve it without adding horizontal drift to the flight sample.
        let velocity = self.direction().map(|n| {
            (n * i64::from(self.speed.max(MOTOR_SCALE)) / SCALE * 4096 / i64::from(MOTOR_SCALE))
                as i32
        });
        let drop_facing = (velocity[0] == 0 && velocity[1] == 0).then(|| {
            let heading = self.yaw.sample(self.heading);
            (heading.wrapping_neg().wrapping_add(1024) >> 11) as u8
        });
        MissileSample {
            motor_age: self.motor_age(tick),
            drop_facing,
            takeoff_puffs: self.takeoff_puffs(tick),
            trail: self.last_trail == Some(tick),
            from,
            launched: self.launched,
            tick,
            slot,
            position: self.position,
            velocity,
        }
    }

    fn advance(&mut self, tick: u32, surface: Option<Cell>) -> bool {
        let k = self.kind;
        let t = tick.saturating_sub(self.launched);
        let Some(age) = t.checked_sub(k.tilt_start()) else {
            return false;
        };
        if t < k.motor_start() {
            self.pitch_q8 = i32::from(k.initial) * 256
                + ((i64::from(k.final_pitch - k.initial) * 256 * i64::from(age))
                    / i64::from(k.tilt)) as i32;
            // A vertical tube spends the final preparation visit igniting.
            if k.lifts() && t + 1 < k.motor_start() {
                self.position[2] += i32::from(k.raise);
            }
            return false;
        }
        // The transition to powered flight ends this visit. The first
        // acceleration happens on the next one. A vertical tube has
        // already spent this visit finishing the lift.
        if t == k.motor_start() && !k.lifts() {
            self.pitch_q8 = i32::from(k.final_pitch) * 256;
            return false;
        }
        let [dx, dy, dz] = core::array::from_fn(|axis| {
            i64::from(self.target[axis]) - i64::from(self.position[axis])
        });
        // The lazy trajectory uses whole leptons for progress but the
        // continuous slope for pitch. Compute the root once, retaining
        // fractional distance only during the curved portion.
        let planar = dx * dx + dy * dy;
        let distance_q16 = if k.lazy && self.cruise_distance != 0 {
            (i128::from(planar) << 32).isqrt() as i64
        } else {
            planar.isqrt() << 16
        };
        let distance = (distance_q16 >> 16) as i32;
        let turn = (i32::from(k.turn) * 256 + i32::from(k.turn_fraction)).max(0);
        let [x, y, z] = self.position;
        let floor = surface.map_or(0, |c| {
            c.surface_z(
                false,
                (x + 128).rem_euclid(256) - 128,
                (y + 128).rem_euclid(256) - 128,
            )
        });
        self.yaw.advance();
        if !self.diving {
            self.speed = if self.acceleration == 0 {
                self.cap
            } else {
                self.speed.saturating_add(self.acceleration).min(self.cap)
            };
        }
        if self.cruise_distance == 0 {
            // The climb visit still travels along the launch rail. Levelling
            // begins on the next visit, after crossing the local altitude.
            self.pitch_q8 = i32::from(k.final_pitch) * 256;
            let ceiling = surface.map_or(self.ceiling, |_| floor + i32::from(k.altitude));
            if z >= ceiling {
                self.cruise_distance = distance.max(1);
            }
        } else {
            if z <= floor {
                return true;
            }
            // Test the current nose before changing pitch or advancing.
            // A bridge over the destination's floor presents its deck.
            if k.lazy || self.diving {
                let nose = self.nose()[2];
                if nose <= self.target[2]
                    || surface.is_some_and(|c| {
                        c.is_high_bridge()
                            && c.surface_z(false, 0, 0) == self.target[2]
                            && nose <= c.surface_z(true, 0, 0)
                    })
                {
                    return true;
                }
                if k.lazy {
                    let goal = if distance == 0 {
                        -2048 << 16
                    } else {
                        phase_angle(dz << 16, distance_q16)
                    };
                    let climb = i64::from(k.final_pitch) << 16;
                    let blend =
                        (climb - goal) * i64::from(distance) / i64::from(self.cruise_distance);
                    self.pitch_q8 = ((goal + blend) / 256) as i32;
                } else {
                    let goal = if distance == 0 {
                        -2048
                    } else {
                        (2048 - i32::from(bearing(dz, i64::from(distance))) / 8).clamp(-2048, 2048)
                    } * 256;
                    self.pitch_q8 += (goal - self.pitch_q8).clamp(-turn, turn);
                }
            }
            if !self.diving {
                if !k.lazy {
                    self.pitch_q8 = (self.pitch_q8 - turn).max(0);
                    self.diving = i64::from(distance) <= -dz;
                }
                let desired = bearing(-dy, dx) as u16;
                if desired != self.heading {
                    self.yaw = DriveTurn::begin(
                        self.yaw.sample(self.heading),
                        desired,
                        u16::from(k.rot) * 45,
                    );
                    self.heading = desired;
                }
            }
        }
        self.position = self.along_axis(self.speed / MOTOR_SCALE);
        false
    }
}

impl Battle {
    pub(in crate::battle) fn retire_launcher(&mut self, id: u32) {
        if let Some(rack) = self.projectiles.racks.remove(&id) {
            self.projectiles.rockets.refills.remove(&(rack.refill, id));
        }
    }

    pub(in crate::battle) fn bind_rails(&mut self, id: u32, kind: Option<RocketRules>) {
        if let Some(kind) = kind {
            let rack = self
                .projectiles
                .racks
                .entry(id)
                .or_insert_with(|| Rack::new(kind, self.tick));
            if rack.count != kind.count
                || rack.child_type != kind.type_key
                || (!rack.reports.is_empty() && kind.strength <= 0)
            {
                self.projectiles.rockets.refills.remove(&(rack.refill, id));
                *rack = Rack::new(kind, self.tick);
            }
            if rack.reports.is_empty() && kind.strength > 0 {
                rack.reports = (0..kind.count)
                    .map(|_| self.scenario_rng.next_u32() as u16)
                    .collect();
            }
            rack.alternate = kind.alternate;
        } else if !self.projectiles.racks.is_empty() {
            self.retire_launcher(id);
        }
    }

    // Initial placement can turn before the first child is assigned. After
    // releasing a volley, a fixed mount must wait for a replacement.
    pub(in crate::battle) fn rail_reloading(&self, id: u32) -> bool {
        self.projectiles
            .racks
            .get(&id)
            .is_some_and(|rack| rack.designate > rack.refill && rack.used(self.tick) >= rack.count)
    }

    pub fn rocket_rack(&self, id: u32) -> Option<(usize, usize, bool)> {
        let rack = self.projectiles.racks.get(&id)?;
        Some((
            usize::from(rack.count - rack.used(self.tick)),
            usize::from(rack.count),
            rack.alternate,
        ))
    }

    pub(super) fn available_rail(
        &mut self,
        id: u32,
        target: u32,
        cell: (i32, i32),
    ) -> Option<usize> {
        let aim = if target == 0 {
            Aim::Ground(cell.0, cell.1)
        } else {
            Aim::Target(target)
        };
        self.projectiles.racks.get_mut(&id)?.ready(self.tick, aim)
    }

    /// Empty one rail of the launcher `id` and start its reload.
    pub(super) fn fire_rail(&mut self, id: u32, rail: usize, kind: RocketRules) -> u16 {
        let rack = self.projectiles.racks.get_mut(&id).expect("reserved rail");
        let refills = &mut self.projectiles.rockets.refills;
        refills.remove(&(rack.refill, id));
        rack.fire(rail, self.tick, kind);
        let Some(report) = rack.reports.get_mut(rail) else {
            return 0;
        };
        refills.insert((rack.refill, id));
        core::mem::take(report)
    }

    /// Replacement happens on the manager visit, including when the
    /// launcher has no target or the previous child is still in flight.
    pub(in crate::battle) fn replenish_rails(&mut self) {
        let refills = &mut self.projectiles.rockets.refills;
        while let Some(&(at, id)) = refills.first() {
            if at > self.tick {
                break;
            }
            refills.pop_first();
            if let Some(rack) = self.projectiles.racks.get_mut(&id) {
                for report in rack.reports.iter_mut().take(usize::from(rack.launched)) {
                    *report = self.scenario_rng.next_u32() as u16;
                }
            }
        }
    }

    pub(super) fn launch_rocket(
        &mut self,
        report: u16,
        kind: RocketRules,
        gun: &super::Ballistics,
        LaunchPose { origin, yaw, floor }: LaunchPose,
        target: [i32; 3],
    ) -> u32 {
        self.projectiles.rockets.launch(Rocket {
            aircraft: 0,
            report,
            exit: None,
            crash_spin: None,
            last_lift: None,
            last_trail: None,
            kind,
            launched: self.tick,
            position: origin,
            target,
            ceiling: floor + i32::from(kind.altitude),
            // The socket uses the continuous hull orientation. Its child
            // receives the nearest of the 256 aircraft headings.
            heading: DriveTurn::heading(yaw).wrapping_add(128) & !255,
            yaw: DriveTurn::default(),
            pitch_q8: i32::from(kind.initial) * 256,
            speed: 0,
            cap: i32::from(gun.speed_256).saturating_mul(MOTOR_SCALE),
            acceleration: (i32::from(gun.acceleration_q8) * 1000
                + i32::from(kind.acceleration_fraction))
            .max(0),
            cruise_distance: 0,
            diving: false,
        })
    }

    pub(super) fn rocket_sample(&self, flight: &Flight) -> Option<MissileSample> {
        let rocket = self
            .projectiles
            .rockets
            .live
            .get(flight.rocket.checked_sub(1)? as usize)?;
        if rocket.aircraft != 0
            && self
                .index_of(rocket.aircraft)
                .is_none_or(|i| self.units[i].hp <= 0)
        {
            return None;
        }
        Some(rocket.sample(self.tick, flight.from_id, flight.slot))
    }

    pub fn set_rocket_exhaust_clocks(&mut self, takeoff: (u32, u32), trail: (u32, u32)) {
        self.projectiles.rockets.takeoff_clock = takeoff;
        self.projectiles.rockets.trail_clock = trail;
    }

    pub(super) fn stamp_rocket_exhaust(&self, index: u32, stamp: &mut super::super::SyncStamp) {
        if let Some(r) = self.projectiles.rockets.live.get((index - 1) as usize) {
            stamp.word(r.last_lift.unwrap_or(u32::MAX));
            stamp.word(r.last_trail.unwrap_or(u32::MAX));
        }
    }

    pub(super) fn fly_rocket(&mut self, flight: &mut Flight) -> Course {
        let slot = (flight.rocket - 1) as usize;
        let [x, y, _] = self.projectiles.rockets.live[slot].position;
        let surface = self
            .terrain_grid()
            .and_then(|g| g.get((x + 128).div_euclid(256), (y + 128).div_euclid(256)))
            .copied();
        let rocket = &mut self.projectiles.rockets.live[slot];
        let hit = rocket.advance(self.tick, surface);
        let x = rocket.position[0].saturating_add(128).div_euclid(256);
        let y = rocket.position[1].saturating_add(128).div_euclid(256);
        let outside = x < 0 || y < 0 || x >= self.width || y >= self.height;
        let aircraft = rocket.aircraft;
        let has_aircraft = rocket.kind.strength > 0;
        let index = (aircraft != 0).then(|| self.index_of(aircraft)).flatten();
        let intercepted = self.projectiles.rockets.live[slot].crash_spin.is_some()
            || (aircraft != 0 && index.is_none_or(|i| self.units[i].hp <= 0));
        // Interception ends the airframe after its motor visit. An exhaust
        // pulse due on this visit precedes the warhead and its debris.
        if !hit && !outside {
            // Timed images share the visit order with subsequent rounds,
            // including when no camera can see the launcher.
            let rocket = &mut self.projectiles.rockets.live[slot];
            rocket.exhaust(self.tick);
            let takeoff = rocket.takeoff_puffs(self.tick);
            let trail = rocket.last_trail == Some(self.tick);
            let (duration, step) = self.projectiles.rockets.takeoff_clock;
            for _ in 0..takeoff {
                self.admit_timed_animation(duration, step);
            }
            if trail {
                let (duration, step) = self.projectiles.rockets.trail_clock;
                self.admit_timed_animation(duration, step);
            }
        }
        if !hit && !outside && !intercepted {
            if has_aircraft {
                self.track_rocket(flight, index, x, y);
            }
            return Course::Flying;
        }
        if let Some(i) = index.filter(|_| !intercepted) {
            self.expire_combat_target(aircraft);
            self.units[i].hp = 0;
        }
        let rocket = &self.projectiles.rockets.live[slot];
        flight.flight = self
            .tick
            .saturating_sub(rocket.launched)
            .min(u32::from(u16::MAX)) as u16;
        // Both normal and intercepted warheads explode at their actual nose.
        // A still-live target does not pull the explosion back to its centre.
        let nose = rocket.nose();
        flight.contact_point = Some(nose);
        flight.aim_x = nose[0].saturating_add(128).div_euclid(256);
        flight.aim_y = nose[1].saturating_add(128).div_euclid(256);
        if intercepted
            || !self.index_of(flight.to_id).is_some_and(|i| {
                self.units[i].hp > 0 && self.unit_covers_cell(i, flight.aim_x, flight.aim_y)
            })
        {
            flight.to_id = 0;
            flight.collision = super::ImpactCollision::None;
        }
        if intercepted {
            flight.targets = super::TARGETS_ALL;
        }
        // A rocket above a crossing can hit the span even when its blast
        // cannot reach the riverbed. A burst below the deck still uses the floor.
        let floor = self
            .terrain_grid()
            .and_then(|grid| grid.get(flight.aim_x, flight.aim_y))
            .map_or(0, |cell| {
                let deck = cell.is_high_bridge()
                    && Self::reaches_bridge_height(cell.surface_z(true, 0, 0), nose[2]);
                cell.surface_z(deck, 0, 0)
            });
        if nose[2].saturating_sub(floor) > i32::from(flight.spread_256) {
            flight.wall = false;
            flight.wall_absolute = false;
            flight.wood = false;
        }
        self.projectiles.rockets.free.push(flight.rocket);
        if outside {
            Course::Expired
        } else {
            Course::Impact
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descending_round() -> Rocket {
        Rocket {
            aircraft: 0,
            report: 0,
            exit: None,
            crash_spin: None,
            last_lift: None,
            last_trail: None,
            kind: RocketRules {
                body: 128,
                turn: 65,
                ..Default::default()
            },
            launched: 0,
            position: [768, 768, 101],
            target: [790, 768, 0],
            ceiling: 768,
            heading: DriveTurn::heading(270 * 32),
            yaw: DriveTurn::default(),
            pitch_q8: -1024 * 256,
            speed: 32 * MOTOR_SCALE,
            cap: 32 * MOTOR_SCALE,
            acceleration: 0,
            cruise_distance: 2048,
            diving: true,
        }
    }

    fn launchers() -> Battle {
        let mut b = Battle::new(
            5,
            5,
            (1..=2)
                .map(|id| Unit {
                    id,
                    x: id as i32,
                    y: 2,
                    side: 1,
                    hp: 20,
                    kind: KIND_TANK,
                })
                .collect(),
            alloc::vec![false; 25],
        );
        b.seed_scenario(12);
        b
    }

    #[test]
    fn fixed_mount_can_face_during_placement_but_not_while_all_sockets_reload() {
        let mut b = launchers();
        let kind = RocketRules {
            count: 2,
            strength: 10,
            release: 27,
            regen: 38,
            ..Default::default()
        };
        b.bind_rails(1, Some(kind));
        assert!(!b.rail_reloading(1));
        b.tick = 31;
        b.fire_rail(1, 0, kind);
        assert!(!b.rail_reloading(1));
        b.fire_rail(1, 1, kind);
        assert!(b.rail_reloading(1));
        b.tick = 100;
        assert!(b.rail_reloading(1));
        b.tick += 1;
        assert!(!b.rail_reloading(1));
    }

    #[test]
    fn child_identity_is_allocated_on_fill_and_replaced_only_on_refill() {
        let mut b = launchers();
        let mut expected = b.scenario_rng.clone();
        let kind = RocketRules {
            count: 2,
            type_key: 5,
            strength: 10,
            release: 27,
            regen: 38,
            ..Default::default()
        };
        let ids = [1, 2].map(|id| {
            b.bind_rails(id, Some(kind));
            b.bind_rails(id, Some(kind));
            [expected.next_u32() as u16, expected.next_u32() as u16]
        });
        assert_eq!(b.scenario_rng, expected);
        b.tick = 31;
        assert_eq!(b.fire_rail(2, 0, kind), ids[1][0]);
        assert_eq!(b.fire_rail(1, 0, kind), ids[0][0]);
        b.retire_launcher(2);
        b.tick = 100;
        b.replenish_rails();
        assert_eq!(b.scenario_rng, expected);
        b.tick += 1;
        b.replenish_rails();
        b.replenish_rails();
        let fresh = expected.next_u32() as u16;
        assert_eq!(b.scenario_rng, expected);
        assert!(b.projectiles.rockets.refills.is_empty());
        assert_eq!(b.projectiles.racks[&1].reports, [fresh, ids[0][1]]);
    }

    #[test]
    fn only_an_airborne_loss_can_start_a_single_crash_on_the_same_round() {
        let mut b = launchers();
        let mut r = descending_round();
        r.aircraft = 1;
        let key = b.projectiles.rockets.launch(r);
        b.agents[0].naval.rocket_key = key;
        b.agents[1].naval.rocket_key = key;
        b.agents[1].motion.air_height = 320;
        let before = b.scenario_rng.clone();
        b.begin_rocket_crash(1);
        b.begin_rocket_crash(0);
        assert_eq!(b.scenario_rng, before);
        b.agents[0].motion.air_height = 320;
        b.begin_rocket_crash(0);
        let after = b.scenario_rng.clone();
        assert_ne!(before, after);
        b.begin_rocket_crash(0);
        assert_eq!(after, b.scenario_rng);
        let (roll, pitch) = b.projectiles.rockets.live[0].crash_spin.unwrap();
        assert!((100_000..=250_000).contains(&roll.abs()));
        assert!((0..=100_000).contains(&pitch));
        assert_eq!(b.wreck_poses().count(), 0);
    }

    #[test]
    fn vertical_rockets_keep_their_heading_without_drifting() {
        let mut r = descending_round();
        for (heading, facing) in [(0, 0), (16384, 24), (32768, 16), (49152, 8), (65535, 0)] {
            r.heading = heading;
            r.pitch_q8 = 2048 * 256;
            let s = r.sample(1, 1, 0);
            assert_eq!(s.drop_facing, Some(facing));
            assert_eq!(&s.velocity[..2], &[0, 0]);
            assert!(s.velocity[2] > 0);
            r.pitch_q8 /= 2;
            assert_eq!(r.sample(2, 1, 0).drop_facing, None);
        }
    }

    #[test]
    fn exhaust_resets_from_the_next_visit_and_does_not_replay_missed_puffs() {
        let mut r = descending_round();
        r.kind.pause = 2;
        r.kind.tilt = 4;
        r.kind.raise = 1;
        r.kind.height_gated = true;
        for t in [0, 5, 6, 7, 8, 10, 11, 12, 13] {
            r.exhaust(t);
            let s = r.sample(t, 1, 0);
            assert_eq!(s.takeoff_puffs, if t == 0 { 2 } else { 0 });
            assert_eq!(s.trail, matches!(t, 6 | 10 | 13));
        }
        assert!(!r.sample(16, 1, 0).trail);
    }

    #[test]
    fn zero_pause_uses_tilt_without_vertical_travel() {
        let mut r = descending_round();
        r.kind.height_gated = true;
        r.kind.pause = 0;
        r.kind.tilt = 12;
        r.kind.raise = 3;
        let origin = r.position;
        for t in 0..=12 {
            r.exhaust(t);
            assert!(!r.advance(t, None));
            assert_eq!(r.position, origin);
            assert_eq!(r.takeoff_puffs(t), u8::from(matches!(t, 0 | 12)));
            assert_eq!(r.last_trail, (t == 12).then_some(t));
        }
    }

    #[test]
    fn an_interception_visits_the_motor_before_the_warhead() {
        for (last_pulse, emits) in [(None, true), (Some(1), false)] {
            let mut b = Battle::new(7, 7, alloc::vec![], alloc::vec![false; 49]);
            b.set_rocket_exhaust_clocks((0, 0), (40, 2));
            let mut r = descending_round();
            r.kind.tilt = 2;
            r.position[2] = 768;
            r.crash_spin = Some((1, 0));
            r.last_trail = last_pulse;
            let key = b.projectiles.rockets.launch(r);
            b.tick = 2;
            let mut shot = Flight {
                rocket: key,
                ..Default::default()
            };
            assert!(matches!(b.fly_rocket(&mut shot), Course::Impact));
            assert_eq!(b.projectiles.animations.len(), usize::from(emits));
        }
    }

    #[test]
    fn active_exhaust_occupies_its_own_visit_between_a_rocket_and_a_round() {
        for (duration, should_wait) in [(0, true), (6, false)] {
            let mut b = Battle::new(7, 7, alloc::vec![], alloc::vec![false; 49]);
            b.set_rocket_exhaust_clocks((0, 0), (duration, 2));
            let mut r = descending_round();
            r.kind.tilt = 2;
            r.kind.final_pitch = 1024;
            r.position[2] = 768;
            let key = b.projectiles.rockets.launch(r);
            b.projectiles.flights.push(Flight {
                rocket: key,
                ..Default::default()
            });
            b.tick = 1;
            b.visit_projectiles(0);
            assert!(b.projectiles.animations.is_empty());
            b.tick = 2;
            b.visit_projectiles(0);
            assert_eq!(b.projectiles.animations.len(), usize::from(duration != 0));
            b.projectiles.rockets.live[0].position[0] = -1024;
            b.projectiles.flights.push(Flight {
                due_tick: 42,
                ..Default::default()
            });
            b.tick = 3;
            b.visit_projectiles(0);
            assert_eq!(b.projectiles.flights.len(), 1);
            assert_eq!(
                b.projectiles.flights[0].due_tick,
                42 + u32::from(should_wait)
            );
        }
    }

    #[test]
    fn terminal_pitch_preserves_sub_lepton_slope_for_warhead_position() {
        let mut r = descending_round();
        r.kind.lazy = true;
        r.kind.final_pitch = 1024;
        r.kind.body = 256;
        r.position = [0, 0, 1268];
        r.target = [84, 14, 1000];
        r.cruise_distance = 3767;
        r.speed = 38 * MOTOR_SCALE;
        r.cap = r.speed;
        assert!(!r.advance(1, None));
        // The centre travels 36 leptons down, but the 256-lepton nose
        // projects another 240. Truncating the slope first gives 241.
        assert_eq!(r.position[2], 1232);
        assert_eq!(r.nose()[2], 992);
    }

    #[test]
    fn terminal_contact_samples_the_nose_before_steering_and_ignores_planar_proximity() {
        let mut r = descending_round();
        // Already closer than one body length, but the nose is still clear.
        assert_eq!(r.nose(), [858, 768, 10]);
        assert!(!r.advance(1, None));
        let point = r.nose();
        assert!(point[2] < 0 && point[0] > r.target[0]);
        assert!(r.advance(2, None));
        assert_eq!(r.nose(), point);
    }

    #[test]
    fn bridge_contact_requires_the_destination_to_share_the_cell_floor() {
        let bridge = Cell {
            bridge: crate::map::terrain::BridgeDeck::High,
            bridge_elev: 4,
            ..Cell::default()
        };
        let mut r = descending_round();
        r.position[2] = bridge.surface_z(true, 0, 0) + 60;
        assert!(r.nose()[2] < bridge.surface_z(true, 0, 0));
        assert!(r.advance(1, Some(bridge)));
        r.target[2] += 104;
        assert!(!r.advance(1, Some(bridge)));
    }

    #[test]
    fn pitch_and_yaw_have_independent_rates_and_a_dive_keeps_its_course() {
        let mut r = descending_round();
        r.position[2] = 768;
        r.target = [768, 3072, 0];
        r.diving = false;
        r.pitch_q8 = 1024 * 256;
        r.kind.turn_fraction = 67;
        r.kind.rot = 4;
        let mut snap = r;
        snap.kind.rot = 0;
        assert!(!r.advance(1, None));
        assert!(!snap.advance(1, None));
        assert_eq!(r.pitch_q8, 1024 * 256 - 65 * 256 - 67);
        assert_eq!(r.pitch_q8, snap.pitch_q8);
        assert!(r.position[0] > snap.position[0] && r.position[1] < snap.position[1]);
        r.diving = true;
        let course = r.heading;
        r.target[0] += 1024;
        assert!(!r.advance(2, None));
        assert_eq!(r.heading, course);
    }

    #[test]
    fn signed_pitch_keeps_the_half_bin_through_the_dive() {
        use super::super::guidance::phase_wave;
        for (angle, bin) in [
            (0, 0),
            (127, 0),
            (128, 1),
            (-127, 0),
            (-128, 1),
            (-256, 8191),
            (-384, 8191),
            (-512, 8190),
            (-640, 8191),
            (-2048 * 256, 6144),
            (2048 * 256, 2048),
        ] {
            assert_eq!(direction(angle), phase_wave(bin));
        }
    }

    #[test]
    fn designation_cannot_survive_a_missed_visit_or_substitute_target() {
        let kind = RocketRules {
            count: 1,
            release: 60,
            regen: 400,
            ..Default::default()
        };
        let mut rack = Rack::new(kind, 0);
        let target = Aim::Target(4);
        let ground = Aim::Ground(7, 8);
        assert_eq!(rack.ready(20, target), None);
        assert_eq!(rack.ready(21, target), None);
        assert_eq!(rack.ready(31, ground), None);
        assert_eq!(rack.ready(51, ground), None);
        assert_eq!(rack.ready(61, ground), Some(0));
        rack.fire(0, 61, kind);
        assert_eq!(rack.ready(521, target), None);
        assert_eq!(rack.ready(531, target), None);
        assert_eq!(rack.ready(541, target), Some(0));
    }

    #[test]
    fn salvo_replaces_both_children_before_starting_another_attack() {
        let kind = RocketRules {
            count: 2,
            release: 80,
            regen: 80,
            ..Default::default()
        };
        let mut rack = Rack::new(kind, 0);
        let aim = Aim::Target(10);
        assert_eq!(rack.used(20), 2);
        assert_eq!(rack.used(21), 0);
        assert_eq!(rack.ready(41, aim), None);
        assert_eq!(rack.ready(51, aim), Some(0));
        rack.fire(0, 51, kind);
        assert_eq!(rack.ready(71, aim), Some(1));
        rack.fire(1, 71, kind);
        assert_eq!(rack.used(230), 2);
        assert_eq!(rack.used(231), 0);
        assert_eq!(rack.ready(241, aim), None);
        assert_eq!(rack.ready(250, aim), None);
        assert_eq!(rack.ready(251, aim), Some(0));
    }

    #[test]
    fn tilt_climb_and_terminal_flight_are_distinct_for_land_and_sea_rails() {
        for (pause, tilt, initial, final_pitch, raise, lazy) in [
            (0, 60, 430, 1024, 0, true),
            (20, 60, 0, 1024, 0, false),
            (20, 100, 2048, 2048, 1, false),
        ] {
            let mut r = Rocket {
                aircraft: 0,
                report: 0,
                exit: None,
                crash_spin: None,
                last_lift: None,
                last_trail: None,
                kind: RocketRules {
                    pause,
                    tilt,
                    initial,
                    final_pitch,
                    raise,
                    height_gated: raise != 0,
                    lazy,
                    turn: 65,
                    body: 128,
                    ..Default::default()
                },
                launched: 0,
                position: [0, 0, 0],
                target: [12 * 256, -6 * 256, 0],
                ceiling: 768,
                heading: 16384,
                yaw: DriveTurn::default(),
                pitch_q8: i32::from(initial) * 256,
                speed: 0,
                cap: 38 * MOTOR_SCALE,
                acceleration: 2 * MOTOR_SCALE / 5,
                cruise_distance: 0,
                diving: false,
            };
            let ignition = u32::from(pause + tilt) + u32::from(raise != 0);
            for t in 0..ignition {
                assert!(!r.advance(t, None));
                assert_eq!(r.position[0], 0);
                assert!(r.sample(t, 1, 0).motor_age.is_none());
            }
            assert_eq!(r.position[2], i32::from(raise) * i32::from(tilt - 1));
            let mut high = 0;
            let impact = (ignition..600).find(|&t| {
                assert_eq!(r.sample(t, 1, 0).motor_age, Some(t - ignition));
                high = high.max(r.position[2]);
                let boosting = high < r.ceiling;
                let hit = r.advance(t, None);
                if raise == 0 && t <= ignition + 5 {
                    // At 0.4 leptons per visit, a 45-degree rail only
                    // clears the first whole lepton on the fifth impulse.
                    let age = t - ignition;
                    assert_eq!(r.speed, age as i32 * (2 * MOTOR_SCALE / 5));
                    assert_eq!(r.position[2], i32::from(age == 5));
                }
                if boosting {
                    assert_eq!(r.heading, 16384);
                    assert_eq!(r.position[1], 0);
                }
                hit
            });
            assert!(impact.is_some());
            assert!(high >= 768 && r.pitch_q8 < 0 && r.position[1] < 0);
        }
    }
}
