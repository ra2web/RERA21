//! A spark system owns both its emission timer and its airborne particles.
//! Only the resolved samples cross into presentation. Their motion and color
//! advance in the object pass even if no player can see the source.
use alloc::vec::Vec;

use super::Battle;
use crate::battle::SyncStamp;
use crate::time::scenario::ScenarioRng;

const UNIT: u32 = 1_000_000;

/// Bound once from the selected system and its particle type. Rates use parts
/// per million and velocities are measured in leptons per simulation step.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SparkProfile {
    pub cap: u16,
    pub duration: u16,
    pub probability: u32,
    pub gravity: u16,
    pub life: u16,
    pub spread: [u16; 3],
    pub lift: i32,
    pub speed: u32,
    pub colors: Vec<[u8; 3]>,
    pub light: u8,
    pub damaging: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SparkSample {
    pub position: [i32; 3],
    pub color: [u8; 3],
    pub light: u8,
    pub damaging: bool,
}

struct Spark {
    position: [i32; 3],
    velocity: [i32; 3],
    life: u32,
    color: usize,
    mix: u32,
}

#[derive(Default)]
pub(super) struct Emitter {
    slot: u64,
    origin: [i32; 3],
    remaining: u16,
    phase: u8,
    particles: Vec<Spark>,
}

fn fraction(rng: &mut ScenarioRng) -> u32 {
    const TOP: u32 = i32::MAX as u32 - 1;
    (u64::from(rng.range(0..=TOP)) * u64::from(UNIT) / u64::from(TOP)) as u32
}

impl SparkProfile {
    fn spread(&self, rng: &mut ScenarioRng) -> [i32; 3] {
        self.spread
            .map(|limit| (rng.next_u32() as i32) % i32::from(limit.max(1)))
    }
}

impl Emitter {
    fn stamp_position(stamp: &mut SyncStamp, position: [i32; 3]) {
        for axis in position {
            stamp.word(axis as u32);
        }
    }

    pub(super) fn stamp(&self, stamp: &mut SyncStamp) {
        stamp.wide(self.slot);
        Self::stamp_position(stamp, self.origin);
        stamp.word(u32::from(self.remaining));
        stamp.word(self.particles.len() as u32);
        for p in &self.particles {
            Self::stamp_position(stamp, p.position);
            Self::stamp_position(stamp, p.velocity);
            stamp.word(p.life);
        }
    }

    fn emit(&mut self, rules: &SparkProfile, rng: &mut ScenarioRng, direction: Option<[i32; 3]>) {
        if self.remaining == 0 {
            return;
        }
        self.remaining -= 1;
        if self.remaining == 0 || fraction(rng) <= rules.probability {
            let half = u32::from(rules.cap / 2);
            let count = half + (rng.next_u32() as i32).unsigned_abs() % half.max(1);
            // A spray samples its common vector before the nozzle selects
            // either that vector or its bound direction. Each spark then
            // gets its own spread around the selected axis.
            let random_axis = rules.spread(rng);
            let axis = direction.unwrap_or(random_axis);
            self.particles.reserve(count as usize);
            for _ in 0..count {
                let life = u32::from(rules.life.max(1));
                let life = life + (rng.next_u32() as i32).unsigned_abs() % life;
                let [dx, dy, dz] = rules.spread(rng);
                self.particles.push(Spark {
                    position: self.origin,
                    velocity: [
                        dx + axis[0],
                        dy + axis[1],
                        rules.lift.saturating_add(dz.abs() + axis[2]),
                    ],
                    life,
                    color: 0,
                    mix: 0,
                });
            }
        }
        match fraction(rng) {
            0..300_000 => self.phase = (self.phase - 3).max(17),
            300_000..600_000 => self.phase = (self.phase + 3).min(41),
            _ => {}
        }
    }

    fn samples<'a>(&'a self, rules: &'a SparkProfile) -> impl Iterator<Item = SparkSample> + 'a {
        let emit = !self.particles.is_empty() && rules.light != 0;
        let glow = emit.then(|| {
            let cap = usize::from(rules.cap.max(1));
            let size = usize::from(rules.light);
            let level = (size * self.particles.len() / cap).clamp(size * 2 / 5, size);
            SparkSample {
                position: self.origin,
                color: [0; 3],
                light: (level * usize::from(79 - self.phase) / 64) as u8,
                damaging: rules.damaging,
            }
        });
        glow.into_iter().chain(self.particles.iter().map(move |p| {
            let start = rules.colors[p.color];
            let end = rules.colors.get(p.color + 1).copied().unwrap_or(start);
            let color = core::array::from_fn(|i| {
                let a = u32::from(start[i]) * (UNIT - p.mix);
                let b = u32::from(end[i]) * p.mix;
                ((a + b + UNIT / 2) / UNIT) as u8
            });
            SparkSample {
                position: p.position,
                color,
                light: 0,
                damaging: rules.damaging,
            }
        }))
    }
}

