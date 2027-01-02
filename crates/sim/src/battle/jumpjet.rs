//! Surface-relative VTOL movement. Orders survive the vertical phase and
//! occupancy changes only when the corresponding layer can be claimed.
mod descent;
mod destination;
mod wreck;
pub(super) use wreck::Wreck;
pub use wreck::WreckPose;
mod animation;
pub(super) use animation::FlightAction;
mod rotor;
mod station;
mod travel;

use super::{
    Battle, KIND_BASE, KIND_INFANTRY, LocomotorKind, MOBILITY_FLY, MOBILITY_LAND, MoveZone, Order,
};
pub(super) use station::JetHeading;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JumpjetProfile {
    /// Cruise height and vertical step, in leptons.
    pub height: u32,
    pub climb: u32,
    /// Additional drop per step when a crash is enabled for this type.
    pub crash: Option<u32>,
    /// Horizontal cruise speed in leptons per tick, independent of ground Speed.
    pub speed: u16,
    pub acceleration: u16,
    pub turn_rate: u16,
    /// Polling interval of a placed ground sentry's Guard mission.
    pub guard_ticks: u32,
    /// Infantry action stage at which the weapon fires, on land or in flight.
    pub ground_fire_up: u16,
    /// Number of cels in the airborne firing sequence, including windup.
    pub fire_frames: u16,
    /// Cels per direction before a moving suit can restart its hover action.
    pub hover_frames: u16,
    pub balloon_hover: bool,
    pub deploy_to_land: bool,
    /// Authored deployment sequence length and cadence, excluding shadows.
    pub deploy_frames: u16,
    pub deploy_frame_ticks: u16,
    /// Persistent body frame cadence, in whole simulation steps.
    pub walk_rate: u32,
    pub idle_rate: u32,
    pub hover_attack: bool,
    /// Require hovering or standing for an infantry shot (JumpJetTurn).
    pub turn_to_fire: bool,
}

/// Both object and cell attacks keep a hover mission alive. The cell
/// remains a fixed aim point even when a unit moves across it.
fn has_attack_order(order: Order) -> bool {
    matches!(
        order,
        Order::Attack { .. } | Order::Guard { .. } | Order::AttackGround { .. }
    )
}

/// A lethal hit releases occupancy and targeting immediately. This snapshot
/// keeps the remaining descent independent of the deleted unit and render rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InfantryFall {
    pub house: Option<u32>,
    pub offset: (i16, i16),
    pub yaw32: u16,
    pub moving: bool,
    pub flight_frame: u32,
    /// Explosion at the point of loss, independent of the descending body.
    pub blast_id: u64,
    pub height: u32,
    first: u32,
    stride: u32,
    drift: descent::Drift,
}

impl InfantryFall {
    pub(super) fn intercept_deck(&mut self, levels: u8) -> bool {
        let lift = u32::from(levels) * super::LEVEL_HEIGHT;
        if self.height < lift {
            return false;
        }
        self.height -= lift;
        self.first = self.first.saturating_sub(lift);
        true
    }

    pub fn height_at(self, age: u32) -> u32 {
        if age == 0 {
            return self.height;
        }
        self.first
            .saturating_sub(self.stride.saturating_mul(age - 1))
    }

    pub fn touchdown(self) -> u32 {
        self.first.div_ceil(self.stride).saturating_add(1)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct HoverStation {
    dx: i8,
    dy: i8,
    spot: u8,
    pending: bool,
}

/// A destination can remain active over an unlandable surface. Descent
/// checks and stationary holds have distinct locomotor animation states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LandingVisit {
    Descend,
    Hold,
}

/// A moving infantryman may track a weapon contact before the flight
/// controller can hand over navigation. Losing that contact leaves a
/// queued attack awaiting a replacement until the end of the leg.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FlightContact {
    #[default]
    None,
    Approach(u32),
    /// Temporary damage response during the last steering leg. A renewal
    /// of Guard before the next mission visit can still cancel pursuit.
    Reply(u32),
    Queued(u32),
    Lost,
}

impl FlightContact {
    pub(super) fn target(self) -> Option<u32> {
        match self {
            Self::Approach(id) | Self::Reply(id) | Self::Queued(id) => Some(id),
            Self::None | Self::Lost => None,
        }
    }

    pub(super) fn lost(self) -> Self {
        match self {
            Self::Queued(_) | Self::Lost => Self::Lost,
            _ => Self::None,
        }
    }
}

/// Current progress toward a reserved cell. Advance once per simulation
/// step. Rendering samples a copy so drawing cannot advance the craft.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct FlightLeg {
    turn: Option<travel::RotorTurn>,
    arrival_yaw: Option<u16>,
    landing: Option<LandingVisit>,
    departure: Option<rotor::Departure>,
    station: station::Approach,
    remaining: u16,
    velocity: u16,
    cruise: u16,
    braking: bool,
    from_spot: u8,
    to_spot: u8,
}

impl FlightLeg {
    fn infantry_in_motion(&self) -> bool {
        u32::from(self.velocity) * 10 > u32::from(self.cruise)
    }

    /// Hovering infantry use the four quarter-cell positions. Spot zero
    /// remains the cell center for transit and other aircraft.
    fn spot(number: u8) -> (i32, i32) {
        match number {
            1 => (-64, -64),
            2 => (64, -64),
            3 => (-64, 64),
            4 => (64, 64),
            _ => (0, 0),
        }
    }

    fn vector(self, dx: i32, dy: i32) -> (i32, i32, i32) {
        let from = Self::spot(self.from_spot);
        let to = Self::spot(self.to_spot);
        let x = dx * 256 + from.0 - to.0;
        let y = dy * 256 + from.1 - to.1;
        (x, y, (x * x + y * y).isqrt().max(1))
    }

    fn advance(&mut self, profile: JumpjetProfile) -> u16 {
        if let Some(departure) = self.departure {
            if self.braking {
                self.brake_rotor(profile);
                self.departure = Some(departure.step());
                return 0;
            }
            self.departure = Some(departure.step());
        }
        if self.to_spot != 0 {
            self.advance_station(profile);
            return 0;
        } else if self.braking {
            let approach = self.cruise.div_ceil(2);
            let slowdown = u32::from(approach) * (u32::from(profile.braking_ticks()) + 1) / 2;
            if self.remaining <= self.cruise {
                self.remaining = 0;
                return 0;
            }
            let minimum = if u32::from(self.remaining) > slowdown {
                approach
            } else {
                1
            };
            self.velocity = self.velocity.saturating_sub(profile.brake()).max(minimum);
        } else {
            self.velocity = self
                .velocity
                .saturating_add(profile.acceleration.max(1))
                .min(self.cruise);
        }
        let residual = self.velocity.saturating_sub(self.remaining);
        self.remaining = self.remaining.saturating_sub(self.velocity);
        residual
    }
}

/// Entry state for the first binding of a jumpjet locomotor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JumpjetStart {
    Placed,
    Reinforcement,
}

impl Battle {
    pub(super) fn infantry_fall(&self, ui: usize) -> Option<InfantryFall> {
        let agent = &self.agents[ui];
        let height = agent.motion.air_height;
        if agent.motion.jet == 0 || height == 0 || self.units[ui].kind != KIND_INFANTRY {
            return None;
        }
        let jet = self.jet_profile(ui);
        let drop = jet.crash?;
        // The normal vertical update precedes the crash transition. A unit
        // killed on the way up may still gain height on this first step.
        let first = jet
            .approach_height(height, agent.motion.jet_target_height)
            .saturating_sub(drop);
        // The target is lost at impact. Preserve the actual flight heading
        // even when the living sentry was aiming in a different direction.
        let yaw32 = agent
            .motion
            .jet_leg
            .station_heading()
            .map(|heading| heading.yaw())
            .or_else(|| self.body_yaw32(self.units[ui].id))
            .unwrap_or_default();
        let drift = descent::Drift::new(agent.motion.jet_leg, jet, yaw32);
        let (moving, flight_frame) = self
            .flight_infantry_pose(self.units[ui].id)
            .unwrap_or_default();
        Some(InfantryFall {
            house: self.controlling_house(ui),
            offset: self.jumpjet_samples(ui).map_or((0, 0), |pair| pair[0]),
            yaw32,
            moving,
            flight_frame,
            blast_id: 0,
            height,
            first,
            stride: jet.climb.saturating_add(drop),
            drift,
        })
    }

