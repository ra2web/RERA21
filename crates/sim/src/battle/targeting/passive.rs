//! Passive target searches, guard mission visits, and weapon readiness use
//! separate simulation clocks. None of these timers rate-limit player orders.
use super::super::engineers::Errand;
use super::super::jumpjet::FlightContact;
use super::super::{Battle, KIND_BASE, Order, chebyshev};
use crate::time::scenario::ScenarioRng;

const INITIAL_DELAY: u32 = 45;

/// A free sentry can retain its search result across the movement pass
/// while its next timer is assigned in object order.
enum GuardContact {
    Pending,
    Observed(Option<u32>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Duty {
    Guard,
    PlacedMiner,
    Move,
    Attack,
    Stopping,
    Assigned,
}

/// A sentry keeps its guard rate when a different mission takes over.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::battle) struct GroundGuard {
    rate: u32,
    duty: Duty,
    watch: Watch,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Watch {
    Local,
    Area((i32, i32)),
    Posted((i32, i32)),
    Escort {
        target: u32,
        last: (i32, i32),
    },
    /// An escort resumes an area watch from its next mission visit.
    Detached,
    Sticky,
    /// A temporary drive clock. The post is the eventual arrival cell,
    /// including a factory's automatic step away from the exit.
    InTransit,
}

impl super::super::Agent {
    pub(in crate::battle) fn escorted_object(&self) -> Option<u32> {
        match self.ground_guard?.watch {
            Watch::Escort { target, .. } => Some(target),
            _ => None,
        }
    }

    pub(in crate::battle) fn detach_escort(&mut self) {
        use super::super::maneuvers::Maneuver;
        if let Some(g) = &mut self.ground_guard {
            g.watch = Watch::Detached;
        }
        // Navigation to the lost object is stale. A separate combat contact
        // is still valid, and keeps both its reload and its mission clock.
        if self.maneuver == Maneuver::GuardMove {
            self.maneuver = Maneuver::None;
            self.order = Order::Idle;
            self.firing_goal = None;
        }
    }
}

impl GroundGuard {
    pub(super) fn in_transit(self) -> bool {
        self.watch == Watch::InTransit
    }

    pub(in crate::battle) fn new(rate: u32) -> Self {
        Self {
            rate,
            duty: Duty::Guard,
            watch: Watch::Local,
        }
    }

    /// A script may assign Guard while the locomotor is still centering
    /// over its final cell. That last Move belongs to the new guard duty.
    pub(in crate::battle) fn scripted(rate: u32, order: Order) -> Self {
        let mut guard = Self::new(rate);
        if matches!(order, Order::Move { .. }) {
            guard.duty = Duty::Stopping;
        }
        guard
    }

    pub(in crate::battle) fn centering(self) -> bool {
        self.duty == Duty::Stopping && self.watch == Watch::Local
    }

    /// The drive ends in a local guard. The last stride keeps its own clock.
    pub(super) fn arrive(&mut self) {
        self.watch = Watch::Local;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FootAttack {
    Inactive,
    Committed,
    /// The damage response lost its target before the inherited mission visit.
    ReplyEnding,
    /// Guard takes over after this visit's passive acquisition phase.
    GuardQueued,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::battle) struct PassiveScan {
    pub(super) next: u32,
    pub(in crate::battle) visit: u32,
    pending: u32,
    /// An automatic interception owns the mission timer through its final visit.
    intercepting: bool,
    pub(in crate::battle) flight: FlightContact,
    /// Stop cancels horizontal travel but keeps an accepted lift. Only
    /// opportunity fire can search for a new contact during the wait.
    pub(in crate::battle) hover_stopped: bool,
    /// A hovering vehicle can finish travel without leaving the Move mission.
    pub(in crate::battle) hover_move: bool,
    /// A weapon contact never takes the place of a navigation order.
    opportunity: u32,
    /// A computer-led Move may search on its next visit, independently of the unit flag.
    team_search: bool,
    crew: bool,
    /// A committed foot Attack owns the visit timer even after losing its target.
    foot_attack: FootAttack,
    /// A sentry answering a hit inherits Guard's pending mission visit.
    drive_response: bool,
    pub(in crate::battle) fire_at: u32,
    pub(in crate::battle) firing_at_id: u32,
    /// Bound only for an ordinary ground infantry firing action.
    pub(in crate::battle) discharge_slot: Option<u8>,
    /// Why an engineer with a building to visit is walking there.
    pub(in crate::battle) errand: Errand,
    /// The current action stage already had its eligibility check this tick.
    pub(in crate::battle) visited_release: bool,
}

impl PassiveScan {
    pub(in crate::battle) fn new(born: u32) -> Self {
        let first = born.saturating_add(1);
        Self {
            next: first.saturating_add(INITIAL_DELAY),
            visit: first,
            pending: 0,
            intercepting: false,
            flight: FlightContact::None,
            hover_stopped: false,
            hover_move: false,
            opportunity: 0,
            team_search: false,
            crew: false,
            foot_attack: FootAttack::Inactive,
            drive_response: false,
            fire_at: 0,
            firing_at_id: 0,
            discharge_slot: None,
            errand: Errand::Ordered,
            visited_release: false,
        }
    }

    /// Surviving crew enter the simulation during a visit. Both clocks
    /// originate on that visit, even while the escape order is active.
    pub(in crate::battle) fn start_on_visit(&mut self, now: u32) {
        self.crew = true;
        self.visit = now;
        self.next = now.saturating_add(INITIAL_DELAY);
    }

    /// Losing allegiance replaces both the current and any pending contact.
    pub(in crate::battle) fn retarget(&mut self, now: u32) {
        self.ordered();
        self.foot_attack = FootAttack::Inactive;
        self.next = now;
        self.visit = now;
    }

    /// A guard may wake on its search clock or on an earlier mission visit.
    /// Mobile guards without a contact have only the search clock.
    pub(in crate::battle) fn waiting_for_guard(&self, tick: u32, building: bool) -> bool {
        tick < self.next
            && (tick < self.visit || (!building && self.pending == 0 && !self.intercepting))
    }

    pub(in crate::battle) fn has_move_search(&self) -> bool {
        self.team_search || self.opportunity != 0
    }

    pub(in crate::battle) fn clear_opportunity(&mut self) {
        self.opportunity = 0;
    }

    pub(in crate::battle) fn ordered(&mut self) {
        self.hover_move = false;
        self.clear_contact();
    }

    /// A passive contact can expire without replacing the flight mission.
    pub(in crate::battle) fn clear_contact(&mut self) {
        if self.foot_attack == FootAttack::ReplyEnding {
            self.foot_attack = FootAttack::Inactive;
        }
        self.pending = 0;
        self.intercepting = false;
        self.flight = FlightContact::None;
        self.hover_stopped = false;
        self.opportunity = 0;
        self.team_search = false;
        self.drive_response = false;
        self.fire_at = 0;
        self.firing_at_id = 0;
        self.discharge_slot = None;
    }

    /// The first visit after committing to an air target or firing a round
    /// is due on the next step. Subsequent tracking visits are two steps apart.
    pub(in crate::battle) fn note_interceptor_release(&mut self, now: u32) {
        if self.intercepting {
            self.visit = now.saturating_add(1);
        }
    }

    pub(in crate::battle) fn lost(&mut self, now: u32, rng: &mut ScenarioRng) {
        // Losing the object shortens a long wait. An imminent or overdue
        // search keeps its deadline and consumes no random value.
        if self.next.saturating_sub(now) > 10 {
            self.next = now.saturating_add(rng.range(4..=8));
        }
        let reply = self.drive_response;
        let intercepting = self.intercepting;
        self.clear_contact();
        if intercepting {
            // An impact follows the building visit. Advance the cadence to
            // the first remaining Attack visit without polling every tick.
            self.intercepting = true;
            if self.visit <= now {
                let elapsed = now - self.visit;
                self.visit = now.saturating_add(2 - elapsed % 2);
            }
        }
        if reply {
            self.foot_attack = FootAttack::ReplyEnding;
        }
    }

    pub(in crate::battle) fn schedule(&mut self, tick: u32, delay: u16, rng: &mut ScenarioRng) {
        let interval = u32::from(delay) + rng.range(0..=2);
        self.next = tick.saturating_add(interval.max(1));
    }

    pub(in crate::battle) fn tracking(&self, order: Order) -> Option<u32> {
        match order {
            Order::Attack { target } | Order::Guard { target } => Some(target),
            Order::Idle | Order::Move { .. } if self.pending != 0 => Some(self.pending),
            Order::Idle | Order::Move { .. } if self.opportunity != 0 => Some(self.opportunity),
            _ => None,
        }
    }
}

impl Battle {
    /// The orders and positions can agree while the next search or dive
    /// differs. Visit in roster order and include only logical state.
    pub(in crate::battle) fn stamp_mission_visits(&self, state: &mut super::super::SyncStamp) {
        for (i, a) in self.agents.iter().enumerate() {
            let scan = &a.scan;
            if a.disabled_until > self.tick || a.warp_until > self.tick {
                state.word(self.units[i].id);
                state.word(a.disabled_until.saturating_sub(self.tick));
                state.word(a.warp_until.saturating_sub(self.tick));
                state.word(u32::from(self.chrono_source_held(i)));
            }
            // Rank can change a sentry's effective weapon before its first shot.
            if let Some(row) = self.abilities.rows.get(i) {
                row.veteran.stamp(state);
            } else {
                state.word(0);
            }
            state.word(u32::from(a.commissioned));
            if self.units[i].kind == KIND_BASE {
                state.word(a.grid_visit_hp as u32);
                state.word(self.grid_health(i) as u32);
                if let Some(q) = a.quarters.as_ref()
                    && let Some(capacity) = q.armory
                {
                    state.word(capacity);
                    state.word(q.courses_used);
                    state.word(q.course_ticks);
                }
            }
            if a.stance.is_some() {
                state.word(
                    u32::from(self.landing_for_deploy(i))
                        | u32::from(self.continuing_foot_approach(i)) << 1,
                );
                state.word(u32::from(self.is_braced(i)));
            }
            state.word(scan.next);
            state.word(scan.visit);
            state.word(scan.pending);
            if scan.flight != FlightContact::None {
                state.word(match scan.flight {
                    FlightContact::Reply(_) => 2,
                    FlightContact::Approach(_) => 1,
                    _ => 0,
                });
                state.optional(scan.flight.target());
            }
            state.word(scan.opportunity);
            if let Some(cycle) = &a.distribution {
                state.word(cycle.served.len() as u32);
                for &(target, _) in &cycle.served {
                    state.word(target);
                }
            }
            state.word(scan.foot_attack as u32);
            state.word(
                u32::from(scan.drive_response)
                    | u32::from(scan.team_search) << 1
                    | u32::from(scan.intercepting) << 2
                    | u32::from(scan.crew) << 3
                    | u32::from(scan.hover_stopped) << 4
                    | u32::from(a.hunting) << 5
                    | u32::from(scan.hover_move) << 6,
            );
            if a.wing_slots != 0 {
                state.word(a.wing_command as u32);
            }
            state.word(scan.fire_at);
            state.word(scan.firing_at_id);
            state.optional(scan.discharge_slot.map(u32::from));
            state.word(scan.errand as u32 | (u32::from(a.waiting_harvest) << 8));
            if let Some(g) = a.ground_guard {
                state.word(1);
                state.word(g.rate);
                state.word(g.duty as u32);
                match g.watch {
                    Watch::Local => state.word(0),
                    Watch::Area(post) => {
                        state.word(1);
                        state.point(post);
                    }
                    Watch::Posted(post) => {
                        state.word(5);
                        state.point(post);
                    }
                    Watch::Escort { target, last } => {
                        state.word(4);
                        state.word(target);
                        state.point(last);
                    }
                    Watch::Detached => state.word(6),
                    Watch::Sticky => state.word(2),
                    Watch::InTransit => state.word(3),
                }
            } else {
                state.word(0);
            }
            let cloak = self.abilities.rows[i].cloak;
            state.word(u32::from(cloak.enabled));
            state.word(u32::from(cloak.active));
            state.word(cloak.cooldown.into());
            let n = &a.naval;
            state.word(u32::from(n.underwater));
            state.word(n.dive_cd.into());
            state.word(n.surfacing.into());
            state.word(n.diving.into());
            state.word(n.dive_bits.into());
        }
    }

    /// Resolve target expiry before rolling any effects for this casualty.
    /// Build once per damage phase and reuse the allocation. Stable ids
    /// survive roster compaction and spawning.
    pub(in crate::battle) fn expire_combat_target(&mut self, target: u32) {
        if self.targeting_delay != 0 {
            self.expire_tracked_target(target);
        }
    }

    /// Retaliation and passive searches can acquire a new contact between
    /// two losses in the same damage phase. Keep the observer order stable
    /// without rebuilding the roster-wide index on each new reply.
    pub(in crate::battle) fn watch_new_contact(&mut self, ui: usize, target: u32) {
        if self.target_watch_ready {
            let pair = (target, self.units[ui].id);
            if let Err(slot) = self.target_watch.binary_search(&pair) {
                self.target_watch.insert(slot, pair);
            }
        }
    }

    /// A departure invalidates every contact even if the id still resolves.
    pub(in crate::battle) fn expire_tracked_target(&mut self, target: u32) {
        self.release_observers(target, None);
    }

    /// After a transfer a hunter can keep pursuing a live hostile.
    pub(in crate::battle) fn recheck_target_owner(&mut self, ti: usize) {
        let u = self.units[ti];
        self.release_observers(u.id, u.has_combat_position().then_some(ti));
    }

    fn release_observers(&mut self, target: u32, transferred: Option<usize>) {
        if !self.target_watch_ready {
            self.target_watch.clear();
            for (unit, a) in self.units.iter().zip(&self.agents) {
                if unit.hp > 0
                    && let Some(id) = a.scan.tracking(a.order)
                {
                    self.target_watch.push((id, unit.id));
                }
                if unit.hp > 0
                    && let Some(id) = a.escorted_object()
                {
                    self.target_watch.push((id, unit.id));
                }
                if unit.hp > 0
                    && let Some(id) = a.scan.flight.target()
                {
                    self.target_watch.push((id, unit.id));
                }
            }
            self.target_watch.sort_unstable();
            self.target_watch_ready = true;
        }
        let start = self.target_watch.partition_point(|&(id, _)| id < target);
        for n in start..self.target_watch.len() {
            let (id, observer) = self.target_watch[n];
            if id != target {
                break;
            }
            let Some(i) = self.index_of(observer) else {
                continue;
            };
            if self.agents[i].escorted_object() == Some(target) {
                self.agents[i].detach_escort();
            }
            let flight = &mut self.agents[i].scan.flight;
            if flight.target() == Some(target) {
                *flight = flight.lost();
            }
            let a = &self.agents[i];
            if self.units[i].hp > 0 && a.scan.tracking(a.order) == Some(target) {
                if a.hunting
                    && matches!(a.order, Order::Attack { target: aim } if aim == target)
                    && transferred.is_some_and(|ti| {
                        self.combat_may_target(i, ti)
                            && self.acquisition_candidate(i, ti)
                            && self.can_engage_target(i, ti)
                    })
                {
                    continue;
                }
                // Expiry can precede the next mission visit. Preserve any
                // independent navigation before releasing the contact.
                if matches!(a.order, Order::Attack { .. } | Order::Guard { .. }) {
                    self.drop_attack_target(i);
                    self.agents[i].firing_goal = None;
                }
                let a = &mut self.agents[i];
                if self.targeting_delay == 0 {
                    a.scan.clear_contact();
                } else {
                    a.scan.lost(self.tick, &mut self.scenario_rng);
                }
            }
        }
    }

    pub fn scenario_ground_guard(&mut self, id: u32, rate: u32) {
        let Some(i) = self.index_of(id) else { return };
        if self.units[i].kind != KIND_BASE && self.agents[i].mobility != super::super::MOBILITY_FLY
        {
            self.agents[i].waiting_harvest = false;
            self.agents[i].ground_guard = Some(GroundGuard::new(rate));
        }
    }

    pub fn scenario_area_guard(&mut self, id: u32) {
        let Some(i) = self.index_of(id) else { return };
        if self.can_watch_area(i) {
            self.begin_area_watch(i, self.tick.saturating_add(1));
        }
    }

    /// Guard the area around `post`, starting with the way there.
    pub(in crate::battle) fn scenario_area_guard_at(&mut self, id: u32, post: (i32, i32)) {
        let Some(i) = self.index_of(id) else { return };
        if self.can_watch_area(i) {
            self.watch_area(i, post, self.tick.saturating_add(1));
        }
    }

    pub(in crate::battle) fn begin_area_watch(&mut self, i: usize, visit: u32) {
        self.watch_area(i, (self.units[i].x, self.units[i].y), visit);
    }

    fn watch_area(&mut self, i: usize, post: (i32, i32), visit: u32) {
        self.start_watch(i, post, visit, Watch::Area(post));
    }

    fn start_watch(&mut self, i: usize, post: (i32, i32), visit: u32, watch: Watch) {
        let a = &mut self.agents[i];
        // A parked sentry polls for a nearby hover station. The area mission
        // owns both the search and the approach, including the first lift.
        a.motion.parked_guard = false;
        a.waiting_harvest = false;
        a.ground_guard = Some(GroundGuard {
            watch,
            ..GroundGuard::new(self.area_guard_ticks)
        });
        a.scan.visit = visit;
        self.inherit_hover_route(i);
        self.set_sentry_post(i, Some(post));
    }

    /// Moving anchors use the rule in leptons. Fixed posts use a fraction
    /// of the area's search range, which differs between game profiles.
    pub fn set_guard_distances(&mut self, distance_256: u32, base_game: bool) {
        self.guard_mode_stray_256 = distance_256;
        self.stationary_guard_percent = if base_game { 75 } else { 110 };
    }

    pub(in crate::battle) fn post_guard(
        &mut self,
        i: usize,
        post: (i32, i32),
        target: Option<u32>,
    ) {
        let watch = if let Some((target, ti)) = target.and_then(|id| Some((id, self.index_of(id)?)))
        {
            self.target_watch_ready = false;
            Watch::Escort {
                target,
                last: (self.units[ti].x, self.units[ti].y),
            }
        } else {
            Watch::Posted(post)
        };
        self.start_watch(i, post, self.tick.saturating_add(1), watch);
    }

    pub(in crate::battle) fn commanded_post(&self, i: usize) -> Option<super::super::OrderTarget> {
        use super::super::OrderTarget;
        match self.agents[i].ground_guard?.watch {
            Watch::Posted((x, y)) => Some(OrderTarget::Move { x, y }),
            Watch::Escort { target, .. } => Some(OrderTarget::Approach { target }),
            _ => None,
        }
    }

    fn repost(&mut self, i: usize, rate: u32, explored: &dyn Fn(u8, i32, i32) -> bool) {
        let post = (self.units[i].x, self.units[i].y);
        if let Some(g) = &mut self.agents[i].ground_guard {
            g.watch = Watch::Area(post);
        }
        self.set_sentry_post(i, Some(post));
        self.visit_area_watch(i, post, rate, explored);
    }

    pub(in crate::battle) fn is_area_watch(&self, i: usize) -> bool {
        self.agents[i].ground_guard.is_some_and(|g| {
            matches!(
                g.watch,
                Watch::Area(_) | Watch::Posted(_) | Watch::Escort { .. } | Watch::Detached
            )
        })
    }

    pub(in crate::battle) fn is_sticky_watch(&self, i: usize) -> bool {
        self.agents[i]
            .ground_guard
            .is_some_and(|g| g.watch == Watch::Sticky)
    }

    /// A flight can be on Guard before reaching the center of its stop
    /// cell. This local leg is interruptible, unlike an ordered move.
    pub(in crate::battle) fn centering_guard(&self, i: usize) -> bool {
        let a = &self.agents[i];
        a.motion.jet != 0
            && matches!(a.order, Order::Move { .. })
            && !a.scan.hover_stopped
            && a.ground_guard.is_some_and(GroundGuard::centering)
    }

    pub(in crate::battle) fn is_local_watch(&self, i: usize) -> bool {
        self.agents[i]
            .ground_guard
            .is_some_and(|g| g.watch == Watch::Local)
    }

    pub fn scenario_sticky(&mut self, id: u32) {
        self.scenario_watch(id, Watch::Sticky, self.sticky_ticks);
    }

    fn scenario_watch(&mut self, id: u32, watch: Watch, rate: u32) {
        let Some(i) = self.index_of(id) else { return };
        if self.units[i].kind == KIND_BASE || self.agents[i].mobility == super::super::MOBILITY_FLY
        {
            return;
        }
        let a = &mut self.agents[i];
        a.waiting_harvest = false;
        if a.ground_guard.is_none_or(|guard| guard.watch != watch) {
            a.ground_guard = Some(GroundGuard {
                watch,
                ..GroundGuard::new(rate)
            });
            a.scan.visit = self.tick.saturating_add(1);
            self.set_sentry_post(i, None);
        }
    }

    pub(in crate::battle) fn leave_sentry_post(&mut self, i: usize) {
        if let Some(guard) = &mut self.agents[i].ground_guard
            && guard.watch != Watch::Local
        {
            *guard = GroundGuard::new(self.infantry_guard_ticks.unwrap_or(guard.rate));
            self.set_sentry_post(i, None);
        }
    }

    /// Begin a new Guard mission on an interrupted worker. Its first visit
    /// belongs to the next mission pass, never the command handler.
    pub fn start_worker_guard(&mut self, id: u32, rate: u32) {
        let Some(i) = self.index_of(id) else { return };
        let a = &mut self.agents[i];
        if a.worker && self.units[i].hp > 0 && matches!(a.order, Order::Idle) {
            a.ground_guard = Some(GroundGuard::new(rate));
            a.scan.visit = self.tick.saturating_add(1);
        }
    }

    /// A stopped worker owns Guard until an ore order is accepted. Relinquish
    /// that watch without changing the drive segment, reload or cargo.
    pub fn resume_worker_harvest(&mut self, id: u32) {
        if let Some(i) = self.index_of(id)
            && self.agents[i].worker
        {
            self.retire_worker_watch(i);
        }
    }

    fn retire_worker_watch(&mut self, i: usize) {
        if self.agents[i].ground_guard.take().is_some() {
            self.set_sentry_post(i, None);
        }
        self.agents[i].waiting_harvest = false;
    }

    /// Acquiring a target or moving aside after a hit is still part of Guard.
    /// An explicit route, even to the very same cell, belongs to Move.
    fn worker_guard_order(&self, i: usize) -> bool {
        let a = &self.agents[i];
        matches!(a.order, Order::Idle | Order::Guard { .. })
            || (matches!(a.order, Order::Move { .. })
                && a.maneuver == super::super::maneuvers::Maneuver::GuardMove)
    }

    /// A stationary miner keeps its placed guard clock until a field mission
    /// takes over. Workers never use a passive target scan to drive that clock.
    pub fn visit_worker_guard(&mut self, id: u32) {
        let Some(i) = self.index_of(id) else { return };
        let agent = &self.agents[i];
        if agent.worker && self.units[i].hp > 0 && self.worker_guard_order(i) {
            self.visit_ground_guard(i);
        }
    }

    /// A guarding ore truck is a sentry until its own Guard visit can hand
    /// control to Harvest. Check the owner's dock conditions only when due.
    /// No random choice belongs to the economic preparation pass.
    pub fn prepare_placed_miner_guard(
        &mut self,
        id: u32,
        resume: impl FnOnce(&Self, bool) -> bool,
    ) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        let a = &self.agents[i];
        if !a.worker
            || self.units[i].hp <= 0
            || !self.worker_guard_order(i)
            || a.sleeping
            || a.hunting
            || a.ground_guard.is_none()
            || a.scan.visit > self.tick.saturating_add(1)
            || self.guard_unavailable(i)
        {
            return false;
        }
        if resume(self, self.computer_controlled(i)) {
            self.retire_worker_watch(i);
            return true;
        }
        if let Some(guard) = self.agents[i].ground_guard.as_mut() {
            guard.duty = Duty::PlacedMiner;
        }
        false
    }

    /// The object pass preserves the map order relative to other guards.
    /// All other worker missions remain owned by the economy dispatcher.
    pub(in crate::battle) fn visit_placed_miner_guard(&mut self, i: usize) {
        let a = &mut self.agents[i];
        let Some(guard) = &mut a.ground_guard else {
            return;
        };
        if guard.duty != Duty::PlacedMiner {
            return;
        }
        guard.duty = Duty::Guard;
        if self.worker_guard_order(i) {
            self.visit_ground_guard(i);
        }
    }

    pub fn set_infantry_attack_ticks(&mut self, ticks: u32) {
        self.infantry_attack_ticks = Some(ticks);
    }

    /// A direct reply changes the mission immediately without rescheduling
    /// its first visit. Hold and passive contacts stay on Guard instead.
    pub(in crate::battle) fn begin_counterattack(&mut self, ui: usize, target: u32) {
        let target = self.attack_subject(ui, target);
        self.watch_new_contact(ui, target);
        let drive = self.is_ground_drive(ui);
        let a = &mut self.agents[ui];
        a.scan.hover_move = false;
        a.scan.drive_response = drive && !a.worker && a.ground_guard.is_some();
        a.order = Order::Attack { target };
    }

    pub(in crate::battle) fn keeps_patrol_reply(&self, ui: usize) -> bool {
        let a = &self.agents[ui];
        matches!(
            a.maneuver,
            super::super::maneuvers::Maneuver::WaypointReply { engage: true, .. }
        ) && matches!(a.order, Order::Attack { target } if self.maneuver_target_valid(ui, target))
    }

    fn waypoint_approach_target(&self, ui: usize) -> Option<usize> {
        let Order::Attack { target } = self.agents[ui].order else {
            return None;
        };
        let ti = self.index_of(target)?;
        let (unit, foe) = (&self.units[ui], &self.units[ti]);
        let distance = chebyshev(unit.x, unit.y, foe.x, foe.y);
        (foe.has_combat_position()
            && self.hostile_contact(ui, ti)
            && self.tracked_target_visible(ui, ti)
            && self.can_engage_target(ui, ti)
            && !self.in_attack_range(ui, ti, distance)
            && !self.below_weapon_minimum(ui, ti, distance))
        .then_some(ti)
    }

    // A hit queues the team's route behind Attack. Only an Attack visit
    // before the stride ends can replace that destination with a firing cell.
    fn plan_waypoint_reply(&mut self, ui: usize) {
        let a = &self.agents[ui];
        if matches!(
            a.maneuver,
            super::super::maneuvers::Maneuver::WaypointReply { .. }
        ) && a.firing_goal.is_none()
            && !self.player_controls_at(ui)
            && let Some(ti) = self.waypoint_approach_target(ui)
        {
            self.ensure_occupancy();
            self.agents[ui].firing_goal = self.firing_approach(ui, ti, None, self.approach_reset);
        }
    }

    pub(in crate::battle) fn update_waypoint_reply(&mut self, ui: usize, x: i32, y: i32) {
        if self.keeps_patrol_reply(ui) {
            return;
        }
        let a = &self.agents[ui];
        if let Some((gx, gy)) = a.firing_goal
            && a.move_cooldown == 0
            && (self.units[ui].x, self.units[ui].y) != (i32::from(gx), i32::from(gy))
            && self.waypoint_approach_target(ui).is_some()
        {
            // This is a single detour. A newly blocked firing cell releases
            // the pending route instead of stranding the team on Attack.
            self.ensure_occupancy();
            if self.hunt_cell_open(ui, (i32::from(gx), i32::from(gy))) {
                return;
            }
        }
        let a = &self.agents[ui];
        if a.move_cooldown == 0
            && matches!(a.order, Order::Attack { .. })
            && !a.opportunity_fire
            && self.is_walking_infantry(ui)
        {
            // Visit the weapon once at the landing spot, before restoring Move.
            self.visit_weapon_release(ui);
        }
        let a = &mut self.agents[ui];
        match a.order {
            Order::Attack { .. } if a.move_cooldown > 0 => return,
            Order::Attack { target } if a.opportunity_fire => a.scan.opportunity = target,
            Order::Idle | Order::Attack { .. } => {}
            _ => {
                a.maneuver = super::super::maneuvers::Maneuver::None;
                return;
            }
        }
        a.maneuver = super::super::maneuvers::Maneuver::None;
        a.firing_goal = None;
        a.order = Order::Move { x, y };
    }

    /// A responder can lose its target inside the hit's own callbacks.
    /// It still owes one Attack visit, but has no target to pursue.
    pub(in crate::battle) fn finish_counterattack_at_visit(&mut self, ui: usize) {
        let a = &mut self.agents[ui];
        a.scan.foot_attack = FootAttack::ReplyEnding;
        a.scan.drive_response = false;
    }

    pub fn configure_close_range(&mut self, id: u32, enabled: bool) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        self.agents[i].close_range = enabled;
        true
    }

    /// Attack runs before the next spot reservation. Stop and target loss
    /// interrupt the weapon immediately, but the mission exits at its deadline.
    #[inline]
    pub(in crate::battle) fn visit_foot_attack_mission(&mut self, ui: usize) {
        let a = &self.agents[ui];
        // Hunt can hold an Attack target. Its search and mission interval
        // belong together at the hunter's turn, even for a walking firer.
        if a.hunting && self.timed_ground_hunter(ui) {
            self.agents[ui].scan.foot_attack = FootAttack::Inactive;
            return;
        }
        if let Order::Attack { target } = a.order {
            if self.tick >= a.scan.visit && self.units[ui].hp > 0 && self.is_walking_infantry(ui) {
                self.visit_walking_attack(ui, target);
            }
        } else if matches!(
            a.scan.foot_attack,
            FootAttack::Committed | FootAttack::ReplyEnding
        ) {
            // A new mission owns its own clock. Only an empty Attack goes
            // through the ordinary exit before a sentry can resume Guard.
            let empty = a.order == Order::Idle
                && !a.sleeping
                && !a.hunting
                && self.units[ui].hp > 0
                && (a.scan.foot_attack == FootAttack::ReplyEnding || self.is_walking_infantry(ui));
            if empty && self.tick < a.scan.visit {
                return;
            }
            if empty && let Some(period) = self.infantry_attack_ticks {
                // The outgoing mission still owns this step. Preserve even
                // an overdue search until the first Guard visit.
                let _ = self.next_mission_interval(period);
                let scan = &mut self.agents[ui].scan;
                scan.foot_attack = FootAttack::GuardQueued;
                scan.visit = self.tick.saturating_add(1);
            } else {
                self.agents[ui].scan.foot_attack = FootAttack::Inactive;
            }
        } else if a.scan.foot_attack == FootAttack::GuardQueued
            && (self.tick >= a.scan.visit || a.order != Order::Idle)
        {
            self.agents[ui].scan.foot_attack = FootAttack::Inactive;
        }
    }

    fn visit_walking_attack(&mut self, ui: usize, target: u32) {
        let Some(ti) = self.index_of(target) else {
            return;
        };
        if self.units[ti].hp <= 0 {
            return;
        }
        let sabotage = self.c4_pair(ui, ti);
        let period = if sabotage {
            // After planting, the old deadline controls whether to advance
            // inside or scatter. Scatter chooses its direction before rearming.
            if self.agents[ui].maneuver == super::super::maneuvers::Maneuver::C4Planted {
                return;
            }
            self.sabotage_ticks
        } else if let Some(period) = self.infantry_attack_ticks {
            period
        } else {
            return;
        };
        let mut delay = period.saturating_add(self.scenario_rng.range(0..=2));
        let agent = &self.agents[ui];
        if !sabotage
            && (agent.close_range
                || agent
                    .spec
                    .is_some_and(|s| s.targets != 0 && s.range_256 <= 2 * 256))
        {
            // Use the pre-stride positions and the centre of a foundation,
            // without the range bonus for shooting at its nearer edge.
            let distance = self.vehicle_reach(ui, ti);
            if distance.within_horizontal(3 * 256) && !distance.within_horizontal(256 * 11 / 10) {
                delay /= 2;
            }
        }
        self.agents[ui].scan.foot_attack =
            if sabotage || self.is_braced(ui) || self.changing_deployment(ui) {
                FootAttack::Inactive
            } else {
                FootAttack::Committed
            };
        self.agents[ui].scan.visit = self.tick.saturating_add(delay.max(1));
        self.plan_waypoint_reply(ui);
    }

    pub fn set_ground_move_ticks(&mut self, ticks: u32) {
        self.ground_move_ticks = Some(ticks);
    }

    fn finishing_drive(&self, i: usize) -> bool {
        let a = &self.agents[i];
        a.move_cooldown > 0
            && a.order == Order::Idle
            && a.maneuver == super::super::maneuvers::Maneuver::None
            && a.ground_guard.is_some_and(|g| g.duty == Duty::Move)
            && self.is_ground_drive(i)
    }

    /// Reserving the last cell clears the navigation order before the
    /// body arrives. The entry mission still owns the walker during that
    /// stride, just as Attack owns it until Guard actually takes over.
    pub(in crate::battle) fn guard_unavailable(&self, ui: usize) -> bool {
        let a = &self.agents[ui];
        a.motion.descent.is_some()
            || a.ingress_visit != 0
            || a.scan.foot_attack != FootAttack::Inactive
            // Keep the overdue scan. The self-cell mission owns the weapon
            // until the stance ends, including when its reload has finished.
            || self.timed_area_deployed(ui)
    }

    pub(in crate::battle) fn stop_drive_mission(&mut self, i: usize) {
        let a = &self.agents[i];
        // A flight order can own the locomotor for a visit at height zero.
        // A parked unit without such an order still has its ground mission.
        if a.motion.jet != 0
            && !self.is_area_watch(i)
            && (a.motion.air_height != 0
                || self.jumpjet_in_motion(i)
                || matches!(a.order, Order::Move { .. }))
            && (self.jet_profile(i).balloon_hover || self.jet_profile(i).deploy_to_land)
        {
            if !a.opportunity_fire {
                self.agents[i].ground_guard = None;
            }
            self.agents[i].scan.hover_stopped = true;
        }
        if let Some(g) = self.agents[i].ground_guard.as_mut()
            && matches!(g.duty, Duty::Move | Duty::Attack)
        {
            g.duty = Duty::Stopping;
        }
    }

    /// A map unit can leave Sleep on a direct order without ever having
    /// held a Guard mission. Give it the same mission clock as a sentry.
    pub(in crate::battle) fn admit_drive_order(&mut self, i: usize) {
        let a = &self.agents[i];
        if a.ground_guard.is_some()
            || a.sleeping
            || a.hunting
            || a.worker
            || !matches!(
                a.order,
                Order::Attack { .. } | Order::AttackGround { .. } | Order::Move { .. }
            )
        {
            return;
        }
        if let Some(rate) = self.infantry_guard_ticks
            && (self.is_ground_drive(i) || self.is_ship_drive(i))
        {
            let mut clock = GroundGuard::new(rate);
            if self.abilities.rows[i].guard_area {
                clock.watch = Watch::InTransit;
            }
            self.agents[i].ground_guard = Some(clock);
        }
    }

    pub(in crate::battle) fn visit_ground_guard(&mut self, i: usize) {
        self.visit_ground_guard_with_sight(i, &|_, _, _| true);
    }

    pub(in crate::battle) fn visit_ground_guard_with_sight(
        &mut self,
        i: usize,
        explored: &dyn Fn(u8, i32, i32) -> bool,
    ) {
        // A settled guard cannot change duty before its mission clock.
        // Returning to a post on the last footfall and clearing a drive
        // response are immediate, independent of that clock.
        let a = &self.agents[i];
        if self.tick < a.scan.visit
            && matches!(a.order, Order::Idle | Order::Guard { .. })
            && a.ground_guard.is_some_and(|g| g.duty == Duty::Guard)
            && !a.scan.drive_response
            && a.motion.walk_arrival != self.tick
        {
            return;
        }
        if self.guard_unavailable(i) {
            return;
        }
        use super::super::maneuvers::Maneuver;
        let drive = self.is_ground_drive(i) || self.is_ship_drive(i);
        let finishing = self.finishing_drive(i);
        let teleport = self.is_chrono_infantry(i);
        let foot = teleport || self.is_walking_infantry(i);
        if self.tick >= self.agents[i].scan.visit
            && self.centering_guard(i)
            && self.infantry_flight_leg(i)
        {
            if let FlightContact::Reply(target) = self.agents[i].scan.flight {
                if self.hover_reply_valid(i, target) {
                    self.begin_counterattack(i, target);
                } else {
                    self.agents[i].scan.flight = FlightContact::None;
                }
            }
            if matches!(self.agents[i].order, Order::Move { .. })
                && let Some(period) = self.ground_move_ticks
            {
                let delay = self.next_mission_interval(period);
                self.agents[i].scan.visit = self.tick.saturating_add(delay);
            }
        }
        let a = &mut self.agents[i];
        let Some(guard) = &mut a.ground_guard else {
            return;
        };
        // Walkers reserve a spot and hovering guards finish centering.
        // Keep the guard profile for the first update after arrival.
        if (teleport
            || a.maneuver == Maneuver::WalkMove
            || (a.motion.jet != 0 && guard.duty == Duty::Stopping))
            && matches!(a.order, Order::Move { .. })
        {
            return;
        }
        let rate = guard.rate;
        let watch = guard.watch;
        // A sentry answering incoming fire retains the outstanding mission
        // deadline. Subsequent Attack visits are independent of rearming.
        // Check this before assigning a new Move or scripted drive deadline.
        let attacking = matches!(a.order, Order::Attack { .. });
        a.scan.drive_response &= drive && attacking;
        if (a.scan.drive_response
            || (attacking
                && self.units[i].kind == super::super::KIND_INFANTRY
                && a.motion.jet != 0
                && a.mobility == super::super::MOBILITY_FLY))
            && let Some(attack) = self.infantry_attack_ticks
        {
            if !a.sleeping && !a.hunting && self.tick >= a.scan.visit {
                let delay = attack.saturating_add(self.scenario_rng.range(0..=2)).max(1);
                a.scan.visit = self.tick.saturating_add(delay);
                self.plan_waypoint_reply(i);
            }
            return;
        }
        if drive && let Some(move_ticks) = self.ground_move_ticks {
            // A drive reserves its final cell before the last stride ends.
            // Clearing an obstruction is part of Guard, even while driving.
            let duty = match (a.order, a.maneuver) {
                (Order::Attack { .. } | Order::AttackGround { .. }, Maneuver::None) => Duty::Attack,
                (Order::Move { .. }, Maneuver::None) => Duty::Move,
                (Order::Idle, _) if finishing => Duty::Move,
                (Order::Move { .. }, Maneuver::GuardMove)
                | (Order::Idle | Order::Guard { .. }, _) => Duty::Guard,
                _ => Duty::Assigned,
            };
            let entering = guard.duty != duty;
            if entering {
                let accepting_guard = guard.duty == Duty::Stopping && duty == Duty::Guard;
                guard.duty = duty;
                a.scan.visit = self.tick;
                // Stop admits Guard on the current dispatch. Its first
                // mission visit follows admission, independently of reload.
                if accepting_guard
                    || (duty == Duty::Attack
                        && a.wing_command == super::super::sorties::WingCommand::Admitted)
                {
                    return;
                }
            }
            if duty != Duty::Guard {
                // Attack mission visits are independent of weapon reload,
                // even when another object carries out the attack. Changing
                // the target of a running Attack keeps its current deadline.
                let period = match duty {
                    Duty::Attack => self.infantry_attack_ticks,
                    Duty::Move => Some(move_ticks),
                    _ => None,
                };
                if let Some(period) = period
                    && !a.sleeping
                    && !a.hunting
                    && self.tick >= a.scan.visit
                {
                    if !entering
                        && let Order::AttackGround { x, y, .. } = a.order
                        && self.finish_boarding_cell_attack(i, x, y)
                    {
                        return;
                    }
                    let delay = self.next_mission_interval(period);
                    self.agents[i].scan.visit = self.tick.saturating_add(delay);
                }
                return;
            }
        } else if guard.duty != Duty::Guard {
            guard.duty = Duty::Guard;
            a.scan.visit = self.tick;
        }
        if !matches!(a.order, Order::Idle | Order::Guard { .. })
            && a.maneuver != Maneuver::GuardMove
        {
            // A foot order borrows the mission timer, not the unit's
            // guard profile. After stop or target loss the next search uses
            // its existing deadline, independently of weapon reload.
            if !foot {
                a.ground_guard = None;
            }
            return;
        }
        // A walker finishes its reserved stride even if the contact was
        // cleared in transit. Returning to the post starts at that footfall,
        // independent of the mission clock. A fresh contact can redirect it.
        if a.motion.walk_arrival == self.tick
            && self.tick != 0
            && foot
            && !teleport
            && !a.sleeping
            && !a.hunting
            && a.order == Order::Idle
            && a.maneuver == Maneuver::None
            && let Watch::Area((x, y)) | Watch::Posted((x, y)) = watch
            && (self.units[i].x, self.units[i].y) != (x, y)
        {
            a.order = Order::Move { x, y };
            a.maneuver = Maneuver::GuardMove;
        }
        if !a.sleeping && !a.hunting && self.tick >= a.scan.visit {
            let cooldown = a.cooldown;
            // A deployed sentry checks its current gun on the mission clock.
            // The ordinary acquisition timer keeps running independently.
            if self.is_braced(i) && self.foot_deployment(i).is_some() {
                if !self.agents[i].no_passive || !self.refuses_passive_acquire(i) {
                    self.refresh_guard_contact(i);
                }
                let delay = self.next_mission_interval(rate);
                self.agents[i].scan.visit = self.tick.saturating_add(delay);
                return;
            }
            if let Watch::Escort { target, last } = watch {
                if let Some(ti) = self.index_of(target).filter(|&ti| self.valid_escort(i, ti)) {
                    let post = (self.units[ti].x, self.units[ti].y);
                    if last != post
                        && let Some(g) = &mut self.agents[i].ground_guard
                    {
                        g.watch = Watch::Escort { target, last: post };
                    }
                    self.visit_escort(i, ti, last, rate, explored);
                } else {
                    self.agents[i].detach_escort();
                    self.repost(i, rate, explored);
                }
                return;
            }
            if watch == Watch::Detached {
                self.repost(i, rate, explored);
                return;
            }
            if let Watch::Area(post) | Watch::Posted(post) = watch {
                self.visit_area_watch(i, post, rate, explored);
                return;
            }
            let charging = self.visit_electric_guard(i);
            // A foot sentry makes its idle decision before the Guard timer
            // is rearmed. Parked jumpjets have a separate mission dispatcher.
            if self.foot_sentry(i) {
                self.visit_sentry_idle(i);
            }
            let delay = if charging && let Some(attack) = self.infantry_attack_ticks {
                // The next threat check does not wait for the bolt to reload.
                self.next_mission_interval(attack)
            } else if cooldown > 0 {
                u32::from(cooldown)
            } else {
                self.next_mission_interval(rate)
            };
            self.agents[i].scan.visit = self.tick.saturating_add(delay);
            self.visit_guard_disguise(i);
        }
    }

    pub fn set_passive_search(&mut self, delay: u16, guard: Option<u32>) {
        self.targeting_delay = delay;
        self.guard_aa_ticks = guard;
    }

    /// Free crew take their place among the guards already on the map.
    /// The mobile pass still handles orders and any immediate enemy contact.
    pub(in crate::battle) fn schedule_crew_guard(&mut self, ui: usize) -> bool {
        let a = &self.agents[ui];
        if !a.scan.crew
            || a.order != Order::Idle
            || a.sleeping
            || a.hunting
            || a.maneuver != super::super::maneuvers::Maneuver::None
            || a.ground_guard
                .is_none_or(|g| g.watch != Watch::Local || g.duty != Duty::Guard)
            || a.special.engineer
            || a.scan.firing_at_id != 0
            || a.move_cooldown != 0
            || self.guard_unavailable(ui)
            || !self.foot_sentry(ui)
            || self.is_braced(ui)
        {
            return false;
        }
        let search = self.targeting_delay != 0 && self.tick >= a.scan.next;
        if self.tick < a.scan.visit && !search {
            return false;
        }
        if search && let Some(target) = self.nearest_hostile_in_weapon_range(ui) {
            self.visit_ground_guard(ui);
            self.visit_mobile_search_with(ui, GuardContact::Observed(Some(target)));
            return true;
        }
        self.building_visits.push(self.units[ui].id);
        true
    }

    /// An interceptor that loses power leaves Attack on its next mission
    /// visit. Its contact is released before impacts, so a subsequent
    /// destruction cannot shorten the independent passive search timer.
    pub(in crate::battle) fn check_interceptor_supply(&mut self, ui: usize) {
        let scan = &self.agents[ui].scan;
        if !scan.intercepting
            || self.tick < scan.visit
            || !(self.tick - scan.visit).is_multiple_of(2)
            || self.weapon_powered(ui)
        {
            return;
        }
        let a = &mut self.agents[ui];
        a.order = Order::Idle;
        a.scan.ordered();
        a.scan.visit = self.tick.saturating_add(1);
    }

    /// A tower's Guard visit is a separate mission from firing at a contact.
    /// Keep only due ids, since boarded units can leave the roster before then.
    pub(in crate::battle) fn schedule_building_visit(&mut self, ui: usize) -> bool {
        if self.units[ui].kind != KIND_BASE
            || self.guard_aa_ticks.is_none()
            || self.targeting_delay == 0
        {
            return false;
        }
        let scan = self.agents[ui].scan;
        if self.tick >= scan.visit || self.tick >= scan.next {
            self.building_visits.push(self.units[ui].id);
        }
        true
    }

    /// Mobile weapons have rearmed, but no projectiles have been visited.
    /// The building may switch to attack here. It first aims on its next visit.
    pub(in crate::battle) fn visit_building_guards(&mut self) {
        self.order_building_fires();
        let mut indexed = false;
        for entry in 0..self.building_visits.len() {
            let Some(ui) = self.index_of(self.building_visits[entry]) else {
                continue;
            };
            let unit = self.units[ui];
            self.ignite_before((self.agents[ui].activation, unit.id));
            let agent = &self.agents[ui];
            if unit.hp <= 0 || agent.sleeping || !matches!(agent.order, Order::Idle) {
                continue;
            }
            if unit.kind != KIND_BASE {
                self.visit_ground_guard(ui);
                self.visit_mobile_search_with(ui, GuardContact::Observed(None));
                continue;
            }
            if agent.special.needs_engineer && !agent.commissioned {
                continue;
            }
            if !self.has_weapon(ui) {
                self.visit_unarmed_building_guard(ui);
                continue;
            }
            if !indexed && self.tick >= agent.scan.next {
                self.prepare_targeting_index();
                indexed = true;
            }
            if let Some(target) = self.passive_target(ui) {
                self.agents[ui].order = if self.campaign && unit.side == super::super::SIDE_ENEMY {
                    Order::Attack { target }
                } else {
                    Order::Guard { target }
                };
            }
        }
        if indexed {
            self.invalidate_targeting_index();
        }
        self.ignite_before((u64::MAX, u32::MAX));
        self.building_visits.clear();
    }

    /// The acquisition radius limits new picks. A target already held can
    /// stay engaged across reloads and turns while it remains in weapon range.
    fn passive_contact_valid(&self, ui: usize, id: u32) -> bool {
        let Some(ti) = self.index_of(id) else {
            return false;
        };
        let (a, t) = (self.units[ui], self.units[ti]);
        if self.mends(ui) {
            return self.mends_from_here(ui, ti);
        }
        if self.charging_contact(ui, ti) {
            return self.can_engage_target(ui, ti)
                && self.in_attack_range(ui, ti, chebyshev(a.x, a.y, t.x, t.y));
        }
        t.hp > 0
            && (self.answers_fire(ui, ti)
                || (self.combat_may_target(ui, ti) && self.acquisition_candidate(ui, ti)))
            && self.tracked_target_visible(ui, ti)
            && self.can_engage_target(ui, ti)
            // Reloading masks a range failure on a guard's contact check.
            // Actual fire still has a separate weapon-range gate.
            && ((self.is_ground_drive(ui) && self.agents[ui].cooldown != 0)
                || self.in_attack_range(ui, ti, chebyshev(a.x, a.y, t.x, t.y)))
    }

    /// The script renews this permission only while an aggressive, non-suicide
    /// team owns the move. A player's house never inherits that permission.
    pub fn script_move_search(&mut self, side: u8, members: &[u32]) {
        if !self.campaign || self.winner.is_some() {
            return;
        }
        for &id in members {
            let Some(i) = self.index_of(id) else { continue };
            if self.units[i].side == side
                && matches!(self.agents[i].order, Order::Move { .. })
                && !self.player_controls_at(i)
            {
                self.agents[i].scan.team_search = true;
            }
        }
    }

    /// Workers keep their harvest job, and a moving gun keeps its destination.
    /// The weapon uses the normal search deadline, detection and reload gates.
    pub(in crate::battle) fn visit_opportunity(&mut self, ui: usize) {
        let team = core::mem::take(&mut self.agents[ui].scan.team_search);
        let agent = &self.agents[ui];
        if agent.scan.opportunity == 0 && self.tick < agent.scan.next {
            return;
        }
        let eligible = (agent.opportunity_fire || (team && matches!(agent.order, Order::Move { .. })))
            && !agent.sleeping
            && !agent.hunting
            // The area mission owns this search deadline, including the
            // unfinished part of a crossing after its target was dropped.
            && !self.is_area_watch(ui)
            && !agent.special.engineer
            && self.units[ui].kind != KIND_BASE
            && !self.refuses_passive_acquire(ui)
            && !self.factory_delivering(ui)
            && !self.chrono_frozen(ui)
            && (matches!(agent.order, Order::Move { .. })
                || (agent.order == Order::Idle
                    && (agent.worker || agent.move_cooldown != 0 || agent.scan.opportunity != 0)));
        if !eligible || !self.has_weapon(ui) {
            self.agents[ui].scan.opportunity = 0;
            return;
        }
        let old = agent.scan.opportunity;
        let keep = old != 0 && self.passive_contact_valid(ui, old);
        // A team permits a new search only while the member lacks a target.
        // A weapon with its own moving-fire policy still visits on schedule.
        if keep && !agent.opportunity_fire {
            return;
        }
        let due = self.tick >= agent.scan.next;
        if !keep && old != 0 {
            self.agents[ui].scan.opportunity = 0;
        }
        if !due {
            return;
        }
        self.agents[ui]
            .scan
            .schedule(self.tick, self.targeting_delay, &mut self.scenario_rng);
        if !keep {
            let id = self.acquire_contact(ui).unwrap_or(0);
            self.agents[ui].scan.opportunity = id;
        }
    }

    pub(in crate::battle) fn weapon_order(&self, ui: usize) -> Order {
        let a = &self.agents[ui];
        if let Some(target) = self.arrival_fire_target(ui) {
            return Order::Guard { target };
        }
        match a.order {
            Order::Idle | Order::Move { .. } if a.scan.opportunity != 0 => Order::Guard {
                target: a.scan.opportunity,
            },
            order => order,
        }
    }

    pub(in crate::battle) fn release_weapon_contact(&mut self, ui: usize) {
        if self.arrival_fire_target(ui).is_some() {
            let scan = &mut self.agents[ui].scan;
            scan.flight = scan.flight.lost();
            return;
        }
        let a = &mut self.agents[ui];
        if a.scan.opportunity != 0 && matches!(a.order, Order::Idle | Order::Move { .. }) {
            a.scan.opportunity = 0;
        } else {
            self.drop_attack_target(ui);
        }
    }

    /// Mobile guard visits and their searches precede building visits.
    /// An active building attack, a direct order or a flight mission owns
    /// its own target and does not refresh the passive guard clock.
    pub(in crate::battle) fn visit_mobile_search(&mut self, ui: usize) {
        self.visit_mobile_search_with(ui, GuardContact::Pending);
    }

    fn visit_mobile_search_with(&mut self, ui: usize, contact: GuardContact) {
        if self.guard_unavailable(ui) {
            return;
        }
        if self.agents[ui].special.engineer {
            self.visit_engineer_search(ui);
            return;
        }
        if self.agents[ui].motion.jet != 0 {
            if self.changing_deployment(ui) {
                return;
            }
            // On deployment the gun resumes Guard with its assigned target.
            // An overdue passive search precedes the first full reload.
            if self.just_deployed(ui)
                && let Order::Attack { target } = self.agents[ui].order
            {
                self.agents[ui].order = Order::Guard { target };
            }
        }
        // During a guard pivot a contact belongs to the weapon. Once the
        // crossing owns the route it can finish independently of Guard.
        let a = &self.agents[ui];
        if a.scan.pending != 0
            && self.units[ui].kind != KIND_BASE
            && self.is_ship_drive(ui)
            && (a.motion.sail.underway() || !matches!(a.order, Order::Move { .. }))
        {
            let target = core::mem::take(&mut self.agents[ui].scan.pending);
            if (self.agents[ui].maneuver == super::super::maneuvers::Maneuver::GuardMove
                || self.agents[ui].order == Order::Idle)
                && self.passive_contact_valid(ui, target)
            {
                self.agents[ui].order = Order::Guard { target };
            }
        }
        let a = &self.agents[ui];
        if self.targeting_delay == 0
            || self.tick < a.scan.next
            || self.finishing_drive(ui)
            || self.units[ui].kind == KIND_BASE
            || a.sleeping
            || a.hunting
            || matches!(
                a.maneuver,
                super::super::maneuvers::Maneuver::Advance { .. }
            )
        {
            return;
        }
        let guard_move = a.maneuver == super::super::maneuvers::Maneuver::GuardMove
            && matches!(a.order, Order::Move { .. })
            && a.ground_guard.is_some()
            && !a.opportunity_fire;
        if !guard_move
            && !matches!(a.order, Order::Guard { .. })
            && !(a.order == Order::Idle && (a.motion.parked_guard || a.ground_guard.is_some()))
        {
            return;
        }
        if (!self.has_weapon(ui) && !self.mends(ui))
            || (a.no_passive && self.refuses_passive_acquire(ui))
            || (self.control_primary(a) && !self.control_can_auto_acquire(ui))
        {
            return;
        }
        if a.ground_guard.is_some_and(|g| g.watch != Watch::Local) {
            return;
        }
        self.agents[ui]
            .scan
            .schedule(self.tick, self.targeting_delay, &mut self.scenario_rng);
        if guard_move {
            // A failed search must leave the current destination intact.
            if let Some(target) = self.nearest_hostile_in_weapon_range(ui) {
                if self.is_ship_drive(ui)
                    && !self.agents[ui].motion.sail.underway()
                    && !self.body_turn_idle(self.units[ui].id)
                {
                    self.agents[ui].scan.pending = target;
                } else {
                    self.agents[ui].order = Order::Guard { target };
                }
            }
        } else {
            match contact {
                GuardContact::Pending => self.refresh_guard_contact(ui),
                GuardContact::Observed(found) => {
                    self.agents[ui].order =
                        found.map_or(Order::Idle, |target| Order::Guard { target });
                }
            }
        }
    }

    fn refresh_guard_contact(&mut self, ui: usize) {
        if let Order::Guard { target } = self.agents[ui].order
            && self.passive_contact_valid(ui, target)
        {
            return;
        }
        self.agents[ui].order = self
            .nearest_hostile_in_weapon_range(ui)
            .map_or(Order::Idle, |target| Order::Guard { target });
    }

    /// Keep the weapon trigger closed for disarm tools. Only the computer
    /// uses an engineer's scanner to acquire a building on its own.
    fn visit_engineer_search(&mut self, ui: usize) {
        use super::super::maneuvers::Maneuver;
        let a = &self.agents[ui];
        let hunt = a.hunting;
        let promoting = hunt && a.engineer_target.is_some() && a.scan.errand == Errand::Guard;
        if a.sleeping
            || a.garrison_target.is_some()
            || (a.engineer_target.is_some() && !promoting)
            || !(promoting
                || matches!(a.order, Order::Idle | Order::Guard { .. })
                || a.maneuver == Maneuver::GuardMove)
        {
            return;
        }
        if hunt {
            if self.tick < a.scan.visit {
                return;
            }
        } else if self.targeting_delay == 0
            || self.tick < a.scan.next
            || a.ground_guard.is_none()
            || a.no_passive
        {
            return;
        }
        // Campaign allies can be driven into Hunt by a wound. They do
        // not initiate the enemy's routine Guard searches.
        let autonomous = if hunt {
            self.computer_engineer(ui)
        } else {
            self.computer_controlled(ui)
        };
        if !autonomous
            || !self.is_walking_infantry(ui)
            || self.is_berserk(self.units[ui].id)
            || self.facility_contact(self.units[ui].id)
            || self.scenario_pending(self.units[ui].id)
        {
            return;
        }
        let held = a
            .engineer_target
            .and_then(|id| self.index_of(id))
            .filter(|&ti| self.engineer_can_claim(ui, ti));
        self.agents[ui]
            .scan
            .schedule(self.tick, self.targeting_delay, &mut self.scenario_rng);
        if let Some(ti) = held.or_else(|| self.engineer_contact(ui, hunt))
            && self.begin_engineer_contact(ui, ti, hunt)
        {
            return;
        }
        if hunt && let Some(rate) = self.abilities.globals.hunt_ticks {
            let interval = self.next_mission_interval(rate);
            self.agents[ui].scan.visit = self.tick.saturating_add(interval);
        }
    }

    pub(in crate::battle) fn passive_target(&mut self, ui: usize) -> Option<u32> {
        self.passive_target_in(ui, None)
    }

    pub(in crate::battle) fn passive_target_in(
        &mut self,
        ui: usize,
        block: Option<&super::DefenseBlock>,
    ) -> Option<u32> {
        let tick = self.tick;
        // A failed Hunt search still owns the next visit. Falling back to
        // Guard here would admit contacts outside the hunter's region.
        if self.agents[ui].hunting
            || (self.agents[ui].scan.hover_stopped && !self.agents[ui].opportunity_fire)
            || self.guard_unavailable(ui)
            || self.finishing_drive(ui)
            || self.agents[ui]
                .ground_guard
                .is_some_and(|guard| guard.watch != Watch::Local)
            || (self.agents[ui].stance.is_some() && self.transitioning_on_foot(ui))
        {
            return None;
        }
        if self.agents[ui].motion.jet != 0 && self.changing_deployment(ui) {
            return None;
        }
        if self.agents[ui].no_passive && self.refuses_passive_acquire(ui) {
            return None;
        }
        if self.targeting_delay == 0 && !self.agents[ui].motion.parked_guard {
            return self.acquire_in_block(ui, block);
        }
        let guard = self
            .guard_aa_ticks
            .filter(|_| self.units[ui].kind == KIND_BASE);
        if self.agents[ui].scan.intercepting {
            let scan = &mut self.agents[ui].scan;
            if tick < scan.visit {
                return None;
            }
            // Returning to Guard permits a due passive search immediately.
            // The Guard interval is rolled only on the next mission visit.
            scan.intercepting = false;
            scan.visit = tick.saturating_add(1);
        }
        let scan = self.agents[ui].scan;
        if scan.pending != 0 {
            if tick < scan.visit && tick < scan.next {
                return None;
            }
            // A guard visit that accepts a contact changes mission before
            // the passive block runs. Until then the search clock still runs.
            if self.passive_contact_valid(ui, scan.pending) {
                if tick >= scan.visit {
                    let intercepting = guard.is_some()
                        && self
                            .index_of(scan.pending)
                            .is_some_and(|ti| self.air_target(ti));
                    let live = &mut self.agents[ui].scan;
                    live.intercepting = intercepting;
                    live.visit = tick.saturating_add(1);
                    return Some(core::mem::take(&mut live.pending));
                }
                self.agents[ui]
                    .scan
                    .schedule(tick, self.targeting_delay, &mut self.scenario_rng);
                return None;
            }
            self.agents[ui].scan.pending = 0;
        }
        let scan = &mut self.agents[ui].scan;
        if let Some(base) = guard
            && tick >= scan.visit
        {
            let delay = base.saturating_add(self.scenario_rng.range(0..=2));
            scan.visit = tick.saturating_add(delay.max(1));
        }
        if tick < scan.next {
            return None;
        }
        scan.schedule(tick, self.targeting_delay, &mut self.scenario_rng);
        let id = self.acquire_in_block(ui, block)?;
        // The building's Guard mission runs before its passive search. Even
        // when both timers expire together, this visit has already finished.
        if guard.is_some() {
            self.agents[ui].scan.pending = id;
            return None;
        }
        Some(id)
    }
}

#[cfg(test)]
mod tests;
