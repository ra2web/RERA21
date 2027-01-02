//! Single-player simulation deadlines. A paint, a simulation step and an
//! operating-system wakeup are independent events. Network turns stay external.
use crate::config::{DEFAULT_SPEED, MAX_SPEED, SPEED_SIX_HZ};
use web_time::{Duration, Instant};

const QUANTUM: Duration = Duration::from_millis(16);
const UNIT: u128 = 1_000_000_000;

/// Elapsed play time uses 60 whole 16 ms intervals per displayed second.
/// Measure both ends against one origin so redraws never round away time.
/// Simulation steps, speed changes and countdowns do not use this clock.
#[derive(Default)]
pub(super) struct MatchTime {
    origin: Option<Instant>,
    running_since: Option<u128>,
    banked: u128,
}

impl MatchTime {
    /// Preserve the partial second as well as the displayed integer counter.
    pub(super) fn saved_quanta(&mut self, now: Instant) -> u64 {
        self.sample(now, false);
        self.banked.min(u128::from(u64::MAX)) as u64
    }

    pub(super) fn restored(quanta: u64) -> Self {
        Self {
            banked: quanta.into(),
            ..Self::default()
        }
    }

    pub(super) fn sample(&mut self, now: Instant, running: bool) -> u32 {
        if !running && self.running_since.is_none() {
            return (self.banked / 60) as u32;
        }
        let origin = *self.origin.get_or_insert(now);
        let current = now.saturating_duration_since(origin).as_millis() / QUANTUM.as_millis();
        let active = self
            .running_since
            .map_or(0, |start| current.saturating_sub(start));
        let total = self.banked + active;
        if running {
            self.running_since.get_or_insert(current);
        } else {
            self.running_since = None;
            self.banked = total;
        }
        (total / 60) as u32
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Rate {
    Buckets(u32),
    Free,
    PerSecond(u32),
}

fn rate(level: u32) -> Rate {
    match level {
        0..=5 => Rate::Buckets(6 - level),
        6 => Rate::PerSecond(SPEED_SIX_HZ),
        7 => Rate::PerSecond(120),
        8 => Rate::PerSecond(300),
        _ => Rate::Free,
    }
}

pub(super) struct LocalPace {
    level: u32,
    origin: Instant,
    last: Option<Instant>,
    // Only the extended rates bank work. Units are billionths of a step.
    credit: u128,
    frozen: f64,
}

impl Default for LocalPace {
    fn default() -> Self {
        Self {
            level: DEFAULT_SPEED,
            origin: Instant::now(),
            last: None,
            credit: 0,
            frozen: 0.0,
        }
    }
}

impl LocalPace {
    pub(super) fn reset(&mut self) {
        self.last = None;
        self.credit = 0;
        self.frozen = 0.0;
    }

    pub(super) fn free_running(&self) -> bool {
        rate(self.level) == Rate::Free
    }

    /// Present each turn near the normal surface rate. Slow gears allow extra
    /// paints for input. Fast forwarding and free run pace the surface separately.
    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(super) fn presentation_period(&self, frame: Duration) -> Option<Duration> {
        match rate(self.level) {
            Rate::Buckets(n) => {
                let period = QUANTUM * n;
                (frame..frame * 2).contains(&period).then_some(period)
            }
            Rate::PerSecond(hz) if hz <= SPEED_SIX_HZ => Some(Duration::from_secs(1) / hz),
            _ => None,
        }
    }

    pub(super) fn speed(&self) -> u32 {
        self.level
    }

    pub(super) fn set_local_speed(&mut self, level: u32) {
        self.change_at(level.min(MAX_SPEED), Instant::now());
    }

    fn change_at(&mut self, level: u32, now: Instant) {
        if self.level == level {
            return;
        }
        self.account(now);
        self.level = level;
        if self.last.is_some() {
            self.last = Some(now);
        }
    }

    pub(super) fn suspend(&mut self, now: Instant) {
        if self.last.is_some() {
            self.frozen = self.fraction(now);
            self.account(now);
            self.last = None;
        }
    }

    fn account(&mut self, now: Instant) {
        if let (Some(last), Rate::PerSecond(hz)) = (self.last, rate(self.level)) {
            self.credit += now.saturating_duration_since(last).as_nanos() * u128::from(hz);
            self.last = Some(now);
        }
    }

    fn boundary(&self, last: Instant, buckets: u32) -> Instant {
        let phase = last.saturating_duration_since(self.origin).as_nanos() % QUANTUM.as_nanos();
        last + QUANTUM * buckets - Duration::from_nanos(phase as u64)
    }

    /// Reserve at most one dispatch. A full dispatch leaves outstanding
    /// credit available to the next poll, including after a speed change.
    pub(super) fn poll(&mut self, now: Instant, batch: u32) -> (u32, Instant) {
        debug_assert_ne!(batch, 0);
        self.account(now);
        let current = rate(self.level);
        if self.credit >= UNIT {
            let due = (self.credit / UNIT).min(u128::from(batch)) as u32;
            self.credit -= u128::from(due) * UNIT;
            self.last = Some(now);
            // Entering free run satisfies outstanding timed work as part of
            // the normal batch, including a short final remainder.
            let steps = if current == Rate::Free { batch } else { due };
            return (steps, self.next(now));
        }
        let steps = match current {
            Rate::Free => batch,
            Rate::Buckets(n) => {
                if let Some(last) = self.last {
                    let deadline = self.boundary(last, n);
                    if now < deadline {
                        return (0, deadline);
                    }
                }
                // Start a fresh interval from the actual step's coarse time.
                // An overrun does not grant several turns at this instant.
                1
            }
            Rate::PerSecond(_) => 0,
        };
        self.last = Some(now);
        (steps, self.next(now))
    }

    fn next(&self, now: Instant) -> Instant {
        if self.credit >= UNIT {
            return now;
        }
        match rate(self.level) {
            Rate::Buckets(n) => self.boundary(now, n),
            Rate::Free => now,
            Rate::PerSecond(hz) => {
                now + Duration::from_nanos((UNIT - self.credit).div_ceil(u128::from(hz)) as u64)
            }
        }
    }

    pub(super) fn between_frames(&self) -> bool {
        matches!(rate(self.level), Rate::PerSecond(hz) if hz > SPEED_SIX_HZ)
    }

    // Only return whole timed steps that a dispatch reserved but did not run.
    pub(super) fn defer(&mut self, steps: u32) {
        self.credit += u128::from(steps) * UNIT;
    }

    pub(super) fn alpha(&self) -> f64 {
        self.fraction(Instant::now())
    }

    fn fraction(&self, now: Instant) -> f64 {
        let Some(last) = self.last else {
            return self.frozen;
        };
        if self.credit >= UNIT && rate(self.level) != Rate::Free {
            return 1.0;
        }
        let elapsed = now.saturating_duration_since(last);
        match rate(self.level) {
            Rate::Free => 0.0,
            Rate::Buckets(n) => {
                (elapsed.as_secs_f64() / (self.boundary(last, n) - last).as_secs_f64()).min(1.0)
            }
            Rate::PerSecond(hz) => {
                let amount = self.credit + elapsed.as_nanos() * u128::from(hz);
                amount.min(UNIT) as f64 / UNIT as f64
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_clock_counts_whole_intervals_across_redraws_and_speed_changes() {
        let mut time = MatchTime::default();
        let mut pace = LocalPace::default();
        let start = pace.origin;
        for ms in 0..=1920 {
            let now = start + Duration::from_millis(ms);
            if ms == 200 {
                pace.change_at(5, now);
            }
            if ms == 900 {
                pace.change_at(6, now);
            }
            if ms == 1200 {
                pace.change_at(9, now);
            }
            let _ = pace.poll(now, 1);
            assert_eq!(time.sample(now, true), (ms / 960) as u32);
        }
    }

    #[test]
    fn inactive_intervals_do_not_accumulate_or_discard_partial_seconds() {
        let mut time = MatchTime::default();
        let origin = Instant::now();
        let at = |ms| origin + Duration::from_millis(ms);
        assert_eq!(time.sample(at(0), false), 0);
        assert_eq!(time.sample(at(2000), true), 0);
        assert_eq!(time.sample(at(2487), false), 0);
        assert_eq!(time.sample(at(8050), false), 0);
        assert_eq!(time.sample(at(8464), true), 0);
        assert_eq!(time.sample(at(8943), true), 0);
        assert_eq!(time.sample(at(8944), true), 1);
        assert_eq!(time.sample(at(9904), false), 2);
        assert_eq!(time.sample(at(80000), false), 2);
        let mut rematch = MatchTime::default();
        assert_eq!(rematch.sample(at(80000), true), 0);
    }

    #[test]
    fn presentation_tracks_single_frame_intervals_across_speed_changes() {
        let mut clock = LocalPace::default();
        let frame = Duration::from_millis(15);
        for level in 0..=9 {
            clock.set_local_speed(level);
            let expected = match level {
                5 => Some(QUANTUM),
                6 => Some(Duration::from_micros(12_500)),
                _ => None,
            };
            assert_eq!(clock.free_running(), level == 9);
            assert_eq!(clock.presentation_period(frame), expected);
        }
        clock.set_local_speed(4);
        assert_eq!(clock.presentation_period(QUANTUM), None);
        assert_eq!(clock.presentation_period(QUANTUM * 2), Some(QUANTUM * 2));
        assert_eq!(clock.presentation_period(QUANTUM * 3), None);
    }

    #[test]
    fn all_slow_gears_wait_for_whole_clock_buckets() {
        for level in 0..=5 {
            let mut c = LocalPace::default();
            let t = c.origin;
            c.change_at(level, t);
            let interval = QUANTUM * (6 - level);
            let mut at = t + Duration::from_millis(11);
            for turn in 1..=100 {
                let due = t + interval * turn;
                assert_eq!(c.poll(at, 8), (1, due));
                assert_eq!(c.poll(due - Duration::from_nanos(1), 8), (0, due));
                at = due + Duration::from_millis(1);
            }
            let late = at + Duration::from_secs(4);
            assert_eq!(c.poll(late, 8).0, 1);
            assert_eq!(c.poll(late, 8).0, 0);
        }
    }

    #[test]
    fn free_run_depends_on_work_and_never_on_paint_count() {
        let mut c = LocalPace::default();
        let t = c.origin;
        c.change_at(MAX_SPEED, t);
        for batch in [1, 8, 4, 1, 1, 8] {
            assert_eq!(c.poll(t, batch), (batch, t));
        }
    }

    #[test]
    fn free_run_consumes_earned_work_without_shortening_a_batch_or_changing_pose() {
        let mut c = LocalPace::default();
        let start = c.origin;
        c.change_at(8, start);
        assert_eq!(c.poll(start, 8).0, 0);
        let switch = start + Duration::from_millis(45); // 13.5 earned steps
        c.change_at(MAX_SPEED, switch);
        assert_eq!(c.poll(switch, 8), (8, switch));
        assert_eq!(c.fraction(switch), 0.0);
        assert_eq!(c.poll(switch, 8), (8, switch));
        c.change_at(7, switch);
        assert_eq!(c.fraction(switch), 0.5);
        assert_eq!(c.poll(switch + Duration::from_millis(5), 8).0, 1);
    }

    #[test]
    fn interrupted_dispatch_keeps_timed_work_through_pause_and_speed_change() {
        let mut clock = LocalPace::default();
        let t = clock.origin;
        let at = |ms| t + Duration::from_millis(ms);
        clock.change_at(8, t);
        assert!(clock.between_frames());
        assert_eq!(clock.poll(t, 8).0, 0);
        assert_eq!(clock.poll(at(25), 8).0, 7);
        clock.defer(5);
        clock.suspend(at(26));
        clock.change_at(7, at(500));
        assert!(clock.between_frames());
        assert_eq!(clock.poll(at(800), 8).0, 5);
        assert_eq!(clock.poll(at(801), 8).0, 0);
        assert_eq!(clock.poll(at(802), 8).0, 1);
        for level in [6, 5, 9] {
            clock.change_at(level, at(802));
            assert!(!clock.between_frames());
        }
    }

    #[test]
    fn extended_rates_keep_every_step_through_late_wakes() {
        for (level, hz) in [(6, 80), (7, 120), (8, 300)] {
            let mut c = LocalPace::default();
            let t = c.origin;
            c.change_at(level, t);
            let mut sum = 0;
            for n in [0, 1, 8, 21, 119, 998, 999, 1000, 2001, 3037, 9000] {
                let now = t + Duration::from_millis(n);
                loop {
                    let (count, deadline) = c.poll(now, 8);
                    sum += count;
                    if deadline > now {
                        break;
                    }
                    assert_eq!(count, 8);
                }
                assert_eq!(sum as u64, hz * n / 1000);
            }
        }
    }

    #[test]
    fn fixed_six_and_unlimited_do_not_share_elapsed_time() {
        let mut c = LocalPace::default();
        let t = c.origin;
        let interval = Duration::from_micros(12_500);
        assert_eq!(c.poll(t, 8), (0, t + interval));
        for turn in 1..=800 {
            let at = t + interval * turn;
            assert_eq!(c.poll(at - Duration::from_nanos(1), 8), (0, at));
            assert_eq!(c.poll(at, 8), (1, at + interval));
        }
        c.change_at(9, t + interval * 800);
        let back = t + Duration::from_secs(15);
        assert_eq!(c.poll(back, 8), (8, back));
        c.change_at(6, back);
        assert_eq!(c.poll(back, 8), (0, back + interval));
        assert_eq!(c.poll(back + interval, 8), (1, back + interval * 2));
    }

    #[test]
    fn change_speed_and_pause_keep_earned_time_only() {
        let mut c = LocalPace::default();
        let t = c.origin;
        c.change_at(8, t);
        c.poll(t, 8);
        c.suspend(t + Duration::from_millis(75));
        let resume = t + Duration::from_secs(22);
        c.change_at(7, resume);
        assert_eq!(c.poll(resume, 8), (8, resume));
        assert_eq!(c.poll(resume, 8), (8, resume));
        assert_eq!(c.poll(resume, 8).0, 6);
        assert_eq!(c.fraction(resume), 0.5);
        c.change_at(8, resume + Duration::from_millis(5));
        assert_eq!(c.poll(resume + Duration::from_millis(8), 8).0, 2);
        c.reset();
        assert_eq!(c.poll(resume + Duration::from_secs(10), 8).0, 0);
    }
}