    /// Each visit schedules the next relative to this one. The order on
    /// entry matters: a target found later this tick waits for another visit.
    pub(super) fn poll_jumpjet_guard(&mut self, ui: usize) {
        let a = &self.agents[ui];
        if a.hunting || a.sleeping || self.tick < a.scan.visit {
            return;
        }
        if a.motion.guard_station.is_some() {
            self.visit_ground_guard(ui);
            return;
        }
        let has_target = match a.order {
            Order::Attack { target } | Order::Guard { target } => {
                self.index_of(target).is_some_and(|i| self.units[i].hp > 0)
            }
            Order::AttackGround { x, y, scenery } => !scenery || self.has_scenery(x, y),
            _ => false,
        };
        if self.jet_profile(ui).hover_attack
            && has_target
            && !self.is_braced(ui)
            && let Some(station) = self.open_hover_station(ui)
        {
            self.agents[ui].motion.guard_station = Some(station);
            // The locomotor takes the request on its next step. Guard keeps
            // visiting during flight, waking on rearm if a round is pending.
            self.agents[ui].ground_guard = Some(super::targeting::GroundGuard::new(
                self.jet_profile(ui).guard_ticks,
            ));
            self.visit_ground_guard(ui);
            return;
        }
        self.visit_sentry_idle(ui);
        let base = self.jet_profile(ui).guard_ticks;
        let delay = base.saturating_add(self.scenario_rng.range(0..=2)).max(1);
        self.agents[ui].scan.visit = self.tick.saturating_add(delay);
    }

    /// The pilot needs a landing cell even after the player's navigation
    /// target has been cancelled during vertical takeoff.
    pub(super) fn takeoff_stop_destination(&self, ui: usize) -> Option<Order> {
        let agent = &self.agents[ui];
        let unit = self.units[ui];
        let motion = &agent.motion;
        if unit.kind != super::KIND_TANK
            || motion.jet == 0
            || motion.jet_leg.departure.is_none()
            || motion.air_height == 0
            || !(matches!(agent.order, Order::Move { .. })
                || (has_attack_order(agent.order) && motion.guard_station.is_some()))
        {
            return None;
        }
        let profile = self.jet_profile(ui);
        if profile.balloon_hover || profile.deploy_to_land || motion.air_height > profile.height / 2
        {
            return None;
        }
        // Cancelling a weapon station creates a fresh navigation request
        // at command admission, before the next motion visit. An ordinary
        // Move already has a locomotor destination from the last visit.
        let (dx, dy) = if motion.guard_station.is_some() && has_attack_order(agent.order) {
            self.hover_neighbor(ui, (unit.x, unit.y), false, self.tick)
        } else {
            self.open_hover_cell(ui)
        }?;
        Some(Order::Move {
            x: unit.x + i32::from(dx),
            y: unit.y + i32::from(dy),
        })
    }

    /// A hover patrol keeps its combat target while flying to a separate
    /// firing position. Its route follows the same steering as a move order.
    pub(super) fn hover_patrol(&self, ui: usize) -> bool {
        let a = &self.agents[ui];
        a.motion.jet != 0
            && matches!(self.units[ui].kind, KIND_INFANTRY | super::KIND_TANK)
            && self.is_area_watch(ui)
            && a.body.is_some_and(|b| !b.scripted)
            && self.jet_profile(ui).balloon_hover
    }

    /// The current physical cell can differ from the reserved one during a turn.
    fn patrol_stop_cell(&self, i: usize) -> Option<(u16, u16)> {
        let (x, y) = self.hover_cell_at(i, self.jumpjet_samples(i)?[0]);
        self.cell_index(x, y)?;
        Some((x.try_into().ok()?, y.try_into().ok()?))
    }

    pub(super) fn open_hover_cell(&self, ui: usize) -> Option<(i8, i8)> {
        let unit = self.units[ui];
        self.hover_neighbor(
            ui,
            (unit.x, unit.y),
            unit.kind == KIND_INFANTRY,
            self.tick.saturating_sub(1),
        )
    }

    fn hover_neighbor(
        &self,
        ui: usize,
        origin: (i32, i32),
        infantry: bool,
        phase: u32,
    ) -> Option<(i8, i8)> {
        // Enumerate top and bottom edges column by column, then the sides.
        // The frame selects among legal cells. Only the subcell draws from
        // the simulation stream, once, when the destination is assigned.
        const RING: [(i8, i8); 8] = [
            (-1, -1),
            (-1, 1),
            (0, -1),
            (0, 1),
            (1, -1),
            (1, 1),
            (-1, 0),
            (1, 0),
        ];
        let mut open = [(0, 0); RING.len()];
        let mut count = 0;
        for (dx, dy) in RING {
            let x = origin.0 + i32::from(dx);
            let y = origin.1 + i32::from(dy);
            if self.player_dest_playable(x, y)
                && self.spawn_cell_open_ready(x, y, MOBILITY_FLY)
                && (!self.needs_clear_hover(ui) || self.hover_ground_open(ui, x, y))
                && (!infantry
                    || self
                        .occ_subs
                        .sub_slots(x, y)
                        .is_none_or(|s| (2..=4).any(|spot| s.is_free(spot))))
            {
                open[count] = (dx, dy);
                count += 1;
            }
        }
        if count == 0 {
            return None;
        }
        Some(open[phase as usize % count])
    }

    /// Distinguish a lost contact from a live one requiring an approach.
    fn hover_target_in_range(&self, ui: usize) -> Option<bool> {
        match self.agents[ui].order {
            Order::AttackGround { x, y, .. } => Some(self.in_ground_range(ui, x, y)),
            Order::Attack { target } | Order::Guard { target } => {
                let ti = self.index_of(target)?;
                let (a, t) = (self.units[ui], self.units[ti]);
                (t.hp > 0)
                    .then(|| self.in_attack_range(ui, ti, super::chebyshev(a.x, a.y, t.x, t.y)))
            }
            _ => None,
        }
    }

    fn open_hover_station(&mut self, ui: usize) -> Option<HoverStation> {
        let (dx, dy) = self.open_hover_cell(ui)?;
        let unit = self.units[ui];
        let spot = self.hover_spot(unit.x + i32::from(dx), unit.y + i32::from(dy))?;
        Some(HoverStation {
            dx,
            dy,
            spot,
            pending: true,
        })
    }

    pub(super) fn hover_spot(&mut self, x: i32, y: i32) -> Option<u8> {
        let occupied = self.occ_subs.sub_slots(x, y);
        let start = self.scenario_rng.range(0..=3) as u8;
        (0..4)
            .map(|n| (start + n) % 4 + 1)
            .find(|&n| n >= 2 && occupied.is_none_or(|s| s.is_free(n)))
    }

    fn hover_cell_at(&self, ui: usize, (ox, oy): (i16, i16)) -> (i32, i32) {
        let unit = self.units[ui];
        (
            unit.x + (i32::from(ox) + 128).div_euclid(256),
            unit.y + (i32::from(oy) + 128).div_euclid(256),
        )
    }

