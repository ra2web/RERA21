//! Gas released by an animation. Each puff has an independent damage clock.
//! Particles hit the occupants of their current cell, without an extra splash.
use super::{Battle, GasParticle, GasPending, GroundEffect, LEPTONS};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GasProfile {
    pub image: [u8; 16],
    pub start_frame: u16,
    pub start_state: u8,
    pub end_state: u8,
    pub advance: u8,
    pub delete_on_limit: bool,
    pub lifetime: u16,
    pub damage: u16,
    pub period: u16,
    pub verses: [i32; 11],
    pub poison: bool,
    pub penetrates_bunker: bool,
    pub prone_damage_1000: Option<u16>,
    pub infantry_death: u8,
    pub next: Option<u16>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GasEmitter {
    pub infantry_death: u8,
    pub profile: u16,
    pub count: u16,
    pub delay: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GasSample {
    pub image: [u8; 16],
    pub position: [i32; 3],
    pub frame: usize,
}

impl Battle {
    pub fn set_death_gas(&mut self, profiles: Vec<GasProfile>, emitters: Vec<GasEmitter>) {
        self.field.gas_profiles = profiles;
        let slots = &mut self.field.gas_emitters;
        slots.clear();
        for source in emitters {
            let i = usize::from(source.infantry_death);
            if i >= slots.len() {
                slots.resize(i + 1, None);
            }
            slots[i] = Some(source);
        }
    }

    pub fn set_death_sequence(&mut self, code: u8, sequence: super::DeathSequence) {
        let i = usize::from(code);
        if self.field.death_sequences.len() <= i {
            self.field.death_sequences.resize(i + 1, Default::default());
        }
        self.field.death_sequences[i] = sequence;
    }

    pub fn set_death_marks(&mut self, marks: Vec<Option<GroundEffect>>) {
        self.field.death_marks = marks;
    }

    /// The same animation visit releases particles and then resolves its
    /// ground mark. Keep that ordering even for simultaneous casualties.
    pub(in crate::battle) fn emit_death_effect(
        &mut self,
        code: u8,
        [x, y, z]: [i32; 3],
        grounded: bool,
    ) -> Option<(u64, super::DeathSequence)> {
        let slot = usize::from(code);
        let sequence = self
            .field
            .death_sequences
            .get(slot)
            .copied()
            .unwrap_or_default();
        let animation = self.admit_timed_animation(sequence.duration(), sequence.step);
        let clock = (animation != 0).then_some((animation, sequence));
        let source = self.field.gas_emitters.get(slot).copied().flatten();
        let mark = self
            .field
            .death_marks
            .get(slot)
            .copied()
            .flatten()
            .filter(|_| grounded);
        let Some(delay) = source.map(|e| e.delay).or_else(|| mark.map(|m| m.delay)) else {
            return clock;
        };
        // The first animation frame follows the death step.
        self.field.gas_pending.push(GasPending {
            animation,
            contact_age: delay,
            tick: self.tick.saturating_add(delay).saturating_add(1),
            count: source.map_or(0, |e| e.count),
            profile: source.map(|e| e.profile),
            mark,
            // The particle profile supplies damage and lifetime at birth.
            damage: 0,
            period: 0,
            lifetime: 0,
            x_lep: x + LEPTONS / 2,
            y_lep: y + LEPTONS / 2,
            z_lep: z,
        });
        clock
    }

    /// Presentation reads current positions, even after a batch of steps.
    /// No simulation events accumulate while a viewer is absent.
    pub fn active_gas(&self) -> impl Iterator<Item = GasSample> + '_ {
        self.field.gas.iter().filter_map(|p| {
            let profile = self.field.gas_profiles.get(usize::from(p.profile?))?;
            Some(GasSample {
                image: profile.image,
                position: [p.x_lep - LEPTONS / 2, p.y_lep - LEPTONS / 2, p.z_lep],
                frame: usize::from(profile.start_frame) + usize::from(p.state),
            })
        })
    }

    fn start_gas(&mut self, mut p: GasParticle) {
        self.field.next_gas_id = self.field.next_gas_id.wrapping_add(1).max(1);
        p.id = self.field.next_gas_id;
        if let Some(index) = p.profile {
            let Some(stage) = self.field.gas_profiles.get(usize::from(index)) else {
                return;
            };
            p.state = stage.start_state;
            p.damage = stage.damage;
            p.damage_period = stage.period.max(1);
            p.lifetime = stage.lifetime.max(1);
            // MaxEC is the base and the span. Even a span of one takes a draw.
            let roll = (self.scenario_rng.next_u32() as i32).unsigned_abs();
            p.remaining = p
                .lifetime
                .wrapping_add((roll % u32::from(p.lifetime)) as u16);
        }
        p.damage_left = p.damage_period;
        self.field.gas.push(p);
    }

    fn admit_gas(&mut self, animated: bool) {
        let mut pending = 0;
        for i in 0..self.field.gas_pending.len() {
            let e = self.field.gas_pending[i];
            if e.tick > self.tick || (e.profile.is_some() || e.mark.is_some()) != animated {
                self.field.gas_pending[pending] = e;
                pending += 1;
                continue;
            }
            if e.animation != 0 {
                let Some(age) = self.impact_logic_age(e.animation) else {
                    continue;
                };
                if age < e.contact_age {
                    self.field.gas_pending[pending] = e;
                    pending += 1;
                    continue;
                }
            }
            self.field.gas.reserve(usize::from(e.count));
            for _ in 0..e.count {
                self.start_gas(GasParticle {
                    id: 0,
                    profile: e.profile,
                    state: 0,
                    x_lep: e.x_lep,
                    y_lep: e.y_lep,
                    z_lep: e.z_lep,
                    drift_x: 0,
                    drift_y: 0,
                    drift_z: 0,
                    lifetime: e.lifetime,
                    remaining: e.lifetime,
                    damage: e.damage,
                    damage_period: e.period,
                    damage_left: e.period,
                });
            }
            if let Some(effect) = e.mark {
                self.field_apply_ground_effect(
                    e.x_lep.div_euclid(LEPTONS),
                    e.y_lep.div_euclid(LEPTONS),
                    effect,
                );
            }
        }
        self.field.gas_pending.truncate(pending);
    }

    fn gas_floor(&self, p: &GasParticle) -> i32 {
        let x = p.x_lep.div_euclid(LEPTONS);
        let y = p.y_lep.div_euclid(LEPTONS);
        self.terrain_grid()
            .and_then(|grid| grid.get(x, y))
            .map_or(0, |cell| {
                cell.surface_z(
                    false,
                    p.x_lep.rem_euclid(LEPTONS) - LEPTONS / 2,
                    p.y_lep.rem_euclid(LEPTONS) - LEPTONS / 2,
                )
            })
            + 5
    }

    #[cfg(test)]
    pub(super) fn tick_gas(&mut self) {
        self.visit_live_gas();
        self.admit_field_gas();
    }

    /// Existing particles predate the projectiles just fired. They steer
    /// and dose their cells after weapon release but before impact.
    pub(in crate::battle) fn visit_live_gas(&mut self) {
        self.advance_gas_since(0);
    }

    pub(super) fn admit_field_gas(&mut self) {
        if self.field.gas_pending.is_empty() {
            return;
        }
        let first = self.field.gas.len();
        self.admit_gas(false);
        self.advance_gas_since(first);
        // Animation births are visible now, but their first AI pass is next step.
        self.admit_gas(true);
    }

    fn advance_gas_since(&mut self, first: usize) {
        let count = self.field.gas.len();
        if first == count {
            return;
        }
        let steer = self.tick.saturating_sub(1).is_multiple_of(2);
        // Newest first. Damage samples the old cell before any movement.
        for i in (first..count).rev() {
            let mut p = self.field.gas[i];
            if steer {
                let mut draw = || (self.scenario_rng.next_u32() as i32).unsigned_abs();
                if draw() & 7 == 0 {
                    let axis = if draw() & 1 == 0 {
                        &mut p.drift_x
                    } else {
                        &mut p.drift_y
                    };
                    *axis = (*axis + (draw() % 3) as i8 - 1).clamp(-2, 2);
                }
                p.drift_z = if p.z_lep > self.gas_floor(&p) {
                    (p.drift_z - 1).max(-5)
                } else {
                    p.drift_z.max(0)
                };
            }
            p.damage_left -= 1;
            if p.damage_left == 0 {
                p.damage_left = p.damage_period;
                if p.damage != 0 {
                    let profile = p
                        .profile
                        .and_then(|n| self.field.gas_profiles.get(usize::from(n)))
                        .copied();
                    self.gas_damage_cell(p, profile.as_ref());
                }
            }
            let profile = p
                .profile
                .and_then(|n| self.field.gas_profiles.get(usize::from(n)));
            let advance = i32::from(profile.map_or(1, |v| v.advance).max(1)) + (p.id & 1) as i32;
            let phase = (p.id as i32)
                .wrapping_add(i32::from(p.lifetime))
                .wrapping_sub(i32::from(p.remaining));
            if phase % advance == 0 {
                p.state = p.state.wrapping_add(1);
            }
            p.remaining = p.remaining.wrapping_sub(1);
            if let Some(config) = profile
                && config.end_state != 0
                && p.state >= config.end_state
            {
                if config.delete_on_limit {
                    p.remaining = 0;
                } else {
                    p.state = 0;
                }
            }
            self.field.gas[i] = p;
        }
        let mut expired = false;
        for i in (first..count).rev() {
            let mut p = self.field.gas[i];
            if !steer {
                let floor = self.gas_floor(&p);
                if p.z_lep > floor {
                    p.z_lep = (p.z_lep - 2).max(floor);
                }
                p.x_lep = p.x_lep.saturating_add(i32::from(p.drift_x));
                p.y_lep = p.y_lep.saturating_add(i32::from(p.drift_y));
                p.z_lep = p
                    .z_lep
                    .saturating_add(i32::from(p.drift_z))
                    .max(self.gas_floor(&p));
                self.field.gas[i] = p;
            }
            if p.profile.is_none() {
                self.push_gas_event(&p, p.remaining == 0);
            }
            if p.remaining == 0 {
                expired = true;
                if let Some(index) = p.profile
                    && let Some(next) = self
                        .field
                        .gas_profiles
                        .get(usize::from(index))
                        .and_then(|v| v.next)
                {
                    p.profile = Some(next);
                    self.start_gas(p);
                }
            }
        }
        if expired {
            self.field.gas.retain(|p| p.remaining != 0);
        }
    }

    fn gas_receiver_cell(&self, i: usize) -> (i32, i32) {
        let unit = self.units[i];
        if self.agents[i].move_cooldown == 0 || !self.is_walking_infantry(i) {
            return (unit.x, unit.y);
        }
        let (dx, dy) = self.walk_samples(i)[0];
        (
            unit.x + (i32::from(dx) + LEPTONS / 2).div_euclid(LEPTONS),
            unit.y + (i32::from(dy) + LEPTONS / 2).div_euclid(LEPTONS),
        )
    }

    fn gas_damage_cell(&mut self, p: GasParticle, config: Option<&GasProfile>) {
        let x = p.x_lep.div_euclid(LEPTONS);
        let y = p.y_lep.div_euclid(LEPTONS);
        let mut ids = core::mem::take(&mut self.field.cell_scratch);
        self.collect_ground_at_cell(x, y, &mut ids);
        // A walking reservation may be one cell ahead of the body. Inspect
        // only adjoining infantry slots, even on a very large battlefield.
        let initial = ids.len();
        for cy in y - 1..=y + 1 {
            for cx in x - 1..=x + 1 {
                if (cx, cy) == (x, y) {
                    continue;
                }
                let Some(slots) = self.occ_subs.sub_slots(cx, cy) else {
                    continue;
                };
                for &id in slots.slots() {
                    if id != 0
                        && let Some(i) = self.index_of(id)
                        && self.agents[i].move_cooldown != 0
                        && self.is_walking_infantry(i)
                    {
                        ids.push(id);
                    }
                }
            }
        }
        if ids.len() != initial {
            ids.sort_unstable();
            ids.dedup();
        }
        // Later spawns at the same location are visited first. Reserving a
        // spot during a callback affects the next receiver's choice.
        for &id in ids.iter().rev() {
            let Some(ui) = self.index_of(id) else {
                continue;
            };
            let target = self.units[ui];
            if target.hp <= 0
                || self.gas_receiver_cell(ui) != (x, y)
                || self.agents[ui].mobility == crate::battle::MOBILITY_FLY
                || (config.is_some_and(|v| v.poison) && self.status_immune_poison(id))
                || self.bunker_spares(ui, config.is_some_and(|v| v.penetrates_bunker))
            {
                continue;
            }
            let verses = config.map_or(&[][..], |v| &v.verses[..]);
            let raw = self.infantry_raw_damage(
                ui,
                i32::from(p.damage),
                config.and_then(|v| v.prone_damage_1000),
            );
            let dealt = self.power_damage_versed(id, raw, 0, 0, verses);
            if dealt <= 0 {
                continue;
            }
            if self.units[ui].hp <= 0 {
                self.combat_fell(ui, config.map_or(0, |v| v.infantry_death));
            } else {
                // A particle has no live attacker to retaliate against. The
                // ordinary receiver decides whether the mission may scatter.
                self.scatter_on_wound(ui, 0, 0);
            }
        }
        self.field.cell_scratch = ids;
    }
}
