//! Ground infantry commit their next volley at the authored action stage.
//! Only a continuous, eligible attack on the same target and weapon can
//! finish a windup. Range, aim, and rearm remain ordinary combat checks.

use super::{Battle, KIND_INFANTRY, Order};

// Fear is a simulation clock. Animation reads the last accepted change,
// including the tick where a new firing action interrupts Down or Up.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Posture {
    fear: u16,
    pub(super) crawls: bool,
    pub(super) fraidycat: bool,
    pub(super) prone: bool,
    changed: u32,
}

pub(super) const FEAR_LIMIT: u16 = 300;
const HIT_FEAR: u16 = 100;
const PANIC_THRESHOLD: u16 = 200;
const PRONE_THRESHOLD: u16 = 50;

impl Posture {
    pub(super) fn panicked(&self) -> bool {
        self.fear >= PANIC_THRESHOLD
    }
}

impl Battle {
    pub fn panic_animation(&self, id: u32) -> bool {
        self.index_of(id)
            .is_some_and(|i| self.agents[i].motion.posture.panicked())
    }

    /// Allow infantry without a crawl strip to take cover and run while frightened.
    pub fn set_running_cover(&mut self, enabled: bool) {
        self.running_cover = enabled;
    }

    pub fn configure_infantry_posture(&mut self, id: u32, crawls: bool, fraidycat: bool) {
        let Some(i) = self.index_of(id) else { return };
        if self.units[i].kind != KIND_INFANTRY {
            return;
        }
        let p = &mut self.agents[i].motion.posture;
        p.crawls = crawls;
        p.fraidycat = fraidycat;
    }

    /// A positive infantry hit can cause fear even when the payload changes
    /// allegiance rather than HP. Source-free hits use the health bands.
    pub(super) fn fear_on_hit(&mut self, i: usize, sourced: bool) {
        let unit = self.units[i];
        if unit.kind != KIND_INFANTRY || unit.hp <= 0 {
            return;
        }
        let p = self.agents[i].motion.posture;
        let latch = sourced && p.fear < HIT_FEAR;
        if !(latch && p.fraidycat) && self.abilities.rows[i].resists_fear() {
            return;
        }
        let fear = if latch {
            if p.fraidycat { FEAR_LIMIT } else { HIT_FEAR }
        } else {
            let hp = i64::from(unit.hp) * 1000;
            let max = i64::from(self.unit_max_hp(i));
            let g = &self.abilities.globals;
            let mut add = if hp > max * i64::from(g.condition_red_1000) {
                25
            } else {
                50
            };
            if hp > max * i64::from(g.condition_yellow_1000) {
                add /= 2;
            }
            (p.fear + add).min(FEAR_LIMIT)
        };
        self.set_infantry_fear(i, fear);
    }

    pub(super) fn set_infantry_fear(&mut self, i: usize, fear: u16) {
        let m = &mut self.agents[i].motion;
        if m.posture.panicked() != (fear >= PANIC_THRESHOLD)
            && let Some(walk) = &mut m.walk
        {
            walk.restart_action(self.tick);
        }
        m.posture.fear = fear;
    }

