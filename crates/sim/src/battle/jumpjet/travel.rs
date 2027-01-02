//! A turning helicopter travels along its own bearing. A straight stride
//! would place the body in the destination cell before it has turned.
use super::{
    Battle, FlightLeg, JetHeading, JumpjetProfile, KIND_INFANTRY, MOBILITY_FLY, MOBILITY_LAND,
    Order,
};
use crate::battle::airfield::steering::displacement;
use crate::battle::infantry_scatter::scatter_delta;
use crate::battle::rings::Rings;
use crate::battle::turret::{DriveTurn, YAW_CIRCLE};

const CELL: i32 = 256;

fn inside_arrival_radius(dx: i32, dy: i32) -> bool {
    u64::from(dx.unsigned_abs()).pow(2) + u64::from(dy.unsigned_abs()).pow(2) < 20 * 20
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
enum Takeoff {
    Requested,
    Climbing,
    Hovering,
    #[default]
    Travelling,
}

#[derive(Clone, Copy, Default, Debug)]
pub(super) struct RotorTurn {
    offset: (i16, i16),
    delta: (i16, i16),
    pub(super) heading: JetHeading,
    destination: (i32, i32),
    pub(super) hold: bool,
    takeoff: Takeoff,
    next_spot: Option<u8>,
    /// The leg ends in the cell in which it was ordered.
    stopping: bool,
}

/// A navigation cell and the exact hover point within it. A foundation
/// with an even side has its midpoint on a cell boundary.
#[derive(Clone, Copy)]
pub(super) struct RotorGoal {
    pub(super) cell: (i32, i32),
    offset: (i32, i32),
}

impl RotorGoal {
    fn centered(cell: (i32, i32)) -> Self {
        Self {
            cell,
            offset: (0, 0),
        }
    }

    fn over([x, y, _]: [i32; 3]) -> Self {
        let cell = (
            (x + CELL / 2).div_euclid(CELL),
            (y + CELL / 2).div_euclid(CELL),
        );
        Self {
            cell,
            offset: (x - cell.0 * CELL, y - cell.1 * CELL),
        }
    }
}

impl RotorTurn {
    pub(super) fn admit_lift(&mut self) -> bool {
        if self.takeoff != Takeoff::Requested {
            return false;
        }
        self.takeoff = Takeoff::Climbing;
        true
    }

    pub(super) fn visit_height(&mut self, altitude: u32, cruise: u32) {
        if self.takeoff == Takeoff::Climbing && altitude >= cruise {
            self.takeoff = Takeoff::Hovering;
        }
    }

    pub(super) fn samples(self) -> [(i16, i16); 2] {
        let (x, y) = self.offset;
        [
            self.offset,
            (
                x.saturating_add(self.delta.0),
                y.saturating_add(self.delta.1),
            ),
        ]
    }

    fn remaining(self, delta: (i32, i32)) -> (i32, i32, i32) {
        self.remaining_to(delta, (0, 0))
    }

    fn remaining_to(self, delta: (i32, i32), offset: (i32, i32)) -> (i32, i32, i32) {
        let dx = delta.0 * CELL + offset.0 - i32::from(self.offset.0);
        let dy = delta.1 * CELL + offset.1 - i32::from(self.offset.1);
        (
            dx,
            dy,
            (i64::from(dx).pow(2) + i64::from(dy).pow(2)).isqrt() as i32,
        )
    }
}

impl FlightLeg {
    pub(in crate::battle) fn stamp_steering(&self, id: u32, state: &mut crate::battle::SyncStamp) {
        if let Some(turn) = self.turn {
            state.word(id);
            state.point(turn.destination);
            state.word(u32::from(turn.stopping));
            state.word(u32::from(self.to_spot));
            state.optional(turn.next_spot.map(u32::from));
        }
    }
}

impl Battle {
    /// Posting a sentry changes its search policy. A lift already in
    /// progress keeps the previously selected cell and infantry subcell.
    pub(in crate::battle) fn inherit_hover_route(&mut self, i: usize) {
        let motion = &self.agents[i].motion;
        if motion.air_height != 0 && self.units[i].kind == KIND_INFANTRY && self.hover_patrol(i) {
            let unit = self.units[i];
            let goal = motion
                .jet_leg
                .turn
                .map(|turn| turn.destination)
                .or_else(|| {
                    let station = motion.guard_station?;
                    (self.agents[i].move_cooldown == 0).then_some((
                        unit.x + i32::from(station.dx),
                        unit.y + i32::from(station.dy),
                    ))
                });
            if let Some((x, y)) = goal {
                self.agents[i].firing_goal = Some((x as u16, y as u16));
                self.prepare_hover_move(i, self.jet_profile(i));
            }
        }
        self.agents[i].motion.guard_station = None;
    }

    /// Reserve a quarter-cell once per destination. A changed order keeps
    /// the physical position, current steering arc and horizontal speed.
    pub(super) fn prepare_hover_move(&mut self, ui: usize, profile: JumpjetProfile) -> bool {
        let Some(goal) = self.hover_destination(ui) else {
            return false;
        };
        self.hover_route(ui, profile, goal)
    }

    /// A stop and a new destination are separate navigation requests.
    /// Choose the hover point on admission, before scheduling the next visit.
    pub(in crate::battle) fn patrol_route(&mut self, i: usize, goal: Option<(u16, u16)>) {
        if self.agents[i].firing_goal == goal {
            return;
        }
        if !self.infantry_flight_leg(i) {
            if let Some((x, y)) = goal
                && self.hover_route(i, self.jet_profile(i), (i32::from(x), i32::from(y)))
            {
                self.agents[i].firing_goal = goal;
            }
            return;
        }

        // The mission changes navigation after the locomotor has committed
        // this step. Interrupting a route first requests a local hover. Keep
        // it if the requested destination cannot accommodate another flyer.
        let Some(cell) = self.patrol_stop_cell(i) else {
            return;
        };
        if goal == Some(cell) {
            return;
        }
        let local = self.local_hover_slot(i, cell);
        let assigned = goal.and_then(|(x, y)| {
            self.hover_spot(i32::from(x), i32::from(y))
                .map(|s| ((x, y), s))
        });
        if let Some((destination, spot)) = assigned.or(local) {
            self.queue_hover_slot(i, destination, spot);
        }
    }

    /// Keep the committed stride. The new subcell takes effect on the
    /// next steering visit, just like a change of patrol destination.
    pub(super) fn redirect_hover_stop(&mut self, i: usize, x: i32, y: i32, spot: u8) {
        let profile = self.jet_profile(i);
        let a = &mut self.agents[i];
        if let Some(turn) = &mut a.motion.jet_leg.turn {
            a.order = Order::Move { x, y };
            a.firing_goal = None;
            a.ground_guard = Some(crate::battle::targeting::GroundGuard::scripted(
                profile.guard_ticks,
                a.order,
            ));
            turn.stopping = true;
            turn.next_spot = Some(spot);
        }
    }

    fn local_hover_slot(&mut self, i: usize, cell: (u16, u16)) -> Option<((u16, u16), u8)> {
        let (x, y) = (i32::from(cell.0), i32::from(cell.1));
        if let Some(index) = self.cell_index(x, y) {
            let mark = self.layer_mark(index, MOBILITY_FLY);
            if mark != 0 && mark != i as u32 + 1 {
                return None;
            }
        }
        self.hover_spot(x, y).map(|spot| (cell, spot))
    }

    fn queue_hover_slot(&mut self, i: usize, cell: (u16, u16), spot: u8) {
        let a = &mut self.agents[i];
        if let Some(turn) = &mut a.motion.jet_leg.turn {
            a.firing_goal = Some(cell);
            turn.next_spot = Some(spot);
        }
    }

    pub(in crate::battle) fn stop_hover_patrol(&mut self, i: usize) {
        if !self.infantry_flight_leg(i) || !self.is_area_watch(i) {
            return;
        }
        if let Some(cell) = self.patrol_stop_cell(i) {
            // Release the tracked target before clearing the route. Each
            // cancellation requests a local station without resetting thrust.
            if super::has_attack_order(self.agents[i].order)
                && let Some((cell, spot)) = self.local_hover_slot(i, cell)
            {
                self.queue_hover_slot(i, cell, spot);
            }
            if let Some((cell, spot)) = self.local_hover_slot(i, cell) {
                self.queue_hover_slot(i, cell, spot);
            }
        }
    }

    fn hover_route(&mut self, ui: usize, profile: JumpjetProfile, (x, y): (i32, i32)) -> bool {
        let a = &self.agents[ui];
        let Some(body) = a.body else { return false };
        if !profile.balloon_hover || profile.speed == 0 || body.scripted {
            return false;
        }
        let leg = a.motion.jet_leg;
        if leg
            .turn
            .is_some_and(|turn| turn.destination == (x, y) || turn.next_spot.is_some())
        {
            return true;
        }
        let unit = self.units[ui];
        if (x, y) == (unit.x, unit.y) && leg.turn.is_none() {
            return false;
        }
        let airborne = a.mobility == MOBILITY_FLY && a.motion.air_height != 0;
        let offset = match self.jumpjet_samples(ui) {
            Some(pair) => pair[0],
            // An order after the lift-off finds the craft over the center.
            None if airborne => (0, 0),
            None => {
                // The first lift-off rises from the soldier's own spot.
                let (x, y) = self.walk_spot_offset(ui);
                (x as i16, y as i16)
            }
        };
        let heading = if a.mobility == MOBILITY_FLY && a.motion.guard_station.is_none() {
            leg.station_heading()
                .unwrap_or_else(|| JetHeading::new(DriveTurn::heading(body.yaw32)))
        } else {
            JetHeading::takeoff()
        };
        let spot = a
            .motion
            .guard_station
            .filter(|s| (unit.x + i32::from(s.dx), unit.y + i32::from(s.dy)) == (x, y))
            .map(|s| s.spot);
        let Some(spot) = spot.or_else(|| self.hover_spot(x, y)) else {
            return false;
        };
        let patrol = self.hover_patrol(ui);
        let cruise = self.veteran_speed_at(ui).apply_u16(profile.speed).max(1);
        let a = &mut self.agents[ui];
        a.move_cooldown = 0;
        a.motion.stride = 0;
        a.motion.carry = 0;
        a.motion.jet_leg = FlightLeg {
            turn: Some(RotorTurn {
                offset,
                destination: (x, y),
                takeoff: if a.mobility != MOBILITY_FLY && patrol {
                    Takeoff::Requested
                } else if a.motion.air_height < profile.height {
                    Takeoff::Climbing
                } else {
                    Takeoff::Travelling
                },
                stopping: (x, y) == (unit.x, unit.y),
                ..Default::default()
            }),
            station: super::station::Approach::cruise(heading, cruise),
            cruise,
            velocity: leg.velocity,
            to_spot: spot,
            ..Default::default()
        };
        self.set_rolling_heading(ui, heading.yaw());
        true
    }

    fn hover_destination(&self, ui: usize) -> Option<(i32, i32)> {
        let a = &self.agents[ui];
        match a.order {
            Order::Move { x, y } => Some((x, y)),
            order
                if self.hover_patrol(ui)
                    || (super::has_attack_order(order) && self.needs_clear_hover(ui)) =>
            {
                a.firing_goal.map(|(x, y)| (i32::from(x), i32::from(y)))
            }
            _ => None,
        }
    }

    /// Sustained hover uses the same flight path to approach a weapon target
    /// and to move. The combat order stays live when the craft reaches range.
    pub(super) fn rotor_goal(&self, ui: usize, profile: JumpjetProfile) -> Option<RotorGoal> {
        let a = &self.agents[ui];
        match a.order {
            Order::Move { .. } => self.hover_destination(ui).map(RotorGoal::centered),
            order
                if self.hover_patrol(ui)
                    || (super::has_attack_order(order)
                        && self.needs_clear_hover(ui)
                        && a.firing_goal.is_some()) =>
            {
                self.hover_destination(ui).map(RotorGoal::centered)
            }
            order
                if super::has_attack_order(order)
                    && self.units[ui].kind != KIND_INFANTRY
                    && a.motion.guard_station.is_some() =>
            {
                // The world destination stays fixed as the craft crosses
                // the boundary into its reserved hover cell.
                if let Some(turn) = a.motion.jet_leg.turn {
                    return Some(RotorGoal::centered(turn.destination));
                }
                let station = a.motion.guard_station?;
                let unit = self.units[ui];
                Some(RotorGoal::centered((
                    unit.x + i32::from(station.dx),
                    unit.y + i32::from(station.dy),
                )))
            }
            Order::Idle | Order::Guard { .. } if self.units[ui].kind != KIND_INFANTRY => a
                .motion
                .jet_leg
                .turn
                .filter(|turn| turn.stopping)
                .map(|turn| RotorGoal::centered(turn.destination)),
            Order::Attack { target } if profile.balloon_hover => {
                let ti = self.index_of(target)?;
                let (unit, t) = (self.units[ui], self.units[ti]);
                let distance = crate::battle::chebyshev(unit.x, unit.y, t.x, t.y);
                // Reinforcements outside the play area do not approach a
                // target until a Move has brought them in.
                if t.hp <= 0
                    || !self.entered_play_area(ui)
                    || (!self.combat_may_target(ui, ti) && !self.directed_fire(ui, ti))
                    || !self.can_engage_target(ui, ti)
                    || self.below_weapon_minimum(ui, ti, distance)
                {
                    return None;
                }
                let (slot, _) = self.select_engage_weapon(ui, ti)?;
                if let Some(middle) = self.overhead_station(ui, ti, slot) {
                    return Some(RotorGoal::over(middle));
                }
                // The weapon may start firing while the airship is still
                // braking towards the station chosen on approach.
                if let Some((x, y)) = a.firing_goal {
                    return Some(RotorGoal::centered((i32::from(x), i32::from(y))));
                }
                if self.in_attack_range(ui, ti, distance) {
                    return None;
                }
                Some(RotorGoal::centered((t.x, t.y)))
            }
            Order::AttackGround { x, y, scenery } if profile.balloon_hover => {
                if !self.entered_play_area(ui) || (scenery && !self.has_scenery(x, y)) {
                    return None;
                }
                let (slot, _) = self.ground_weapon(ui, x, y)?;
                let gun = &a.ballistics[usize::from(slot)];
                (gun.vertical_drop().is_some() && gun.minimum_256 == 0)
                    .then_some(RotorGoal::centered((x, y)))
            }
            _ => None,
        }
    }

    /// Whether a craft that makes room may hover over the cell. An airship can
    /// slip over the border of the play area. The other types stay inside.
    fn spare_hover_cell(&self, ui: usize, x: i32, y: i32) -> bool {
        let airship = self.units[ui].kind != KIND_INFANTRY && self.jet_profile(ui).balloon_hover;
        (airship || self.agents[ui].path_outside || self.player_dest_playable(x, y))
            && self.terrain_passable(x, y, MOBILITY_FLY)
    }

    /// Whether another craft hovers in the cell of this one. Craft that only
    /// pass through do not hold the air.
    pub(super) fn hover_cell_held(&self, ui: usize, x: i32, y: i32) -> bool {
        let Some(cell) = self.cell_index(x, y) else {
            return false;
        };
        let own = ui as u32 + 1;
        let unit = self.units[ui];
        let station = super::has_attack_order(self.agents[ui].order);
        // Two attackers can finish braking in the same tick. Give that
        // station to one of them in roster order, never displacing both.
        let settled =
            station && (x, y) == (unit.x, unit.y) && self.agents[ui].motion.jet_leg.turn.is_none();
        let hovers = |mark: u32| {
            let a = &self.agents[mark as usize - 1];
            let leg = &a.motion.jet_leg;
            mark != own
                && a.motion.jet != 0
                && a.motion.air_height != 0
                && (leg.turn.is_none() || (!station && leg.velocity == 0))
                && (!settled || mark < own || !super::has_attack_order(a.order))
                && !matches!(a.order, Order::Move { .. })
        };
        self.air_occ.get(&cell).is_some_and(|&mark| hovers(mark))
            || self
                .air_transit
                .get(&cell)
                .is_some_and(|stack| stack.iter().any(|&mark| hovers(mark)))
    }

    /// A cell has air for one hovering craft. The next one to arrive leaves
    /// for a random neighbour, so a team with one shared waypoint spreads out.
    /// Infantry that only stop where they are share the cell.
    fn next_hover_cell(&mut self, ui: usize, stopping: bool) -> Option<(i32, i32)> {
        let profile = self.jet_profile(ui);
        let unit = self.units[ui];
        if !(profile.balloon_hover || profile.deploy_to_land)
            || (stopping && unit.kind == KIND_INFANTRY)
            || !self.hover_cell_held(ui, unit.x, unit.y)
        {
            return None;
        }
        let first = self.scenario_rng.range(0..=7) as usize;
        (0..8).find_map(|n| {
            let (dx, dy) = scatter_delta(first, n);
            let (x, y) = (unit.x + dx, unit.y + dy);
            self.spare_hover_cell(ui, x, y).then_some((x, y))
        })
    }

    /// A player Stop ends pursuit. Finish centering even after a plain Move,
    /// but only continue a drop over a contact already in reach at Stop.
    pub(in crate::battle) fn stop_bomb_run(&mut self, ui: usize) {
        let unit = self.units[ui];
        let a = &self.agents[ui];
        if a.motion.jet == 0
            || unit.kind != super::super::KIND_TANK
            || !self.jet_profile(ui).balloon_hover
            || !a.ballistics.iter().any(|gun| gun.vertical_drop().is_some())
            || self.is_area_watch(ui)
            || self.is_sticky_watch(ui)
        {
            return;
        }
        let keep_contact = self.hover_target_in_range(ui) == Some(true);
        let rate = self.jet_profile(ui).guard_ticks;
        let a = &mut self.agents[ui];
        if let Some(turn) = &mut a.motion.jet_leg.turn {
            turn.destination = (unit.x, unit.y);
            turn.stopping = true;
        }
        if keep_contact && a.ground_guard.is_none() {
            a.ground_guard = Some(crate::battle::targeting::GroundGuard::new(rate));
            a.scan.visit = self.tick.saturating_add(1);
        }
    }

    /// The flight of a hovering craft whose team stops ends over the cell below
    /// it, or over the nearest one inside the play area. Rotorcraft that land
    /// have their own approach, and infantry on patrol pick a local hover slot.
    pub(in crate::battle) fn settle_hover(&mut self, ui: usize) {
        let motion = &self.agents[ui].motion;
        if motion.jet == 0 || motion.jet_leg.turn.is_none() || motion.jet_leg.velocity == 0 {
            return;
        }
        let profile = self.jet_profile(ui);
        let unit = self.units[ui];
        if !(profile.balloon_hover || profile.deploy_to_land)
            || (unit.kind == KIND_INFANTRY && self.hover_patrol(ui))
        {
            return;
        }
        let Some((x, y)) = Rings::new(unit.x, unit.y, self.width, self.height).find(|&(x, y)| {
            self.player_dest_playable(x, y) && self.terrain_passable(x, y, MOBILITY_FLY)
        }) else {
            return;
        };
        let a = &mut self.agents[ui];
        a.order = Order::Move { x, y };
        a.path_outside = (x, y) != (unit.x, unit.y);
    }

    pub(super) fn prepare_rotor_turn(&mut self, ui: usize, profile: JumpjetProfile) -> bool {
        let unit = self.units[ui];
        let a = &self.agents[ui];
        let Some(body) = a.body else {
            self.agents[ui].motion.jet_leg.turn = None;
            return false;
        };
        if unit.kind == KIND_INFANTRY || profile.speed == 0 || body.step32 == 0 || body.scripted {
            self.agents[ui].motion.jet_leg.turn = None;
            return false;
        }
        if let Some(turn) = a.motion.jet_leg.turn {
            if matches!(a.order, Order::Move { .. })
                || self.hover_patrol(ui)
                || (turn.stopping && matches!(a.order, Order::Guard { .. }))
                || (super::has_attack_order(a.order)
                    && (a.motion.guard_station.is_some() || a.firing_goal.is_some()))
                || (profile.balloon_hover
                    && matches!(
                        a.order,
                        Order::Idle | Order::Attack { .. } | Order::AttackGround { .. }
                    ))
            {
                return true;
            }
            self.agents[ui].motion.jet_leg.turn = None;
            return false;
        }
        let Some(goal) = self.rotor_goal(ui, profile) else {
            return false;
        };
        let (x, y) = goal.cell;
        let offset = self.jumpjet_samples(ui).map_or((0, 0), |s| s[0]);
        if (body.turning && !profile.balloon_hover)
            || ((x, y) == (unit.x, unit.y)
                && goal.offset == (i32::from(offset.0), i32::from(offset.1))
                && !self.hover_patrol(ui))
        {
            return false;
        }
        // At lift-off the controller owns an eastward bearing independent
        // of the parked hull. Retargeting in flight retains the live heading.
        let heading = if (profile.balloon_hover || a.motion.guard_station.is_some())
            && a.motion.air_height == 0
        {
            JetHeading::takeoff()
        } else {
            JetHeading::new(DriveTurn::heading(body.yaw32))
        };
        let a = &mut self.agents[ui];
        let velocity = if a.move_cooldown == 0 {
            a.motion.pace
        } else {
            a.motion.jet_leg.velocity
        };
        a.move_cooldown = 0;
        a.motion.stride = 0;
        a.motion.carry = 0;
        a.motion.jet_leg = FlightLeg {
            departure: a.motion.jet_leg.departure,
            turn: Some(RotorTurn {
                offset,
                delta: (0, 0),
                hold: false,
                takeoff: Takeoff::Travelling,
                next_spot: None,
                heading,
                destination: (x, y),
                stopping: false,
            }),
            velocity,
            ..FlightLeg::default()
        };
        true
    }

    fn rotor_approach(&self, ui: usize, profile: JumpjetProfile, distance: i32) -> FlightLeg {
        let mut leg = self.agents[ui].motion.jet_leg;
        let speed = self.veteran_speed_at(ui);
        leg.cruise = speed.apply_u16(profile.speed).max(1);
        leg.remaining = u16::try_from(distance).unwrap_or(u16::MAX);
        leg.braking = true;
        leg
    }

    pub(super) fn rotor_target_height(&self, ui: usize, profile: JumpjetProfile) -> u32 {
        let a = &self.agents[ui];
        let (Order::Move { x, y }, Some(turn)) = (a.order, a.motion.jet_leg.turn) else {
            return profile.height;
        };
        if profile.balloon_hover
            || profile.deploy_to_land
            || a.motion.air_height < profile.height / 2
            || !self.spawn_cell_open_ready(x, y, MOBILITY_LAND)
            || self.cell_is_water(x, y)
        {
            return profile.height;
        }
        let unit = self.units[ui];
        let (_, _, distance) = turn.remaining((x - unit.x, y - unit.y));
        self.rotor_approach(ui, profile, distance)
            .rotor_demand(profile)
            .1
    }

    pub(in crate::battle) fn advance_rotor_move(&mut self, ui: usize) -> bool {
        let a = &self.agents[ui];
        if a.motion.jet_leg.landing.is_some() {
            return true;
        }
        let Some(mut turn) = a.motion.jet_leg.turn else {
            return false;
        };
        if self.units[ui].kind != KIND_INFANTRY
            && !matches!(a.order, Order::Idle | Order::Guard { .. })
        {
            turn.stopping = false;
        }
        let profile = self.jet_profile(ui);
        let Some(goal) = self.rotor_goal(ui, profile) else {
            // Hold the physical offset. Snapping back to cell centre would
            // move both the aim point of an incoming shot and the shadow.
            if profile.balloon_hover && self.units[ui].kind != KIND_INFANTRY {
                let motion = &mut self.agents[ui].motion;
                turn.delta = (0, 0);
                motion.jet_leg.turn = Some(turn);
                motion.jet_leg.velocity = 0;
                motion.pace = 0;
                // Let the order processor retire a lost or converted target.
                return self.agents[ui].order == Order::Idle;
            }
            return false;
        };
        if profile.deploy_to_land && self.changing_deployment(ui) {
            return true;
        }
        let (x, y) = goal.cell;
        // Lower ground ahead lets a craft sink below its cruise height. The
        // climb is over all the same, so the flight goes on and can arrive.
        let height = match a.motion.air_height {
            0 => 0,
            height if height >= a.motion.jet_target_height => height.max(profile.height),
            height => height,
        };
        let unit = self.units[ui];
        if turn.hold {
            turn.delta = (0, 0);
            self.agents[ui].motion.jet_leg.turn = Some(turn);
            return true;
        }
        if unit.kind == KIND_INFANTRY {
            if a.mobility != MOBILITY_FLY {
                return true;
            }
            let leg = &mut self.agents[ui].motion.jet_leg;
            let (tx, ty) = FlightLeg::spot(leg.to_spot);
            let (dx, dy, _) =
                turn.remaining((turn.destination.0 - unit.x, turn.destination.1 - unit.y));
            let (step, mut arrived) = leg.advance_route(profile, dx + tx, dy + ty, height);
            if let Some(spot) = turn.next_spot.take() {
                turn.destination = (x, y);
                leg.to_spot = spot;
                // Steering has committed this displacement. Brake for the
                // newly admitted hover point on the next motion step.
                let (tx, ty) = FlightLeg::spot(spot);
                let dx = (x - unit.x) * CELL + tx - i32::from(turn.offset.0) - step.0;
                let dy = (y - unit.y) * CELL + ty - i32::from(turn.offset.1) - step.1;
                if height >= profile.height {
                    leg.update_air_demand(
                        dx,
                        dy,
                        crate::battle::airfield::separation(dx, dy),
                        profile.turn_rate,
                    );
                }
                arrived = false;
            }
            let speed = leg.velocity;
            // Target tracking belongs to hover. On finishing a climb
            // the pilot can face the contact before starting the forward
            // leg. During that leg steering belongs to the waypoint.
            let hovering = turn.takeoff == Takeoff::Hovering;
            if hovering {
                turn.takeoff = Takeoff::Travelling;
            }
            if profile.turn_to_fire && (hovering || arrived) {
                let a = &self.agents[ui];
                let contact = match a.order {
                    Order::Guard { target } | Order::Attack { target } => Some(target),
                    _ => a.scan.flight.target(),
                };
                let offset = (
                    (i32::from(turn.offset.0) + step.0) as i16,
                    (i32::from(turn.offset.1) + step.1) as i16,
                );
                if let Some(ti) = contact.and_then(|id| self.index_of(id))
                    && self.units[ti].hp > 0
                    && let Some(raw) = self.target_bearing_from(ui, ti, offset)
                {
                    self.agents[ui].motion.jet_leg.station.track(raw);
                }
            }
            let yaw = DriveTurn::yaw_from_raw(self.agents[ui].motion.jet_leg.station.raw_heading());
            self.set_rolling_heading(ui, yaw);
            self.advance_infantry_action(ui, profile);
            return self.apply_air_step(ui, turn, step, speed, arrived);
        }
        let (dx, dy, distance) = turn.remaining_to((x - unit.x, y - unit.y), goal.offset);
        if distance == 0 && goal.offset != (0, 0) && a.motion.jet_leg.velocity == 0 {
            return true;
        }
        // Takeoff and a turn in progress finish their steering visit before
        // a new destination takes over. Level flight can redirect immediately.
        let (tx, ty) = if turn.heading.aligned() && a.motion.jet_leg.velocity != 0 {
            turn.destination = (x, y);
            (x, y)
        } else {
            core::mem::replace(&mut turn.destination, (x, y))
        };
        let gate = if profile.balloon_hover {
            profile.height / 2
        } else {
            profile.height / 4
        };
        if height != profile.height && height.saturating_sub(profile.climb) <= gate {
            self.agents[ui].motion.jet_leg.turn = Some(turn);
            if profile.balloon_hover {
                self.set_rolling_heading(ui, turn.heading.yaw());
            }
            return true;
        }
        let (hx, hy) = (dx + (tx - x) * CELL, dy + (ty - y) * CELL);
        let before = turn.heading.yaw();
        let heading = turn.heading.advance(hx, hy, profile.turn_rate);
        let yaw = turn.heading.yaw();
        let prev = a.motion.jet_leg.velocity;
        self.set_rolling_heading(ui, yaw);
        if height <= profile.height / 2 && prev == 0 {
            self.agents[ui].motion.jet_leg.turn = Some(turn);
            return true;
        }
        let mut leg = self.rotor_approach(ui, profile, distance);
        leg.brake_rotor(profile);
        self.agents[ui].motion.jet_leg.cruise = leg.cruise;
        let speed = leg.velocity;
        // Slow down on tight reversals so the flight radius can shrink
        // inside the remaining distance instead of orbiting the target.
        let limit = if turn.heading.aligned()
            || leg.departure.is_some_and(super::rotor::Departure::climbing)
        {
            i32::from(speed)
        } else {
            let change = before.abs_diff(yaw);
            let step = change.min(YAW_CIRCLE - change);
            (i64::from(distance) * i64::from(step) * 6 / i64::from(YAW_CIRCLE)).max(1) as i32
        };
        let magnitude = i32::from(speed).min(limit);
        let step = match displacement(heading, magnitude) {
            (0, 0) if turn.heading.aligned() => (dx.signum(), dy.signum()),
            step => step,
        };
        // Test the actual residual vector. Truncating the stride length
        // before subtracting speed can miss the edge on a diagonal, or
        // snap too early while the aircraft is still banking.
        if !inside_arrival_radius(dx - step.0, dy - step.1) {
            return self.apply_air_step(ui, turn, step, speed, false);
        }
        // Position snaps on the last visit. Facing still samples the
        // residual vector of the physical step on the following visit.
        let mut arrival = turn.heading;
        arrival.advance(dx - step.0, dy - step.1, profile.turn_rate);
        if !self.apply_air_step(ui, turn, (dx, dy), speed, true) {
            return false;
        }
        self.agents[ui].motion.jet_leg.arrival_yaw = Some(arrival.yaw());
        if !profile.balloon_hover && !profile.deploy_to_land && self.cell_is_water(x, y) {
            // The landing controller retains this cell independently of
            // the completed order. Queued orders may leave immediately.
            self.agents[ui].motion.jet_leg.landing = Some(super::LandingVisit::Descend);
        }
        true
    }

    fn apply_air_step(
        &mut self,
        ui: usize,
        mut turn: RotorTurn,
        (vx, vy): (i32, i32),
        speed: u16,
        arrived: bool,
    ) -> bool {
        let unit = self.units[ui];
        let px = unit.x * CELL + i32::from(turn.offset.0) + vx;
        let py = unit.y * CELL + i32::from(turn.offset.1) + vy;
        // Only the destination has to lie in the play area. The way there may
        // cross any border. Beyond the grid the nearest cell stays claimed.
        let nx = (px + CELL / 2).div_euclid(CELL).clamp(0, self.width - 1);
        let ny = (py + CELL / 2).div_euclid(CELL).clamp(0, self.height - 1);
        if (nx, ny) != (unit.x, unit.y) {
            let from = self.cell_index(unit.x, unit.y).unwrap();
            let to = self.cell_index(nx, ny).unwrap();
            let mark = ui as u32 + 1;
            // Preserve absolute altitude while the underlying terrain changes.
            let ground = |cell| self.ground_levels.get(cell).copied().unwrap_or(0u8);
            let rise = (i32::from(ground(to)) - i32::from(ground(from)))
                * super::super::LEVEL_HEIGHT as i32;
            let m = &mut self.agents[ui].motion;
            m.air_height = m.air_height.saturating_add_signed(-rise);
            m.jet_target_height = m.jet_target_height.saturating_add_signed(-rise);
            self.occ_vacate_ground(from, MOBILITY_FLY, mark);
            self.set_layer_mark(to, MOBILITY_FLY, mark);
            self.units[ui].x = nx;
            self.units[ui].y = ny;
            self.on_cell_entered(ui, (unit.x, unit.y), (nx, ny));
        }
        if arrived && (px != nx * CELL || py != ny * CELL) && unit.kind != KIND_INFANTRY {
            // Preserve the exact stationary offset for the next launch.
            turn.offset = ((px - nx * CELL) as i16, (py - ny * CELL) as i16);
            turn.delta = (0, 0);
            let m = &mut self.agents[ui].motion;
            m.jet_leg = FlightLeg {
                turn: Some(turn),
                ..FlightLeg::default()
            };
            m.pace = 0;
            return true;
        }
        if arrived {
            let moving = matches!(self.agents[ui].order, Order::Move { .. });
            if unit.kind == KIND_INFANTRY {
                self.agents[ui].motion.jet_leg.turn = None;
            } else {
                self.agents[ui].motion.jet_leg = FlightLeg::default();
                self.agents[ui].motion.guard_station = None;
            }
            if self.hover_patrol(ui) {
                self.agents[ui].firing_goal = None;
            }
            self.agents[ui].motion.pace = 0;
            if moving && let Some((x, y)) = self.next_hover_cell(ui, turn.stopping) {
                self.agents[ui].order = Order::Move { x, y };
            } else if moving {
                // Revalidate from the settled subcell. A lost attack has no
                // chase destination and the saved Move has already arrived.
                let target = self.agents[ui]
                    .scan
                    .flight
                    .target()
                    .filter(|&id| self.maneuver_target_valid(ui, id));
                self.agents[ui].order =
                    target.map_or(Order::Idle, |target| Order::Guard { target });
                self.agents[ui].path_outside = false;
                self.clear_maneuver(ui);
            }
        } else {
            turn.offset = ((px - nx * CELL) as i16, (py - ny * CELL) as i16);
            turn.delta = (vx as i16, vy as i16);
            let m = &mut self.agents[ui].motion;
            m.jet_leg.turn = Some(turn);
            m.jet_leg.velocity = speed;
            m.pace = speed;
        }
        true
    }
}

#[cfg(test)]
mod border_flights;

#[cfg(test)]
mod script_flights;

#[cfg(test)]
mod hover_tests;

#[test]
fn arrival_uses_post_turn_displacement_on_both_axes() {
    assert!(inside_arrival_radius(19, -6));
    assert!(!inside_arrival_radius(19, -7));
    assert!(!inside_arrival_radius(-12, 16));
}
