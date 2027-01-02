//! Integer move cadence. Fixed-speed ground vehicles pay for track samples;
//! walking infantry travel between their actual spots within adjacent cells.
//! `scale == 0` keeps legacy kind / spec move periods.
//! Drive facing holds (bound hull not yet facing the next cell) are queried here;
//! [`Battle::prepare_drive_step`] owns starting the TurnTask.
//! Compact locomotor runtime (`kind` / `zone` / `carry` / `pace` / `flags`) is owned
//! here so nested [`loco`] can bind without a separate Agent field or `battle.rs` edit.

#[path = "locomotion.rs"]
pub(super) mod loco;

mod walking;
pub(in crate::battle) use walking::offset as spot_offset;

use super::{Battle, KIND_INFANTRY, KIND_TANK, MOBILITY_LAND};

use super::projectiles::{WAVE_SCALE, mount_bearing, phase_wave};

/// Clockwise full-turn word from a map delta, with north at zero.
pub fn bearing(dx: i32, dy: i32) -> u16 {
    mount_bearing(-i64::from(dy), i64::from(dx)) as u16
}

/// Quantize once, before projecting. Negative increments floor because
/// coordinates are truncated after adding them to the map position.
pub(in crate::battle) fn displacement(heading: u16, speed: i32) -> (i32, i32) {
    let phase = (16_383 - i32::from(heading as i16)) * 16_384 / 65_534;
    let index = ((phase / 2).rem_euclid(8192) + (phase & 1)).min(8191);
    let (sin, cos) = phase_wave(index as usize);
    let axis = |v: i64| (v * i64::from(speed)).div_euclid(WAVE_SCALE) as i32;
    (axis(cos), axis(-sin))
}

/// Chassis pitch, in milliradians and milliradians per simulation step.
/// Independent of terrain, occupancy, weapon aim and the movement clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Rock {
    pitch: i16,
    rate: i16,
    loaded: bool,
}

impl Rock {
    fn crush_vehicle(&mut self) {
        // At the turning point the rate is zero for a step, but the
        // suspension is still loaded. Repeated contacts cannot restart it.
        if *self == Self::default() {
            self.rate = -50;
        }
    }

    fn approach_wall(&mut self) {
        self.loaded = true;
        self.rate = -50;
    }

    fn release_wall(&mut self) {
        self.loaded = false;
        self.rate += 20;
    }

    #[inline]
    pub(super) fn advance(&mut self) {
        if *self == Self::default() {
            return;
        }
        let old = self.pitch;
        self.pitch += self.rate;
        let limit = if self.loaded { 314 } else { 785 };
        if self.pitch.abs() > limit {
            self.pitch = self.pitch.clamp(-limit, limit);
            self.rate = 0;
        }
        if (old < 0 && self.pitch >= 0) || (old > 0 && self.pitch <= 0) {
            *self = Self::default();
        } else {
            self.rate += if old > 0 { -5 } else { 5 };
        }
    }
}

/// A parachuting foot unit remains in the cell list even when its altitude
/// requires an anti-air weapon. Only types marked as aircraft also participate
/// in the aircraft search pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Descent {
    Cell,
    Tracked,
}

