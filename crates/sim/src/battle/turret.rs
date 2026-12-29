//! Independent vehicle / building turret aim and fire gating for [`Battle`].
//! Parent owns `Agent::turret`, aims before `resolve_combat`, turns after, and
//! updates body yaw on cell steps. Callers bind via [`Battle::configure_turret`] /
//! [`Battle::seed_turret`]. Units with fixed weapons aim with the hull.
//!
//! Hull / body turn (`Agent::body`) covers scripted ForceFacing plus ground-drive
//! and non-turret attack facing. Drive holds the cell step until the hull faces
//! the next waypoint (DriveLocomotor TurnTask); attack without a turret gates
//! fire on hull aim. Barrel facing is never force-synced when the hull turns.

use super::{Battle, KIND_BASE, Order};

/// Full circle in 1/32-degree units (360° × 32).
pub(super) const YAW_CIRCLE: u16 = 11_520;
/// Ordinary mobile aim gate: strictly less than 11.25°.
const GATE_NORMAL: u16 = 360;
/// Guided mobile aim gate: strictly less than 45°.
const GATE_GUIDED: u16 = 1_440;
/// Degrees → yaw32.
const YAW_PER_DEG: u16 = 32;
/// Octant → degrees (and yaw32 via `× YAW_PER_DEG`).
const DEG_PER_OCTANT: u16 = 45;

/// Live turret state for one agent. Absent ⇒ no facing gate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Turret {
    /// First installation. Rebinding weapons does not restart the mount.
    installed_at: u32,
    /// Visual assembly selected for the active weapon. Its bearing is
    /// independent of the chassis and survives a passenger change.
    pub model: u16,
    /// Hull facing; only advances on displacement (or seed).
    pub body_yaw32: u16,
    /// Current barrel / turret facing.
    pub yaw32: u16,
    /// Aim target for this tick (body when idle / no valid foe).
    pub desired_yaw32: u16,
    /// Max turn per tick in yaw32; `0` snaps instantly after the fire check.
    pub step32: u16,
    /// Per weapon slot: projectile ROT ≠ 0 ⇒ guided gate.
    pub guided: [bool; 2],
    /// Per weapon slot: omni-fire skips the aim gate.
    pub omni: [bool; 2],
    travel: DriveTurn,
    mount_heading: u16,
    /// None skips motion reporting entirely for mounts without a listener.
    reported_turn: Option<bool>,
    aim: Option<VehicleAim>,
    guard_delay: u16,
    last_fire: u32,
}

/// A vehicle aiming at a contact commits to a turn before tracking a new
/// bearing, even while the hull is travelling. Navigation alone has no lock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct VehicleAim {
    destination: u16,
    sight: Option<u16>,
    rotating: bool,
}

impl Turret {
    /// Sample the travel timer before this step can replace the aim point.
    /// Only the untimed vehicle path uses the remaining angular error.
    pub(super) fn motion_edge(&mut self, stationary: bool) -> Option<bool> {
        let prior = self.reported_turn.as_mut()?;
        let moving = self.travel.remaining != 0
            || (!stationary
                && self.aim.is_none()
                && self.step32 != 0
                && self.yaw32 != self.desired_yaw32);
        if *prior == moving {
            return None;
        }
        *prior = moving;
        Some(moving)
    }

    /// A mount changes direction from its current sample. Rounding to the
    /// display angle first can turn a seven-step arc into an eight-step arc.
    fn track_mount(&mut self, heading: u16) {
        if heading == self.mount_heading {
            return;
        }
        let from = self.travel.sample(self.mount_heading);
        self.travel = DriveTurn::begin(from, heading, self.step32);
        self.mount_heading = heading;
        self.desired_yaw32 = DriveTurn::yaw_from_raw(heading);
        if self.travel.remaining == 0 {
            self.yaw32 = self.desired_yaw32;
        }
    }

    fn track_contact(&mut self, sight: Option<u16>) {
        if let Some(aim) = &mut self.aim {
            aim.sight = sight;
        } else {
            self.travel = DriveTurn::default();
            self.aim = Some(VehicleAim {
                destination: DriveTurn::heading(self.yaw32),
                sight,
                rotating: false,
            });
        }
    }

    fn advance_contact(&mut self, tick: u32, idle: bool) {
        let Some(aim) = &mut self.aim else { return };
        let returning = idle
            && self.travel.remaining == 0
            && tick.saturating_sub(self.last_fire) >= u32::from(self.guard_delay) + 5;
        let next = if returning {
            Some(DriveTurn::heading(self.body_yaw32))
        } else if !idle && !aim.rotating {
            aim.sight
        } else {
            None
        };
        if let Some(raw) = next.filter(|&raw| raw != aim.destination) {
            let from = self.travel.sample(aim.destination);
            self.travel = DriveTurn::begin(from, raw, self.step32);
            aim.destination = raw;
        }
        // The fire check precedes rotation. It reads the latch recorded at
        // the previous check, even when the displayed pose has just arrived.
        // The idle return is requested after that latch has been sampled.
        aim.rotating = !returning && self.travel.remaining != 0;
        self.travel.advance();
        self.desired_yaw32 = DriveTurn::yaw_from_raw(aim.destination);
        self.yaw32 = DriveTurn::yaw_from_raw(self.travel.sample(aim.destination));
    }
}

/// A drive turn samples a fixed arc at integer ticks. Keeping the quotient
/// and the time left avoids accumulating rounding errors in display angles.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct DriveTurn {
    delta_per_tick: i16,
    remaining: u16,
}

impl DriveTurn {
    // The movement circle runs clockwise. Display yaw runs counterclockwise.
    pub(super) fn heading(yaw32: u16) -> u16 {
        (((u32::from(yaw32) * 256 + 22) / 45) as u16).wrapping_neg()
    }

    pub(super) fn begin(from: u16, to: u16, step32: u16) -> Self {
        // The signed half turn takes the negative arc on the movement circle.
        let diff = to.wrapping_sub(from) as i16;
        let rate = ((u32::from(step32.min(127 * 45)) * 256 + 22) / 45) as u16;
        let remaining = diff.unsigned_abs().checked_div(rate).unwrap_or(0);
        let delta_per_tick = i32::from(diff)
            .checked_div(i32::from(remaining))
            .unwrap_or(0) as i16;
        Self {
            delta_per_tick,
            remaining,
        }
    }

    /// A barrel slewing toward a movement destination breaks an exact
    /// half-turn tie clockwise. The independently steered hull turns left.
    fn barrel(from: u16, to: u16, step32: u16) -> Self {
        let mut arc = Self::begin(from, to, step32);
        if to.wrapping_sub(from) == 32768 {
            arc.delta_per_tick = arc.delta_per_tick.wrapping_neg();
        }
        arc
    }

    pub(super) fn advance(&mut self) {
        self.remaining = self.remaining.saturating_sub(1);
    }

    pub(super) fn sample(self, to: u16) -> u16 {
        to.wrapping_sub((self.delta_per_tick as u16).wrapping_mul(self.remaining))
    }

    fn yaw(self, desired: u16) -> u16 {
        Self::yaw_from_raw(self.sample(Self::heading(desired)))
    }

    pub(super) fn yaw_from_raw(raw: u16) -> u16 {
        (((u32::from(raw.wrapping_neg()) * 45 + 128) / 256) % u32::from(YAW_CIRCLE)) as u16
    }
}

/// Hull facing / scripted body turn. Absent ⇒ no body-turn binding (turret hull
/// may still track displacement via [`Turret::body_yaw32`] alone).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct BodyTurn {
    pub yaw32: u16,
    pub desired_yaw32: u16,
    /// Max turn per tick in yaw32 (`ROT × 45`); `0` snaps immediately.
    pub step32: u16,
    /// Active script turn (TurnTask analogue).
    pub turning: bool,
    /// Script actually changed facing; cleared on move / morph / appear.
    pub scripted: bool,
    /// A standing aim or landing pose holds until the next stride or scripted turn.
    aimed: bool,
    drive: DriveTurn,
}

impl BodyTurn {
    fn plan_drive_turn(&mut self, desired: u16) {
        self.drive = DriveTurn::begin(
            DriveTurn::heading(self.yaw32),
            DriveTurn::heading(desired),
            self.step32,
        );
        self.desired_yaw32 = desired;
        self.turning = self.yaw32 != desired;
        self.scripted = false;
    }