    pub(super) fn scripted_hover_move(&self, i: usize) -> bool {
        let a = &self.agents[i];
        self.campaign
            && a.motion.jet != 0
            && a.outside_source == super::MoveSource::Script
            && a.maneuver == super::maneuvers::Maneuver::None
            && matches!(a.order, Order::Move { .. })
            && self.hover_leg_active(i)
            && self.in_script_team(i)
    }

    pub(super) fn hover_reply_valid(&self, i: usize, target: u32) -> bool {
        (self.holds_hover_post(i) || self.scripted_hover_move(i))
            && self.index_of(target).is_some_and(|ti| {
                self.units[ti].has_combat_position()
                    && self.hostile_contact(i, ti)
                    && self.tracked_target_visible(i, ti)
                    && self.can_engage_target(i, ti)
            })
    }

    /// A team waiting on local Guard still owns navigation. A wound can
    /// interrupt an approach to the post and redirect the soldier within its
    /// current cell. The weapon may answer there without taking the team
    /// off its script. A new order or a disband releases this restriction.
    pub(super) fn holds_hover_post(&self, i: usize) -> bool {
        let a = &self.agents[i];
        a.motion.jet != 0
            && self.units[i].kind == KIND_INFANTRY
            && a.mobility == MOBILITY_FLY
            && a.motion.air_height != 0
            && self.campaign
            && !a.hunting
            && !a.scan.hover_stopped
            && self.is_local_watch(i)
            && self.jet_profile(i).hover_attack
            && self.in_script_team(i)
    }

    /// A wound supplies a contact, not a new navigation goal. While the
    /// pilot is braking, Attack inherits the active movement deadline.
    pub(super) fn queue_hover_reply(&mut self, i: usize, target: u32) {
        self.watch_new_contact(i, target);
        let flying = self.hover_leg_active(i);
        let a = &mut self.agents[i];
        if flying {
            a.scan.flight = FlightContact::Reply(target);
        } else {
            // A stationary member can accept Guard on the next dispatch,
            // with its weapon still trained on the attacker.
            a.order = Order::Guard { target };
        }
    }

    /// A script can reassert Guard on a counterattack without interrupting
    /// an explicit attack. Preserve the weapon contact while steering stops.
    pub(super) fn renew_hover_post(&mut self, i: usize, target: u32) {
        if self.infantry_flight_leg(i) {
            if let Some(cell) = self.patrol_stop_cell(i) {
                let (x, y) = (i32::from(cell.0), i32::from(cell.1));
                if let Some(spot) = self.hover_spot(x, y) {
                    self.redirect_hover_stop(i, x, y, spot);
                }
            }
        } else {
            let a = &mut self.agents[i];
            a.order = Order::Guard { target };
            a.scan.flight = FlightContact::None;
            a.firing_goal = None;
            a.scan.visit = self.tick.saturating_add(1);
        }
    }

    /// Stopping a hovering sentry selects a position in its physical cell.
    /// The next mission keeps the existing visit deadline. A repeated hit can
    /// pick the same spot, in which case the approach keeps its momentum.
    pub(super) fn answer_hover_fire(&mut self, ui: usize, attacker: u32) {
        let unit = self.units[ui];
        let a = &self.agents[ui];
        // A human's current target has priority. A campaign defender may
        // renew its existing engagement when that same enemy hits it.
        if !self.campaign
            || unit.side != super::SIDE_ENEMY
            || unit.kind != KIND_INFANTRY
            || a.motion.jet == 0
            || a.mobility != MOBILITY_FLY
            || a.ground_guard.is_none()
            || a.sleeping
            || a.hunting
            || !matches!(a.order, Order::Guard { target } | Order::Attack { target } if target == attacker)
            || !self.jet_profile(ui).hover_attack
        {
            return;
        }
        if self.holds_hover_post(ui) {
            // A deliberate attack has already superseded a team's post.
            if matches!(a.order, Order::Guard { .. }) {
                self.queue_hover_reply(ui, attacker);
            }
            return;
        }
        let (ox, oy) = self.jumpjet_samples(ui).map_or((0, 0), |v| v[0]);
        let (x, y) = self.hover_cell_at(ui, (ox, oy));
        let (dx, dy) = (x - unit.x, y - unit.y);
        let Some(cell) = self.cell_index(x, y) else {
            return;
        };
        let mark = ui as u32 + 1;
        let occupied = self.layer_mark(cell, MOBILITY_FLY);
        if occupied != 0 && occupied != mark && (x, y) != (unit.x, unit.y) {
            return;
        }
        let Some(spot) = self.hover_spot(x, y) else {
            return;
        };
        if (x, y) != (unit.x, unit.y)
            && let Some(old) = self.cell_index(unit.x, unit.y)
        {
            self.occ_vacate_ground(old, MOBILITY_FLY, mark);
            self.set_layer_mark(cell, MOBILITY_FLY, mark);
            self.units[ui].x = x;
            self.units[ui].y = y;
        }
        let profile = self.jet_profile(ui);
        let offset = (
            (i32::from(ox) - dx * 256) as i16,
            (i32::from(oy) - dy * 256) as i16,
        );
        self.watch_new_contact(ui, attacker);
        let a = &mut self.agents[ui];
        a.order = Order::Attack { target: attacker };
        a.motion.guard_station = None;
        a.motion.parked_guard = false;
        if a.motion.jet_leg.redirect_station(offset, spot, profile) {
            a.move_cooldown = 2;
            a.motion.stride = 2;
        }
    }

    /// A scatter order is admitted after the movement pass. Reserve its
    /// subcell now, leaving the first climb to the next locomotor visit.
    pub(super) fn begin_scatter_flight(&mut self, ui: usize) {
        let profile = self.jet_profile(ui);
        if self.prepare_hover_move(ui, profile) {
            self.agents[ui].motion.parked_guard = false;
            self.agents[ui].motion.guard_station = None;
        }
    }

    pub(super) fn jumpjet_station(&mut self, ui: usize) -> Option<(i32, i32)> {
        let a = &self.agents[ui];
        if a.body.is_some_and(|b| b.scripted && b.turning) {
            return None;
        }
        let HoverStation { dx, dy, .. } = a.motion.guard_station?;
        let x = self.units[ui].x + i32::from(dx);
        let y = self.units[ui].y + i32::from(dy);
        if has_attack_order(a.order) && self.spawn_cell_open_ready(x, y, MOBILITY_FLY) {
            return Some((x, y));
        }
        self.agents[ui].motion.parked_guard = false;
        self.agents[ui].motion.guard_station = None;
        None
    }

    pub fn configure_jumpjet(&mut self, id: u32, profile: JumpjetProfile) -> bool {
        self.configure_jumpjet_start(id, profile, JumpjetStart::Placed)
    }