/// Per-agent scaled stride + compact locomotor runtime.
/// `scale == 0` means legacy move periods.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Motion {
    /// Altitude relative to the surface below the unit, in leptons.
    pub air_height: u32,
    pub(super) descent: Option<Descent>,
    /// Remaining height above the floor while falling through a broken span.
    /// This does not reserve an aircraft cell or enable flight controls.
    pub bridge_fall: u16,
    /// One-based index into the battle's immutable jumpjet profiles.
    pub jet: u32,
    /// Per-unit body animation, retained across landing and deployment.
    pub(super) rotor_frame: u32,
    pub(super) flight_action: super::jumpjet::FlightAction,
    pub(super) jet_target_height: u32,
    pub(super) jet_leg: super::jumpjet::FlightLeg,
    /// Map-placed sentries can begin parked, even if they hover after flight.
    pub(super) parked_guard: bool,
    /// The vehicle has a berth track in a tank bunker. This spares every other
    /// unit the lookup in the list of tracks.
    pub(super) berthed: bool,
    /// Selected by the Guard mission before the first step off the ground.
    pub(super) guard_station: Option<super::jumpjet::HoverStation>,
    /// The movement pass for which a worker is approaching a resource cell.
    pub(super) mining_approach: u32,
    /// Movement scale; 0 disables scaled strides.
    pub scale: u8,
    pub(super) posture: super::infantry_fire::Posture,
    /// Bresenham remainder (`u16::MAX` = not primed since configure).
    pub rem: u16,
    /// Last successful step interval while cooling down.
    pub stride: u16,
    /// A foot arrival consumes its own update before the next spot is reserved.
    pub(super) walk_arrival: u32,
    /// A movement scale by itself does not supply a foot locomotor.
    pub(super) walk: Option<walking::Walk>,
    /// [`super::locomotion::LocomotorKind`] as `u8` (Foot = 0).
    pub kind: u8,
    /// An involuntary sidestep is not available to this locomotor.
    pub(super) fixed_route: bool,
    /// [`super::locomotion::MoveZone`] as `u8` (Ground = 0).
    pub zone: u8,
    /// Fixed-speed ground Drive stores a signed track balance (`i16` bits).
    /// Other uses: inertia leptons, warp ticks, altitude or jumpjet speed.
    pub carry: u16,
    /// Kind-dependent current speed (drive/hover/jumpjet/missile) in lepton-scale units.
    pub pace: u16,
    /// Loco flags: bit0 crusher … bit6 step-pending, bit7 accelerates.
    pub flags: u8,
    /// Pre-step cell X when [`loco::FLAG_STEP_PENDING`] is set (see drive hold).
    pub from_x: i16,
    /// Pre-step cell Y when [`loco::FLAG_STEP_PENDING`] is set.
    pub from_y: i16,
    /// Source deck selection before the path updates the destination layer.
    pub from_bridge: bool,
    /// A crushable occupant shares this leg's reservation until arrival.
    /// The flag identifies the reserved physical layer, not a roster index.
    pub crush_layer: Option<bool>,
    /// A crusher crossing an unoccupied cell still checks physical contact
    /// on arrival. There is no covered mark to restore if the leg is aborted.
    pub(super) crush_probe: Option<bool>,
    /// Distinguishes signed track credit from other locomotor carry units
    /// across a live ground / water or ground / air mobility change.
    pub(super) track_clock: bool,
    /// Last three completed surface samples, newest first. None at rest.
    pub(super) ramp_history: Option<[u8; 3]>,
    pub(super) rock: Rock,
    pub(super) suppress_crush_tilt: bool,
    pub(super) wall_crossing: bool,
    pub(super) track: super::drive::Track,
    pub(super) sail: super::sailing::Sailing,
    /// Drive: AccelerationFactor×1000 (default 30). Hover: accel seconds.
    pub accel: u8,
    /// Hover: brake seconds. Drive unused (0).
    pub brake: u8,
    /// [`loco::WaypointKind`] as `u8`.
    pub wp: u8,
    /// Last non-zero tile speed permille (zero-rate fallback; default 0 → treat as 1000).
    pub last_tile: u16,
}

/// Unprimed remainder sentinel: next successful step loads `den - 1`.
const REM_UNPRIMED: u16 = u16::MAX;

/// Leptons for an orthogonal cell step.
const ORTHO_LEPTONS: u32 = 256;
/// Leptons for a diagonal cell step (≈ √2 × 256).
const DIAG_LEPTONS: u32 = 362;

impl Motion {
    /// Stopping cancels velocity. A fixed track also owns a signed sample
    /// balance which survives idle time until a pivot or a rejected leg.
    pub(super) fn end_run(&mut self) {
        self.pace = 0;
        if !self.track_clock {
            self.carry = 0;
        }
    }
}

impl Battle {
    /// Body-local pitch relative to the supporting surface. Negative lifts the nose.
    pub fn vehicle_pitch_mrad_at(&self, i: usize) -> i16 {
        self.agents.get(i).map_or(0, |a| a.motion.rock.pitch)
    }