    /// An in-place drive pivot retains its destination even while the track
    /// is stopped. Scripted turns and idle weapon aiming have no drive arc.
    pub(super) fn drive_heading(self) -> Option<u16> {
        (self.drive.remaining != 0)
            .then(|| self.drive.sample(DriveTurn::heading(self.desired_yaw32)))
    }
}

/// Stop an in-progress scripted body turn without clearing yaw / scripted overlay.
/// Order loops pass only the agent `body` field (no full `&mut Battle`).
#[inline]
pub(super) fn cancel_body_turning(slot: &mut Option<BodyTurn>) {
    if let Some(body) = slot.as_mut() {
        body.turning = false;
        body.drive = DriveTurn::default();
    }
}

impl Battle {
    /// Bind independent turret turn / gate flags on a living unit.
    /// Does not change HP, weapons, or `Unit` / `UnitSpec`. Default facing is north (0)
    /// until [`Battle::seed_turret`] or a move updates the hull. When a body-turn
    /// binding already recorded a hull yaw, that value seeds the new turret hull
    /// instead of unconditionally forcing north.
    pub fn configure_turret(
        &mut self,
        id: u32,
        step32: u16,
        guided: [bool; 2],
        omni: [bool; 2],
    ) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        match self.agents[i].turret.as_mut() {
            Some(tur) => {
                tur.step32 = step32;
                tur.guided = guided;
                tur.omni = omni;
            }
            None => {
                let hull = self.agents[i].body.map(|b| b.yaw32).unwrap_or(0);
                self.agents[i].turret = Some(Turret {
                    installed_at: self.tick,
                    model: 0,
                    body_yaw32: hull,
                    yaw32: hull,
                    desired_yaw32: hull,
                    step32,
                    guided,
                    omni,
                    travel: DriveTurn::default(),
                    mount_heading: DriveTurn::heading(hull),
                    reported_turn: None,
                    aim: None,
                    guard_delay: 36,
                    last_fire: 0,
                });
            }
        }
        self.agents[i].refresh_gunner_aim();
        true
    }

    /// Subscribe once. Rebinding a weapon while turning preserves the current edge.
    pub fn track_turret_motion(&mut self, id: u32) {
        if let Some(i) = self.index_of(id)
            && let Some(turret) = &mut self.agents[i].turret
        {
            turret.reported_turn.get_or_insert(false);
        }
    }

    /// The post-fire hold shares the guard-area targeting delay.
    pub fn configure_turret_dwell(&mut self, id: u32, guard_area_targeting_delay: u16) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].hp <= 0 {
            return false;
        }
        let Some(tur) = &mut self.agents[ui].turret else {
            return false;
        };
        tur.guard_delay = guard_area_targeting_delay;
        true
    }

    pub(super) fn note_turret_fire(&mut self, ui: usize) {
        if let Some(tur) = &mut self.agents[ui].turret {
            tur.last_fire = self.tick;
        }
        if self.timed_mount(ui) {
            self.agents[ui].scan.fire_at = self.tick.saturating_add(1);
        }
    }

    fn timed_mount(&self, ui: usize) -> bool {
        let agent = &self.agents[ui];
        self.units[ui].kind == KIND_BASE
            && self.guard_aa_ticks.is_some()
            && (agent.turret.is_some()
                || agent
                    .quarters
                    .as_ref()
                    .is_some_and(|q| q.can_fire && q.firing_count != 0))
    }

    fn waiting_for_mount_visit(&self, ui: usize, target: u32) -> bool {
        let scan = &self.agents[ui].scan;
        scan.firing_at_id == target && self.tick < scan.fire_at
    }

    /// The attack mission samples aim and readiness together. Rotation still
    /// advances every step. A successful discharge shortens the next visit.
    pub(super) fn visit_mount(&mut self, ui: usize, target: u32) -> bool {
        if !self.timed_mount(ui) {
            return true;
        }
        if self.waiting_for_mount_visit(ui, target) {
            return false;
        }
        let scan = &mut self.agents[ui].scan;
        scan.firing_at_id = target;
        scan.fire_at = self.tick.saturating_add(2);
        true
    }

    /// Bind hull turn rate on a living unit. Preserves any prior yaw; does not
    /// force north or sync the barrel. `step32` is already-converted `ROT × 45`.
    pub fn configure_body_turn(&mut self, id: u32, step32: u16) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        match self.agents[i].body.as_mut() {
            Some(body) => {
                body.step32 = step32;
            }
            None => {
                let yaw = self.agents[i].turret.map(|t| t.body_yaw32).unwrap_or(0);
                self.agents[i].body = Some(BodyTurn {
                    yaw32: yaw,
                    desired_yaw32: yaw,
                    step32,
                    turning: false,
                    scripted: false,
                    aimed: false,
                    drive: DriveTurn::default(),
                });
            }
        }
        true
    }

    /// The apron faces west. A vehicle delivered on nearby ground faces southwest.
    pub fn orient_free_vehicle(&mut self, id: u32, on_apron: bool) {
        const WEST: u8 = 192;
        const SOUTHWEST: u8 = 160;
        let Some(i) = self.index_of(id) else { return };
        let heading = if on_apron { WEST } else { SOUTHWEST };
        self.set_rolling_heading(i, yaw32_from_raw_facing(heading));
        self.place_turret(id, heading);
    }

    /// Start a ship or throttle-controlled ground drive at its reinforcement heading.
    /// The rolling track and its mounted weapon share the initial bearing.
    pub fn orient_rolling_arrival(&mut self, id: u32, heading: u8) {
        let Some(i) = self.index_of(id) else { return };
        if !self.is_ship_drive(i) || self.units[i].hp <= 0 {
            return;
        }
        self.set_rolling_heading(i, yaw32_from_raw_facing(heading));
        self.place_turret(id, heading);
    }

    /// Tick-0 only: set hull yaw from map facing byte `0..=255`.
    /// Raw is a 256-step clockwise circle (0N/64E/128S/192W); sim yaw32 is CCW, so
    /// `yaw32 = wrapping_neg(raw) × 45`. Does not move the barrel. Requires a prior
    /// [`Battle::configure_body_turn`].
    pub fn seed_body_yaw(&mut self, id: u32, raw: u8) -> bool {
        if self.tick != 0 {
            return false;
        }
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        let yaw = yaw32_from_raw_facing(raw);
        if self.airfield.seed_yaw(id, yaw) {
            return true;
        }
        {
            let Some(body) = self.agents[i].body.as_mut() else {
                return false;
            };
            body.yaw32 = yaw;
            body.desired_yaw32 = yaw;
            body.turning = false;
            body.drive = DriveTurn::default();
            body.scripted = false;
        }
        if let Some(tur) = self.agents[i].turret.as_mut() {
            tur.body_yaw32 = yaw;
        }
        true
    }

    /// Initial pose at a door, in either campaign or skirmish. A completed step
    /// returns control to the walking animation, as for a scripted facing.
    pub fn face_exiting_infantry(&mut self, id: u32, dx: i32, dy: i32) {
        let Some(i) = self.index_of(id) else { return };
        if self.units[i].kind != super::KIND_INFANTRY || self.units[i].hp <= 0 || (dx, dy) == (0, 0)
        {
            return;
        }
        let yaw = yaw32_from_delta(dx, dy);
        if let Some(body) = self.agents[i].body.as_mut() {
            body.yaw32 = yaw;
            body.desired_yaw32 = yaw;
            body.turning = false;
            body.drive = DriveTurn::default();
            body.scripted = true;
            self.sync_turret_hull(i, yaw);
        }
    }

    /// Explicit hull facing for presentation until movement takes over.
    pub fn scripted_body_yaw32(&self, id: u32) -> Option<u16> {
        let i = self.index_of(id)?;
        let body = self.agents.get(i)?.body?;
        if body.scripted {
            Some(body.yaw32)
        } else {
            None
        }
    }

    /// Walkers normally face their displacement. A flight infantryman can
    /// already be tracking a target on the ground and keeps that facing
    /// between the last firing cel and the beginning of lift.
    pub fn infantry_body_yaw32(&self, id: u32) -> Option<u16> {
        let i = self.index_of(id)?;
        let a = &self.agents[i];
        if self.units[i].kind != super::KIND_INFANTRY {
            return None;
        }
        if a.motion.jet != 0
            && (a.motion.air_height != 0
                || matches!(a.order, Order::Guard { .. } | Order::Attack { .. }))
        {
            return self.body_yaw32(id);
        }
        a.body
            .filter(|body| body.scripted || body.aimed)
            .map(|body| body.yaw32)
    }

    /// True when the unit has no active scripted body turn (missing / idle).
    pub fn body_turn_idle(&self, id: u32) -> bool {
        match self.index_of(id).and_then(|i| self.agents.get(i)?.body) {
            Some(body) => !body.turning,
            None => true,
        }
    }

    /// Campaign ForceFacing: map octant (low 3 bits, clockwise) → sim yaw32
    /// (counter-clockwise, 0 north). `step32 == 0` snaps; positive steps use
    /// [`turn_toward`]. Does not force-sync the barrel.
    pub fn script_force_facing(&mut self, side: u8, ids: &[u32], facing: i32) {
        if !self.campaign || self.winner.is_some() {
            return;
        }
        self.turn_hulls(side, ids, facing);
    }

    /// A vehicle at a berth still turns with its drive. Repeated enter
    /// visits must not restart the same timed turn.
    pub fn face_worker(&mut self, side: u8, id: u32, facing: i32) {
        if self.winner.is_some() {
            return;
        }
        let Some(i) = self.index_of(id) else { return };
        if !self.agents[i].worker || self.units[i].side != side || self.units[i].hp <= 0 {
            return;
        }
        let Some(body) = self.agents[i].body else {
            return;
        };
        if !self.is_ground_drive(i) {
            self.turn_hulls(side, &[id], facing);
            return;
        }
        let desired = yaw32_from_facing_octant(facing);
        if body.drive.remaining != 0 && body.desired_yaw32 == desired {
            return;
        }
        self.begin_drive_turn(i, desired, false);
    }

    fn turn_hulls(&mut self, side: u8, ids: &[u32], facing: i32) {
        let desired = yaw32_from_facing_octant(facing);
        for &id in ids {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            if self.units[i].side != side || self.units[i].hp <= 0 {
                continue;
            }
            if self.agents[i].body.is_none() {
                let yaw = self.agents[i].turret.map(|t| t.body_yaw32).unwrap_or(0);
                self.agents[i].body = Some(BodyTurn {
                    yaw32: yaw,
                    desired_yaw32: yaw,
                    step32: 0,
                    turning: false,
                    scripted: false,
                    aimed: false,
                    drive: DriveTurn::default(),
                });
            }
            let (step32, yaw_now) = match self.agents[i].body {
                Some(b) => (b.step32, b.yaw32),
                None => continue,
            };
            let mut sync_hull = None;
            if let Some(body) = self.agents[i].body.as_mut() {
                body.drive = DriveTurn::default();
                body.desired_yaw32 = desired;
                if step32 == 0 {
                    if yaw_now != desired {
                        body.yaw32 = desired;
                        body.scripted = true;
                        sync_hull = Some(desired);
                    }
                    body.turning = false;
                } else if yaw_now == desired {
                    // Already facing: TurnTask completes on the first check.
                    body.turning = false;
                } else {
                    body.turning = true;
                    body.scripted = true;
                }
            }
            if let Some(yaw) = sync_hull {
                self.sync_turret_hull(i, yaw);
            }
        }
    }

    /// Tick-0 only: set hull and turret from map facing byte `0..=255`.
    /// That byte is a 256-step clockwise circle (not degrees, not octants); sim yaw32
    /// is CCW so `yaw32 = wrapping_neg(raw) × 45` (0N/64E/128S/192W).
    /// Requires a prior [`Battle::configure_turret`].
    pub fn seed_turret(&mut self, id: u32, raw: u8) -> bool {
        if self.tick != 0 {
            return false;
        }
        self.place_turret(id, raw)
    }

    fn place_turret(&mut self, id: u32, raw: u8) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        let Some(tur) = self.agents[i].turret.as_mut() else {
            return false;
        };
        let yaw = yaw32_from_raw_facing(raw);
        tur.body_yaw32 = yaw;
        tur.yaw32 = yaw;
        tur.desired_yaw32 = yaw;
        tur.travel = DriveTurn::default();
        tur.mount_heading = DriveTurn::heading(yaw);
        tur.aim = None;
        true
    }

    /// Absolute turret facing in yaw32 (`0` north; west/south/east = `90°/180°/270° × 32`).
    pub fn turret_yaw32(&self, id: u32) -> Option<u16> {
        let i = self.index_of(id)?;
        self.agents.get(i)?.turret.map(|t| t.yaw32)
    }

    /// One snapshot for rendering a vehicle turret independently of its hull.
    pub fn vehicle_mount(&self, id: u32) -> Option<(u16, u16)> {
        let turret = self.agents.get(self.index_of(id)?)?.turret?;
        Some((turret.yaw32, turret.model))
    }

    /// Yaw and elapsed simulation steps since the mount was installed.
    pub fn turret_pose(&self, id: u32) -> Option<(u16, u32)> {
        let i = self.index_of(id)?;
        let turret = self.agents.get(i)?.turret?;
        let age = self
            .rotary_frame_at(i)
            .unwrap_or_else(|| self.tick.saturating_sub(turret.installed_at));
        Some((turret.yaw32, age))
    }

    /// Absolute hull facing in yaw32 when a body-turn binding is present.
    pub fn body_yaw32(&self, id: u32) -> Option<u16> {
        self.body_yaw_at(self.index_of(id)?)
    }

    /// A stationary pivot is visited at the start of a turn and painted
    /// at its end. Sample the arc without consuming the next movement visit.
    /// A rolling bend already advances with the stride.
    pub fn render_body_yaw32(&self, id: u32) -> Option<u16> {
        let i = self.index_of(id)?;
        let agent = &self.agents[i];
        if let Some(body) = agent.body
            && body.turning
            && body.drive.remaining != 0
            && !body.scripted
            && agent.move_cooldown == 0
            && self.is_ground_drive(i)
        {
            let mut arc = body.drive;
            arc.advance();
            return Some(arc.yaw(body.desired_yaw32));
        }
        self.body_yaw_at(i)
    }

    fn body_yaw_at(&self, i: usize) -> Option<u16> {
        let agent = &self.agents[i];
        if agent.mobility == super::MOBILITY_FLY
            && let Some(yaw) = self.airfield.yaw(self.units[i].id)
        {
            return Some(yaw);
        }
        if self.units[i].kind == super::KIND_INFANTRY
            && agent.motion.jet != 0
            && !agent.body.is_some_and(|b| b.scripted && b.turning)
        {
            // A hovering gunner can strafe sideways. Sample the target from
            // the current position without steering the flight or fire gate.
            let contact = match agent.order {
                Order::Attack { target } | Order::Guard { target } => Some(target),
                _ => self.arrival_fire_target(i),
            };
            if let Some(target) = contact
                && self.units[i].hp > 0
                && let Some(ti) = self.index_of(target)
                && self.units[ti].hp > 0
            {
                let offset = self.jumpjet_samples(i).map_or((0, 0), |pair| pair[0]);
                if let Some(raw) = self.target_bearing_from(i, ti, offset) {
                    return Some(DriveTurn::yaw_from_raw(raw));
                }
            }
            if agent.motion.air_height != 0
                && let Some(heading) = agent.motion.jet_leg.station_heading()
            {
                return Some(heading.yaw());
            }
        }
        agent.body.map(|b| b.yaw32)
    }

    /// Keep a physical turn when replacing the destination. A scripted
    /// facing or standing attack aim yields to a new movement order.
    pub(super) fn accept_move_facing(&mut self, ui: usize) {
        if matches!(self.agents[ui].order, Order::Unfold { .. }) {
            cancel_body_turning(&mut self.agents[ui].body);
        }
        if let Some(body) = self.agents[ui].body.as_mut()
            && body.drive.remaining == 0
        {
            body.turning = false;
            body.scripted = false;
        }
    }

    /// Advance once before choosing the next cell. No new path search or
    /// change of turn destination is needed while the chassis is turning.
    pub(super) fn waiting_for_drive_turn(&mut self, ui: usize) -> bool {
        let Some(body) = self.agents[ui].body.as_mut() else {
            return false;
        };
        if body.drive.remaining == 0 {
            return false;
        }
        body.drive.remaining -= 1;
        body.yaw32 = body.drive.yaw(body.desired_yaw32);
        body.turning = body.drive.remaining != 0;
        let (yaw, pending) = (body.yaw32, body.turning);
        self.sync_turret_hull(ui, yaw);
        pending
    }

    fn begin_drive_turn(&mut self, ui: usize, desired: u16, rolling: bool) {
        let Some(body) = self.agents[ui].body.as_mut() else {
            return;
        };
        body.plan_drive_turn(desired);
        // On a track boundary this tick already covers the terminal sample.
        // From rest the first sample is at elapsed time zero.
        if rolling {
            body.drive.advance();
        }
        body.yaw32 = body.drive.yaw(desired);
        body.turning = body.drive.remaining != 0;
        let yaw = body.yaw32;
        self.sync_turret_hull(ui, yaw);
    }

    /// Turn a parked hull with its own turn rate. Returns at once.
    pub(super) fn turn_parked_hull(&mut self, ui: usize, yaw: u16) {
        if self.is_ground_drive(ui) {
            if self.agents[ui].body.is_some_and(|body| body.yaw32 != yaw) {
                self.begin_drive_turn(ui, yaw, false);
            }
            return;
        }
        let Some(body) = self.agents[ui].body.as_mut() else {
            return;
        };
        if body.step32 == 0 {
            self.set_rolling_heading(ui, yaw);
            return;
        }
        body.desired_yaw32 = yaw;
        body.turning = body.yaw32 != yaw;
        body.scripted |= body.turning;
    }

    /// The destination structure supplies the required hull orientation.
    /// Use the same signed arc and whole-tick timing as a stationary pivot.
    pub(super) fn face_for_unfold(&mut self, ui: usize, facing: u8) -> bool {
        let desired = yaw32_from_facing_octant(i32::from(facing));
        let Some(body) = self.agents[ui].body else {
            return true;
        };
        if body.drive.remaining == 0 && body.yaw32 != desired {
            self.begin_drive_turn(ui, desired, false);
        }
        self.agents[ui]
            .body
            .is_some_and(|b| b.yaw32 == desired && !b.turning)
    }

    /// A fresh drive turn uses this tick for facing, even for a sub-tick
    /// angle. The first aligned check can then admit the vehicle.
    pub(super) fn prepare_drive_step(&mut self, ui: usize, dx: i32, dy: i32) -> bool {
        // A fixed ground track already paid for its terminal point. A
        // stationary pivot starts at elapsed zero, just as it does at rest.
        let rolling = self.agents[ui].motion.pace > 0 && !self.fixed_ground_drive(ui);
        if !self.drive_facing_blocks(ui, dx, dy) {
            return true;
        }
        let (step32, scripted_turn) = match self.agents[ui].body {
            Some(b) => (b.step32, b.scripted && b.turning),
            None => return true,
        };
        // ForceFacing owns desired — hold the step, do not retarget the hull.
        if scripted_turn {
            return false;
        }
        let desired = yaw32_from_delta(dx, dy);
        if self.is_ground_drive(ui) || self.is_ship_drive(ui) {
            self.begin_drive_turn(ui, desired, rolling);
            return false;
        }
        if step32 == 0 {
            if let Some(body) = self.agents[ui].body.as_mut() {
                body.yaw32 = desired;
                body.desired_yaw32 = desired;
                body.turning = false;
            }
            self.sync_turret_hull(ui, desired);
            return true;
        }
        if let Some(body) = self.agents[ui].body.as_mut() {
            body.desired_yaw32 = desired;
            body.turning = true;
        }
        false
    }

    /// Set desired facing from Attack/Guard target, or return to hull when idle / invalid.
    fn turret_target_delta(&self, ui: usize, ti: usize) -> (i32, i32) {
        let from = &self.units[ui];
        let to = &self.units[ti];
        let (dx, dy) = (to.x - from.x, to.y - from.y);
        if from.kind != KIND_BASE {
            return (dx, dy);
        }
        // Work in half cells so even foundations retain their true center.
        let (w, h) = self.footprint(from.id).map_or((1, 1), |f| (f.w, f.h));
        let (tw, th) = if to.kind == KIND_BASE {
            self.footprint(to.id).map_or((1, 1), |f| (f.w, f.h))
        } else {
            (1, 1)
        };
        (2 * dx + tw - w, 2 * dy + th - h)
    }

    fn building_aim(&self, ui: usize, ti: usize) -> Option<u16> {
        let center = self.turret_target_delta(ui, ti);
        let offset = self
            .drive_offsets_256(self.units[ti].id)
            .map_or((0, 0), |samples| samples[0]);
        // Both sockets share the same fixed pivot, even for towers whose
        // primary or secondary slot is empty.
        let slots = &self.agents[ui].ballistics;
        let mount = if slots[0].mount.building {
            slots[0].mount
        } else {
            slots[1].mount
        };
        stationary_bearing(center, offset, mount.aim_offset())
    }

    fn building_cell_aim(&self, ui: usize, x: i32, y: i32) -> Option<u16> {
        let u = self.units[ui];
        let (w, h) = self.footprint(u.id).map_or((1, 1), |f| (f.w, f.h));
        let slots = &self.agents[ui].ballistics;
        let mount = if slots[0].mount.building {
            slots[0].mount
        } else {
            slots[1].mount
        };
        let center = (2 * (x - u.x) + 1 - w, 2 * (y - u.y) + 1 - h);
        stationary_bearing(center, (0, 0), mount.aim_offset())
    }

    /// A turret and a fixed building's primary facing use the same aim
    /// pivot and ROT clock. The latter must not install a visible turret.
    fn aim_fixed_building(&mut self, ui: usize) {
        // A ready fixed gun fires directly. Its first rearm visit sets
        // the desired facing, so the first spray samples the original yaw.
        if self.agents[ui].cooldown == 0 && !self.projectiles.fire_linked(self.units[ui].id) {
            return;
        }
        let heading = match self.weapon_order(ui) {
            Order::Attack { target } | Order::Guard { target } => self
                .index_of(target)
                .filter(|&ti| self.units[ti].hp > 0)
                .and_then(|ti| self.building_aim(ui, ti)),
            Order::AttackGround { x, y, .. } => self.building_cell_aim(ui, x, y),
            _ => None,
        };
        let Some(heading) = heading else { return };
        let Some(body) = &mut self.agents[ui].body else {
            return;
        };
        let desired = DriveTurn::yaw_from_raw(heading);
        // Reissuing the same order can have cancelled the active turn
        // without changing the desired bearing. Resume from this heading.
        if desired == body.desired_yaw32 && (body.turning || body.yaw32 == desired) {
            return;
        }
        body.drive = DriveTurn::begin(DriveTurn::heading(body.yaw32), heading, body.step32);
        body.desired_yaw32 = desired;
        body.turning = body.drive.remaining != 0;
        if !body.turning {
            body.yaw32 = desired;
        }
    }

    /// A fixed muzzle is projected along the object-to-target bearing.
    /// The independent turning clock steers the outgoing stream instead.
    pub(super) fn fixed_socket_yaw(&self, ui: usize, target: [i32; 3]) -> u16 {
        let [x, y, _] = self.object_center_256(ui);
        let east = i64::from(target[0]) - i64::from(x);
        let north = i64::from(y) - i64::from(target[1]);
        DriveTurn::yaw_from_raw(super::projectiles::mount_bearing(north, east) as u16)
    }

    pub(super) fn stamp_stream_mount(&self, ui: usize, stamp: &mut super::SyncStamp) {
        let agent = &self.agents[ui];
        let (yaw, desired, rate, arc) = if self.units[ui].kind == KIND_BASE
            && let Some(t) = agent.turret
        {
            stamp.word(2);
            stamp.word(u32::from(t.mount_heading));
            (t.yaw32, t.desired_yaw32, t.step32, t.travel)
        } else if let Some(b) = agent.body {
            stamp.word(1);
            stamp.word(u32::from(b.turning) | (u32::from(b.scripted) << 1));
            (b.yaw32, b.desired_yaw32, b.step32, b.drive)
        } else {
            stamp.word(0);
            return;
        };
        stamp.word(u32::from(yaw) | (u32::from(desired) << 16));
        stamp.word(u32::from(rate) | (u32::from(arc.remaining) << 16));
        stamp.word(u32::from(arc.delta_per_tick as u16));
    }

    pub(super) fn stream_sweep_yaw(&self, ui: usize) -> Option<u16> {
        let agent = &self.agents[ui];
        if self.units[ui].kind == KIND_BASE
            && let Some(turret) = agent.turret
        {
            return (turret.travel.remaining != 0).then_some(turret.yaw32);
        }
        agent
            .body
            .filter(|body| body.turning)
            .map(|body| body.yaw32)
    }

    /// A rolling hull may already have reserved the next cell. Use the
    /// physical firing position and keep the full angle through the slew.
    fn vehicle_bearing(&self, ui: usize, tx: i32, ty: i32) -> Option<u16> {
        let [x, y, _] = self.surface_position_at(ui).0;
        let (dx, dy) = (i64::from(tx) - i64::from(x), i64::from(ty) - i64::from(y));
        (dx != 0 || dy != 0).then(|| super::projectiles::mount_bearing(-dy, dx) as u16)
    }

    fn contact_bearing(&self, ui: usize, ti: usize) -> Option<u16> {
        let [mut x, mut y, _] = self.fire_target_position(ui, ti);
        if self.units[ti].kind == KIND_BASE
            && let Some(f) = self.footprint(self.units[ti].id)
        {
            x += (f.w - 1) * 128;
            y += (f.h - 1) * 128;
        }
        self.vehicle_bearing(ui, x, y)
    }

    pub(super) fn target_bearing_from(
        &self,
        ui: usize,
        ti: usize,
        offset: (i16, i16),
    ) -> Option<u16> {
        let from = self.units[ui];
        let to = self.units[ti];
        let (ox, oy) = if to.kind == KIND_BASE {
            self.footprint(to.id).map_or((0, 0), |f| {
                ((i64::from(f.w) - 1) * 128, (i64::from(f.h) - 1) * 128)
            })
        } else {
            self.drive_offsets_256(to.id).map_or((0, 0), |samples| {
                (i64::from(samples[0].0), i64::from(samples[0].1))
            })
        };
        let dx = i64::from(to.x - from.x) * 256 + ox - i64::from(offset.0);
        let dy = i64::from(to.y - from.y) * 256 + oy - i64::from(offset.1);
        (dx != 0 || dy != 0).then(|| super::projectiles::mount_bearing(-dy, dx) as u16)
    }

    /// Runs once per tick before combat so the fire gate sees pre-turn facing.
    /// Hull-only (no turret) units in range also start a body turn toward the target.
    pub(super) fn aim_turrets(&mut self) {
        self.aim_weapons_in(0..self.units.len());
    }

    pub(super) fn aim_weapons_in(&mut self, actors: core::ops::Range<usize>) {
        for ui in actors {
            if self.units[ui].hp <= 0 || self.agents[ui].scan.visited_release {
                continue;
            }
            if let Some(turret) = self.agents[ui].turret {
                let drive = self.is_ground_drive(ui);
                let parked = drive
                    && self.agents[ui].move_cooldown == 0
                    && !matches!(self.agents[ui].order, Order::Move { .. });
                // A stationary mount keeps its last aim when the order ends.
                // Only mobile turrets have a chassis to realign to.
                let rest = if self.units[ui].kind == KIND_BASE {
                    None
                } else {
                    Some(turret.body_yaw32)
                };
                let next = match self.weapon_order(ui) {
                    Order::Attack { target }
                    | Order::Guard { target }
                    | Order::Repair { target } => match self.index_of(target) {
                        Some(ti)
                            if self.units[ti].hp > 0
                                && if self.mending(ui) {
                                    self.repair_weapon(ui, ti).is_some()
                                } else {
                                    self.combat_may_target(ui, ti) || self.directed_fire(ui, ti)
                                } =>
                        {
                            if self.units[ui].kind == KIND_BASE {
                                if (!self.timed_mount(ui)
                                    || !self.waiting_for_mount_visit(ui, target))
                                    && let Some(raw) = self.building_aim(ui, ti)
                                    && let Some(tur) = &mut self.agents[ui].turret
                                {
                                    tur.track_mount(raw);
                                }
                                continue;
                            } else if drive {
                                let omni = turret.omni;
                                let free = omni.contains(&true)
                                    && self
                                        .tracked_weapon(ui, ti)
                                        .is_some_and(|(slot, _)| omni[usize::from(slot.min(1))]);
                                let sight = if free {
                                    None
                                } else {
                                    self.contact_bearing(ui, ti)
                                };
                                if let Some(tur) = &mut self.agents[ui].turret {
                                    tur.track_contact(sight);
                                }
                                continue;
                            } else {
                                let (dx, dy) = self.turret_target_delta(ui, ti);
                                (dx != 0 || dy != 0).then(|| yaw32_from_delta(dx, dy))
                            }
                        }
                        _ => rest,
                    },
                    Order::AttackGround { x, y, .. } => {
                        let u = self.units[ui];
                        let (dx, dy) = (x - u.x, y - u.y);
                        if u.kind == KIND_BASE {
                            if let Some(raw) = self.building_cell_aim(ui, x, y)
                                && let Some(tur) = &mut self.agents[ui].turret
                            {
                                tur.track_mount(raw);
                            }
                            continue;
                        }
                        if drive {
                            let sight = self
                                .ground_weapon(ui, x, y)
                                .filter(|(slot, _)| !turret.omni[usize::from(*slot)])
                                .and_then(|_| self.vehicle_bearing(ui, x * 256, y * 256));
                            if let Some(tur) = &mut self.agents[ui].turret {
                                tur.track_contact(sight);
                            }
                            continue;
                        }
                        (dx != 0 || dy != 0).then(|| yaw32_from_delta(dx, dy))
                    }
                    Order::Move { x, y } if drive => {
                        // The turret follows a new move target immediately, even
                        // while the chassis must finish the committed track.
                        let unit = &self.units[ui];
                        let delta = (x - unit.x, y - unit.y);
                        if delta == (0, 0) {
                            rest
                        } else {
                            Some(yaw32_from_delta(delta.0, delta.1))
                        }
                    }
                    Order::Idle | Order::AreaUnload | Order::Move { .. } | Order::Unfold { .. } => {
                        rest
                    }
                };
                if let (Some(yaw), Some(tur)) = (next, self.agents[ui].turret.as_mut()) {
                    if tur.aim.is_some() {
                        if parked {
                            tur.track_contact(None);
                            continue;
                        }
                        tur.aim = None;
                        tur.travel = DriveTurn::default();
                    }
                    if tur.desired_yaw32 != yaw {
                        tur.travel = DriveTurn::default();
                        tur.desired_yaw32 = yaw;
                    }
                }
                continue;
            }
            // No turret: hull faces the target only while standing in weapon range
            // (chase / drive still own waypoint facing via prepare_drive_step).
            // Scripted ForceFacing TurnTask owns desired yaw until it completes —
            // do not hijack across north / half-circle with attack aim.
            let Some(body) = self.agents[ui].body else {
                continue;
            };
            if self.units[ui].kind == KIND_BASE && !body.scripted {
                self.aim_fixed_building(ui);
                continue;
            }
            // A fixed naval mount follows a moving contact during an in-place
            // turn. An active crossing or script still owns the hull.
            let vessel =
                self.agents[ui].mobility == super::MOBILITY_WATER && self.is_ship_drive(ui);
            if (body.scripted && body.turning)
                || (!vessel && body.drive.remaining != 0)
                || (vessel && self.agents[ui].motion.sail.underway())
            {
                continue;
            }
            let arrival = self.arrival_fire_target(ui);
            let guns = &self.agents[ui].ballistics;
            let (x, y, target_index, launcher) =
                if let Order::AttackGround { x, y, .. } = self.agents[ui].order {
                    if !self.in_ground_range(ui, x, y) {
                        continue;
                    }
                    let gun = self
                        .ground_weapon(ui, x, y)
                        .map(|(slot, _)| &guns[usize::from(slot)]);
                    if gun.is_some_and(|gun| gun.omni_fire) {
                        continue;
                    }
                    (x, y, None, gun.filter(|gun| self.hull_launch(ui, gun)))
                } else {
                    let target = match self.agents[ui].order {
                        Order::Attack { target }
                        | Order::Guard { target }
                        | Order::Repair { target } => target,
                        Order::Move { .. } => {
                            let Some(id) = arrival else { continue };
                            id
                        }
                        _ => continue,
                    };
                    let Some(ti) = self.index_of(target) else {
                        continue;
                    };
                    if !self.units[ti].has_combat_position() {
                        continue;
                    }
                    let gun = if guns
                        .iter()
                        .any(|gun| gun.omni_fire || self.hull_launch(ui, gun))
                    {
                        self.tracked_weapon(ui, ti)
                            .map(|(slot, _)| &guns[usize::from(slot)])
                    } else {
                        None
                    };
                    if gun.is_some_and(|gun| gun.omni_fire) {
                        continue;
                    }
                    let contact = matches!(self.agents[ui].order, Order::Attack { .. })
                        && self.charge_weapon_vs(ui, ti);
                    if !contact
                        && !self.mending(ui)
                        && !self.combat_may_target(ui, ti)
                        && !self.directed_fire(ui, ti)
                    {
                        continue;
                    }
                    let dist = super::chebyshev(
                        self.units[ui].x,
                        self.units[ui].y,
                        self.units[ti].x,
                        self.units[ti].y,
                    );
                    // A sapper at the footprint edge can be several cells from the anchor.
                    let in_reach = if contact {
                        self.ivan_in_range(ui, ti)
                    } else if self.mending(ui) {
                        self.mends_from_here(ui, ti)
                    } else {
                        self.in_attack_range(ui, ti, dist)
                    };
                    if !in_reach {
                        continue;
                    }
                    (
                        self.units[ti].x,
                        self.units[ti].y,
                        Some(ti),
                        gun.filter(|gun| self.hull_launch(ui, gun)),
                    )
                };
            if vessel || launcher.is_some() {
                // The drive owns a jumping vehicle's heading until it
                // finishes the crossing. The fire gate can still release
                // a jump inside the current arc while the hull is moving.
                let jumping = launcher.is_some_and(|gun| gun.limbo_launch);
                if jumping && (self.agents[ui].move_cooldown != 0 || self.approach_waiting(ui)) {
                    continue;
                }
                if launcher.is_some_and(|gun| gun.rocket.is_some())
                    && !vessel
                    && self.rail_reloading(self.units[ui].id)
                {
                    continue;
                }
                let Some(heading) = self.hull_bearing(ui, target_index, x, y, launcher.is_some())
                else {
                    continue;
                };
                // Launch from the actual hull bearing. A contact already
                // inside the firing arc needs no new turn.
                if body.drive.remaining == 0
                    && launcher.is_some_and(|gun| {
                        within_fire_arc(DriveTurn::heading(body.yaw32), heading, gun.turn != 0)
                    })
                {
                    continue;
                }
                let desired = DriveTurn::yaw_from_raw(heading);
                if (body.drive.remaining == 0 && body.yaw32 != desired)
                    || (body.drive.remaining != 0 && body.desired_yaw32 != desired)
                {
                    if jumping {
                        // The jump tests the incoming bearing. Even a pivot
                        // shorter than one drive step takes effect after fire.
                        if let Some(hull) = &mut self.agents[ui].body {
                            hull.plan_drive_turn(desired);
                        }
                    } else {
                        self.begin_drive_turn(ui, desired, false);
                    }
                }
                continue;
            }
            let dx = x - self.units[ui].x;
            let dy = y - self.units[ui].y;
            if dx == 0 && dy == 0 {
                continue;
            }
            let desired = yaw32_from_delta(dx, dy);
            if self.units[ui].kind == super::KIND_INFANTRY
                && self.agents[ui].motion.jet == 0
                && let Some(hull) = self.agents[ui].body.as_mut()
            {
                hull.aimed = true;
            }
            let step32 = body.step32;
            let yaw_now = body.yaw32;
            if yaw_now == desired {
                if let Some(b) = self.agents[ui].body.as_mut() {
                    b.desired_yaw32 = desired;
                }
                continue;
            }
            // A foot soldier starts the ground firing sequence facing its
            // target. JumpjetTurnRate applies to the airborne body.
            let grounded = self.units[ui].kind == super::KIND_INFANTRY
                && self.agents[ui].motion.jet != 0
                && self.agents[ui].motion.air_height == 0;
            // The firing action faces its own contact. The approach keeps
            // steering independently toward the reserved subcell.
            if step32 == 0 || grounded || arrival.is_some() {
                if let Some(b) = self.agents[ui].body.as_mut() {
                    b.yaw32 = desired;
                    b.desired_yaw32 = desired;
                    b.turning = false;
                }
            } else if let Some(b) = self.agents[ui].body.as_mut() {
                b.desired_yaw32 = desired;
                b.turning = true;
            }
        }
    }

    /// One shortest-arc turret step after the fire check, then one body-turn step
    /// (TurnTask / FacingUtil) on the same living unit. Body runs even without a
    /// turret; unbound / idle units take only the `turning` gate (no yaw math).
    /// Body completes only on a later check once already facing — arrival tick
    /// stays `turning`.
    pub(super) fn turn_turrets(&mut self) {
        for ui in 0..self.units.len() {
            if self.units[ui].hp <= 0 {
                continue;
            }
            let travel =
                matches!(self.agents[ui].order, Order::Move { .. }) && self.is_ground_drive(ui);
            let stationary = self.units[ui].kind == KIND_BASE;
            let idle = matches!(self.weapon_order(ui), Order::Idle);
            if let Some(tur) = self.agents[ui].turret.as_mut() {
                if tur.aim.is_some() {
                    tur.advance_contact(self.tick, idle);
                } else if stationary {
                    tur.travel.advance();
                    tur.yaw32 = DriveTurn::yaw_from_raw(tur.travel.sample(tur.mount_heading));
                } else if travel && tur.yaw32 != tur.desired_yaw32 {
                    if tur.travel.remaining == 0 {
                        tur.travel = DriveTurn::barrel(
                            DriveTurn::heading(tur.yaw32),
                            DriveTurn::heading(tur.desired_yaw32),
                            tur.step32,
                        );
                    } else {
                        tur.travel.advance();
                    }
                    tur.yaw32 = tur.travel.yaw(tur.desired_yaw32);
                } else {
                    tur.travel = DriveTurn::default();
                    tur.yaw32 = turn_toward(tur.yaw32, tur.desired_yaw32, tur.step32);
                }
            }
            let Some(body) = self.agents[ui].body else {
                continue;
            };
            if stationary && body.drive.remaining != 0 {
                if let Some(body) = &mut self.agents[ui].body {
                    body.drive.advance();
                    body.yaw32 = body.drive.yaw(body.desired_yaw32);
                    body.turning = body.drive.remaining != 0;
                }
                continue;
            }
            if !body.turning || body.drive.remaining != 0 {
                continue;
            }
            if body.yaw32 == body.desired_yaw32 {
                if let Some(b) = self.agents[ui].body.as_mut() {
                    b.turning = false;
                }
                continue;
            }
            let next = turn_toward(body.yaw32, body.desired_yaw32, body.step32);
            if let Some(b) = self.agents[ui].body.as_mut() {
                b.yaw32 = next;
            }
            self.sync_turret_hull(ui, next);
        }
    }

    pub(super) fn set_rolling_heading(&mut self, ui: usize, yaw: u16) {
        if let Some(body) = self.agents[ui].body.as_mut() {
            body.yaw32 = yaw;
            body.desired_yaw32 = yaw;
            body.turning = false;
            body.scripted = false;
            body.aimed = false;
            body.drive = DriveTurn::default();
        }
        self.sync_turret_hull(ui, yaw);
    }

    /// A landing has no stride from which to recover the inherited heading.
    /// Keep it visible at rest until movement or a new aim takes over.
    pub(super) fn set_landed_heading(&mut self, ui: usize, yaw: u16) {
        self.set_rolling_heading(ui, yaw);
        if self.units[ui].kind == super::KIND_INFANTRY
            && let Some(body) = self.agents[ui].body.as_mut()
        {
            body.aimed = true;
        }
    }

    /// Update hull facing after a successful cell step (`dx`,`dy` of that step).
    pub(super) fn note_turret_body_step(&mut self, ui: usize, dx: i32, dy: i32) {
        if dx == 0 && dy == 0 {
            return;
        }
        if self.agents[ui].motion.track.bending() {
            return;
        }
        let yaw = yaw32_from_delta(dx, dy);
        if self.is_ground_drive(ui) && self.agents[ui].body.is_some_and(|body| body.yaw32 != yaw) {
            // A rolling bend admitted by the drive advances alongside the stride.
            self.begin_drive_turn(ui, yaw, true);
            return;
        }
        self.set_rolling_heading(ui, yaw);
    }

    /// Clear scripted body overlay (move / morph).
    /// TODO(compat): factory-exit / reinforce "appear" should also clear when that
    /// delivery path owns the same living agent; new spawns already start with
    /// `body: None`.
    pub(super) fn clear_scripted_body(&mut self, ui: usize) {
        if let Some(body) = self.agents[ui].body.as_mut() {
            body.scripted = false;
            body.aimed = false;
            body.turning = false;
            body.drive = DriveTurn::default();
        }
    }

    /// Write hull yaw into the turret body slot only — never the barrel.
    fn sync_turret_hull(&mut self, ui: usize, yaw: u16) {
        if let Some(tur) = self.agents[ui].turret.as_mut() {
            tur.body_yaw32 = yaw;
        }
    }

    /// Fire-aim gate for a selected engage pair. No turret / omni ⇒ allow.
    /// Building mounts use a wrapped bearing independent of projectile steering.
    pub(super) fn turret_may_fire(&self, ui: usize, ti: usize) -> bool {
        self.agents[ui].turret.is_none()
            || self
                .tracked_weapon(ui, ti)
                .is_none_or(|(slot, _)| self.turret_slot_ready(ui, slot))
    }

    pub(super) fn turret_slot_ready(&self, ui: usize, slot: u8) -> bool {
        let Some(tur) = self.agents[ui].turret else {
            return true;
        };
        let slot = usize::from(slot.min(1));
        if let Some(aim) = tur.aim {
            let guided = tur.guided[slot];
            if aim.rotating && !guided && !self.bursting(ui) {
                return false;
            }
            if tur.omni[slot] {
                return true;
            }
            let current = tur.travel.sample(aim.destination);
            return within_fire_arc(current, aim.sight.unwrap_or(current), guided);
        }
        if tur.omni[slot] {
            return true;
        }
        if self.units[ui].kind == KIND_BASE {
            let mount = self.agents[ui].ballistics[slot].mount;
            let tolerance = if mount.voxel { 0 } else { GATE_NORMAL };
            return stationary_error(tur.desired_yaw32, tur.yaw32) <= tolerance;
        }
        let gate = if tur.guided[slot] {
            GATE_GUIDED
        } else {
            GATE_NORMAL
        };
        plain_abs_yaw(tur.desired_yaw32, tur.yaw32) < gate
    }

    /// Check the fixed weapon before the hull turns. A turret checks its own bearing.
    pub(super) fn body_may_fire(&self, ui: usize, ti: usize) -> bool {
        let a = &self.agents[ui];
        if (a.turret.is_some() || a.body.is_none()) && a.motion.jet == 0 {
            return true;
        }
        if self.units[ui].kind == super::KIND_INFANTRY
            && a.motion.jet != 0
            && a.motion.air_height != 0
            && !a.body.is_some_and(|body| body.scripted)
        {
            // A flying infantryman's firing sequence faces its contact
            // independently of its course. The locomotor gates movement.
            let profile = self.jet_profile(ui);
            return !profile.turn_to_fire
                || (a.motion.air_height >= profile.height
                    && !self.infantry_flight_leg(ui)
                    && a.move_cooldown == 0);
        }
        let slot = self.tracked_weapon(ui, ti).map_or(0, |(slot, _)| slot);
        self.hull_permits_fire(ui, slot, Some(ti), self.units[ti].x, self.units[ti].y)
    }

    pub(super) fn body_facing_cell(&self, ui: usize, slot: u8, x: i32, y: i32) -> bool {
        self.hull_permits_fire(ui, slot, None, x, y)
    }

    /// Both a fixed rail and a vehicle that leaves play on launch impart
    /// their chassis heading to the projectile. Turn on the drive clock.
    fn hull_launch(&self, ui: usize, gun: &super::Ballistics) -> bool {
        gun.rocket.is_some() || (gun.limbo_launch && self.is_ground_drive(ui))
    }

    /// Track the physical target, including the offset of an even-sized base.
    fn hull_bearing(
        &self,
        ui: usize,
        target: Option<usize>,
        x: i32,
        y: i32,
        launcher: bool,
    ) -> Option<u16> {
        if (self.agents[ui].mobility == super::MOBILITY_WATER && self.is_ship_drive(ui)) || launcher
        {
            return match target {
                Some(ti) => self.contact_bearing(ui, ti),
                None => self.vehicle_bearing(ui, x * 256, y * 256),
            };
        }
        let dx = x - self.units[ui].x;
        let dy = y - self.units[ui].y;
        (dx != 0 || dy != 0)
            .then(|| super::projectiles::mount_bearing(-i64::from(dy), i64::from(dx)) as u16)
    }

    fn hull_permits_fire(
        &self,
        ui: usize,
        slot: u8,
        target: Option<usize>,
        x: i32,
        y: i32,
    ) -> bool {
        let gun = &self.agents[ui].ballistics[usize::from(slot)];
        if gun.stationary_fire && self.balloon_in_transit(ui) {
            return false;
        }
        if self.units[ui].kind == KIND_BASE || self.agents[ui].turret.is_some() || gun.omni_fire {
            return true;
        }
        let Some(body) = self.agents[ui].body else {
            return true;
        };
        let Some(desired) = self.hull_bearing(ui, target, x, y, self.hull_launch(ui, gun)) else {
            return true;
        };
        within_fire_arc(DriveTurn::heading(body.yaw32), desired, gun.turn != 0)
    }
}