    pub(super) fn visit_infantry_posture(&mut self, i: usize) {
        let a = &self.agents[i];
        let mut p = a.motion.posture;
        if p.fear == 0 && !p.prone {
            return;
        }
        if !self.abilities.rows[i].fearless {
            p.fear = p.fear.saturating_sub(1);
        }
        let deployed = self.is_braced(i)
            || self.changing_deployment(i)
            || self.is_rad_deployed_unit(self.units[i].id);
        let moving = a.move_cooldown != 0
            || matches!(a.order, Order::Move { .. })
            || a.firing_goal.is_some();
        let prone = (p.crawls || self.running_cover)
            && !p.fraidycat
            && p.fear >= PRONE_THRESHOLD
            && !deployed
            && a.motion.jet == 0
            && a.motion.air_height == 0
            && (p.prone || !moving || self.computer_controlled(i));
        if p.prone != prone {
            p.prone = prone;
            p.changed = if deployed { 0 } else { self.tick };
            // A standing windup cannot release a round on a prone frame.
            let scan = &mut self.agents[i].scan;
            scan.firing_at_id = 0;
            scan.fire_at = 0;
            scan.discharge_slot = None;
        }
        let m = &mut self.agents[i].motion;
        if (m.posture.prone != p.prone || m.posture.panicked() != p.panicked())
            && let Some(walk) = &mut m.walk
        {
            walk.restart_action(self.tick);
        }
        let posture_changed = m.posture.prone != p.prone;
        m.posture = p;
        if posture_changed {
            self.refresh_walk_pace(i);
        }
        // Fleeing uses the decayed fear level, independently of the panic
        // animation. Choose another spot only after the last stride finishes.
        if p.fraidycat && p.fear > PRONE_THRESHOLD && !moving && !deployed {
            let a = &self.agents[i];
            let u = self.units[i];
            if a.order == Order::Idle
                && !a.sleeping
                && a.motion.air_height == 0
                && a.motion.jet == 0
                && u.has_combat_position()
                && self.unit_mobile(i)
                && !self.guard_unavailable(i)
                && !self.is_carried(u.id)
                && !self.in_factory_exit(i)
            {
                self.scatter_from_rest(i);
            }
        }
    }

    /// Current ground posture and ticks since the last Down/Up action.
    pub fn infantry_posture(&self, id: u32) -> Option<(bool, u32)> {
        let i = self.index_of(id)?;
        let p = self.agents[i].motion.posture;
        (self.units[i].hp > 0 && p.changed != 0)
            .then_some((p.prone, self.tick.saturating_sub(p.changed)))
    }

    /// ProneDamage acts on positive raw damage before armour and distance.
    pub(super) fn infantry_raw_damage(&self, i: usize, raw: i32, factor: Option<u16>) -> i32 {
        if raw > 0
            && self.agents[i].motion.posture.prone
            && let Some(factor) = factor
        {
            return (i64::from(raw) * i64::from(factor) / 1000).clamp(1, i64::from(i32::MAX))
                as i32;
        }
        raw
    }

    /// A scheduled fire frame consumes ammunition and starts rearm during
    /// this actor's turn, before the next actor rolls its mission interval.
    /// The projectile still participates in the ordinary impact pass.
    pub(super) fn visit_infantry_discharge(&mut self, ui: usize) {
        let scan = &self.agents[ui].scan;
        if self.units[ui].kind != super::KIND_INFANTRY
            || scan.discharge_slot.is_none()
            || scan.fire_at != self.tick
        {
            return;
        }
        self.visit_weapon_release(ui);
    }

    pub(super) fn ground_infantry_ready(
        &mut self,
        ui: usize,
        target: u32,
        slot: u8,
        previous: (u32, u32),
        previous_slot: Option<u8>,
    ) -> bool {
        let agent = &self.agents[ui];
        // Reaching the weapon radius partway through a stride cannot start
        // the firing action. Wait for the reserved spot, even on a direct order.
        if agent.move_cooldown != 0 && !agent.opportunity_fire && self.is_walking_infantry(ui) {
            return false;
        }
        let weapon = &agent.ballistics[usize::from(slot)];
        // Each round starts an action after its reload or burst gap.
        // Designators use the launch manager's own timing.
        let deployed = self.is_braced(ui);
        if weapon.designate
            || (deployed && self.foot_deployment(ui).is_none_or(|p| p.fire_frames == 0))
            || self.changing_deployment(ui)
        {
            return true;
        }
        // Negative release stages cannot match a forward-running action.
        let prone = !deployed && agent.motion.posture.prone;
        let Ok(delay) = u16::try_from(weapon.infantry_discharge[usize::from(prone)]) else {
            return false;
        };
        if delay == 0 && !prone {
            return true;
        }
        let prior = if previous_slot == Some(slot) {
            previous
        } else {
            (0, 0)
        };
        self.agents[ui].scan.discharge_slot = Some(slot);
        self.infantry_release_ready(ui, target, prior, delay)
    }
}

#[cfg(test)]
mod tests;