    /// The route may arm two straight legs. Only a wall on the actual
    /// destination is reserved for destruction. A bend cannot bypass it.
    pub(super) fn prepare_wall_leg(&mut self, i: usize, at: (i32, i32), ground: bool) -> bool {
        self.agents[i].motion.wall_crossing = false;
        if !ground || !self.is_ground_drive(i) {
            return false;
        }
        let profile = self.unit_crush_profile(i);
        if !profile.crusher && !profile.omni_crusher {
            return false;
        }
        let wall = self.can_crush_wall_at(i, at.0, at.1);
        // On the final leg the forward probe continues along the entry
        // direction. It may tilt the chassis but must never remove that wall.
        let u = self.units[i];
        let (x, y) = self
            .ground_path
            .next_floor
            .unwrap_or((2 * at.0 - u.x, 2 * at.1 - u.y));
        let armed = wall || self.can_crush_wall_at(i, x, y);
        self.agents[i].motion.wall_crossing =
            armed && (wall || profile.crush_walls) && !self.agents[i].motion.suppress_crush_tilt;
        armed
    }

    /// A reservation may precede actual track contact by many steps.
    pub(super) fn check_wall_crossing(&mut self, i: usize) {
        if self.track_entered_destination(i) {
            let m = &mut self.agents[i].motion;
            m.wall_crossing = false;
            m.rock.approach_wall();
        }
    }