/// Half-angles of 1/16 and 1/32 turn on the same wrapped circle as the sight.
pub(super) fn within_fire_arc(current: u16, desired: u16, guided: bool) -> bool {
    let tolerance = if guided { 4_096 } else { 2_048 };
    (current.wrapping_sub(desired) as i16).unsigned_abs() <= tolerance
}

fn stationary_error(a: u16, b: u16) -> u16 {
    let delta = a.abs_diff(b);
    delta.min(YAW_CIRCLE - delta)
}

/// The aim pivot is relative to the foundation centre, whereas the muzzle
/// is relative to the anchor cell. Keep the moving target's sub-cell offset
/// until after the bearing has been calculated.
fn stationary_bearing(center: (i32, i32), offset: (i16, i16), pivot: [i32; 2]) -> Option<u16> {
    let dx = i64::from(center.0) * 128 + i64::from(offset.0) - i64::from(pivot[0]);
    let dy = i64::from(center.1) * 128 + i64::from(offset.1) - i64::from(pivot[1]);
    if dx == 0 && dy == 0 {
        return None;
    }
    Some(super::projectiles::mount_bearing(-dy, dx) as u16)
}

/// Map facing `0..=255` → yaw32 (CCW, 0 north).
///
/// Map bytes are a 256-step clockwise circle (0N/64E/128S/192W). Sim facing is the
/// same circle read counter-clockwise, so negate over the 256 period then scale:
/// `yaw32 = wrapping_neg(raw) × 45` (not `raw × 45`, not `× 32`).
fn yaw32_from_raw_facing(raw: u8) -> u16 {
    u16::from(raw.wrapping_neg()) * 45
}

