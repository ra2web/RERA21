//! Subcell progress for ground vehicles. The two legs of a
//! planned bend share a track. Replacing the order cannot reshape it.
use super::{Battle, Order, turret::yaw32_from_delta};

mod curves;

type Step = (i8, i8);
type Offset = (i16, i16);

/// Where a moving body is drawn at the start and at the end of a step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DriveSamples {
    /// Distance from the centre of its cell, in leptons.
    pub offsets: [(i16, i16); 2],
    /// Height of the floor below both points, on maps with terrain.
    pub heights: Option<[i32; 2]>,
}

/// Interpolation moves the hull between track points. Its floor changes
/// only when a point has been crossed.
#[derive(Clone, Copy, Default)]
struct TravelSample {
    offset: (i16, i16),
    contact: (i16, i16),
}

impl TravelSample {
    fn at(offset: (i16, i16)) -> Self {
        Self {
            offset,
            contact: offset,
        }
    }

    fn between(contact: Offset, next: Offset, remainder: i16) -> Self {
        let offset = (
            contact.0 + (next.0 - contact.0) * remainder / 7,
            contact.1 + (next.1 - contact.1) * remainder / 7,
        );
        // A diagonal may straddle two cell boundaries. Integer interpolation
        // must not place a vehicle in a third cell that neither endpoint owns.
        let cell = |(x, y): Offset| ((x + 128).div_euclid(256), (y + 128).div_euclid(256));
        let here = cell(offset);
        let offset = if here == cell(contact) || here == cell(next) {
            offset
        } else if remainder > 3 {
            next
        } else {
            contact
        };
        Self { offset, contact }
    }
}

