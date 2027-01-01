//! Weapon optics are resolved once by the host. No per-tick section lookups.
use super::{Battle, KIND_BASE, Order, WeaponSpec};
use crate::battle::{Shot, ShotEffect};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LaserTrace {
    pub duration: u16,
    /// Side and mission house of the shooter, if the ray has its colour.
    pub owner: Option<(u8, Option<u32>)>,
    pub width: u8,
    /// A tower-to-tower transfer uses elevated anchors on both ends.
    pub support_height: Option<u16>,
    /// The ray starts at the previous impact, without a second muzzle offset.
    pub reflected: bool,
    /// A discharge has consumed ammunition, but the emitter is still charging.
    pub charging: bool,
    /// Only the leading segment carries the positional charge sound.
    pub starts_charge: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LaserProfile {
    /// Two pulses follow a circular emitter before discharging.
    pub disk: bool,
    pub duration: u16,
    pub house_color: bool,
    pub color: [u8; 3],
    pub split: Option<LaserSplit>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaserSplit {
    pub count: u16,
    pub inviso: bool,
    pub cluster: Option<u32>,
    pub weapon: WeaponSpec,
    pub minimum_256: u32,
    pub child: u32,
    pub impact_id: u32,
    pub anim: [u8; 16],
    pub payload_id: u32,
    pub infantry_death: u8,
    pub subject_to_walls: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrismSupport {
    pub type_key: u16,
    pub fire_up: u16,
    pub animated_fire: bool,
    pub range_256: u32,
    pub max: u16,
    pub delay: u16,
    pub duration: u16,
    pub height: u16,
    pub modifier_1000: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::battle) enum FireTarget {
    Unit(u32),
    Ground(i32, i32),
}

pub(super) struct Charge {
    target: FireTarget,
    side: u8,
    start: u32,
    last_aim: u32,
    helpers: Vec<u32>,
    delivered: u16,
}

/// The rotating head and its charge sequence exchange places in the same
/// ordered list as rounds. The render clock does not decide impact times.
pub(super) struct Head {
    tower: u32,
    animation: u64,
    charging: bool,
}

impl LaserProfile {
    pub(in crate::battle) fn trace(&self, side: u8, house: Option<u32>) -> LaserTrace {
        LaserTrace {
            duration: self.duration,
            width: 2,
            owner: self.house_color.then_some((side, house)),
            ..LaserTrace::default()
        }
    }
}

impl Battle {
    pub fn set_laser_profiles(&mut self, lasers: &[LaserProfile], support: Option<PrismSupport>) {
        while let Some(head) = self.abilities.prism_heads.pop() {
            self.detach_animation(head.animation);
        }
        self.abilities.prism_charges.clear();
        self.abilities.prism_links.clear();
        self.abilities.lasers.clear();
        self.abilities.lasers.extend_from_slice(lasers);
        self.abilities.prism_support = support.filter(|p| p.type_key != 0);
    }

    pub(in crate::battle) fn laser_profile(&self, id: u32) -> Option<&LaserProfile> {
        self.abilities.lasers.get(id.checked_sub(1)? as usize)
    }

    /// Elapsed simulation time of this tower's current windup, including
    /// supporting towers. No presentation timer is advanced independently.
    pub fn prism_charge_elapsed(&self, id: u32) -> Option<u32> {
        let leader = self.abilities.prism_links.get(&id).copied().unwrap_or(id);
        let charge = self.abilities.prism_charges.get(&leader)?;
        let i = self.index_of(id)?;
        if self.units[i].hp <= 0 || self.units[i].side != charge.side || !self.weapon_powered(i) {
            return None;
        }
        let phase = if leader == id {
            charge.helpers.len()
        } else {
            charge.helpers.iter().position(|&helper| helper == id)?
        };
        self.tick
            .checked_sub(charge.start)?
            .checked_sub(phase as u32)
    }

    /// Clock of the active head when it is not replaced by a windup. The
    /// timestamp lives with the unit even after its ordered visit is detached.
    pub fn prism_rotation_elapsed(&self, id: u32) -> Option<u32> {
        let i = self.index_of(id)?;
        let unit = &self.units[i];
        let row = self.abilities.rows.get(i)?;
        let animated = self
            .abilities
            .prism_support
            .is_some_and(|rule| rule.animated_fire && row.type_key == rule.type_key)
            || self.agents[i]
                .quarters
                .as_deref()
                .is_some_and(|q| q.delayed_fire != 0);
        if !animated
            || unit.kind != KIND_BASE
            || unit.hp <= 0
            || self.building_up(i)
            || self.prism_charge_elapsed(id).is_some()
        {
            return None;
        }
        let mut start = row.active_since;
        if let Some(window) = self.agents[i].buildup {
            start = start.max(window.completion());
        }
        Some(self.tick.saturating_sub(start))
    }

    fn can_support_prism(&self, i: usize, side: u8, rule: PrismSupport) -> bool {
        let other = self.units[i];
        other.kind == KIND_BASE
            && other.side == side
            && other.hp > 0
            && self
                .abilities
                .rows
                .get(i)
                .is_some_and(|row| row.type_key == rule.type_key)
            && self.agents[i].cooldown == 0
            && !self.agents[i].sleeping
            && matches!(self.agents[i].order, Order::Idle | Order::Guard { .. })
            && self.weapon_powered(i)
            && !self.building_up(i)
            && self.unit_order_depth(other.id) == 0
            && self
                .laser_profile(self.agents[i].ballistics[1].laser_id)
                .is_some()
    }

    /// All delayed building weapons exchange their active layer for a
    /// charge layer. Only the optical primary reserves other emitters.
    pub(in crate::battle) fn prepare_building_fire(
        &mut self,
        ai: usize,
        target: FireTarget,
        slot: u8,
    ) -> bool {
        let support = self.abilities.prism_support.filter(|rule| {
            slot == 0
                && self
                    .abilities
                    .rows
                    .get(ai)
                    .is_some_and(|row| row.type_key == rule.type_key)
                && self
                    .laser_profile(self.agents[ai].ballistics[0].laser_id)
                    .is_some()
        });
        let rule = if let Some(rule) = support {
            rule
        } else {
            let delay = self.agents[ai]
                .quarters
                .as_deref()
                .map_or(0, |q| q.delayed_fire);
            if delay == 0 {
                return true;
            }
            PrismSupport {
                animated_fire: true,
                fire_up: delay,
                ..Default::default()
            }
        };
        let gun = self.units[ai];
        if self.abilities.prism_links.contains_key(&gun.id) {
            if matches!(self.agents[ai].order, Order::Attack { .. }) {
                self.abilities.prism_links.remove(&gun.id);
            } else {
                return false;
            }
        }
        if let Some(charge) = self.abilities.prism_charges.get_mut(&gun.id) {
            if charge.target == target && charge.side == gun.side {
                charge.last_aim = self.tick;
                return self.advance_prism_transfer(ai, rule);
            }
            self.abilities.prism_charges.remove(&gun.id);
            self.abilities
                .prism_links
                .retain(|_, leader| *leader != gun.id);
        }

        let mut candidates = core::mem::take(&mut self.abilities.prism_candidates);
        candidates.clear();
        if rule.max > 0 && rule.range_256 > 0 {
            let limit = u64::from(rule.range_256).pow(2) / (256 * 256);
            for (i, other) in self.units.iter().enumerate() {
                if i == ai
                    || !self.can_support_prism(i, gun.side, rule)
                    || self.abilities.prism_links.contains_key(&other.id)
                    || self.abilities.prism_charges.contains_key(&other.id)
                {
                    continue;
                }
                let dx = i64::from(gun.x) - i64::from(other.x);
                let dy = i64::from(gun.y) - i64::from(other.y);
                let d = dx * dx + dy * dy;
                if d as u64 <= limit {
                    candidates.push((d, other.id, i));
                }
            }
            candidates.sort_unstable();
        }
        let count = candidates.len().min(usize::from(rule.max));
        let mut helpers = Vec::with_capacity(count);
        for &(_, id, _) in &candidates[..count] {
            self.abilities.prism_links.insert(id, gun.id);
            helpers.push(id);
        }
        self.abilities.prism_candidates = candidates;
        self.abilities.prism_charges.insert(
            gun.id,
            Charge {
                target,
                side: gun.side,
                start: self.tick,
                last_aim: self.tick,
                helpers,
                delivered: 0,
            },
        );
        self.advance_prism_transfer(ai, rule)
    }

    /// Invalid aim, lost range, destroyed towers or a switched-off grid
    /// interrupt charging. A subsequent valid attack starts from zero.
    pub(in crate::battle) fn expire_prism_charges(&mut self) {
        if self.abilities.prism_charges.is_empty() && self.abilities.prism_heads.is_empty() {
            return;
        }
        let tick = self.tick;
        let active = &mut self.abilities.prism_charges;
        active.retain(|_, charge| charge.last_aim == tick);
        self.abilities
            .prism_links
            .retain(|_, leader| active.contains_key(leader));
        self.update_prism_heads();
    }

    fn update_prism_heads(&mut self) {
        let mut heads = core::mem::take(&mut self.abilities.prism_heads);
        heads.retain_mut(|head| {
            if head.charging && self.prism_charge_elapsed(head.tower).is_none() {
                self.retire_animation(head.animation);
                let Some(i) = self.index_of(head.tower).filter(|&i| self.units[i].hp > 0) else {
                    return false;
                };
                // The restored head follows the shot. It can receive the
                // skipped visit of another tower's retiring charge sequence.
                self.abilities.rows[i].active_since = self.tick;
                head.animation = self.admit_animation(u32::MAX);
                head.charging = false;
            }
            if !head.charging
                && (!self.animation_has_predecessor(head.animation)
                    || self
                        .index_of(head.tower)
                        .is_none_or(|i| self.units[i].hp <= 0))
            {
                self.detach_animation(head.animation);
                return false;
            }
            true
        });
        self.abilities.prism_heads = heads;
    }

    fn begin_prism_head(&mut self, tower: u32) {
        let heads = &mut self.abilities.prism_heads;
        if let Some(index) = heads.iter().position(|h| h.tower == tower) {
            let head = heads.remove(index);
            self.detach_animation(head.animation);
        }
        let animation = self.admit_animation(u32::MAX);
        self.abilities.prism_heads.push(Head {
            tower,
            animation,
            charging: true,
        });
    }

    /// Each helper begins one simulation step after the previous helper.
    /// Only a transfer actually emitted can amplify the following main pulse.
    fn advance_prism_transfer(&mut self, ai: usize, rule: PrismSupport) -> bool {
        let gun = self.units[ai];
        if rule.animated_fire && rule.fire_up > 0 {
            let charge = &self.abilities.prism_charges[&gun.id];
            let phase = self.tick.saturating_sub(charge.start) as usize;
            if phase <= charge.helpers.len() {
                let tower = charge.helpers.get(phase).copied().unwrap_or(gun.id);
                self.begin_prism_head(tower);
            }
        }
        loop {
            let charge = &self.abilities.prism_charges[&gun.id];
            let next = usize::from(charge.delivered);
            // The first firing visit both starts the animation and consumes
            // one delay tick. Each following tower starts one visit later.
            let delay = u32::from(rule.fire_up.saturating_sub(1));
            if self.tick.saturating_sub(charge.start) < delay + next as u32 {
                return false;
            }
            let Some(&id) = charge.helpers.get(next) else {
                return true;
            };
            let linked = self.abilities.prism_links.get(&id) == Some(&gun.id);
            if linked {
                self.abilities.prism_links.remove(&id);
            }
            let Some(i) = self
                .index_of(id)
                .filter(|&i| linked && self.can_support_prism(i, gun.side, rule))
            else {
                self.abilities
                    .prism_charges
                    .get_mut(&gun.id)
                    .unwrap()
                    .helpers
                    .remove(next);
                continue;
            };
            let other = self.units[i];
            let optics = self
                .laser_profile(self.agents[i].ballistics[1].laser_id)
                .unwrap();
            let mut support = optics.trace(other.side, self.controlling_house(i));
            support.support_height = Some(rule.height);
            support.duration = rule.duration;
            support.width = 3;
            let color = optics.color;
            self.agents[i].cooldown = rule.delay;
            self.shot_buf.push(Shot {
                from: id,
                to: gun.id,
                x: other.x,
                y: other.y,
                tx: gun.x,
                ty: gun.y,
                tick: self.tick,
                flight: 0,
                style: 0,
                anim: [0; 16],
                effect: ShotEffect {
                    report: Some((
                        self.abilities.rows[i].type_key,
                        self.agents[i].report_variant,
                    )),
                    laser: Some(support),
                    ..ShotEffect::default()
                },
                beam: Some(color),
                slot: 1,
                yaw32: 0,
                hull_yaw32: 0,
            });
            self.abilities
                .prism_charges
                .get_mut(&gun.id)
                .unwrap()
                .delivered += 1;
            return false;
        }
    }

    pub(in crate::battle) fn focus_laser(
        &mut self,
        ai: usize,
        laser_id: u32,
        slot: u8,
        damage: &mut i32,
    ) -> Option<LaserTrace> {
        let gun = self.units[ai];
        // A non-optical release also completes its charge immediately.
        let charge = if gun.kind == KIND_BASE && !self.abilities.prism_charges.is_empty() {
            self.abilities.prism_charges.remove(&gun.id)
        } else {
            None
        };
        let mut trace = self
            .laser_profile(laser_id)?
            .trace(gun.side, self.controlling_house(ai));
        let Some(rule) = self.abilities.prism_support.filter(|p| {
            gun.kind == KIND_BASE
                && slot == 0
                && self
                    .abilities
                    .rows
                    .get(ai)
                    .is_some_and(|row| row.type_key == p.type_key)
        }) else {
            return Some(trace);
        };
        trace.width = 3;
        let count = charge?.delivered;
        if count != 0 {
            trace.width = 5;
            let multiplier = 1000 + count as i64 * i64::from(rule.modifier_1000);
            *damage = (i64::from(*damage).saturating_mul(multiplier) / 1000)
                .min(i64::from(i32::MAX)) as i32;
        }
        Some(trace)
    }
}

#[cfg(test)]
mod tests;