    /// True while the unit's locomotor is active. A path reservation alone
    /// does not start the engine and a continuous flight has no cell stride.
    pub fn locomotion_active(&self, id: u32) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        let a = &self.agents[i];
        if self.units[i].hp <= 0 {
            return false;
        }
        if a.motion.jet != 0 {
            return self.jumpjet_in_motion(i);
        }
        if a.mobility == super::MOBILITY_FLY && self.aircraft_airborne(id) {
            return true;
        }
        (a.motion.kind == super::LocomotorKind::Drive as u8
            && a.body.is_some_and(|body| body.turning))
            || self.ground_motion_active(i)
    }

    fn ground_motion_active(&self, i: usize) -> bool {
        let a = &self.agents[i];
        if self.is_ship_drive(i) {
            a.motion.sail.animation_active()
        } else {
            a.move_cooldown != 0 && a.motion.stride != 0
        }
    }

    /// Visit a ground worker once after locomotion. The visible pose belongs
    /// to the step just processed, before this visit advances the body clock.
    /// Turning counts as movement even when the hull stays on one spot.
    pub fn advance_worker_animation(
        &mut self,
        id: u32,
        walk_rate: u32,
        idle_rate: u32,
    ) -> Option<u32> {
        let i = self.index_of(id)?;
        let agent = &self.agents[i];
        if !agent.worker
            || self.units[i].kind != KIND_TANK
            || self.units[i].hp <= 0
            || agent.motion.jet != 0
            || self.is_warped(id)
        {
            return None;
        }
        let moving = agent.body.is_some_and(|body| body.turning) || self.ground_motion_active(i);
        let step = self.tick.saturating_sub(1);
        let frame = agent.motion.rotor_frame;
        let rate = if moving { walk_rate.max(1) } else { idle_rate };
        if rate != 0 && step.is_multiple_of(rate) {
            self.agents[i].motion.rotor_frame = frame.wrapping_add(1);
        }
        (!moving).then_some(step.wrapping_add(frame))
    }

    /// Live altitude above terrain or deck, in leptons. Ground units return zero.
    pub fn air_height(&self, id: u32) -> u32 {
        self.index_of(id)
            .map_or(0, |ui| self.agents[ui].motion.air_height)
    }

    /// Height above the underlying terrain, in leptons, during bridge collapse.
    pub fn bridge_fall_height(&self, id: u32) -> Option<u32> {
        let ui = self.index_of(id)?;
        let height = self.agents[ui].motion.bridge_fall;
        (self.units[ui].hp > 0 && height != 0).then_some(u32::from(height))
    }

    /// Recent ground contacts, deck and suspension affect launch positions.
    /// Read the physical layer directly, independent of occupancy rebuilds.
    pub(super) fn stamp_attitudes(&self, state: &mut super::SyncStamp) {
        for (unit, agent) in self.units.iter().zip(&self.agents) {
            let ramps = agent.motion.ramp_history.filter(|ramps| *ramps != [0; 3]);
            let rock = agent.motion.rock;
            let on_deck = agent.motion.flags & super::FLAG_ON_BRIDGE != 0;
            // Peers can agree on a hull's cell while disagreeing about
            // whether it still owes a contact check or a covered mark.
            let reserved = agent.motion.crush_layer;
            let contact = reserved.or(agent.motion.crush_probe);
            if !on_deck && contact.is_none() && ramps.is_none() && rock == Rock::default() {
                continue;
            }
            state.word(unit.id);
            state.optional(ramps.map(|[a, b, c]| u32::from_be_bytes([0, a, b, c])));
            state.word(u32::from(rock.pitch as u16) << 16 | u32::from(rock.rate as u16));
            state.word(
                u32::from(rock.loaded)
                    | (u32::from(on_deck) << 1)
                    | (u32::from(contact.is_some()) << 2)
                    | (u32::from(contact == Some(true)) << 3)
                    | (u32::from(reserved.is_some()) << 4),
            );
        }
    }

    /// External flight controllers own their altitude, but cannot raise a
    /// grounded craft without claiming its air cell first.
    pub fn set_air_height(&mut self, id: u32, height: u32) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].hp <= 0
            || (height != 0 && self.agents[ui].mobility != super::MOBILITY_FLY)
        {
            return false;
        }
        self.agents[ui].motion.air_height = height;
        true
    }

    /// Ground Drive shares one classification for turning and stride timing.
    pub(super) fn is_ground_drive(&self, ui: usize) -> bool {
        let a = &self.agents[ui];
        a.motion.scale == 65
            && a.motion.kind == loco::LocomotorKind::Drive as u8
            && a.motion.zone == loco::MoveZone::Ground as u8
            && a.mobility == MOBILITY_LAND
            && self.units[ui].kind == KIND_TANK
    }

    pub(super) fn fixed_ground_drive(&self, ui: usize) -> bool {
        self.is_ground_drive(ui)
            && self.agents[ui].motion.flags & loco::FLAG_ACCELERATES == 0
            && self.agents[ui].naval.ship.is_none()
    }

    /// Bind movement scale on a living unit. Resets remainder, last stride,
    /// and move cooldown so the next cell step is immediate (morph / first move).
    pub fn configure_motion(&mut self, id: u32, scale: u8) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        self.cancel_crush_stride(i);
        let rem = if scale == 0 { 0 } else { REM_UNPRIMED };
        let kind = self.agents[i].motion.kind;
        let zone = self.agents[i].motion.zone;
        let flags = self.agents[i].motion.flags
            & !(loco::FLAG_STEP_PENDING)
            & (loco::FLAG_CRUSHER
                | loco::FLAG_OMNI_CRUSHER
                | loco::FLAG_CRUSH_WALLS
                | loco::FLAG_BALLOON
                | loco::FLAG_LANDABLE
                | loco::FLAG_ON_BRIDGE
                | loco::FLAG_ACCELERATES);
        let accel = self.agents[i].motion.accel;
        let brake = self.agents[i].motion.brake;
        let last_tile = self.agents[i].motion.last_tile;
        self.agents[i].motion = Motion {
            air_height: self.agents[i].motion.air_height,
            descent: self.agents[i].motion.descent,
            bridge_fall: self.agents[i].motion.bridge_fall,
            jet: self.agents[i].motion.jet,
            rotor_frame: self.agents[i].motion.rotor_frame,
            flight_action: self.agents[i].motion.flight_action,
            jet_target_height: self.agents[i].motion.jet_target_height,
            jet_leg: Default::default(),
            parked_guard: false,
            berthed: self.agents[i].motion.berthed,
            guard_station: None,
            mining_approach: 0,
            scale,
            posture: self.agents[i].motion.posture,
            rem,
            stride: 0,
            walk_arrival: 0,
            walk: self.agents[i].motion.walk.map(|_| Default::default()),
            kind,
            fixed_route: self.agents[i].motion.fixed_route,
            zone,
            carry: 0,
            pace: 0,
            flags,
            from_x: 0,
            from_y: 0,
            from_bridge: false,
            crush_layer: None,
            crush_probe: None,
            track_clock: false,
            ramp_history: None,
            rock: self.agents[i].motion.rock,
            suppress_crush_tilt: self.agents[i].motion.suppress_crush_tilt,
            wall_crossing: false,
            track: super::drive::Track::default(),
            sail: Default::default(),
            accel,
            brake,
            wp: loco::WaypointKind::None as u8,
            last_tile,
        };
        self.agents[i].move_cooldown = 0;
        true
    }

    /// Team Panic and Unpanic share the infantry fear clock with combat.
    /// Neither command replaces the current order or restarts the stride.
    pub fn set_script_panic(&mut self, side: u8, id: u32, panic: bool) -> bool {
        if self.winner.is_some() || !(self.campaign || self.ai_team_active(side)) {
            return false;
        }
        let Some(i) = self.index_of(id) else {
            return false;
        };
        let u = self.units[i];
        if u.side != side || u.hp <= 0 || u.kind != KIND_INFANTRY {
            return false;
        }
        let row = &self.abilities.rows[i];
        // Rank immunity prevents a new panic but does not prevent clearing
        // fear accumulated before the promotion.
        let immune = if panic {
            row.resists_fear()
        } else {
            row.fearless
        };
        if immune {
            return false;
        }
        let fear = if panic {
            super::infantry_fire::FEAR_LIMIT
        } else {
            0
        };
        self.set_infantry_fear(i, fear);
        true
    }

    /// Whether a walk action currently selects the panic sequence.
    pub fn unit_panicked(&self, id: u32) -> bool {
        self.panic_animation(id)
    }

    /// Last full step interval while this unit is in move cooldown.
    /// Old mode (`scale == 0`), idle / ready to step, or unknown id → 0.
    pub fn stride_ticks(&self, id: u32) -> u16 {
        let Some(i) = self.index_of(id) else {
            return 0;
        };
        let a = &self.agents[i];
        if a.motion.scale == 0 || a.move_cooldown == 0 {
            return 0;
        }
        a.motion.stride
    }

    /// Whole ticks already elapsed in the current move stride while cooling down.
    /// Equals effective stride minus remaining `move_cooldown`; 0 when idle,
    /// unknown, legacy scale, or no active stride.
    pub fn stride_age(&self, id: u32) -> u16 {
        let Some(i) = self.index_of(id) else {
            return 0;
        };
        let a = &self.agents[i];
        if a.motion.scale == 0 || a.move_cooldown == 0 {
            return 0;
        }
        let stride = a.motion.stride;
        if stride == 0 {
            return 0;
        }
        stride.saturating_sub(a.move_cooldown)
    }

    /// True when a bound hull does not yet face cell step `(dx,dy)`.
    /// Unbound bodies never block (legacy snap-on-commit). Used by drive hold and tests.
    /// Foot / Chrono / Missile skip the hold (see nested loco facing gate).
    /// Continuous turn: with momentum (`pace > 0`) and a gentle bend,
    /// the step is allowed while the hull keeps turning (Drive curve / Hover lead).
    ///
    /// When the step is allowed (`false`), stashes the current cell so
    /// [`Self::commit_move_stride`] can run crush / sub-cell / terrain hooks after
    /// `resolve_movement` writes the new coordinates (real entry; no `battle.rs` edit).
    pub(super) fn drive_facing_blocks(&mut self, ui: usize, dx: i32, dy: i32) -> bool {
        if dx == 0 && dy == 0 {
            return false;
        }
        if self.loco_facing_blocks(ui, dx, dy) {
            if self.fixed_ground_drive(ui) {
                // A pivot ends this run. Replacing the destination during
                // a committed stride, on its own, spends no track credit.
                self.agents[ui].motion.pace = 0;
                self.agents[ui].motion.carry = 0;
            }
            return true;
        }
        // A rolling bend starts on commit in note_turret_body_step.
        if let Some(u) = self.units.get(ui) {
            let a = &mut self.agents[ui];
            a.motion.from_x = u.x as i16;
            a.motion.from_y = u.y as i16;
            a.motion.from_bridge = a.motion.flags & loco::FLAG_ON_BRIDGE != 0;
            a.motion.flags |= loco::FLAG_STEP_PENDING;
            if let super::Order::Move { x, y } = a.order {
                let next = (u.x + dx, u.y + dy);
                let prior = loco::WaypointKind::from_u8(a.motion.wp);
                a.motion.wp = loco::classify_waypoint(next, (x, y), prior) as u8;
            }
        }
        false
    }

    /// After a successful cell step: set last stride and return move cooldown.
    /// `diagonal` selects the longer cell traversal.
    /// Drive/Hover inertia updates `pace`/`carry` via acceleration rules (not a fixed Δ).
    /// Applies terrain speed stretch, then crush / infantry sub-cell via pending from-cell.
    pub(super) fn commit_move_stride(&mut self, ui: usize, diagonal: bool) -> u16 {
        self.commit_travel_stride(ui, diagonal, false)
    }

    pub(super) fn commit_travel_stride(
        &mut self,
        ui: usize,
        diagonal: bool,
        coasting: bool,
    ) -> u16 {
        let ticks = if self.has_hover_travel(ui)
            && self.agents[ui].motion.flags & loco::FLAG_STEP_PENDING != 0
        {
            self.start_hover(ui)
        } else if self.is_ship_drive(ui)
            && self.agents[ui].motion.flags & loco::FLAG_STEP_PENDING != 0
        {
            self.start_ship(ui)
        } else if self.agents[ui].motion.jet != 0 {
            self.jumpjet_stride(
                ui,
                if diagonal {
                    DIAG_LEPTONS
                } else {
                    ORTHO_LEPTONS
                },
                coasting,
            )
        } else {
            self.start_stride_clock(ui, diagonal)
        };
        self.finish_cell_step(ui);
        ticks
    }

    pub(super) fn finish_cell_step(&mut self, ui: usize) {
        self.abilities.rows[ui].entered_cell_at = self.tick;
        // Crush / sub-cell / drive carry — real resolve_movement entry.
        let to = (self.units[ui].x, self.units[ui].y);
        let from = if self.agents[ui].motion.flags & loco::FLAG_STEP_PENDING != 0 {
            self.agents[ui].motion.flags &= !loco::FLAG_STEP_PENDING;
            (
                i32::from(self.agents[ui].motion.from_x),
                i32::from(self.agents[ui].motion.from_y),
            )
        } else {
            to
        };
        self.on_cell_entered(ui, from, to);
        self.advance_waypoint_after_commit(ui, to);
    }

    pub(super) fn rated_track_pace(&self, ui: usize, speed: u16) -> u16 {
        let base = (speed.min(100) * 256 / 100).min(255);
        self.veteran_speed_at(ui).apply_u16(base)
    }

    pub(super) fn ground_track_pace(&self, ui: usize, speed: u16) -> u16 {
        self.drive_track_pace(ui, self.rated_track_pace(ui, speed))
    }

    /// Account for one step at the destination. A restored passenger already
    /// owns a sub-cell and needs the clock without a second cell-entry event.
    pub(super) fn start_stride_clock(&mut self, ui: usize, diagonal: bool) -> u16 {
        let scale = self.agents[ui].motion.scale;
        let raw_speed = self.agents[ui].spec.map_or(0, |s| s.speed);
        let track_clock = raw_speed > 0 && self.fixed_ground_drive(ui);
        let motion = &mut self.agents[ui].motion;
        if motion.track_clock != track_clock {
            motion.track_clock = track_clock;
            motion.track.handoff_tick = 0;
            motion.pace = 0;
            motion.carry = 0;
        }
        if track_clock {
            // Convert the type speed first. Rank and terrain act on the
            // resulting per-tick value, never on a rounded cell interval.
            let pace = self.ground_track_pace(ui, raw_speed);
            let motion = &mut self.agents[ui].motion;
            // A successful admission spends the current tick immediately,
            // including the tick on which a pivot finishes. Consecutive
            // legs share the payment that just finished the previous leg.
            let entering = motion.flags & loco::FLAG_STEP_PENDING != 0;
            let fresh = entering && motion.track.handoff_tick != self.tick;
            let (ticks, balance) = motion.track.start_leg(motion.carry as i16, pace, diagonal);
            motion.track.paid_on_entry = fresh;
            let remaining = ticks - u16::from(fresh);
            motion.track.handoff_tick = if entering {
                self.tick.saturating_add(u32::from(remaining))
            } else {
                0
            };
            motion.carry = balance as u16;
            motion.pace = motion.track.speed();
            motion.stride = ticks;
            return remaining;
        }
        let kind = loco::LocomotorKind::from_u8(self.agents[ui].motion.kind);
        let inertia = matches!(
            kind,
            loco::LocomotorKind::Drive | loco::LocomotorKind::Hover
        ) && (self.agents[ui].motion.flags & loco::FLAG_ACCELERATES != 0
            || self.agents[ui].motion.pace > 0
            || self.agents[ui].motion.carry > 0);

        let ticks = if scale == 0 {
            self.agents[ui].motion.stride = 0;
            if inertia {
                self.apply_inertia_pace(ui);
            }
            self.unit_move_period(ui)
        } else if inertia {
            self.commit_inertia_stride(ui, scale, diagonal)
        } else {
            let mut speed = raw_speed;
            // Veteran FASTER multiplies tile speed (baseline MoveTrait).
            if speed > 0 {
                speed = self.veteran_speed_at(ui).apply_u16(speed);
            }
            if speed == 0 {
                self.agents[ui].motion.stride = 0;
                self.unit_move_period(ui)
            } else {
                let ticks = take_stride(&mut self.agents[ui].motion.rem, scale, speed, diagonal);
                self.agents[ui].motion.stride = ticks;
                ticks
            }
        };

        // Terrain permille stretch when scaled (zero-rate uses last_tile fallback).
        if ticks != 0 && scale != 0 {
            let permille = self.tile_speed_permille(ui);
            let stretched = crate::movement::stretch_ticks(ticks, permille);
            self.agents[ui].motion.stride = stretched;
            stretched
        } else {
            ticks
        }
    }

    /// Drive/Hover scaled stride: accelerate pace, spend carry, Bresenham rem.
    fn commit_inertia_stride(&mut self, ui: usize, scale: u8, diagonal: bool) -> u16 {
        let speed = self.apply_inertia_pace(ui);
        if speed == 0 {
            self.agents[ui].motion.stride = 0;
            return self.unit_move_period(ui);
        }
        let carry = self.agents[ui].motion.carry;
        if carry > 0 {
            let (ticks, next_carry) = crate::movement::inertia_cell_ticks(speed, carry, diagonal);
            self.agents[ui].motion.carry = next_carry;
            let _ = take_stride(&mut self.agents[ui].motion.rem, scale, speed, diagonal);
            let ticks = ticks.max(1);
            self.agents[ui].motion.stride = ticks;
            return ticks;
        }
        let ticks = take_stride(&mut self.agents[ui].motion.rem, scale, speed, diagonal);
        let cost = crate::movement::cell_leptons(diagonal);
        if ticks <= 1 {
            let budget = u32::from(speed);
            if budget > cost {
                self.agents[ui].motion.carry =
                    (budget.saturating_sub(cost)).min(u32::from(u16::MAX)) as u16;
            }
        }
        self.agents[ui].motion.stride = ticks;
        ticks
    }

    /// Update Drive/Hover `pace` from acceleration rules; returns effective speed.
    pub(super) fn apply_inertia_pace(&mut self, ui: usize) -> u16 {
        let mut base = match self.agents[ui].spec {
            Some(spec) => spec.speed,
            None => 0,
        };
        if base > 0 {
            base = self.veteran_speed_at(ui).apply_u16(base);
        }
        if base == 0 {
            self.agents[ui].motion.pace = 0;
            return 0;
        }
        let kind = loco::LocomotorKind::from_u8(self.agents[ui].motion.kind);
        let wp = loco::WaypointKind::from_u8(self.agents[ui].motion.wp);
        let accelerates = self.agents[ui].motion.flags & loco::FLAG_ACCELERATES != 0;
        let pace = match kind {
            loco::LocomotorKind::Hover => {
                let accel_secs = u16::from(self.agents[ui].motion.accel.max(1));
                let brake_secs = u16::from(self.agents[ui].motion.brake.max(1));
                let accel = loco::hover_rate(base, accel_secs);
                let decel = loco::hover_rate(base, brake_secs);
                let cur = self.agents[ui].motion.pace;
                match wp {
                    loco::WaypointKind::Single => (base / 2).max(1),
                    loco::WaypointKind::End => cur.saturating_sub(decel).max(1),
                    loco::WaypointKind::Start => accel.min(base),
                    _ => cur.saturating_add(accel).min(base),
                }
            }
            loco::LocomotorKind::Drive if accelerates => {
                let cur = self.agents[ui].motion.pace;
                // accel byte = AccelerationFactor×1000; 0 with flag = 零倍率 (no ramp).
                let factor = u16::from(self.agents[ui].motion.accel);
                match wp {
                    loco::WaypointKind::Single => (base / 2).max(1),
                    loco::WaypointKind::End => loco::drive_decelerate(base, 500),
                    loco::WaypointKind::Start => loco::drive_accelerate(0, base, factor, 1000),
                    _ => loco::drive_accelerate(cur, base, factor, 1000),
                }
            }
            loco::LocomotorKind::Drive => base,
            _ => base,
        };
        self.agents[ui].motion.pace = pace;
        pace
    }

    fn advance_waypoint_after_commit(&mut self, ui: usize, at: (i32, i32)) {
        let kind = loco::LocomotorKind::from_u8(self.agents[ui].motion.kind);
        if !matches!(
            kind,
            loco::LocomotorKind::Drive | loco::LocomotorKind::Hover
        ) {
            return;
        }
        let a = &mut self.agents[ui];
        match a.order {
            super::Order::Move { x, y } if at != (x, y) => return,
            super::Order::Attack { .. }
            | super::Order::AttackGround { .. }
            | super::Order::Repair { .. }
                if a.motion.track_clock =>
            {
                // A chase can continue straight through the next centre.
            }
            _ => a.motion.end_run(),
        }
        a.motion.wp = loco::WaypointKind::None as u8;
    }
}