/// A world-space surface trail detached from its source at emission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WakeSample {
    /// Index into the configured splash list, or a regular surface trail.
    pub splash: Option<u32>,
    pub tick: u32,
    pub from: u32,
    pub position: [i32; 3],
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Track {
    // Budget before the first sample of this leg. A negative value is debt.
    start: i16,
    speed: u16,
    // Fraction already drawn when a stop changed the remaining travel time.
    stopped_at: Option<(u16, core::num::NonZeroU16)>,
    // Only a leg admitted at this deadline shares the terminal payment.
    pub(super) handoff_tick: u32,
    // A blocked approach keeps the new bearing until the next path visit.
    pub(super) retry: Option<(core::num::NonZeroU32, u32)>,
    // From rest the simulation pays once before the first frame is drawn.
    pub(super) paid_on_entry: bool,
    pub(super) bend: Option<Bend>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Bend {
    entry: Step,
    exit: Step,
    entry_on_bridge: bool,
    second: bool,
}

#[derive(Clone, Copy)]
struct Profile {
    samples: i32,
    handoff: i32,
    adjustment: i32,
    start: i32,
    end: i32,
    arc: i32,
}

fn diagonal((dx, dy): Step) -> bool {
    dx != 0 && dy != 0
}

impl Bend {
    /// A variable-speed drive pays one point at a time. The reservation
    /// changes halfway through a bend without restarting its clock.
    pub(super) fn leg_end(self) -> u8 {
        let p = self.profile();
        (if self.second { p.samples } else { p.handoff }) as u8
    }

    pub(super) fn offset(self, paid: u8) -> Offset {
        self.point(i32::from(paid))
    }

    pub(super) fn heading(self, paid: u8) -> u16 {
        self.yaw(i32::from(paid) * 7 + 1)
    }

    fn profile(self) -> Profile {
        // Paid samples up to the occupancy handoff and through the exit,
        // terminal budget adjustment, and bounds of the steering interval.
        let (samples, handoff, adjustment, start, end, arc) =
            match (diagonal(self.entry), diagonal(self.exit)) {
                (false, false) => (39, 20, 0, 5, 29, 64),
                (false, true) => (55, 23, -3, 13, 37, 32),
                (true, true) => (62, 32, -3, 20, 41, 64),
                (true, false) => (57, 28, 0, 22, 34, 32),
            };
        Profile {
            samples,
            handoff,
            adjustment,
            start,
            end,
            arc,
        }
    }

    fn yaw(self, budget: i32) -> u16 {
        let p = self.profile();
        let i = (budget - 1).max(0) / 7 - 1;
        // Steering changes on a paid sample. The axial right-angle turn
        // eases in and out, while mixed and diagonal turns have constant ROT.
        let angle = if !diagonal(self.entry) && !diagonal(self.exit) {
            curves::axial_steering(i + 1)
        } else {
            let len = p.end - p.start;
            ((i - p.start).clamp(0, len) * p.arc + len / 2) / len
        };
        let (dx, dy) = self.entry;
        let sense = (dx * self.exit.1 - dy * self.exit.0).signum();
        let initial = yaw32_from_delta(i32::from(dx), i32::from(dy));
        (i32::from(initial) - i32::from(sense) * angle * 45).rem_euclid(11520) as u16
    }

    fn sample(self, paid: i32, remainder: i16) -> TravelSample {
        let last = self.profile().samples;
        let contact = self.point(paid.min(last));
        if paid + 1 >= last {
            return TravelSample::at(contact);
        }
        TravelSample::between(contact, self.point(paid + 1), remainder)
    }
}

impl Track {
    /// Motion between samples is visual only. The first paid sample moves
    /// the vehicle clear of the previous cell for following traffic.
    pub(super) fn at_origin(self, elapsed: u16) -> bool {
        self.bend.is_none() && self.budget(elapsed) <= 7
    }

    /// The current leg keeps its own payment even when the final cell has
    /// already been reserved and the next leg's momentum was cleared.
    pub(super) fn speed(&self) -> u16 {
        self.speed
    }

    pub(super) fn start_leg(&mut self, carry: i16, pace: u16, diagonal: bool) -> (u16, i16) {
        // A bend is one commitment, even when its exit changes cells.
        let pace = if self.stopped_at.take().is_some() && self.exiting() {
            self.speed.min(pace)
        } else {
            pace
        };
        self.start = carry;
        self.speed = pace;
        let Some(bend) = self.bend else {
            return super::motion::drive_track_stride(carry, pace, diagonal);
        };
        let p = bend.profile();
        let (points, adjustment) = if bend.second {
            self.start += (p.handoff * 7) as i16;
            (p.samples - p.handoff, p.adjustment)
        } else {
            (p.handoff, 0)
        };
        super::motion::track_budget(carry, pace, points * 7, adjustment)
    }

    fn budget(self, elapsed: u16) -> i32 {
        i32::from(self.start) + i32::from(elapsed) * i32::from(self.speed)
    }

    fn brake(&mut self, elapsed: u16, stride: u16, pace: u16, diagonal: bool) -> (u16, i16) {
        let first = u16::from(self.paid_on_entry);
        let phase = core::num::NonZeroU16::new(stride - first).map(|d| (elapsed - first, d));
        // Reprice only the unpaid points. The second leg's budget already
        // includes the handoff, which start_leg will add back exactly once.
        let mut paid = self.budget(elapsed);
        if let Some(bend) = self.bend.filter(|b| b.second) {
            paid -= bend.profile().handoff * 7;
        }
        let budget = self.start_leg(paid as i16, pace, diagonal);
        self.stopped_at = phase;
        self.paid_on_entry = false;
        budget
    }

    fn sample(self, step: Step, elapsed: u16) -> TravelSample {
        let amount = self.budget(elapsed).max(0);
        // Spending the next seven units requires a strictly positive balance
        // afterwards. Hold the last point until the cell transition is paid.
        let points = (amount - 1).max(0) / 7;
        let remainder = (amount - points * 7) as i16;
        if let Some(bend) = self.bend {
            return bend.sample(points, remainder);
        }
        let project = |progress: i32| {
            let behind = (progress - 256) as i16;
            (i16::from(step.0) * behind, i16::from(step.1) * behind)
        };
        if diagonal(step) {
            let contact = project(curves::diagonal_run(points.min(32)));
            return if points < 31 {
                TravelSample::between(
                    contact,
                    project(curves::diagonal_run(points + 1)),
                    remainder,
                )
            } else {
                TravelSample::at(contact)
            };
        }
        let paid = (points * 11).min(256);
        let distance = if paid + 11 < 256 {
            paid + i32::from(remainder) * 11 / 7
        } else {
            paid
        };
        TravelSample {
            offset: project(distance),
            contact: project(paid),
        }
    }

    /// The simulation spends leftover distance on the next reservation. A
    /// renderer cannot see that reservation yet, so clamping its prediction
    /// at the cell centre and then applying the carry makes the hull jump.
    /// Spread the distance over the committed ticks, sharing one endpoint
    /// across each handoff. Keep the physical contact for ramp/deck height.
    fn display_sample(self, step: Step, elapsed: u16, stride: u16) -> TravelSample {
        let first = u16::from(self.paid_on_entry);
        let duration = i32::from(stride.saturating_sub(first).max(1));
        let age = i32::from(elapsed.saturating_sub(first)).min(duration);
        let (age, duration) = if let Some((elapsed, stride)) = self.stopped_at {
            let (paid, total) = (i32::from(elapsed), i32::from(stride.get()));
            (paid * duration + age * (total - paid), total * duration)
        } else {
            (age, duration)
        };
        let offset = if let Some(bend) = self.bend {
            let p = bend.profile();
            let (start, end) = if bend.second {
                (p.handoff, p.samples)
            } else {
                (0, p.handoff)
            };
            let progress = age * (end - start);
            let point = start + progress / duration;
            let remainder = (progress % duration * 7 + duration / 2) / duration;
            TravelSample::between(
                bend.point(point),
                bend.point((point + 1).min(end)),
                remainder as i16,
            )
            .offset
        } else {
            let behind = ((age * 256 + duration / 2) / duration - 256) as i16;
            (i16::from(step.0) * behind, i16::from(step.1) * behind)
        };
        TravelSample {
            offset,
            contact: self.sample(step, elapsed).contact,
        }
    }

    pub(super) fn exiting(self) -> bool {
        self.bend.is_some_and(|b| b.second)
    }

    /// The first leg of a turn ends on the corner, halfway along the track.
    pub(super) fn entering(self) -> bool {
        self.bend.is_some_and(|b| !b.second)
    }

    pub(super) fn bending(self) -> bool {
        self.bend.is_some()
    }
}

impl Battle {
    /// Cancel future navigation, but finish an admitted drive at no more
    /// than 30% of its rated speed. Repeated stops never compound the cap.
    pub(super) fn stop_ground_track(&mut self, i: usize) {
        let a = &self.agents[i];
        let m = &a.motion;
        if a.move_cooldown == 0
            || !m.track_clock
            || m.track.handoff_tick == 0
            || a.move_cooldown > m.stride.saturating_sub(u16::from(m.track.paid_on_entry))
            || !self.fixed_ground_drive(i)
        {
            return;
        }
        let Some(spec) = a.spec else { return };
        let rated = self.rated_track_pace(i, spec.speed);
        let pace = (u32::from(rated) * 3 / 10).max(1) as u16;
        if m.track.speed() <= pace {
            return;
        }
        let u = self.units[i];
        let diagonal = u.x != i32::from(m.from_x) && u.y != i32::from(m.from_y);
        let a = &mut self.agents[i];
        let m = &mut a.motion;
        let age = m.stride - a.move_cooldown;
        let (remaining, balance) = m.track.brake(age, m.stride, pace, diagonal);
        m.track.handoff_tick = self.tick.saturating_add(u32::from(remaining));
        m.carry = balance as u16;
        m.stride = remaining;
        a.move_cooldown = remaining;
    }

    pub(super) fn approach_waiting(&self, ui: usize) -> bool {
        let a = &self.agents[ui];
        a.motion.track.retry.is_some_and(|(until, id)| {
            self.tick < until.get()
                && a.firing_goal.is_some()
                && a.order == Order::Guard { target: id }
        })
    }

    /// Turning away from a blocked line does not authorize the new leg.
    /// The moving contact owns the obstructed edge until the route is retried.
    pub(super) fn defer_blocked_approach(&mut self, ui: usize, goal: (i32, i32)) {
        if self.path_delay == 0 || !self.fixed_ground_drive(ui) {
            return;
        }
        let a = &self.agents[ui];
        let Order::Guard { target } = a.order else {
            return;
        };
        let u = self.units[ui];
        let dx = goal.0 - u.x;
        let dy = goal.1 - u.y;
        if a.firing_goal.is_none()
            || !self.is_area_watch(ui)
            || (dx != 0 && dy != 0 && dx.abs() != dy.abs())
            || self.unit_on_bridge(u.id)
        {
            return;
        }
        let Some(cell) = self.cell_index(u.x + dx.signum(), u.y + dy.signum()) else {
            return;
        };
        let Some(mark) = self.occ[cell].checked_sub(1) else {
            return;
        };
        let blocker = mark as usize;
        if self.units.get(blocker).is_some_and(|b| b.id == target)
            && self.agents[blocker].move_cooldown != 0
            && self.is_ground_drive(blocker)
        {
            let until = self.tick.saturating_add(self.path_delay);
            self.agents[ui].motion.track.retry =
                core::num::NonZeroU32::new(until).map(|t| (t, target));
        }
    }

    /// The first half of a rolling turn holds the next square as well.
    /// Its owner still occupies the corner, at most one step away. No
    /// additional map mark is needed when the turn completes or is cancelled.
    pub(super) fn claimed_bend_exit(&self, ui: usize, (x, y): (i32, i32)) -> bool {
        for dx in -1..=1 {
            for dy in -1..=1 {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let Some(mark) = self
                    .cell_index(x - dx, y - dy)
                    .and_then(|cell| self.occ[cell].checked_sub(1))
                else {
                    continue;
                };
                let oi = mark as usize;
                if oi != ui
                    && let Some(peer) = self.agents.get(oi)
                    && let Some(turn) = peer.motion.track.bend
                    && !turn.second
                    && turn.exit == (dx as i8, dy as i8)
                    && (peer.move_cooldown != 0 || peer.motion.track.handoff_tick == self.tick)
                    && self.units[oi].hp > 0
                    && self.same_owner(ui, oi)
                    && self.is_ground_drive(oi)
                    && !self.unit_on_bridge(self.units[oi].id)
                {
                    return true;
                }
            }
        }
        false
    }

    pub(super) fn admit_drive_bend(&mut self, ui: usize, at: (i32, i32)) {
        if !(self.fixed_ground_drive(ui) || self.is_ship_drive(ui))
            || !(matches!(self.agents[ui].order, Order::Move { .. })
                || self.sentry_ship_goal(ui).is_some()
                || (matches!(
                    self.agents[ui].order,
                    Order::Attack { .. }
                        | Order::AttackGround { .. }
                        | Order::Repair { .. }
                        | Order::Guard { .. }
                ) && self.agents[ui].firing_goal.is_some()))
        {
            return;
        }
        let Some(next) = self.following_ground_step() else {
            return;
        };
        // A planned bend always exits on the ground. Under a high bridge
        // the road above has separate occupancy and cannot block this turn.
        if self.fixed_ground_drive(ui)
            && self.directed_move(ui)
            && (self.claimed_bend_exit(ui, next)
                || self.cell_index(next.0, next.1).is_some_and(|cell| {
                    self.occ[cell]
                        .checked_sub(1)
                        .is_some_and(|mark| self.column_traffic(ui, mark as usize))
                }))
        {
            return;
        }
        let u = &self.units[ui];
        let entry = ((at.0 - u.x) as i8, (at.1 - u.y) as i8);
        let exit = ((next.0 - at.0) as i8, (next.1 - at.1) as i8);
        // A crossing vehicle can clear the next edge during this stride.
        // Keep the approach straight until the handoff, when the pathfinder
        // can recheck the edge. Do not lock in both legs of a detour early.
        if let Order::Move { x, y } = self.agents[ui].order
            && self.fixed_ground_drive(ui)
            && ((x - at.0).signum(), (y - at.1).signum())
                == (i32::from(entry.0), i32::from(entry.1))
            && !self.has_traffic_route(u.id)
            && let Some(ahead) =
                self.cell_index(at.0 + i32::from(entry.0), at.1 + i32::from(entry.1))
            && let Some(mark) = self.occ[ahead].checked_sub(1)
            && self.agents.get(mark as usize).is_some_and(|a| {
                a.move_cooldown != 0
                    || (self.tick != 0 && a.motion.track.handoff_tick == self.tick)
                    || (self.tick != 0
                        && self.agents[ui].motion.track.handoff_tick == self.tick
                        && self.same_owner(ui, mark as usize)
                        && self.directed_move(ui))
            })
            && self.is_ground_drive(mark as usize)
            && !self.unit_on_bridge(u.id)
        {
            return;
        }
        if self.agents[ui].body.is_some_and(|body| {
            body.yaw32 == yaw32_from_delta(i32::from(entry.0), i32::from(entry.1))
        }) {
            self.agents[ui].motion.track.bend = Some(Bend {
                entry,
                exit,
                entry_on_bridge: self.agents[ui].motion.from_bridge,
                second: false,
            });
        }
    }

    /// Advance the curve while a cell is already committed. A new obstruction
    /// can invalidate its exit. In that case resume ordinary route selection.
    pub(super) fn advance_drive_path(&mut self, ui: usize) -> Option<(i32, i32)> {
        let agent = &self.agents[ui];
        let track = agent.motion.track;
        let mut bend = track.bend?;
        let finished = agent.move_cooldown == 0;
        if !self.is_ship_drive(ui) {
            let elapsed = agent.motion.stride.saturating_sub(agent.move_cooldown);
            self.set_rolling_heading(ui, bend.yaw(track.budget(elapsed)));
        }
        if !finished {
            return None;
        }
        self.agents[ui].motion.track.bend = None;
        if bend.second {
            self.set_rolling_heading(
                ui,
                yaw32_from_delta(i32::from(bend.exit.0), i32::from(bend.exit.1)),
            );
            return None;
        }
        let u = &self.units[ui];
        let next = (u.x + i32::from(bend.exit.0), u.y + i32::from(bend.exit.1));
        if !self.ground_drive_edge_open(ui, next) {
            self.agents[ui].motion.carry = 0;
            self.agents[ui].motion.pace = 0;
            // The hull settles on the corner instead of passing over it.
            self.arrive_crush_stride(ui);
            return None;
        }
        bend.second = true;
        self.agents[ui].motion.track.bend = Some(bend);
        Some(next)
    }

    /// Subcell offsets relative to the reserved cell, now and one tick ahead.
    /// Ground drive strides and airborne crossings provide sub-cell samples.
    pub fn drive_offsets_256(&self, id: u32) -> Option<[(i16, i16); 2]> {
        self.travel_samples(self.index_of(id)?)
            .map(|pair| pair.map(|p| p.offset))
    }

    /// Return the physical floor, not the centre of the reserved destination.
    /// A turn may sample a corner of either lane before the cell hand-off.
    pub(super) fn floor_at_offset(&self, i: usize, offset: (i16, i16)) -> (i32, bool) {
        let (height, deck, _) = self.ground_contact(i, offset);
        (height, deck)
    }

    /// A crossing hovercraft cannot park beneath the span. Its reservation
    /// leads the hull, so use the current contact, including the exit stride.
    pub(super) fn hover_in_underpass(&self, i: usize) -> bool {
        if !self.is_hovercraft(i) || !matches!(self.agents[i].order, Order::Move { .. }) {
            return false;
        }
        let (x, y, on_deck) = self.contact_cell(i, self.surface_sample(i).contact);
        !on_deck
            && self
                .cell_index(x, y)
                .is_some_and(|cell| self.high_deck_at(cell))
    }

    pub(super) fn track_entered_destination(&self, i: usize) -> bool {
        let (dx, dy) = self.surface_sample(i).contact;
        (-128..128).contains(&dx) && (-128..128).contains(&dy)
    }

    /// Reservations move at the start of a stride. The water pose and
    /// transition sounds follow the feet across the tile boundary instead.
    pub fn swimming(&self, id: u32) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        let u = &self.units[i];
        let a = &self.agents[i];
        if !self.surfaces || u.kind != super::KIND_INFANTRY || a.motion.air_height != 0 {
            return false;
        }
        if a.move_cooldown == 0 || a.motion.walk.is_none() {
            return a.motion.flags & super::FLAG_ON_BRIDGE == 0 && self.cell_is_water(u.x, u.y);
        }
        let (x, y, deck) = self.contact_cell(i, self.walk_samples(i)[0]);
        !deck && self.cell_is_water(x, y)
    }

    #[inline]
    fn contact_cell(&self, i: usize, offset: Offset) -> (i32, i32, bool) {
        let u = self.units[i];
        let m = &self.agents[i].motion;
        let (dx, dy) = (i32::from(offset.0), i32::from(offset.1));
        let (cx, cy) = ((dx + 128).div_euclid(256), (dy + 128).div_euclid(256));
        let (x, y) = (u.x + cx, u.y + cy);
        let upper = if (cx, cy) != (0, 0) && (x, y) == (i32::from(m.from_x), i32::from(m.from_y)) {
            m.from_bridge
        } else {
            m.flags & super::FLAG_ON_BRIDGE != 0
        };
        (x, y, upper)
    }

    fn ground_contact(&self, i: usize, offset: Offset) -> (i32, bool, u8) {
        let (x, y, upper) = self.contact_cell(i, offset);
        let (dx, dy) = (i32::from(offset.0), i32::from(offset.1));
        let (cx, cy) = (x - self.units[i].x, y - self.units[i].y);
        let Some(cell) = self.terrain_grid().and_then(|g| g.get(x, y)) else {
            return (0, false, 0);
        };
        let deck = upper && cell.has_bridge();
        let ramp = if deck { 0 } else { cell.ramp };
        (
            cell.surface_z(deck, dx - cx * 256, dy - cy * 256),
            deck,
            ramp,
        )
    }

    #[inline]
    fn rolling_contact(&self, i: usize) -> Option<u8> {
        let a = &self.agents[i];
        let m = &a.motion;
        if self.units[i].kind != super::KIND_TANK
            || m.jet != 0
            || m.air_height != 0
            || m.bridge_fall != 0
            || (m.kind != super::LocomotorKind::Drive as u8 && a.naval.ship.is_none())
        {
            return None;
        }
        Some(self.ground_contact(i, self.surface_sample(i).contact).2)
    }

    /// Sample before spending the stride. Several steps can pass between
    /// snapshots, and a turn can cross a ramp before the cell hand-off.
    pub(super) fn remember_drive_surface(&mut self, i: usize) {
        let history = self.rolling_contact(i).and_then(|ramp| {
            let a = &self.agents[i];
            let old = a.motion.ramp_history.unwrap_or([ramp; 3]);
            (a.move_cooldown != 0 || old[..2] != [ramp; 2]).then_some([ramp, old[0], old[1]])
        });
        self.agents[i].motion.ramp_history = history;
    }

    /// Current supporting tile followed by its three preceding samples.
    /// New and stationary objects have a settled surface immediately.
    pub fn vehicle_surfaces_at(&self, i: usize) -> [u8; 4] {
        if i >= self.agents.len() {
            return [0; 4];
        }
        let Some(ramp) = self.rolling_contact(i) else {
            return [0; 4];
        };
        let [a, b, c] = self.agents[i].motion.ramp_history.unwrap_or([ramp; 3]);
        [ramp, a, b, c]
    }

    fn sight_departure(&self, ui: usize) -> Option<(i32, i32, bool)> {
        let u = &self.units[ui];
        let a = &self.agents[ui];
        let m = &a.motion;
        if a.mobility != super::MOBILITY_FLY
            && m.jet == 0
            && m.bridge_fall == 0
            && m.stride > 0
            && a.move_cooldown > 0
        {
            let (mut x, mut y) = (i32::from(m.from_x), i32::from(m.from_y));
            if (u.x - x).abs().max((u.y - y).abs()) == 1 {
                let mut deck = m.from_bridge;
                if let Some(bend) = m.track.bend.filter(|b| b.second) {
                    x -= i32::from(bend.entry.0);
                    y -= i32::from(bend.entry.1);
                    deck = bend.entry_on_bridge;
                }
                return Some((x, y, deck));
            }
        }
        None
    }

    /// The viewer can identify a body once its centre crosses a cell edge.
    /// This is independent of both its movement reservation and its own sight.
    pub fn sight_cell(&self, ui: usize) -> Option<(i32, i32)> {
        let unit = self.units.get(ui)?;
        if unit.kind == super::KIND_BASE {
            return Some((unit.x, unit.y));
        }
        let (x, y) = self.surface_sample(ui).offset;
        Some((
            unit.x + (i32::from(x) + 128).div_euclid(256),
            unit.y + (i32::from(y) + 128).div_euclid(256),
        ))
    }

    /// Coarse culling needs only the altitude, before projecting two contact points.
    pub fn sprite_air_height_at(&self, ui: usize) -> u32 {
        self.agents.get(ui).map_or(0, |a| a.motion.air_height)
    }

    /// Resolve motion once for a drawing candidate, independent of the viewer.
    pub fn sprite_track_at(&self, ui: usize) -> Option<(Option<DriveSamples>, i32, u32, bool)> {
        let agent = self.agents.get(ui)?;
        let track = self.drive_samples_at(ui);
        let floor = track
            .and_then(|t| t.heights)
            .map_or_else(|| self.surface_position_at(ui).0[2], |h| h[0]);
        Some((
            track,
            floor,
            self.hover_clearance_at(ui) as u32,
            agent.sortie_home != 0,
        ))
    }

    /// Cell and world height at the last ground arrival. Reserving the
    /// next cell or transferring occupancy mid-curve does not reveal it.
    /// Airborne sources retain their live altitude and terrain sample.
    pub fn sight_origin(&self, ui: usize) -> Option<[i32; 3]> {
        let u = self.units.get(ui)?;
        let a = &self.agents[ui];
        let m = &a.motion;
        if let Some((x, y, deck)) = self.sight_departure(ui) {
            let height = self
                .terrain_grid()
                .and_then(|g| g.get(x, y))
                .map_or(0, |cell| cell.surface_z(deck && cell.has_bridge(), 0, 0));
            return Some([x, y, height]);
        }
        let offset = self
            .travel_samples(ui)
            .map(|p| p[0].contact)
            .unwrap_or_default();
        let z = self
            .floor_at_offset(ui, offset)
            .0
            .saturating_add(i32::from(m.bridge_fall))
            .saturating_add(i32::try_from(m.air_height).unwrap_or(i32::MAX));
        Some([u.x, u.y, z])
    }

    /// A water crossing reserves the destination before the hull reaches it.
    /// Measure the current position within this stride, including reverse travel.
    fn surface_sample(&self, i: usize) -> TravelSample {
        if let Some(samples) = self.travel_samples(i) {
            return samples[0];
        }
        let a = &self.agents[i];
        let m = &a.motion;
        if !matches!(
            a.mobility,
            super::MOBILITY_WATER | super::MOBILITY_AMPHIBIOUS
        ) || m.stride == 0
            || a.move_cooldown == 0
        {
            return TravelSample::default();
        }
        let u = self.units[i];
        let dx = i32::from(m.from_x) - u.x;
        let dy = i32::from(m.from_y) - u.y;
        if dx.abs().max(dy.abs()) != 1 {
            return TravelSample::default();
        }
        let stride = i32::from(m.stride);
        let left = (i32::from(a.move_cooldown.min(m.stride)) * 256 + stride / 2) / stride;
        TravelSample::at(((dx * left) as i16, (dy * left) as i16))
    }

    /// The last command can have finished by presentation time. Record water
    /// positions on the simulation clock, before a batched step loses them.
    pub fn visit_wakes(&self, mut emit: impl FnMut(WakeSample)) {
        self.grapple_water().iter().copied().for_each(&mut emit);
        self.visit_sinking_wakes(&mut emit);
        let Some(frame) = self.tick.checked_sub(1) else {
            return;
        };
        if !frame.is_multiple_of(8) && !frame.is_multiple_of(10) {
            return;
        }
        let Some(grid) = self.terrain_grid() else {
            return;
        };
        for (i, (unit, a)) in self.units.iter().zip(&self.agents).enumerate() {
            let period = u32::from(a.naval.wake_period);
            if period == 0
                || !frame.is_multiple_of(period)
                || unit.hp <= 0
                || a.move_cooldown == 0
                || a.motion.stride == 0
                || a.motion.bridge_fall != 0
                || a.naval.underwater
            {
                continue;
            }
            let TravelSample { offset, contact } = self.surface_sample(i);
            let (z, deck) = self.floor_at_offset(i, contact);
            let x = unit.x * 256 + i32::from(offset.0);
            let y = unit.y * 256 + i32::from(offset.1);
            let (cx, cy) = ((x + 128).div_euclid(256), (y + 128).div_euclid(256));
            if deck
                || grid
                    .get(cx, cy)
                    .is_none_or(|c| c.land != crate::map::terrain::LandKind::Water)
            {
                continue;
            }
            emit(WakeSample {
                splash: None,
                tick: self.tick,
                from: unit.id,
                position: [x, y, z],
            });
        }
    }

    /// Physical position in leptons, with cell (0,0) centred at the origin.
    pub fn surface_position(&self, id: u32) -> Option<([i32; 3], bool)> {
        let i = self.index_of(id)?;
        (!self.units[i].in_parasite_limbo()).then(|| self.surface_position_at(i))
    }

    /// Clocks are spent at the start of the tick. A vehicle whose turn
    /// is pending still opens the sectors at its previous track sample.
    pub(super) fn pending_drive_cell(&self, i: usize) -> Option<(i32, i32)> {
        let a = &self.agents[i];
        if a.ground_handoff || !a.motion.track_clock || !self.fixed_ground_drive(i) {
            return None;
        }
        let u = self.units[i];
        let (x, y) = self.travel_samples_with(i, |track, step, age, _| {
            track.sample(step, age.saturating_sub(1))
        })?[0]
            .offset;
        Some((
            u.x + (i32::from(x) + 128).div_euclid(256),
            u.y + (i32::from(y) + 128).div_euclid(256),
        ))
    }

    pub(super) fn surface_position_at(&self, i: usize) -> ([i32; 3], bool) {
        let u = self.units[i];
        let TravelSample { offset, contact } = self.surface_sample(i);
        let (z, deck) = self.floor_at_offset(i, contact);
        let height = z + i32::from(self.agents[i].motion.bridge_fall) + self.ramp_height(i);
        (
            [
                u.x * 256 + i32::from(offset.0),
                u.y * 256 + i32::from(offset.1),
                height,
            ],
            deck,
        )
    }

    /// Drive interpolation samples use the same floor as projectile targeting.
    pub fn drive_samples(&self, id: u32) -> Option<DriveSamples> {
        self.drive_samples_at(self.index_of(id)?)
    }

    fn drive_samples_at(&self, i: usize) -> Option<DriveSamples> {
        let id = self.units[i].id;
        let samples = self.travel_samples_with(i, Track::display_sample)?;
        // An aircraft is drawn above the exact point below it, which is also
        // where its wreck starts to fall.
        let heights = ((self.agents[i].mobility != super::MOBILITY_FLY
            || self.aircraft_airborne(id))
            && self.terrain_grid().is_some())
        .then(|| {
            // The height above the floor belongs to the current step. An aircraft
            // keeps this floor until the next one, or a ledge would lift it early.
            if self.agents[i].mobility == super::MOBILITY_FLY {
                return [self.floor_at_offset(i, samples[0].contact).0; 2];
            }
            let lift = self.ramp_height(i);
            samples.map(|p| self.floor_at_offset(i, p.contact).0 + lift)
        });
        Some(DriveSamples {
            offsets: samples.map(|p| p.offset),
            heights,
        })
    }

    fn travel_samples(&self, i: usize) -> Option<[TravelSample; 2]> {
        self.travel_samples_with(i, |track, step, age, _| track.sample(step, age))
    }

    fn travel_samples_with(
        &self,
        i: usize,
        sample: impl Fn(Track, Step, u16, u16) -> TravelSample,
    ) -> Option<[TravelSample; 2]> {
        let id = self.units[i].id;
        let u = self.units[i];
        let a = &self.agents[i];
        if a.factory_producer.is_some()
            && let Some(pair) = self.ramp_offsets(i)
        {
            return Some(pair.map(TravelSample::at));
        }
        // A placed flight infantryman keeps the same quarter-cell aim
        // point across the ground-to-air layer switch.
        if a.motion.jet != 0 {
            return self
                .jumpjet_samples(i)
                .map(|pair| pair.map(TravelSample::at));
        }
        if a.mobility == super::MOBILITY_FLY {
            if a.naval.rocket_key != 0 {
                return self
                    .rocket_offset(i)
                    .map(|offset| [TravelSample::at(offset); 2]);
            }
            return self
                .magnet_samples(id)
                .or_else(|| self.airfield.samples(id))
                .map(|pair| pair.map(TravelSample::at));
        }
        if self.uses_infantry_spots(i) {
            return Some(self.walk_samples(i).map(TravelSample::at));
        }
        let m = &a.motion;
        if self.has_hover_travel(i) {
            return self.hover_samples(i).map(|pair| pair.map(TravelSample::at));
        }
        if m.sail.underway() {
            return self.ship_samples(i).map(|pair| pair.map(TravelSample::at));
        }
        if m.berthed
            && let Some(pair) = self.berth_samples(id)
        {
            return Some(pair.map(TravelSample::at));
        }
        if !m.track_clock
            || m.track.speed == 0
            || a.move_cooldown == 0
            || !self.fixed_ground_drive(i)
        {
            return None;
        }
        let (dx, dy) = (u.x - i32::from(m.from_x), u.y - i32::from(m.from_y));
        if dx.abs().max(dy.abs()) != 1 {
            return None;
        }
        let step = (dx as i8, dy as i8);
        let age = m.stride.saturating_sub(a.move_cooldown);
        Some([
            sample(m.track, step, age, m.stride),
            sample(m.track, step, age.saturating_add(1), m.stride),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn underpass_bend_only_yields_to_traffic_on_its_floor() {
        use crate::battle::{KIND_TANK, LocomotorKind, SIDE_PLAYER, Unit};
        use crate::map::terrain::{BridgeDeck, Grid, LandKind};
        use alloc::vec;

        let tank = |id, x, y| Unit {
            id,
            side: SIDE_PLAYER,
            x,
            y,
            kind: KIND_TANK,
            hp: 100,
        };
        for upper in [true, false] {
            // The only route turns southeast after one eastward step.
            let mut blocked = vec![true; 15];
            for (x, y) in [(0, 0), (1, 0), (2, 1), (3, 1), (3, 2), (4, 2)] {
                blocked[y * 5 + x] = false;
            }
            let mut b = Battle::new(5, 3, vec![tank(1, 0, 0), tank(2, 2, 1)], blocked);
            b.set_campaign(true);
            let mut grid = Grid::default();
            grid.resize(5, 3);
            grid.get_mut(3, 2).unwrap().z = 4;
            assert!(grid.set_bridge(2, 1, BridgeDeck::High, 4, Some(LandKind::Road)));
            assert!(b.bind_terrain(grid));
            for id in [1, 2] {
                assert!(b.configure_locomotor(id, LocomotorKind::Drive));
                assert!(b.configure_motion(id, 65));
            }
            assert!(b.configure_body_turn(1, 225));
            assert!(b.seed_body_yaw(1, 64));
            assert!(b.place_on_bridge(2, upper));
            assert_eq!(b.order_move(&[2], if upper { 3 } else { 4 }, 2, false), 1);
            assert_eq!(b.order_move(&[1], 4, 2, false), 1);
            b.resolve_movers(0..1, false);
            assert_eq!((b.units[0].x, b.units[0].y), (1, 0));
            assert_eq!(b.following_ground_step(), Some((2, 1)));
            assert_eq!(b.agents[0].motion.track.bending(), upper);
        }
    }

    #[test]
    fn wake_samples_the_water_lane_independently_of_the_reserved_cell() {
        use crate::battle::{KIND_TANK, MOBILITY_WATER, SIDE_PLAYER, Unit};
        use crate::map::terrain::{BridgeDeck, Grid, LandKind};
        use alloc::vec;

        let ship = Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 1,
            y: 0,
            kind: KIND_TANK,
            hp: 100,
        };
        let mut b = Battle::new(3, 1, vec![ship], vec![false; 3]);
        let mut grid = Grid::default();
        grid.resize(3, 1);
        for cell in grid.cells_mut() {
            cell.z = 2;
            cell.land = LandKind::Water;
        }
        assert!(b.bind_terrain(grid));
        assert!(b.set_terrain_bridge(1, 0, BridgeDeck::High, 4, Some(LandKind::Road)));
        assert!(b.set_mobility(1, MOBILITY_WATER));
        let a = &mut b.agents[0];
        a.naval.wake_period = 8;
        a.motion.stride = 12;
        a.motion.from_x = 0;
        a.motion.from_y = 0;
        a.move_cooldown = 3;
        let mut samples = vec![];
        b.tick = 8;
        b.visit_wakes(|s| samples.push(s));
        assert!(samples.is_empty());
        b.tick = 9;
        b.visit_wakes(|s| samples.push(s));
        assert_eq!(samples[0].position, [192, 0, 208]);
        assert_eq!(b.surface_position(1), Some((samples[0].position, false)));
        b.agents[0].motion.flags |= crate::battle::FLAG_ON_BRIDGE;
        b.visit_wakes(|s| samples.push(s));
        b.agents[0].motion.flags &= !crate::battle::FLAG_ON_BRIDGE;
        b.agents[0].naval.underwater = true;
        b.visit_wakes(|s| samples.push(s));
        b.agents[0].naval.underwater = false;
        b.agents[0].move_cooldown = 0;
        b.visit_wakes(|s| samples.push(s));
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].position, [192, 0, 208]);
    }

    #[test]
    fn straight_progress_includes_carry_and_short_terminal_interval() {
        let mut track = Track::default();
        assert_eq!(track.start_leg(0, 17, false), (10, 7));
        assert_eq!(track.sample((0, -1), 0).offset, (0, 256));
        assert_eq!(track.sample((0, -1), 1).offset, (0, 230));
        assert_eq!(track.start_leg(7, 17, false), (10, 14));
        assert_eq!(track.sample((0, -1), 0).offset, (0, 245));
        assert_eq!(track.start_leg(14, 17, false), (10, 21));
        assert_eq!(track.sample((0, -1), 9).offset, (0, 3));
        assert_eq!(track.sample((0, -1), 10).offset, (0, 0));
    }

    #[test]
    fn moving_hull_keeps_the_height_of_the_last_completed_point() {
        let mut track = Track::default();
        track.start_leg(0, 17, false);
        let a = track.sample((-1, 0), 5);
        assert_eq!(a.offset, (123, 0));
        assert_eq!(a.contact, (124, 0));
        let ramp = crate::map::terrain::Cell {
            z: 2,
            ramp: 3,
            ..Default::default()
        };
        assert_eq!(ramp.surface_z(false, i32::from(a.contact.0), 0), 209);
        let b = track.sample((-1, 0), 7);
        assert_eq!(b.offset, (69, 0));
        assert_eq!(b.contact, (80, 0));
        assert_eq!(ramp.surface_z(false, i32::from(b.contact.0), 0), 227);
    }

    #[test]
    fn bends_share_budget_and_position_at_the_handoff() {
        for (entry, exit, split, duration) in [
            ((1, 0), (1, 1), 10, 23),
            ((1, 0), (0, 1), 9, 17),
            ((1, 1), (-1, 1), 14, 26),
            ((1, 1), (1, 0), 12, 24),
        ] {
            let mut bend = Bend {
                entry,
                exit,
                entry_on_bridge: false,
                second: false,
            };
            let mut track = Track {
                bend: Some(bend),
                ..Default::default()
            };
            let (first, carry) = track.start_leg(0, 17, diagonal(entry));
            assert_eq!(first, split);
            let (x, y) = track.sample(entry, first).offset;
            let (vx, vy) = track.display_sample(entry, first, first).offset;
            bend.second = true;
            track.bend = Some(bend);
            let (last, _) = track.start_leg(carry, 17, diagonal(exit));
            assert_eq!(first + last, duration);
            assert_eq!(
                track.sample(exit, 0).offset,
                (x - 256 * i16::from(exit.0), y - 256 * i16::from(exit.1))
            );
            assert_eq!(track.sample(exit, last).offset, (0, 0));
            assert_eq!(
                track.display_sample(exit, 0, last).offset,
                (vx - 256 * i16::from(exit.0), vy - 256 * i16::from(exit.1))
            );
            assert_eq!(track.display_sample(exit, last, last).offset, (0, 0));
        }
    }

    #[test]
    fn bend_motion_and_contact_follow_the_paid_intervals_through_reflections() {
        for (entry, exit, elapsed, visible, contact, yaw) in [
            ((0, -1), (1, -1), 9, (22, -228), (19, -220), 9),
            ((0, -1), (1, 0), 9, (77, -212), (70, -208), 39),
            ((1, -1), (1, 1), 12, (236, -211), (235, -211), 56),
            ((1, -1), (1, 0), 1, (11, -11), (8, -8), 32),
            ((1, -1), (1, 0), 12, (228, -207), (227, -206), 48),
            ((1, -1), (1, 0), 19, (396, -256), (395, -256), 64),
        ] {
            for sign in [-1i8, 1] {
                let bend = Bend {
                    entry: (sign * entry.0, entry.1),
                    exit: (sign * exit.0, exit.1),
                    entry_on_bridge: false,
                    second: false,
                };
                let track = Track {
                    speed: 17,
                    bend: Some(bend),
                    ..Default::default()
                };
                let sample = track.sample(bend.entry, elapsed);
                let project = |(x, y): Offset| {
                    (
                        i16::from(sign) * (x - 256 * i16::from(entry.0)),
                        y - 256 * i16::from(entry.1),
                    )
                };
                assert_eq!(sample.offset, project(visible));
                assert_eq!(sample.contact, project(contact));
                assert_eq!(
                    bend.yaw(track.budget(elapsed)),
                    (-i32::from(sign) * yaw * 45).rem_euclid(11520) as u16
                );
            }
        }
    }

    #[test]
    fn diagonal_interpolation_cannot_graze_a_third_cell() {
        let bend = Bend {
            entry: (1, 1),
            exit: (-1, 1),
            entry_on_bridge: false,
            second: true,
        };
        // Both axes cross a boundary, but rounding to the corner would
        // put the hull in a cell outside this diagonal.
        let sample = bend.sample(46, 1);
        assert_eq!(sample.contact, (129, -129));
        assert_eq!(sample.offset, sample.contact);
        assert_eq!(bend.sample(46, 4).offset, (124, -124));
    }
}
