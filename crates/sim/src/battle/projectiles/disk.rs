//! Circular lasers advance two fronts around a moving emitter. The reload
//! belongs to the launch, while the warhead belongs to their meeting.
use super::{Battle, Flight, Shot, ShotEffect, WAVE_SCALE, mount_bearing, phase_wave};
use crate::battle::{KIND_BASE, SyncStamp, range_square};

const SECTORS: u8 = 16;
const HALF: u8 = SECTORS / 2;
const RADIUS: i64 = 240;

#[derive(Clone, Copy)]
pub(super) struct Charge {
    round: Flight,
    profile: u32,
    range: u32,
    report: Option<(u16, u16)>,
    start: u8,
    phase: u8,
}

impl Charge {
    pub(super) fn stamp(&self, state: &mut SyncStamp) {
        state.word(self.round.from_id);
        state.word(self.round.to_id);
        state.point((self.round.aim_x, self.round.aim_y));
        state.word(self.round.payload_id);
        state.word(self.round.damage as u32);
        state.word(self.profile);
        state.word(self.range);
        state.word(u32::from(self.phase));
        state.word(self.round.due_tick);
    }
}

fn rim([x, y, z]: [i32; 3], sector: u8) -> [i32; 3] {
    let (sin, cos) = phase_wave(8192 * usize::from(sector % SECTORS) / usize::from(SECTORS));
    let scaled = |v: i64| (v * RADIUS / WAVE_SCALE) as i32;
    [x + scaled(sin), y - scaled(cos), z]
}

impl Battle {
    /// Endpoints are sampled at emission, in world leptons. Presentation
    /// samples don't count as fresh weapon releases or spend ammunition.
    pub fn disk_segments(&self) -> &[(Shot, [[i32; 3]; 2])] {
        &self.projectiles.disk_segments
    }

    fn disk_target(&self, target: Option<usize>, round: &Flight) -> ([i32; 3], u64) {
        let mut point = self.missile_target(target, round.aim_x, round.aim_y);
        if let Some(i) = target.filter(|&i| self.units[i].kind == KIND_BASE) {
            let (w, h) = self
                .footprint(self.units[i].id)
                .map_or((1, 1), |f| (f.w, f.h));
            point[0] += (w - 1) * 128;
            point[1] += (h - 1) * 128;
            return (point, (w as u64 + h as u64) * 64);
        }
        (point, 0)
    }

    pub(super) fn start_disk(
        &mut self,
        source: usize,
        target: Option<usize>,
        mut round: Flight,
        profile: u32,
        range: i32,
        report: Option<(u16, u16)>,
    ) {
        let [x, y, _] = self.missile_target(Some(source), 0, 0);
        let ([tx, ty, _], _) = self.disk_target(target, &round);
        let bearing = mount_bearing(i64::from(y - ty), i64::from(tx - x)) as u16;
        // Begin opposite the target, rounded to the nearest facet.
        let face = (bearing.wrapping_add(2048) >> 12) as u8;
        round.due_tick = self.tick.saturating_add(1);
        self.projectiles.disks.push(Charge {
            round,
            profile,
            range: range.max(0) as u32,
            report,
            start: (face + HALF) % SECTORS,
            phase: 0,
        });
    }

    pub(super) fn advance_disks(&mut self) {
        self.projectiles.disk_segments.clear();
        // Newer charges resolve first. Compact towards the end to preserve
        // launch order for surviving beams without allocating a second list.
        let len = self.projectiles.disks.len();
        let mut write = len;
        for read in (0..len).rev() {
            let mut charge = self.projectiles.disks[read];
            if self.tick >= charge.round.due_tick && !self.visit_disk(&mut charge) {
                continue;
            }
            write -= 1;
            self.projectiles.disks[write] = charge;
        }
        if write > 0 {
            self.projectiles.disks.copy_within(write.., 0);
            self.projectiles.disks.truncate(len - write);
        }
    }

    fn visit_disk(&mut self, charge: &mut Charge) -> bool {
        let mut round = charge.round;
        let Some(source) = self.index_of(round.from_id) else {
            return false;
        };
        let unit = self.units[source];
        if unit.hp <= 0 || unit.in_parasite_limbo() || self.agents[source].naval.crash_left != 0 {
            return false;
        }
        let target = if round.to_id == 0 {
            None
        } else {
            let Some(i) = self.index_of(round.to_id) else {
                return false;
            };
            if self.units[i].hp <= 0 || self.units[i].in_parasite_limbo() {
                return false;
            }
            round.aim_x = self.units[i].x;
            round.aim_y = self.units[i].y;
            Some(i)
        };

        // The original lock is independent of later orders. Only an invalid
        // endpoint or leaving range interrupts the pulses once released.
        let center = self.missile_target(Some(source), 0, 0);
        let (end, extra) = self.disk_target(target, &round);
        let mut delta = center;
        if self.air_target(source) {
            delta[2] = end[2];
        }
        let distance = delta.iter().zip(end).fold(0u64, |sum, (&a, b)| {
            sum.saturating_add(u64::from(a.abs_diff(b)).pow(2))
        });
        if range_square(distance) >= (u64::from(charge.range) + extra + 1).saturating_pow(2) {
            return false;
        }

        let Some(profile) = self.laser_profile(charge.profile).copied() else {
            return false;
        };
        let mut ray = profile.trace(unit.side, self.controlling_house(source));
        let complete = charge.phase == HALF;
        if !complete {
            ray.duration = u16::from(HALF - charge.phase);
        }
        let shot = Shot {
            from: unit.id,
            to: if complete { round.to_id } else { unit.id },
            x: unit.x,
            y: unit.y,
            tx: if complete { round.aim_x } else { unit.x },
            ty: if complete { round.aim_y } else { unit.y },
            tick: self.tick,
            flight: 0,
            style: 0,
            anim: [0; 16],
            slot: round.slot,
            yaw32: 0,
            hull_yaw32: 0,
            effect: ShotEffect {
                report: if complete { charge.report } else { None },
                elite: round.elite,
                gunner_mode: round.gunner_mode,
                laser: Some(ray),
                ..ShotEffect::default()
            },
            beam: Some(profile.color),
        };
        // The ring follows the first weapon socket. Range is measured from
        // the actor, independent of the height and offset of that socket.
        let mount = self.agents[source].ballistics[0].mount;
        let (yaw, hull) = self.fire_bearings(source, (round.aim_x, round.aim_y));
        let center = self.shell_origin(source, mount, yaw, hull);
        let left = charge.start + charge.phase;
        let right = charge.start + SECTORS - charge.phase;
        if !complete {
            let mut leading = shot;
            if charge.phase == 0 {
                ray.starts_charge = true;
                leading.effect.laser = Some(ray);
            }
            self.projectiles
                .disk_segments
                .push((leading, [rim(center, left), rim(center, left + 1)]));
            self.projectiles
                .disk_segments
                .push((shot, [rim(center, right), rim(center, right - 1)]));
            charge.phase += 1;
            // Each pair is followed by one idle visit.
            charge.round.due_tick = self.tick.saturating_add(2);
            return true;
        }

        self.projectiles
            .disk_segments
            .push((shot, [rim(center, left), end]));
        round.from_x = unit.x;
        round.from_y = unit.y;
        round.from_air_height = self.agents[source].motion.air_height;
        round.contact_point = Some(end);
        self.ensure_occupancy();
        // Direct area damage has no projectile impact animation or debris.
        self.resolve_blast(&round, (round.aim_x, round.aim_y), false, None);
        false
    }
}
