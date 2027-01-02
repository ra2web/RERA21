//! Relative trigger timers. Variable listeners are indexed by authored slot so
//! later team instances inherit them without retaining recycled instance ids.

use std::collections::HashMap;

use super::{Mission, TICKS_PER_SECOND, TriggerInst};

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(super) enum Variable {
    Local(u32),
    Global(u32),
}

#[derive(Default)]
pub(super) struct Delays {
    // Battle visits report completed ticks, starting with one. A standalone
    // mission receives the scenario frame index directly.
    first_frame_tick: u32,
    listeners: HashMap<Variable, Vec<usize>>,
    /// Only arming event 51 consumes randomness. Checking the clock does not.
    pending: Vec<(usize, u32)>,
}

impl Delays {
    pub(super) fn new(
        triggers: &[TriggerInst],
        world: &super::world::WorldEvents,
        tags: &[(String, String)],
    ) -> Self {
        let mut delays = Self::default();
        for (slot, t) in triggers.iter().enumerate() {
            if t.destroyed || !t.events.iter().any(|e| matches!(e.kind, 13 | 51)) {
                continue;
            }
            delays.arm_random(slot, t);
            for e in &t.events {
                let Ok(id) = u32::try_from(e.param) else {
                    continue;
                };
                let key = match e.kind {
                    27 | 28 => Variable::Global(id),
                    36 | 37 => Variable::Local(id),
                    _ => continue,
                };
                let slots = delays.listeners.entry(key).or_default();
                if slots.last() != Some(&slot) {
                    slots.push(slot);
                }
            }
        }
        // At map load tags construct their triggers in [Tags] order, including
        // disabled ones. Keep ties in authored order. Later
        // re-arms follow the order of the actions that caused them.
        if delays.pending.len() > 1 && !tags.is_empty() {
            let order: HashMap<_, _> = tags
                .iter()
                .enumerate()
                .map(|(i, (id, _))| (super::normalize(id), i))
                .collect();
            delays.pending.sort_by_key(|&(slot, _)| {
                world
                    .bind(slot)
                    .and_then(|bind| order.get(&bind.tag))
                    .copied()
                    .unwrap_or(usize::MAX)
            });
        }
        delays
    }

    pub(super) fn arm_random(&mut self, slot: usize, t: &TriggerInst) {
        for e in &t.events {
            if e.kind == 51 {
                self.pending
                    .push((slot, e.param.clamp(0, i64::from(u32::MAX)) as u32));
            }
        }
    }

    pub(super) fn needs_draw(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(super) fn roll(&mut self, triggers: &mut [TriggerInst], mut draw: impl FnMut(u32) -> u32) {
        for (slot, seconds) in self.pending.drain(..) {
            // A whole number of seconds, inclusive. Halve only the fixed part.
            let delay = u64::from(seconds / 2) + u64::from(draw(seconds));
            triggers[slot].random_ticks = delay * u64::from(TICKS_PER_SECOND);
        }
    }
}

impl Mission {
    pub(crate) fn bind_scenario_clock(&mut self) {
        self.delays.first_frame_tick = 1;
    }

    /// Frame zero includes initial setup and the first live map visit.
    /// A later rearm starts at that visit, without adding the offset again.
    pub(super) fn event_elapsed(&self, tick: u32, origin: u32) -> u64 {
        u64::from(tick.saturating_sub(origin.max(self.delays.first_frame_tick)))
    }

    pub(crate) fn roll_delays(&mut self, battle: &mut rera21_sim::battle::Battle) {
        self.delays
            .roll(&mut self.triggers, |n| battle.next_ai_choice(0..=n));
    }

    pub(super) fn restart_timer(&mut self, slot: usize, tick: u32) {
        let trigger = &mut self.triggers[slot];
        trigger.timer_origin = tick;
        self.delays.arm_random(slot, trigger);
    }