/// TeamType ForceFacing octant (clockwise low 3 bits) → sim yaw32 (CCW, 0 north).
fn yaw32_from_facing_octant(facing: i32) -> u16 {
    let oct = (facing & 7) as u16;
    let deg = ((8 - oct) % 8) * DEG_PER_OCTANT;
    deg.wrapping_mul(YAW_PER_DEG) % YAW_CIRCLE
}

/// Target / step facing: `(-round(atan2(dy,dx)°) - 90)` normalized, in yaw32.
pub(super) fn yaw32_from_delta(dx: i32, dy: i32) -> u16 {
    if dx == 0 && dy == 0 {
        return 0;
    }
    let world = atan2_deg_rounded(dy, dx);
    let facing = (-world - 90).rem_euclid(360) as u16;
    facing.wrapping_mul(YAW_PER_DEG) % YAW_CIRCLE
}

fn plain_abs_yaw(a: u16, b: u16) -> u16 {
    a.abs_diff(b)
}

/// Shortest-arc turn: snap when arc `< step`; 180° ties go positive; `step == 0` snaps.
/// Modular on [`YAW_CIRCLE`] so arcs that cross north stay continuous (no snap-to-fixed).
pub(super) fn turn_toward(facing: u16, desired: u16, step32: u16) -> u16 {
    let facing = facing % YAW_CIRCLE;
    let desired = desired % YAW_CIRCLE;
    if facing == desired {
        return facing;
    }
    if step32 == 0 {
        return desired;
    }
    let cw = (desired + YAW_CIRCLE - facing) % YAW_CIRCLE;
    let ccw = (facing + YAW_CIRCLE - desired) % YAW_CIRCLE;
    let min_arc = cw.min(ccw);
    if min_arc < step32 {
        return desired;
    }
    if cw <= ccw {
        (facing + step32) % YAW_CIRCLE
    } else {
        (facing + YAW_CIRCLE - step32) % YAW_CIRCLE
    }
}

