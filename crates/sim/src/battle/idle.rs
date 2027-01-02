//! Ground sentries decide their idle action on a Guard visit. Presentation
//! only samples the chosen sequence; neither visibility nor FPS advances it.
use super::{
    Battle, KIND_INFANTRY, Order, SIDE_PLAYER, infantry_scatter::Scatter, maneuvers::Maneuver,
};
use crate::time::scenario::ScenarioRng;

const MAX_DRAW: u32 = i32::MAX as u32 - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Ready,
    Idle1,
    Idle2,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Clock {
    period_q16: u32,
    due: u32,
    start: u32,
    action: Action,
    fraidycat: bool,
    cow: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Turn {
    octant: i32,
    scatter: bool,
}

fn delay(period_q16: u32, sample: u32) -> u32 {
    // Draw uniformly between half and twice the nominal period. Truncate
    // only the final result, including when the lower endpoint is fractional.
    let max = u128::from(MAX_DRAW);
    let numerator = u128::from(period_q16) * (max + 3 * u128::from(sample));
    (numerator / (2 * max * 65_536)) as u32
}

impl Clock {
    /// A turn returns a clockwise map octant; sequence actions have no turn.
    fn visit(&mut self, now: u32, rng: &mut ScenarioRng, human: bool) -> Option<Turn> {
        if now < self.due {
            return None;
        }
        self.start = now;
        self.due = now.saturating_add(delay(self.period_q16, rng.range(0..=MAX_DRAW)));
        let mut choice = rng.range(0..=10);
        if self.cow && rng.range(0..=10) < 5 {
            choice = 8;
        }
        self.action = match choice {
            1 | 2 | 7 => Action::Idle2,
            3..=5 => Action::Idle1,
            0 => Action::Ready,
            _ => {
                self.action = Action::Ready;
                // Random facings advance counterclockwise from north.
                return Some(Turn {
                    octant: (8 - rng.range(0..=7) as i32) & 7,
                    scatter: choice == 8 && (self.cow || (self.fraidycat && !human)),
                });
            }
        };
        None
    }
}

impl Battle {
    /// Bind before the opening orders. Later ability refreshes must not
    /// restart the animation or move a previously scheduled visit.
    pub fn configure_sentry_idle(&mut self, id: u32, period_q16: u32) {
        self.configure_infantry_idle(id, period_q16, false, false);
    }

    pub fn configure_infantry_idle(
        &mut self,
        id: u32,
        period_q16: u32,
        fraidycat: bool,
        cow: bool,
    ) {
        if !self.campaign || self.tick != 0 {
            return;
        }
        let Some(i) = self.index_of(id) else { return };
        if self.units[i].kind == KIND_INFANTRY {
            self.bind_idle_clock(i, period_q16, fraidycat, cow);
        }
    }

    /// A survivor starts Guard only after its escape order has finished.
    /// Its idle clock ages during the escape, independently of presentation.
    pub fn configure_survivor_idle(
        &mut self,
        id: u32,
        period_q16: u32,
        fraidycat: bool,
        cow: bool,
    ) {
        if !self.campaign {
            return;
        }
        let Some(i) = self.index_of(id) else { return };
        if self.agents[i].sentry_idle.is_none() && self.ground_sentry(i) {
            self.bind_idle_clock(i, period_q16, fraidycat, cow);
        }
    }

    fn bind_idle_clock(&mut self, i: usize, period_q16: u32, fraidycat: bool, cow: bool) {
        self.agents[i].sentry_idle = Some(Clock {
            period_q16,
            fraidycat,
            cow,
            // The opening visit establishes Guard. The first repeat can
            // perform an idle action, even with a one-tick mission rate.
            due: self.tick.saturating_add(2),
            start: 0,
            action: Action::Ready,
        });
    }

    pub(super) fn foot_sentry(&self, i: usize) -> bool {
        self.agents[i].sentry_idle.is_some() && self.ground_sentry(i)
    }

    fn ground_sentry(&self, i: usize) -> bool {
        let a = &self.agents[i];
        a.ground_guard.is_some() && a.motion.jet == 0 && self.uses_infantry_spots(i)
    }

    fn can_fidget(&self, i: usize) -> bool {
        self.agents[i].order == Order::Idle && self.at_rest(i)
    }

    /// The soldier stands on the ground and performs no other action.
    pub(super) fn at_rest(&self, i: usize) -> bool {
        let a = &self.agents[i];
        a.motion.air_height == 0
            && a.move_cooldown == 0
            && !a.sleeping
            && !a.hunting
            && a.scan.firing_at_id == 0
            && !a.motion.posture.prone
            && !self.is_braced(i)
            && !self.changing_deployment(i)
            && a.motion.bridge_fall == 0
            && !a.motion.posture.panicked()
    }

    pub(super) fn visit_sentry_idle(&mut self, i: usize) {
        if !self.can_fidget(i) {
            return;
        }
        let Some(clock) = self.agents[i].sentry_idle.as_mut() else {
            return;
        };
        let unit = self.units[i];
        let Some(turn) = clock.visit(self.tick, &mut self.scenario_rng, unit.side == SIDE_PLAYER)
        else {
            return;
        };
        self.script_force_facing(unit.side, &[unit.id], turn.octant);
        if !turn.scatter || !self.foot_sentry(i) {
            return;
        }
        self.scatter_from_rest(i);
    }

    pub(super) fn scatter_from_rest(&mut self, i: usize) {
        match self.undirected_scatter(i, None) {
            Some(Scatter::Nearby(x, y)) => {
                self.agents[i].order = Order::Move { x, y };
                self.agents[i].maneuver = Maneuver::GuardMove;
                self.agents[i].path_outside = false;
                // Reserve before rearming Guard. Arrival may already have
                // used this visit's displacement allowance.
                self.resolve_movers(i..i + 1, true);
                self.invalidate_targeting_index();
            }
            Some(Scatter::Move(x, y)) => {
                self.agents[i].order = Order::Move { x, y };
                self.agents[i].maneuver = Maneuver::None;
                self.agents[i].path_outside = false;
            }
            None => {}
        }
    }

    /// Slot 0 is Ready, 1 and 2 are the authored idle sequences. A missing
    /// value means this unit has no active ground sentry mission.
    pub fn sentry_idle(&self, id: u32) -> Option<(u8, u32)> {
        let i = self.index_of(id)?;
        let agent = &self.agents[i];
        let clock = agent.sentry_idle?;
        // Foot orders keep their Guard schedule for later. While an
        // explicit mission owns the body, its own animation takes precedence.
        let guarding = matches!(agent.order, Order::Idle | Order::Guard { .. })
            || agent.maneuver == Maneuver::GuardMove;
        if (!agent.motion.parked_guard && !(guarding && self.foot_sentry(i)))
            || agent.motion.air_height != 0
            || self.units[i].hp <= 0
        {
            return None;
        }
        // Ready is an explicit simulation result. It suppresses any
        // independent fidget that would otherwise be driven by still time.
        if !self.can_fidget(i) {
            return Some((0, 0));
        }
        Some((clock.action as u8, self.tick.saturating_sub(clock.start)))
    }
}

#[cfg(test)]
mod tests;