    pub(super) fn variable_changed(&mut self, key: Variable, tick: u32) {
        let Some(slots) = self.delays.listeners.get(&key) else {
            return;
        };
        let count = slots.len();
        for i in 0..count {
            let source = self.delays.listeners[&key][i];
            for position in self.trigger_family(source) {
                let slot = self.run_order[position];
                if !self.triggers[slot].finished && !self.world.tag_expired(slot, tick) {
                    self.restart_timer(slot, tick);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mission::tests::sections;

    #[test]
    fn map_clock_starts_at_frame_zero_and_preserves_rearmed_intervals() {
        for event in ["1,13,0,1", "1,51,0,2", "1,47,0,1", "1,13,0,0"] {
            let mut m = Mission::new(&sections(&[
                ("Tags", &[("tag", "0,Wait,wait")]),
                ("Triggers", &[("wait", "A,<none>,Wait,0,1,1,1,0")]),
                ("Events", &[("wait", event)]),
            ]));
            m.bind_scenario_clock();
            m.delays.roll(&mut m.triggers, |_| 0);
            if event == "1,13,0,0" {
                assert!(m.conditions_met(0, 0));
                continue;
            }
            assert!(!m.conditions_met(0, 15));
            assert!(m.conditions_met(0, 16));
            m.restart_timer(0, 20);
            m.delays.roll(&mut m.triggers, |_| 0);
            assert_eq!(m.conditions_met(0, 34), event == "1,47,0,1");
            assert!(m.conditions_met(0, 35));
        }
    }

    #[test]
    fn opening_draws_follow_tag_order_without_reordering_polls_or_rearms() {
        let mut m = Mission::new(&sections(&[
            (
                "Tags",
                &[
                    ("z", "2,First,first"),
                    ("a", "2,Second,second"),
                    ("b", "2,Reserve,reserve"),
                ],
            ),
            (
                "Triggers",
                &[
                    ("first", "A,<none>,First,0,1,1,1,0"),
                    ("reserve", "A,<none>,Reserve,1,1,1,1,0"),
                    ("second", "A,<none>,Second,0,1,1,1,0"),
                ],
            ),
            (
                "Events",
                &[
                    ("first", "1,51,0,300"),
                    ("reserve", "1,51,0,500"),
                    ("second", "1,51,0,500"),
                ],
            ),
        ]));
        assert_eq!(m.run_order, [0, 1, 2]);
        let mut rolls = [156, 311, 338].into_iter();
        m.delays.roll(&mut m.triggers, |_| rolls.next().unwrap());
        assert_eq!(m.triggers[0].random_ticks, 4590);
        assert_eq!(m.triggers[2].random_ticks, 8415);
        assert_eq!(m.triggers[1].random_ticks, 8820);
        m.restart_timer(1, 100);
        m.restart_timer(2, 100);
        assert_eq!(m.delays.pending, [(1, 500), (2, 500)]);
    }

    #[test]
    fn random_delay_is_armed_once_per_change_and_includes_both_whole_second_bounds() {
        let mut m = Mission::new(&sections(&[
            ("Triggers", &[("wait", "A,<none>,Wait,0,1,1,1,0")]),
            ("Tags", &[("t", "0,Timer,wait")]),
            ("Events", &[("wait", "2,36,0,2,51,0,21")]),
        ]));
        m.delays.roll(&mut m.triggers, |upper| {
            assert_eq!(upper, 21);
            0
        });
        m.locals.insert(2, true);
        assert!(!m.conditions_met(0, 149));
        assert!(m.conditions_met(0, 150));
        m.variable_changed(Variable::Local(2), 225);
        assert!(m.delays.needs_draw());
        m.delays.roll(&mut m.triggers, |upper| upper);
        assert!(!m.conditions_met(0, 689));
        assert!(m.conditions_met(0, 690));
        assert!(!m.delays.needs_draw());
    }

    #[test]
    fn random_repeats_use_one_sample_per_interval_and_replay_with_the_same_seed() {
        let run = |seed| {
            let mut m = Mission::new(&sections(&[
                ("Tags", &[("loop", "2,Loop,wait")]),
                ("Triggers", &[("wait", "A,<none>,Wait,0,1,1,1,0")]),
                ("Events", &[("wait", "1,51,0,20")]),
            ]));
            m.set_script_seed(seed);
            let mut samples = Vec::new();
            m.advance(0);
            for _ in 0..10 {
                let t = &m.triggers[0];
                assert!((150..=450).contains(&t.random_ticks));
                assert_eq!(t.random_ticks % 15, 0);
                let next = t.timer_origin + t.random_ticks as u32;
                samples.push(next);
                m.advance(next - 1);
                assert_eq!(m.triggers[0].execution_count as usize, samples.len() - 1);
                m.advance(next);
                assert_eq!(m.triggers[0].execution_count as usize, samples.len());
            }
            samples
        };
        assert_eq!(run(3), run(3));
        assert_ne!(run(3), run(17));
    }
}