/// A straight run pays seven units per sample, including its terminal
/// sample. The budget must strictly exceed the cost to take a sample.
/// At the terminal the shorter axial gap refunds five units and the
/// longer diagonal gap charges three. A diagonal can leave a debt of two.
pub(super) fn drive_track_stride(balance: i16, pace: u16, diagonal: bool) -> (u16, i16) {
    let (samples, adjustment) = if diagonal { (32, -3) } else { (24, 5) };
    track_budget(balance, pace, samples * 7, adjustment)
}

pub(super) fn track_budget(balance: i16, pace: u16, cost: i32, adjustment: i32) -> (u16, i16) {
    let budget = i32::from(balance);
    let rate = i32::from(pace);
    let ticks = (cost - budget).max(0) / rate + 1;
    let next = budget + ticks * rate - cost + adjustment;
    // The cell scheduler can commit at most one cell in a tick. Discard
    // excess whole strides at extreme speeds rather than banking them.
    (ticks as u16, next.min(cost) as i16)
}

/// Absolute shortest yaw32 arc on the 11520-unit circle.
#[inline]
fn yaw32_arc_abs(from: u16, to: u16) -> u16 {
    const CIRCLE: u16 = 11_520;
    let a = from % CIRCLE;
    let b = to % CIRCLE;
    let raw = a.abs_diff(b);
    raw.min(CIRCLE.saturating_sub(raw))
}

/// One successful cell: accumulate `distance * scale` against `pace * 256`.
/// Successive intervals share one remainder so N steps total
/// `ceil(sum(distance) * scale / (pace * 256))` (no per-step re-rounding).
pub(super) fn take_stride(rem: &mut u16, scale: u8, speed: u16, diagonal: bool) -> u16 {
    let scale = u16::from(scale);
    let pace = speed.min(scale);
    if pace == 0 {
        return 0;
    }
    let dist = if diagonal {
        DIAG_LEPTONS
    } else {
        ORTHO_LEPTONS
    };
    let den = u32::from(pace).saturating_mul(ORTHO_LEPTONS);
    if den == 0 {
        return 0;
    }
    let add = dist.saturating_mul(u32::from(scale));
    if *rem == REM_UNPRIMED {
        // den ∈ [256, 255·256]; den − 1 fits u16.
        *rem = (den - 1) as u16;
    }
    let sum = u32::from(*rem).saturating_add(add);
    let ticks = (sum / den) as u16;
    *rem = (sum % den) as u16;
    ticks
}

#[cfg(test)]
mod tests;