/// Particle systems occupy the same ordered slots as rounds and clips.
/// Store only their live state here, compacting in place during that pass.
#[derive(Default)]
pub(in crate::battle) struct SparkPass {
    read: usize,
    write: usize,
}

impl SparkPass {
    pub(in crate::battle) fn owns(&self, battle: &Battle, slot: u64) -> bool {
        battle
            .control
            .sparks
            .get(self.read)
            .is_some_and(|e| e.slot == slot)
    }

    pub(in crate::battle) fn visit(&mut self, battle: &mut Battle, held: bool) -> bool {
        let done = !held && battle.visit_overload_sparks(self.read);
        if !done {
            if self.read != self.write {
                battle.control.sparks.swap(self.read, self.write);
            }
            self.write += 1;
        }
        self.read += 1;
        done
    }

    pub(in crate::battle) fn finish(self, battle: &mut Battle) {
        debug_assert_eq!(self.read, battle.control.sparks.len());
        battle.control.sparks.truncate(self.write);
    }
}

impl Battle {
    pub(super) fn emit_overload_sparks(&mut self, [x, y, z]: [i32; 3]) {
        // The pulse picks sites before resolving the effect at each site.
        // A missing particle definition must not change the hull reaction.
        for _ in 0..5 {
            let dy = self.scenario_rng.range(0..=400) as i32 - 200;
            let dx = self.scenario_rng.range(0..=400) as i32 - 200;
            self.emit_default_sparks([x + dx, y + dy, z + 100]);
        }
    }

    /// One emitter at the exact impact site. The caller owns any scatter.
    pub(super) fn emit_default_sparks(&mut self, origin: [i32; 3]) {
        let duration = self
            .control
            .table
            .sparks
            .as_deref()
            .filter(|profile| profile.cap > 0 && profile.life > 0 && !profile.colors.is_empty())
            .map(|profile| profile.duration.max(1));
        let Some(remaining) = duration else { return };
        let slot = self.admit_animation(u32::MAX);
        self.control.sparks.push(Emitter {
            slot,
            origin,
            remaining,
            phase: 29,
            particles: Vec::new(),
        });
    }

    fn visit_overload_sparks(&mut self, index: usize) -> bool {
        let Some(rules) = self.control.table.sparks.as_deref() else {
            return true;
        };
        let gravity = i32::from(rules.gravity);
        let speed = rules.speed;
        let colors = rules.colors.len();
        let mut system = core::mem::take(&mut self.control.sparks[index]);
        system.emit(rules, &mut self.scenario_rng, Some([0; 3]));
        system.particles.retain_mut(|p| {
            p.life -= 1;
            if p.life == 0 {
                return false;
            }
            let [x, y, z] = p.position;
            p.velocity[2] = p.velocity[2].saturating_sub(gravity);
            let [dx, dy, dz] = p.velocity;
            let nx = x.saturating_add(dx);
            let ny = y.saturating_add(dy);
            let nz = z.saturating_add(dz).saturating_sub(gravity);
            let change = speed.saturating_add(fraction(&mut self.scenario_rng) / 20);
            p.mix = p.mix.saturating_add(change);
            if p.mix >= UNIT {
                p.mix = 0;
                p.color = (p.color + 1).min(colors - 1);
            }
            p.position = [nx, ny, nz];
            self.fall_surface(nx, ny, z)
                .is_some_and(|(floor, _)| nz > floor)
        });
        let done = system.remaining == 0 && system.particles.is_empty();
        self.control.sparks[index] = system;
        done
    }

    pub fn overload_sparks(&self) -> impl Iterator<Item = SparkSample> + '_ {
        self.control.table.sparks.iter().flat_map(|rules| {
            self.control
                .sparks
                .iter()
                .flat_map(move |s| s.samples(rules))
        })
    }
}