    pub fn configure_jumpjet_start(
        &mut self,
        id: u32,
        profile: JumpjetProfile,
        start: JumpjetStart,
    ) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        let unit = self.units[ui];
        if unit.hp <= 0 || unit.kind == KIND_BASE || profile.height == 0 || profile.climb == 0 {
            return false;
        }
        let index = self
            .jumpjet_profiles
            .iter()
            .position(|p| *p == profile)
            .unwrap_or_else(|| {
                self.jumpjet_profiles.push(profile);
                self.jumpjet_profiles.len() - 1
            });
        let motion = &mut self.agents[ui].motion;
        motion.kind = LocomotorKind::Jumpjet as u8;
        let fresh = motion.jet == 0;
        motion.jet = index as u32 + 1;
        // Rebinding a parked or ascending flyer must preserve the current leg.
        if !fresh {
            return true;
        }
        motion.jet_target_height = profile.height;
        if motion.air_height > 0 {
            return true;
        }
        // A team may receive its first destination one or more ticks after
        // launch. Keep the same initial heading as a takeoff with a live order.
        if start == JumpjetStart::Reinforcement && profile.balloon_hover {
            self.set_rolling_heading(ui, JetHeading::takeoff().yaw());
        }
        if self.agents[ui].mobility == MOBILITY_FLY {
            if !self.land_jumpjet(ui) {
                self.agents[ui].motion.zone = MoveZone::Air as u8;
                // The air reservation avoids a collision at an occupied
                // waypoint. It does not supply altitude to an arriving team.
                if start == JumpjetStart::Placed {
                    self.agents[ui].motion.air_height = profile.height;
                }
                if unit.kind == KIND_INFANTRY {
                    self.infantry_release_at(id, unit.x, unit.y);
                }
            }
        } else {
            self.agents[ui].motion.zone = MoveZone::Ground as u8;
        }
        true
    }

    pub(super) fn jet_profile(&self, ui: usize) -> JumpjetProfile {
        self.jumpjet_profiles[self.agents[ui].motion.jet as usize - 1]
    }

    /// A navigation order can clear on the last horizontal stride. A landing
    /// vehicle still owns that move until occupancy transfers to the ground.
    pub fn script_move_settled(&self, id: u32) -> bool {
        self.index_of(id).is_some_and(|i| {
            let a = &self.agents[i];
            // A lost counterattack contact leaves an idle order until the
            // next maneuver pass. The suspended waypoint still owns the unit.
            if a.order != Order::Idle
                || self.hover_crossing(i)
                || matches!(a.maneuver, super::maneuvers::Maneuver::WaypointReply { .. })
            {
                return false;
            }
            if a.motion.jet == 0 {
                return true;
            }
            let profile = self.jet_profile(i);
            profile.balloon_hover
                || profile.deploy_to_land
                || (a.mobility != MOBILITY_FLY && a.motion.air_height == 0 && a.move_cooldown == 0)
        })
    }

    /// Whether a member has reached the waypoint that its whole team shares.
    /// Most units have to rest. A craft that never lands arrives in flight,
    /// inside the stray distance, which doubles in the air. The distance
    /// includes the height.
    ///
    /// An airplane also has to be above the very cell. At the usual flight
    /// level it is never close enough, and a fighter that has gone home has
    /// not arrived either.
    pub fn script_arrived(&self, id: u32, (x, y): (i32, i32), stray: u32) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        let near = || {
            let radius = u64::from(stray) * if self.air_target(i) { 2 } else { 1 };
            let (at, goal) = (self.object_center_256(i), self.rally_point(x, y));
            let squared = (0..3).map(|axis| u64::from(at[axis].abs_diff(goal[axis])).pow(2));
            super::range_square(squared.sum()) < radius.pow(2)
        };
        let (u, motion) = (&self.units[i], &self.agents[i].motion);
        if let Some(homing) = self.airfield.homing(id) {
            if motion.air_height != 0 {
                return (u.x, u.y) == (x, y) && near();
            }
            if homing {
                return near();
            }
        }
        let hovers = motion.jet != 0 && self.jet_profile(i).balloon_hover;
        self.script_move_settled(id) || (hovers && near())
    }

    pub(super) fn infantry_flight_leg(&self, i: usize) -> bool {
        !self.agents[i].path_outside && self.hover_leg_active(i)
    }

    // Scripted movement permits travel outside the playable rectangle.
    // That permission suppresses passive search, not the flight clock.
    fn hover_leg_active(&self, i: usize) -> bool {
        let a = &self.agents[i];
        a.motion.jet != 0
            && self.units[i].kind == KIND_INFANTRY
            && a.motion.jet_leg.turn.is_some()
            && a.body.is_some_and(|body| !body.scripted)
            && self.jet_profile(i).balloon_hover
    }

    /// On the final approach the gun can act independently of navigation.
    /// A blocked leg or a slow climb short of the destination is still transit.
    pub(super) fn arrival_fire_target(&self, i: usize) -> Option<u32> {
        let a = &self.agents[i];
        let target = a.scan.flight.target()?;
        let Order::Move { x, y } = a.order else {
            return None;
        };
        let unit = self.units[i];
        ((unit.x, unit.y) == (x, y)
            && self.infantry_flight_leg(i)
            && !a.motion.jet_leg.infantry_in_motion())
        .then_some(target)
    }

    /// A balloon can finish a run and hover while still adjusting altitude.
    pub(super) fn balloon_in_transit(&self, i: usize) -> bool {
        let m = &self.agents[i].motion;
        m.jet != 0
            && self.jet_profile(i).balloon_hover
            && (m.jet_leg.velocity != 0
                || m.jet_leg.departure.is_some_and(rotor::Departure::climbing))
    }

    pub(super) fn jumpjet_in_motion(&self, i: usize) -> bool {
        let a = &self.agents[i];
        let m = &a.motion;
        let leg = &m.jet_leg;
        // The navigation visit can precede lift-off. A settled hover keeps
        // its bearing and offset, neither of which implies continued thrust.
        if m.air_height == 0 {
            return leg.departure.is_some() || leg.turn.is_some();
        }
        m.air_height != m.jet_target_height
            || a.move_cooldown != 0
            || (leg.turn.is_some() && leg.velocity != 0)
    }

    /// Body counter and optional (deployment direction, age) share one lookup.
    pub fn rotor_pose(&self, id: u32) -> Option<(u32, Option<(bool, u32)>)> {
        let i = self.index_of(id)?;
        let unit = self.units[i];
        let motion = &self.agents[i].motion;
        if unit.hp <= 0
            || unit.kind != super::KIND_TANK
            || motion.jet == 0
            || self.jet_profile(i).balloon_hover
        {
            return None;
        }
        Some((motion.rotor_frame, self.vehicle_stance(i)))
    }

    pub(super) fn advance_rotor_frame(&mut self, i: usize, previous_height: u32) {
        let profile = self.jet_profile(i);
        if self.units[i].kind == KIND_INFANTRY {
            self.advance_infantry_action(i, profile);
            return;
        }
        if self.units[i].kind != super::KIND_TANK || profile.balloon_hover {
            return;
        }
        let agent = &self.agents[i];
        let m = &agent.motion;
        // Both accepting the first flight leg and completing a descent are
        // movement visits, even with the grounded model at zero height.
        let moving = match m.jet_leg.landing {
            Some(visit) => visit == LandingVisit::Descend,
            None => {
                m.jet_leg.departure.is_some()
                    || m.air_height != previous_height
                    || agent.move_cooldown != 0
                    || (m.air_height != 0 && matches!(agent.order, Order::Move { .. }))
            }
        };
        let walking =
            moving || (profile.hover_attack && !self.is_braced(i) && has_attack_order(agent.order));
        let step = self.tick.saturating_sub(1);
        if (walking && step.is_multiple_of(profile.walk_rate.max(1)))
            || (!moving && profile.idle_rate != 0 && step.is_multiple_of(profile.idle_rate))
            || (m.air_height != 0 && profile.deploy_to_land)
        {
            self.agents[i].motion.rotor_frame = m.rotor_frame.wrapping_add(1);
        }
    }

    /// Seed one map-placed flight infantryman's anchor before its first order.
    /// Map values 0 and 1 both start at the center. Hover destinations
    /// use the three playable quarter-cell positions.
    pub fn seed_jumpjet_spot(&mut self, id: u32, raw: u8) -> bool {
        if !self.campaign || self.tick != 0 || raw > 4 {
            return false;
        }
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        let unit = self.units[ui];
        if unit.hp <= 0 || unit.kind != KIND_INFANTRY || self.agents[ui].motion.jet == 0 {
            return false;
        }
        let requested = if raw <= 1 { 0 } else { raw };
        let spot = if self.agents[ui].mobility == MOBILITY_FLY {
            // A start over blocked ground must not reserve a surface slot.
            requested
        } else {
            self.infantry_release_at(id, unit.x, unit.y);
            let Some(slot) = self.infantry_claim_at(id, unit.x, unit.y, Some(requested)) else {
                return false;
            };
            slot
        };
        // The first horizontal stride departs from the existing leg endpoint.
        self.agents[ui].motion.jet_leg.to_spot = spot;
        if let Some(body) = self.agents[ui].body {
            let raw = super::turret::DriveTurn::heading(body.yaw32);
            self.agents[ui]
                .motion
                .jet_leg
                .station
                .face_from_rest(raw, 0, 0);
        }
        true
    }

    /// Keep authored sentries on their initial surface until the first order
    /// or engagement. After takeoff BalloonHover keeps them aloft.
    pub fn scenario_jumpjet_guard(&mut self, id: u32) {
        if !self.campaign || self.tick != 0 {
            return;
        }
        let Some(ui) = self.index_of(id) else { return };
        let unit = self.units[ui];
        if unit.hp <= 0
            || !matches!(unit.side, super::SIDE_PLAYER | super::SIDE_ENEMY)
            || self.agents[ui].motion.jet == 0
            || self.agents[ui].sleeping
        {
            return;
        }
        // A vehicle placed on Guard can leave on a counterattack. An
        // explicit Hold order would confine it to contacts already in range.
        if unit.side == super::SIDE_PLAYER && unit.kind == KIND_INFANTRY {
            self.guard(&[id]);
        }
        let profile = self.jet_profile(ui);
        // A map sentry may start over water or another object. Keep the
        // separate air reservation, but let its mission initiate takeoff.
        // Reinforcements do not go through scenario setup.
        let reserved = self.agents[ui].mobility == MOBILITY_FLY && !self.loco_can_land(ui);
        let m = &mut self.agents[ui].motion;
        if reserved {
            m.zone = MoveZone::Ground as u8;
            m.air_height = 0;
        }
        m.parked_guard = (unit.kind == KIND_INFANTRY && m.air_height == 0)
            || (reserved && profile.balloon_hover);
        if unit.kind == super::KIND_TANK {
            self.scenario_ground_guard(id, profile.guard_ticks);
        }
    }

    pub(super) fn deploys_to_land(&self, ui: usize) -> bool {
        self.agents[ui].motion.jet != 0 && self.jet_profile(ui).deploy_to_land
    }

    /// Animation stage for a live infantry attack, including its release
    /// step. The renderer can sample repeatedly without advancing combat.
    pub fn infantry_fire_stage(&self, id: u32) -> Option<u16> {
        self.infantry_windup_at(self.index_of(id)?)
            .map(|(stage, _, _)| stage)
    }

    fn infantry_windup_at(&self, ui: usize) -> Option<(u16, u8, bool)> {
        let a = &self.agents[ui];
        if a.scan.firing_at_id == 0
            || a.scan.fire_at < self.tick
            || self.units[ui].hp <= 0
            || self.units[ui].kind != KIND_INFANTRY
        {
            return None;
        }
        let prone =
            a.motion.posture.prone && a.scan.discharge_slot.is_some() && !self.is_braced(ui);
        let (slot, delay) = if a.motion.jet != 0 {
            (0, self.jet_profile(ui).ground_fire_up)
        } else if let Some(slot) = a.scan.discharge_slot {
            (
                self.stance_weapon_source(ui, slot),
                u16::try_from(
                    a.ballistics[usize::from(slot)].infantry_discharge[usize::from(prone)],
                )
                .ok()?,
            )
        } else {
            let ti = self.index_of(a.scan.firing_at_id)?;
            let (slot, _) = self.select_engage_weapon(ui, ti)?;
            (slot, a.ballistics[usize::from(slot)].contact_fire_up)
        };
        Some((
            delay.saturating_sub((a.scan.fire_at - self.tick) as u16),
            slot,
            prone,
        ))
    }

    /// Reached only after the usual range, aim and target tests. The caller
    /// removes last tick's request first, so a failed test cancels the action.
    pub(super) fn flight_infantry_ready(
        &mut self,
        ui: usize,
        target: u32,
        prior: (u32, u32),
    ) -> bool {
        let a = &self.agents[ui];
        if a.motion.jet_leg.infantry_in_motion() {
            return false;
        }
        let delay = self.jet_profile(ui).ground_fire_up;
        let ready = self.infantry_release_ready(ui, target, prior, delay);
        if ready && self.agents[ui].motion.air_height > 0 {
            self.release_infantry_action(ui);
        }
        ready
    }

    fn land_jumpjet(&mut self, ui: usize) -> bool {
        let unit = self.units[ui];
        if !self.loco_can_land(ui) || !self.set_mobility(unit.id, MOBILITY_LAND) {
            return false;
        }
        self.agents[ui].motion.zone = MoveZone::Ground as u8;
        self.agents[ui].motion.jet_leg.departure = None;
        self.agents[ui].motion.jet_leg.landing = None;
        self.finish_deploy_landing(ui);
        if unit.kind == KIND_INFANTRY {
            let _ = self.infantry_claim_at(unit.id, unit.x, unit.y, None);
        }
        self.pickup_on_landing(ui);
        true
    }

    /// The cell stamp belongs to the first ground occupant. An apron can
    /// have a second owner underneath a departing vehicle.
    fn flight_roof_at(&self, cell: usize) -> u32 {
        if self.structures.is_empty() {
            return 0;
        }
        let mark = self.layer_mark(cell, MOBILITY_LAND);
        let roof = |index: u32| {
            let building = self.units.get(index.checked_sub(1)? as usize)?;
            if building.kind != KIND_BASE || building.hp <= 0 {
                return None;
            }
            Some(u32::from(self.footprint(building.id)?.roof_levels) * super::LEVEL_HEIGHT)
        };
        roof(mark)
            .or_else(|| self.occ_covered.get(&cell).copied().and_then(roof))
            .or_else(|| {
                let &owner = self.apron_cells.get(&cell)?;
                let building = self.units.get(self.index_of(owner)?)?;
                (building.hp > 0)
                    .then_some(u32::from(self.footprint(owner)?.roof_levels) * super::LEVEL_HEIGHT)
            })
            .unwrap_or(0)
    }

    fn flight_surface(&self, ui: usize, x: i32, y: i32) -> Option<(i32, i32)> {
        let cell = self.cell_index(x, y)?;
        let (ground, deck) = match self.terrain_grid().and_then(|grid| grid.cells().get(cell)) {
            Some(tile) => (
                tile.surface_z(false, 0, 0),
                tile.surface_z(tile.has_bridge(), 0, 0),
            ),
            None => {
                let level = self.ground_levels.get(cell).copied().unwrap_or(0);
                let floor = i32::from(level) * super::LEVEL_HEIGHT as i32;
                (floor, floor)
            }
        };
        let mut clearance = self.flight_roof_at(cell) as i32;
        // Clear a ground stack once, regardless of its size.
        // A building uses the art-defined roof instead. The upper bridge
        // layer and passing aircraft are not ground occupants.
        if clearance == 0 {
            let mark = self.layer_mark(cell, MOBILITY_LAND);
            let occupied = mark != 0
                && mark as usize != ui + 1
                && self
                    .units
                    .get(mark as usize - 1)
                    .is_some_and(|u| u.hp > 0 && u.kind != KIND_BASE);
            if occupied || (self.campaign && self.clears_infantry_body(ui, cell)) {
                clearance = 85;
            }
        }
        Some((ground, deck + clearance))
    }

    /// Flight is measured above the physical cell. Sample the leading edge
    /// on the course of travel, independent of where the weapon is aiming.
    /// Climb for the higher obstacle and ease down across a receding edge.
    fn flight_obstacle(&self, ui: usize, steering: bool) -> i32 {
        let u = self.units[ui];
        let leg = &self.agents[ui].motion.jet_leg;
        let (x, y) = if leg.turn.is_none() && leg.remaining != 0 {
            self.hover_cell_at(ui, self.jumpjet_samples(ui).map_or((0, 0), |s| s[0]))
        } else {
            (u.x, u.y)
        };
        let Some((floor, top)) = self.flight_surface(ui, x, y) else {
            return 0;
        };
        let Some(turn) = leg
            .turn
            .filter(|turn| steering && (leg.velocity > 0 || turn.hold))
        else {
            return top - floor;
        };
        let heading = leg.station_heading().unwrap_or(turn.heading);
        let octant = usize::from(heading.raw().wrapping_add(4096) >> 13);
        let (dx, dy) = super::infantry_scatter::scatter_delta(octant, 0);
        let Some((_, ahead)) = self.flight_surface(ui, x + dx, y + dy) else {
            return top - floor;
        };
        ahead.max((top + ahead) / 2) - floor
    }

    pub(super) fn advance_jumpjet(&mut self, ui: usize) -> bool {
        let profile = self.jet_profile(ui);
        let unit = self.units[ui];
        // Reissuing the current destination completes that command without
        // restarting the landing controller or losing the last bearing.
        if self.agents[ui].motion.jet_leg.landing.is_some()
            && matches!(self.agents[ui].order, Order::Move { x, y } if (x, y) == (unit.x, unit.y))
        {
            self.agents[ui].order = Order::Idle;
        }
        if let Some(yaw) = self.agents[ui].motion.jet_leg.arrival_yaw.take()
            && self.agents[ui].order == Order::Idle
            && !self.agents[ui].body.is_some_and(|body| body.scripted)
        {
            self.set_rolling_heading(ui, yaw);
        }
        if let Some(visit) = self.agents[ui].motion.jet_leg.landing {
            if self.agents[ui].order == Order::Idle && self.cell_is_water(unit.x, unit.y) {
                // A refused descent returns to a hover without releasing
                // the navigation target. Holding retries the landing.
                let m = &mut self.agents[ui].motion;
                m.jet_leg.landing = Some(match visit {
                    LandingVisit::Descend => LandingVisit::Hold,
                    LandingVisit::Hold => LandingVisit::Descend,
                });
                m.jet_target_height = profile.height;
                m.air_height = profile.approach_height(m.air_height, profile.height);
                return true;
            }
            self.agents[ui].motion.jet_leg.landing = None;
        }
        if profile.deploy_to_land && self.changing_deployment(ui) {
            return true;
        }
        if profile.deploy_to_land
            && self.just_packed(ui)
            && self.agents[ui].order == Order::Idle
            && let Some((dx, dy)) = self.open_hover_cell(ui)
        {
            // Releasing a packed rotorcraft gives it a nearby hover cell.
            // Preserve any explicit destination already supplied by the player.
            self.agents[ui].order = Order::Move {
                x: unit.x + i32::from(dx),
                y: unit.y + i32::from(dy),
            };
        }
        if self.landing_for_deploy(ui)
            && (!self.loco_can_land(ui)
                || matches!(
                    self.agents[ui].order,
                    Order::Move { .. } | Order::Attack { .. } | Order::AttackGround { .. }
                ))
        {
            self.cancel_deploy_landing(ui);
        }
        let agent = &self.agents[ui];
        let height = agent.motion.air_height;
        // A cell is reserved at stride start. During the last stride the
        // order can already be idle, but touchdown must wait for arrival.
        let moving = agent.move_cooldown != 0 || matches!(agent.order, Order::Move { .. });
        let attacking = has_attack_order(agent.order);
        let rotor = unit.kind == super::KIND_TANK
            && !profile.balloon_hover
            && (!agent.hunting || self.rotor_hunt_ticks.is_some());
        if !moving && height == 0 {
            // A placed hunter may fire before lift-off. A live approach
            // still needs the next navigation visit, even within range.
            if self.timed_jet_hunter(ui)
                && profile.balloon_hover
                && unit.kind == super::KIND_TANK
                && self.hover_target_in_range(ui) != Some(false)
                && self.rotor_goal(ui, profile).is_none()
            {
                return true;
            }
            // Acquisition only changes the target. Navigation belongs to
            // the mission visit that assigns the firing position.
            if matches!(agent.order, Order::Guard { .. })
                && agent.firing_goal.is_none()
                && self.hover_patrol(ui)
            {
                return true;
            }
            // A contact in reach belongs to the weapon. A parked airship
            // fires from the ground until an order gives it a destination.
            // Once lift-off is admitted, the climb always runs to the end.
            if unit.kind == super::KIND_TANK
                && profile.balloon_hover
                && !profile.hover_attack
                && matches!(agent.order, Order::Guard { .. })
                && !matches!(agent.maneuver, super::maneuvers::Maneuver::Advance { .. })
                && agent.motion.zone == MoveZone::Ground as u8
                && agent.ground_guard.is_some()
                && !agent.scan.hover_stopped
                && !agent.hunting
                && !self.is_area_watch(ui)
            {
                self.agents[ui].motion.jet_leg.departure = None;
                return true;
            }
            if !attacking
                && (agent.sleeping
                    || agent.motion.parked_guard
                    || (profile.balloon_hover
                        && agent.ground_guard.is_some()
                        && !agent.scan.hover_stopped
                        && !agent.hunting
                        && !(self.hover_patrol(ui) && agent.firing_goal.is_some()))
                    || (rotor && profile.deploy_to_land && !agent.scan.hover_stopped))
            {
                self.agents[ui].motion.jet_leg.departure = None;
                return true;
            }
            // A placed sentry can shoot on the ground. Its Guard mission
            // checks for takeoff on its own cadence, independently of ROF.
            // Direct orders clear parked_guard and never wait for this poll.
            if agent.motion.parked_guard && !agent.hunting {
                let Some(station) = self.agents[ui].motion.guard_station.as_mut() else {
                    return true;
                };
                if core::mem::take(&mut station.pending) {
                    return true;
                }
            }
        }
        let agent = &self.agents[ui];
        let deployed =
            profile.deploy_to_land && (self.is_braced(ui) || self.landing_for_deploy(ui));
        let stay_up = !deployed
            && (moving
                || profile.balloon_hover
                || profile.deploy_to_land
                || (attacking
                    && (profile.hover_attack || matches!(agent.order, Order::Attack { .. }))));
        if rotor && (!attacking || deployed) {
            self.agents[ui].motion.guard_station = None;
        }
        if !moving && !attacking {
            self.agents[ui].motion.pace = 0;
            self.agents[ui].motion.carry = 0;
        }
        self.prepare_hover_destination(ui);
        let starting = self.agents[ui].motion.jet_leg.turn.is_none();
        let hover_move = unit.kind == KIND_INFANTRY && self.prepare_hover_move(ui, profile);
        if self.agents[ui].mobility != MOBILITY_FLY
            || ((rotor || profile.balloon_hover || unit.kind == KIND_INFANTRY)
                && height == 0
                && self.agents[ui].motion.zone == MoveZone::Ground as u8)
        {
            if !stay_up {
                self.agents[ui].motion.jet_leg.departure = None;
                return true;
            }
            if hover_move
                && (self.agents[ui]
                    .motion
                    .jet_leg
                    .turn
                    .as_mut()
                    .is_some_and(|turn| turn.admit_lift())
                    || starting)
            {
                // Navigation takes ownership before the first vertical step.
                return true;
            }
            if rotor && self.agents[ui].motion.jet_leg.departure.is_none() {
                // A new navigation request owns this visit. Do not vacate
                // the ground layer or climb until the next movement step.
                if self.agents[ui].mobility != MOBILITY_FLY
                    && !self.spawn_cell_open(unit.x, unit.y, MOBILITY_FLY)
                {
                    return false;
                }
                // Hover fire sends the locomotor to a nearby open cell. Keep
                // that navigation request separate from the weapon's aim.
                if attacking
                    && profile.hover_attack
                    && self.agents[ui].body.is_some()
                    && self.hover_target_in_range(ui) == Some(true)
                {
                    self.agents[ui].motion.guard_station =
                        self.open_hover_cell(ui).map(|(dx, dy)| HoverStation {
                            dx,
                            dy,
                            spot: 0,
                            pending: false,
                        });
                    // Navigation owns the hull as soon as it accepts a station,
                    // before the first vertical step or horizontal stride.
                    if self.agents[ui].motion.guard_station.is_some()
                        && self.prepare_rotor_turn(ui, profile)
                        && let Some(turn) = self.agents[ui].motion.jet_leg.turn
                    {
                        self.set_rolling_heading(ui, turn.heading.yaw());
                    }
                }
                self.agents[ui].motion.jet_leg.departure = Some(rotor::Departure::new(profile));
                return true;
            }
            if !self.set_mobility(unit.id, MOBILITY_FLY) {
                return false;
            }
            if unit.kind == KIND_INFANTRY {
                self.infantry_release_at(unit.id, unit.x, unit.y);
            }
            self.agents[ui].motion.zone = MoveZone::Air as u8;
            let _ = self.set_loco_bridge(unit.id, false);
        }
        // A helicopter can turn as it climbs. Waiting for clearance before
        // starting a hull turn would add an entire pivot to each takeoff.
        let steering = hover_move || self.prepare_rotor_turn(ui, profile);
        let prior = self.agents[ui].motion.jet_leg;
        let mut level_off = false;
        if steering && let Some(departure) = prior.departure {
            let at_hover_cell = unit.kind == super::KIND_TANK
                && self
                    .rotor_goal(ui, profile)
                    .is_some_and(|goal| goal.cell == (unit.x, unit.y));
            let a = &mut self.agents[ui];
            let (next, hold) = if at_hover_cell {
                departure.enter_hover_cell()
            } else if height == 0 {
                // The first vertical step uses the initial demand. Consume
                // elapsed visits before evaluating subsequent approaches.
                (departure, false)
            } else {
                (departure.step(), false)
            };
            a.motion.jet_leg.departure = Some(next);
            level_off = hold;
        }
        if !steering {
            let a = &mut self.agents[ui];
            if unit.kind == KIND_INFANTRY && profile.speed == 0 {
                if height == 0
                    && let Some(station) = a.motion.guard_station
                {
                    let (x, y, _) = FlightLeg {
                        from_spot: prior.to_spot,
                        to_spot: station.spot,
                        ..Default::default()
                    }
                    .vector(-i32::from(station.dx), -i32::from(station.dy));
                    a.motion
                        .jet_leg
                        .station
                        .face_from_rest(prior.station.raw_heading(), -x, -y);
                } else if height > profile.height / 4 {
                    a.motion.jet_leg.station.turn_at_rest(profile.turn_rate);
                }
            } else if unit.kind == KIND_INFANTRY
                && prior.to_spot != 0
                && prior.remaining > 0
                && height <= profile.height / 2
            {
                // A hit can request a new subcell during ascent. Keep the
                // reservation until there is clearance to start translation.
                a.move_cooldown = 2;
            } else if a.move_cooldown != 0
                || (unit.kind == KIND_INFANTRY && a.motion.jet_leg.remaining > 0)
            {
                // The cooldown expires before motion. Retain the speed of
                // this final step for the attack check, even on a snap.
                a.motion.jet_leg.advance(profile);
                if a.motion.jet_leg.to_spot != 0 {
                    a.move_cooldown = if a.motion.jet_leg.remaining == 0 {
                        0
                    } else {
                        2
                    };
                }
            } else if unit.kind == KIND_INFANTRY {
                a.motion.jet_leg.velocity = 0;
            } else if let Some(departure) = prior.departure {
                a.motion.jet_leg.departure = Some(departure.step());
            }
        }
        if !steering && height <= profile.height / 2 {
            let goal = match self.agents[ui].order {
                Order::Move { x, y } | Order::AttackGround { x, y, .. } => Some((x, y)),
                Order::Attack { target } => self
                    .index_of(target)
                    .map(|ti| (self.units[ti].x, self.units[ti].y)),
                _ => None,
            };
            if let Some((x, y)) = goal
                && (x, y) != (unit.x, unit.y)
                && let Some(body) = self.agents[ui].body.as_mut()
                && !(body.scripted && body.turning)
            {
                body.desired_yaw32 = super::turret::yaw32_from_delta(x - unit.x, y - unit.y);
                body.turning = body.desired_yaw32 != body.yaw32;
            }
        }
        let cooldown = self.agents[ui].move_cooldown;
        let approach = cooldown != 0
            && matches!(self.agents[ui].order, Order::Idle)
            && !profile.balloon_hover
            && !profile.deploy_to_land
            && self.loco_can_land(ui);
        let descend = !stay_up && cooldown == 0 && self.loco_can_land(ui);
        if descend && height <= profile.climb {
            let landed = self.land_jumpjet(ui);
            // Binding a placed unit also claims a ground cell. Only a real
            // descent can generate a new arrival at an unchanged map cell.
            if landed && height > 0 {
                self.record_campaign_event(super::CampaignEvent::Touchdown {
                    id: unit.id,
                    x: unit.x,
                    y: unit.y,
                });
            }
            return landed;
        }
        let target = if descend {
            0
        } else if level_off {
            height
        } else if steering {
            self.rotor_target_height(ui, profile)
        } else if approach && prior.departure.is_some() {
            prior.rotor_demand(profile).1
        } else if approach {
            // Level off above the landing cell until the last braking steps.
            if cooldown < profile.braking_ticks() {
                1
            } else {
                profile.height - profile.height / 4
            }
        } else {
            profile.height
        };
        // A grounded hovering vehicle starts the ascent mission on its
        // first visit. Vertical thrust begins on the following visit.
        if steering
            && starting
            && profile.balloon_hover
            && height == 0
            && unit.kind == super::KIND_TANK
        {
            return true;
        }
        // Once the landing column is reached the surface below the craft
        // governs descent. A building past the destination is not on its route.
        let landing_column = !profile.balloon_hover
            && !profile.deploy_to_land
            && matches!(self.agents[ui].order, Order::Move { x, y } if (x, y) == (unit.x, unit.y))
            && self.loco_can_land(ui);
        let parked = !profile.balloon_hover && !steering && !moving && !attacking;
        let obstacle = if descend || level_off || landing_column || parked {
            0
        } else {
            self.flight_obstacle(ui, steering)
        };
        let m = &mut self.agents[ui].motion;
        if let Some(turn) = &mut m.jet_leg.turn {
            turn.visit_height(height, profile.height);
            // The previous clearance controls translation. Do not carry
            // horizontal momentum through the vertical leg of a climb.
            turn.hold = obstacle > 0 && height < (obstacle as u32).saturating_add(target / 2);
            if turn.hold {
                m.jet_leg.velocity = 0;
                m.pace = 0;
            }
        }
        let target = target.saturating_add_signed(obstacle);
        m.jet_target_height = target;
        m.air_height = profile.approach_height(height, target);
        true
    }

    pub(super) fn jumpjet_can_travel(&self, ui: usize) -> bool {
        let profile = self.jet_profile(ui);
        self.agents[ui].mobility == MOBILITY_FLY
            && !(profile.deploy_to_land && self.changing_deployment(ui))
            && profile.speed != 0
            && self.agents[ui]
                .motion
                .air_height
                .saturating_sub(self.flight_obstacle(ui, false).max(0) as u32)
                > profile.height / 2
    }

    pub(super) fn jumpjet_samples(&self, ui: usize) -> Option<[(i16, i16); 2]> {
        let a = &self.agents[ui];
        let m = &a.motion;
        if let Some(turn) = m.jet_leg.turn {
            return Some(turn.samples());
        }
        let (tx, ty) = FlightLeg::spot(m.jet_leg.to_spot);
        if a.move_cooldown == 0 || m.jet_leg.remaining == 0 {
            return (m.jet_leg.to_spot != 0).then_some([(tx as i16, ty as i16); 2]);
        }
        if m.jet_leg.to_spot != 0 {
            let mut next = m.jet_leg;
            next.advance_station(self.jet_profile(ui));
            return Some([
                m.jet_leg.station.sample(tx, ty),
                next.station.sample(tx, ty),
            ]);
        }
        let (dx, dy) = (
            i32::from(m.from_x) - self.units[ui].x,
            i32::from(m.from_y) - self.units[ui].y,
        );
        if dx.abs().max(dy.abs()) != 1 {
            return None;
        }
        let (dx, dy, distance) = m.jet_leg.vector(dx, dy);
        let offset = |remaining| {
            let remaining = i32::from(remaining);
            (
                (tx + dx * remaining / distance) as i16,
                (ty + dy * remaining / distance) as i16,
            )
        };
        let mut next = m.jet_leg;
        next.advance(self.jet_profile(ui));
        Some([offset(m.jet_leg.remaining), offset(next.remaining)])
    }

    /// Measure from the physical firing position, never from the cell
    /// reserved by navigation. Cell rangefinding snaps only the shooter.
    /// High flight ignores vertical separation without moving the muzzle.
    pub(super) fn jet_range(&self, ui: usize, ti: usize, cell_rangefinding: bool) -> (u64, u64) {
        let [x, y, z] = self.weapon_origin(ui, cell_rangefinding).map(i64::from);
        let ([tx, ty, floor], _) = self.surface_position_at(ti);
        let (mut tx, mut ty) = (i64::from(tx), i64::from(ty));
        let tz = if self.air_target(ui) {
            z
        } else {
            i64::from(floor) + i64::from(self.agents[ti].motion.air_height)
        };
        let mut allowance = 0;
        if self.units[ti].kind == KIND_BASE {
            let (w, h) = self
                .footprint(self.units[ti].id)
                .map_or((1, 1), |f| (f.w, f.h));
            tx += (i64::from(w) - 1) * 128;
            ty += (i64::from(h) - 1) * 128;
            allowance = (w as u64 + h as u64) * 64;
        }
        let squared = x
            .abs_diff(tx)
            .saturating_pow(2)
            .saturating_add(y.abs_diff(ty).saturating_pow(2))
            .saturating_add(z.abs_diff(tz).saturating_pow(2));
        (super::range_square(squared), allowance)
    }

    /// Keep moving into range while braking after a running attack. Do not
    /// advance stationary guards or push an attacker inside minimum range.
    pub(super) fn jumpjet_coasts(&self, ui: usize, ti: usize, distance: i32) -> bool {
        let a = &self.agents[ui];
        if a.motion.jet == 0
            || a.motion.pace == 0
            || distance <= 1
            || (a.cooldown == 0 && a.motion.jet_leg.departure.is_none())
        {
            return false;
        }
        let pace = u32::from(a.motion.pace);
        let profile = self.jet_profile(ui);
        let brake = if a.motion.jet_leg.departure.is_some() {
            (u32::from(profile.acceleration) * 3).div_ceil(2).max(1)
        } else {
            u32::from(profile.brake())
        };
        let stop_distance = pace * pace.div_ceil(brake) / 2;
        stop_distance >= 128
            && !super::weapon_below_minimum(self.selected_ballistics_minimum(ui, ti), distance - 1)
    }

    pub(super) fn jumpjet_stride(&mut self, ui: usize, distance: u32, coasting: bool) -> u16 {
        let profile = self.jet_profile(ui);
        let speed = profile.speed.max(1);
        let speed = self.veteran_speed_at(ui).apply_u16(speed).max(1);
        let landing = !profile.balloon_hover
            && !profile.deploy_to_land
            && matches!(self.agents[ui].order, Order::Move { x, y }
                if (x, y) == (self.units[ui].x, self.units[ui].y))
            && self.loco_can_land(ui);
        let motion = &mut self.agents[ui].motion;
        let mut leg = FlightLeg {
            turn: None,
            arrival_yaw: None,
            landing: None,
            departure: motion.jet_leg.departure,
            station: Default::default(),
            remaining: 0,
            velocity: motion.pace,
            cruise: speed,
            braking: (landing || coasting) && motion.pace > 0,
            from_spot: motion.jet_leg.to_spot,
            to_spot: if motion.parked_guard {
                motion.parked_guard = false;
                motion
                    .guard_station
                    .take()
                    .map_or(0, |station| station.spot)
            } else {
                0
            },
        };
        let distance = if leg.from_spot != 0 || leg.to_spot != 0 {
            let dx = i32::from(motion.from_x) - self.units[ui].x;
            let dy = i32::from(motion.from_y) - self.units[ui].y;
            let (x, y, distance) = leg.vector(dx, dy);
            if leg.to_spot != 0 {
                leg.station = station::Approach::new(x, y, motion.air_height, profile);
            }
            distance as u32
        } else {
            distance
        };
        leg.remaining = (distance as u16).saturating_sub(motion.carry);
        if leg.departure.is_some() && leg.velocity == 0 && motion.carry == 0 {
            // Reaching horizontal clearance both starts the first leg and
            // applies its first acceleration. No extra stationary sample.
            leg.velocity = profile.acceleration.max(1).min(speed).min(leg.remaining);
            leg.remaining -= leg.velocity;
        }
        motion.jet_leg = leg;
        if leg.to_spot != 0 {
            // Keep the reservation until translation reports arrival. A
            // turn, climb or change to braking can change the time left.
            motion.carry = 0;
            motion.pace = 0;
            motion.stride = 2;
            return motion.stride;
        }
        // Predict the duration with the same integral as the live samples.
        // Once at cruise the rest of the leg is a single division.
        let mut residual = motion.carry.saturating_sub(distance as u16);
        let mut ticks = 0;
        while leg.remaining != 0 {
            if !leg.braking && leg.velocity == speed {
                let cruise = leg.remaining.div_ceil(speed);
                residual = cruise * speed - leg.remaining;
                ticks += cruise;
                break;
            }
            residual = leg.advance(profile);
            ticks += 1;
        }
        let stopped = leg.braking;
        motion.carry = if stopped { 0 } else { residual };
        motion.pace = if stopped { 0 } else { leg.velocity };
        motion.stride = ticks.max(1);
        motion.stride
    }
}

impl JumpjetProfile {
    fn approach_height(self, height: u32, target: u32) -> u32 {
        if height < target {
            height.saturating_add(self.climb).min(target)
        } else {
            height.saturating_sub(self.climb).max(target)
        }
    }

    fn brake(self) -> u16 {
        self.speed.div_ceil(10).max(1)
    }

    fn braking_ticks(self) -> u16 {
        self.speed.div_ceil(2).div_ceil(self.brake())
    }
}

#[cfg(test)]
mod tests;