/// `round(atan2(y,x)` in degrees) matching ECMAScript `Math.round` on the degree value.
fn atan2_deg_rounded(y: i32, x: i32) -> i32 {
    if x == 0 && y == 0 {
        return 0;
    }
    let ax = i64::from(x.unsigned_abs());
    let ay = i64::from(y.unsigned_abs());
    let a = if ax == 0 {
        90
    } else {
        // Half-degree gate for rounded degree `n`: tan((2n−1)/2°) ≤ ay/ax < tan((2n+1)/2°).
        // Binary-search the smallest `n` whose upper half-boundary exceeds ay/ax.
        let mut lo = 0i32;
        let mut hi = 90i32;
        while lo < hi {
            let mid = (lo + hi) / 2;
            if mid < 90 && ratio_ge(ay, ax, (2 * mid + 1) as usize) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    };
    if x > 0 {
        if y >= 0 { a } else { -a }
    } else if x < 0 {
        if y >= 0 { 180 - a } else { -180 + a }
    } else if y > 0 {
        90
    } else {
        -90
    }
}

/// cos(k/2°) via complementary sin: cos θ = sin(90° − θ) ⇒ index `180 − half`.
#[inline]
fn cos_half(half: usize) -> i64 {
    SIN_HALF[180 - half]
}

/// Project a flight heading into the grid without rounding to a sprite octant.
pub(super) fn flight_vector(yaw: u16, speed: i32) -> (i32, i32) {
    let half = (usize::from(yaw) + 8) / 16 % 720;
    let s = SIN_HALF[half % 180];
    let c = cos_half(half % 180);
    let (dx, dy) = match half / 180 {
        0 => (-s, -c),
        1 => (-c, s),
        2 => (s, c),
        _ => (c, -s),
    };
    let project = |v: i64| (i64::from(speed) * v).div_euclid(1_000_000_000_000) as i32;
    (project(dx), project(dy))
}

/// Sine and cosine for a 32-way socket, scaled by 10^12.
pub(super) fn socket_direction(dir: usize) -> (i64, i64) {
    let sine = |quarter: usize| {
        let half = quarter * 45 / 2;
        if quarter % 2 == 0 {
            SIN_HALF[half]
        } else {
            (SIN_HALF[half] + SIN_HALF[half + 1]) / 2
        }
    };
    let (s, c) = (sine(dir % 8), sine(8 - dir % 8));
    match dir / 8 {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

/// `ay/ax >= tan(half_deg_index / 2)` using only [`SIN_HALF`].
fn ratio_ge(ay: i64, ax: i64, half: usize) -> bool {
    let s = SIN_HALF[half];
    let c = cos_half(half);
    i128::from(ay) * i128::from(c) >= i128::from(ax) * i128::from(s)
}

/// sin(k/2 °) × 10^12 for k = 0..=180 (half-degree samples for round(atan2) gates).
const SIN_HALF: [i64; 181] = [
    0,
    8_726_535_498,
    17_452_406_437,
    26_176_948_308,
    34_899_496_703,
    43_619_387_365,
    52_335_956_243,
    61_048_539_535,
    69_756_473_744,
    78_459_095_728,
    87_155_742_748,
    95_845_752_520,
    104_528_463_268,
    113_203_213_768,
    121_869_343_405,
    130_526_192_220,
    139_173_100_960,
    147_809_411_130,
    156_434_465_040,
    165_047_605_861,
    173_648_177_667,
    182_235_525_492,
    190_808_995_377,
    199_367_934_417,
    207_911_690_818,
    216_439_613_938,
    224_951_054_344,
    233_445_363_856,
    241_921_895_600,
    250_380_004_054,
    258_819_045_103,
    267_238_376_078,
    275_637_355_817,
    284_015_344_704,
    292_371_704_723,
    300_705_799_504,
    309_016_994_375,
    317_304_656_405,
    325_568_154_457,
    333_806_859_234,
    342_020_143_326,
    350_207_381_259,
    358_367_949_545,
    366_501_226_724,
    374_606_593_416,
    382_683_432_365,
    390_731_128_489,
    398_749_068_925,
    406_736_643_076,
    414_693_242_656,
    422_618_261_741,
    430_511_096_808,
    438_371_146_789,
    446_197_813_110,
    453_990_499_740,
    461_748_613_235,
    469_471_562_786,
    477_158_760_260,
    484_809_620_246,
    492_423_560_103,
    500_000_000_000,
    507_538_362_961,
    515_038_074_910,
    522_498_564_716,
    529_919_264_233,
    537_299_608_347,
    544_639_035_015,
    551_936_985_312,
    559_192_903_471,
    566_406_236_925,
    573_576_436_351,
    580_702_955_711,
    587_785_252_292,
    594_822_786_751,
    601_815_023_152,
    608_761_429_009,
    615_661_475_326,
    622_514_636_638,
    629_320_391_050,
    636_078_220_278,
    642_787_609_687,
    649_448_048_330,
    656_059_028_991,
    662_620_048_216,
    669_130_606_359,
    675_590_207_616,
    681_998_360_062,
    688_354_575_694,
    694_658_370_459,
    700_909_264_300,
    707_106_781_187,
    713_250_449_154,
    719_339_800_339,
    725_374_371_012,
    731_353_701_619,
    737_277_336_810,
    743_144_825_477,
    748_955_720_789,
    754_709_580_223,
    760_405_965_600,
    766_044_443_119,
    771_624_583_388,
    777_145_961_457,
    782_608_156_852,
    788_010_753_607,
    793_353_340_291,
    798_635_510_047,
    803_856_860_617,
    809_016_994_375,
    814_115_518_356,
    819_152_044_289,
    824_126_188_622,
    829_037_572_555,
    833_885_822_067,
    838_670_567_945,
    843_391_445_813,
    848_048_096_156,
    852_640_164_354,
    857_167_300_702,
    861_629_160_442,
    866_025_403_784,
    870_355_695_940,
    874_619_707_139,
    878_817_112_662,
    882_947_592_859,
    887_010_833_178,
    891_006_524_188,
    894_934_361_602,
    898_794_046_299,
    902_585_284_350,
    906_307_787_037,
    909_961_270_877,
    913_545_457_643,
    917_060_074_385,
    920_504_853_452,
    923_879_532_511,
    927_183_854_567,
    930_417_567_982,
    933_580_426_497,
    936_672_189_248,
    939_692_620_786,
    942_641_491_092,
    945_518_575_599,
    948_323_655_206,
    951_056_516_295,
    953_716_950_748,
    956_304_755_963,
    958_819_734_868,
    961_261_695_938,
    963_630_453_209,
    965_925_826_289,
    968_147_640_378,
    970_295_726_276,
    972_369_920_398,
    974_370_064_785,
    976_296_007_120,
    978_147_600_734,
    979_924_704_621,
    981_627_183_448,
    983_254_907_564,
    984_807_753_012,
    986_285_601_537,
    987_688_340_595,
    989_015_863_362,
    990_268_068_742,
    991_444_861_374,
    992_546_151_641,
    993_571_855_677,
    994_521_895_368,
    995_396_198_367,
    996_194_698_092,
    996_917_333_733,
    997_564_050_260,
    998_134_798_422,
    998_629_534_755,
    999_048_221_582,
    999_390_827_019,
    999_657_324_976,
    999_847_695_156,
    999_961_923_064,
    1_000_000_000_000,
];

#[cfg(test)]
mod tests;
