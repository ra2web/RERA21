//! Locomotor modes, teleport, crush, air↔ground zone, interrupt / preemption,
//! and infantry sub-cell rebind on cell commit.
//!
//! Compact runtime lives in parent [`super::Motion`] (`kind` / `zone` / `carry` /
//! `pace` / `flags`). Nested under `motion` via `#[path]` so `battle.rs` stays
//! untouched. Terrain speed, occupancy, and hull facing use wired battle helpers.

use super::super::{
    Agent, Battle, CombatVisualKind, KIND_BASE, KIND_INFANTRY, KIND_TANK, MOBILITY_FLY,
    MOBILITY_LAND, MOBILITY_WATER, Order,
};
use crate::map::terrain::{LandKind, SpeedClass};
use crate::movement::Facing;

/// Motion.flags bit: ordinary crusher.
pub const FLAG_CRUSHER: u8 = 1 << 0;
/// Motion.flags bit: omni-crusher.
pub const FLAG_OMNI_CRUSHER: u8 = 1 << 1;
/// Motion.flags bit: may crush concrete wall overlays (CrusherAll).
pub const FLAG_CRUSH_WALLS: u8 = 1 << 2;
/// Motion.flags bit: Jumpjet balloonHover (stay airborne while idle).
pub const FLAG_BALLOON: u8 = 1 << 3;
/// Motion.flags bit: Winged landable.
pub const FLAG_LANDABLE: u8 = 1 << 4;
/// Motion.flags bit: currently on a bridge deck.
pub const FLAG_ON_BRIDGE: u8 = 1 << 5;
/// Motion.flags bit: `from_x`/`from_y` hold the pre-step cell for `on_cell_entered`.
pub const FLAG_STEP_PENDING: u8 = 1 << 6;
/// Motion.flags bit: Drive accelerates (AccelerationFactor path).
pub const FLAG_ACCELERATES: u8 = 1 << 7;

/// The drive table stores each rate with a 24-bit binary significand.
/// Round the rate once, before multiplying by speed. Even an exact decimal
/// product can then fall just below an integer when the pace is truncated.
fn drive_rate(permille: u16) -> (u64, u64) {
    match permille {
        0 => (0, 1),
        // The surface table supplies at most the full rate before grading.
        1000.. => (1, 1),
        _ => {
            // Scaling by 2^10 makes even the lowest nonzero rate >= 1.
            let n = u64::from(permille);
            let shift = 23 + 10 - (n * 1024 / 1000).ilog2();
            (((n << shift) + 500) / 1000, 1 << shift)
        }
    }
}

/// Drive / Hover waypoint class (baseline DriveWaypointType / Hover WaypointType).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum WaypointKind {
    None = 0,
    Start = 1,
    Normal = 2,
    End = 3,
    Single = 4,
}

impl WaypointKind {
    #[inline]
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Start,
            2 => Self::Normal,
            3 => Self::End,
            4 => Self::Single,
            _ => Self::None,
        }
    }
}

/// Baseline locomotor class (LocomotorFactory).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum LocomotorKind {
    Foot = 0,
    Drive = 1,
    Hover = 2,
    Jumpjet = 3,
    Chrono = 4,
    Winged = 5,
    Missile = 6,
}

impl LocomotorKind {
    #[inline]
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Drive,
            2 => Self::Hover,
            3 => Self::Jumpjet,
            4 => Self::Chrono,
            5 => Self::Winged,
            6 => Self::Missile,
            _ => Self::Foot,
        }
    }
}

/// Movement zone for air↔ground / naval (Jumpjet / Winged / amphib).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum MoveZone {
    Ground = 0,
    Air = 1,
    Water = 2,
}

impl MoveZone {
    #[inline]
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Air,
            2 => Self::Water,
            _ => Self::Ground,
        }
    }
}

/// Chrono delay rules (General chrono* integers). Distances are lepton-scale.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChronoRules {
    /// When false, the post-arrival hold is constant.
    pub trigger: bool,
    /// Distances below this use `min_delay` instead of `dist / factor`.
    pub range_min: u32,
    pub min_delay: u16,
    /// Delay = dist / factor when dist ≥ range_min (factor 0 → min_delay).
    pub distance_factor: u32,
}

impl Default for ChronoRules {
    fn default() -> Self {
        Self {
            trigger: true,
            range_min: 0,
            min_delay: 16,
            distance_factor: 48,
        }
    }
}

/// Hover acceleration / brake durations in seconds at 15 ticks/s (HoverRules).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HoverRules {
    /// Seconds to reach max speed from rest.
    pub acceleration: u16,
    /// Seconds to brake from max speed to rest.
    pub brake: u16,
}

impl Default for HoverRules {
    fn default() -> Self {
        Self {
            acceleration: 1,
            brake: 1,
        }
    }
}

/// Outcome of one locomotor advance attempt toward a cell goal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocoStep {
    /// No progress (blocked, turning, climbing, or cooling down).
    Held,
    /// Ordinary adjacent cell step committed.
    Stepped { x: i32, y: i32, diagonal: bool },
    /// Chrono / script teleport landed on `(x, y)`.
    Teleported { x: i32, y: i32 },
    /// Goal reached / cancel finished.
    Done,
}

/// Crush admission (baseline Crushing.canCrushObject / canCrushConcreteWalls).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CrushProfile {
    pub crusher: bool,
    pub omni_crusher: bool,
    /// MovementZone.CrusherAll → concrete wall overlays.
    pub crush_walls: bool,
}

/// Target-side crush gates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CrushTarget {
    pub crushable: bool,
    pub wall: bool,
    pub deployed: bool,
    pub deployed_crushable: bool,
    pub omni_crush_resistant: bool,
    pub invulnerable: bool,
    pub is_building: bool,
    pub is_overlay: bool,
    pub is_techno: bool,
}

/// Whether `source` may crush `target` (ObjectClass::Is_Crushable_By).
pub fn can_crush(source: CrushProfile, target: CrushTarget) -> bool {
    if !source.crusher && !source.omni_crusher {
        return false;
    }
    if target.invulnerable {
        return false;
    }
    if target.is_overlay && target.wall && source.crush_walls {
        return true;
    }
    if source.omni_crusher
        && target.is_techno
        && !target.is_building
        && !target.omni_crush_resistant
    {
        return true;
    }
    target.crushable && (target.deployed_crushable || !target.deployed)
}

/// Contact is strictly inside half a cell in the horizontal plane.
/// The ground/bridge layer is checked separately.
fn inside_crush_radius(center: (i32, i32), point: [i32; 3]) -> bool {
    let dx = i64::from(point[0] - center.0);
    let dy = i64::from(point[1] - center.1);
    dx * dx + dy * dy < 128 * 128
}

/// Chrono warp delay in ticks for a lepton-scale distance.
pub fn chrono_delay(dist: u32, rules: ChronoRules) -> u16 {
    if !rules.trigger || dist < rules.range_min || rules.distance_factor == 0 {
        return rules.min_delay;
    }
    (dist / rules.distance_factor).clamp(u32::from(rules.min_delay), u32::from(u16::MAX)) as u16
}

/// Geometric distance; no platform-dependent floating point or route length.
pub(in crate::battle) fn warp_distance(from: [i32; 3], to: [i32; 3]) -> u32 {
    let mut squared = 0u64;
    for axis in 0..3 {
        let d = u64::from(from[axis].abs_diff(to[axis]));
        squared = squared.saturating_add(d * d);
    }
    squared.isqrt() as u32
}

#[inline]
pub fn cell_lepton_dist(ax: i32, ay: i32, bx: i32, by: i32) -> u32 {
    warp_distance(
        [ax.saturating_mul(256), ay.saturating_mul(256), 0],
        [bx.saturating_mul(256), by.saturating_mul(256), 0],
    )
}

/// Drive acceleration step (integer). Adds `accel_num/accel_den` of `base` — never a
/// fixed Δpace. Zero numerator keeps `current` (零倍率). Zero denominator → full `base`.
pub fn drive_accelerate(current: u16, base: u16, factor_num: u16, factor_den: u16) -> u16 {
    if base == 0 {
        return 0;
    }
    if factor_den == 0 {
        return base;
    }
    if factor_num == 0 {
        return current;
    }
    let step = (u32::from(base).saturating_mul(u32::from(factor_num))) / u32::from(factor_den);
    // When the rational rounds to 0 but factor is non-zero, advance by 1 lepton-unit.
    let step = step.max(1);
    let next = u32::from(current).saturating_add(step);
    next.min(u32::from(base)) as u16
}

/// Drive end-waypoint deceleration: `lerp(1, base, 1 - progress)` in integer form.
/// `progress_1000` is distance travelled / total in milliscale `[0, 1000]`.
pub fn drive_decelerate(base: u16, progress_1000: u16) -> u16 {
    if base <= 1 {
        return base.max(1);
    }
    let p = progress_1000.min(1000);
    // lerp(1, base, 1-p) = 1 + (base-1)*(1000-p)/1000
    let span = u32::from(base.saturating_sub(1));
    let remain = u32::from(1000u16.saturating_sub(p));
    let v = 1u32.saturating_add(span.saturating_mul(remain) / 1000);
    v.min(u32::from(base)).max(1) as u16
}

/// Classify the next cell step against a Move goal (Start / Normal / End / Single).
pub fn classify_waypoint(next: (i32, i32), goal: (i32, i32), prior: WaypointKind) -> WaypointKind {
    if next == goal {
        return if matches!(prior, WaypointKind::None | WaypointKind::Start) {
            WaypointKind::Single
        } else {
            WaypointKind::End
        };
    }
    match prior {
        WaypointKind::None => WaypointKind::Start,
        WaypointKind::Start | WaypointKind::Normal | WaypointKind::Single | WaypointKind::End => {
            WaypointKind::Normal
        }
    }
}

/// Absolute facing delta in degrees between two cell steps (for continuous turns).
pub fn step_turn_degrees(a: (i32, i32), b: (i32, i32)) -> u16 {
    let fa = Facing::from_cell_delta(a.0, a.1);
    let fb = Facing::from_cell_delta(b.0, b.1);
    fa.arc_abs(fb)
}

/// Hover brake distance in lepton-scale units (triangle under the speed curve).
pub fn hover_brake_distance(speed: u16, deceleration: u16) -> u32 {
    if deceleration == 0 {
        return u32::from(speed).saturating_mul(u32::from(speed));
    }
    let s = u32::from(speed);
    let d = u32::from(deceleration);
    let ticks = s / d;
    s.saturating_mul(ticks)
        .saturating_sub(d.saturating_mul(ticks).saturating_mul(ticks) / 2)
}

/// Hover accel/decel per tick from rules (max_speed / (secs * 15)).
pub fn hover_rate(max_speed: u16, secs: u16) -> u16 {
    if secs == 0 || max_speed == 0 {
        return max_speed.max(1);
    }
    let den = u32::from(secs).saturating_mul(15);
    let rate = u32::from(max_speed) / den;
    rate.max(1) as u16
}

impl Battle {
    /// Bind locomotor kind on a living unit. Resets carry/pace; keeps scale/zone/flags.
    pub fn configure_locomotor(&mut self, id: u32, kind: LocomotorKind) -> bool {
        self.configure_travel(id, kind, false)
    }

    /// An ordinary drive can also serve a train or a harvester with a
    /// return warp. Preserve the limits on involuntary movement.
    pub fn configure_travel(&mut self, id: u32, kind: LocomotorKind, fixed_route: bool) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        self.bind_hover(id, kind);
        self.agents[i].motion.kind = kind as u8;
        self.agents[i].motion.fixed_route = fixed_route;
        self.agents[i].motion.walk = (kind == LocomotorKind::Foot
            && self.units[i].kind == KIND_INFANTRY)
            .then(Default::default);
        self.agents[i].motion.walk_arrival = 0;
        self.agents[i].motion.sail = Default::default();
        if kind != LocomotorKind::Jumpjet {
            self.agents[i].motion.jet = 0;
        }
        self.agents[i].motion.carry = 0;
        self.agents[i].motion.pace = 0;
        self.agents[i].motion.track_clock = false;
        self.agents[i].motion.track = Default::default();
        match kind {
            LocomotorKind::Jumpjet | LocomotorKind::Winged => {
                if self.agents[i].motion.zone == MoveZone::Air as u8 {
                    let _ = self.set_mobility(id, MOBILITY_FLY);
                }
            }
            // Missile locomotor: air-zone flyer; boost/midcourse/terminal live in
            // `sorties::missile` after staging reaches STAGE_FLY.
            LocomotorKind::Missile => {
                self.agents[i].motion.zone = MoveZone::Air as u8;
                let _ = self.set_mobility(id, MOBILITY_FLY);
            }
            LocomotorKind::Chrono => {
                // Chrono ignores terrain during warp; keep current mobility layer.
            }
            _ => {}
        }
        true
    }

    /// Bind crush / air flags on a living unit (no heap).
    pub fn configure_loco_flags(
        &mut self,
        id: u32,
        crusher: bool,
        omni: bool,
        crush_walls: bool,
        balloon: bool,
        landable: bool,
    ) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        let mut f =
            self.agents[i].motion.flags & (FLAG_ON_BRIDGE | FLAG_ACCELERATES | FLAG_STEP_PENDING);
        f &= !FLAG_STEP_PENDING;
        if crusher {
            f |= FLAG_CRUSHER;
        }
        if omni {
            f |= FLAG_OMNI_CRUSHER;
        }
        if crush_walls {
            f |= FLAG_CRUSH_WALLS;
        }
        if balloon {
            f |= FLAG_BALLOON;
        }
        if landable {
            f |= FLAG_LANDABLE;
        }
        self.agents[i].motion.flags = f;
        true
    }

    /// Bind Drive acceleration. `factor_permille` is AccelerationFactor×1000 (default 30 = 0.03).
    /// `accelerates == false` → pace snaps to base each step. Zero factor = 零倍率 (no ramp).
    pub fn configure_drive_accel(
        &mut self,
        id: u32,
        accelerates: bool,
        factor_permille: u16,
    ) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        let was_accelerating = self.agents[i].motion.flags & FLAG_ACCELERATES != 0;
        if was_accelerating != accelerates && self.is_ground_drive(i) {
            // The two drive clocks store their carry in different units.
            self.agents[i].motion.track_clock = false;
            self.agents[i].motion.track = Default::default();
            self.agents[i].motion.carry = 0;
            self.agents[i].motion.pace = 0;
        }
        if accelerates {
            self.agents[i].motion.flags |= FLAG_ACCELERATES;
        } else {
            self.agents[i].motion.flags &= !FLAG_ACCELERATES;
        }
        self.agents[i].motion.accel = factor_permille.min(u16::from(u8::MAX)) as u8;
        true
    }

    /// Bind Hover accel / brake durations (seconds at 15 ticks/s).
    pub fn configure_hover_rules(&mut self, id: u32, rules: HoverRules) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        // Pack: accel secs in accel byte (low), brake secs kept via last_tile high when Hover.
        // Prefer dedicated fields: accel = accel secs, last_tile low 8 = brake secs when Hover.
        self.agents[i].motion.accel = rules.acceleration.min(u16::from(u8::MAX)) as u8;
        self.agents[i].motion.brake = rules.brake.min(u16::from(u8::MAX)) as u8;
        self.agents[i].motion.flags |= FLAG_ACCELERATES;
        true
    }

    /// The approach switch does not suppress recoil at actual contact.
    pub fn set_tilts_when_crushing(&mut self, id: u32, enabled: bool) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        self.agents[ui].motion.suppress_crush_tilt = !enabled;
        true
    }

    /// Read bound locomotor kind (`Foot` when missing).
    pub fn locomotor_of(&self, id: u32) -> LocomotorKind {
        let Some(i) = self.index_of(id) else {
            return LocomotorKind::Foot;
        };
        LocomotorKind::from_u8(self.agents[i].motion.kind)
    }

    /// Read movement zone (`Ground` when missing).
    pub fn move_zone_of(&self, id: u32) -> MoveZone {
        let Some(i) = self.index_of(id) else {
            return MoveZone::Ground;
        };
        MoveZone::from_u8(self.agents[i].motion.zone)
    }

    /// Interrupt an in-flight move: clear carry/pace, cancel hull turn, idle order.
    pub fn interrupt_move(&mut self, id: u32) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        self.cancel_crush_stride(i);
        self.loco_clear_progress(i);
        self.agents[i].order = Order::Idle;
        self.agents[i].path_outside = false;
        self.agents[i].retaliate = false;
        self.clear_maneuver(i);
        true
    }

    /// Mission / order preemption: drop Move/Attack/Guard and loco progress.
    pub fn preempt_mission_move(&mut self, id: u32) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        self.cancel_crush_stride(i);
        self.loco_clear_progress(i);
        if !matches!(self.agents[i].order, Order::Idle) {
            self.agents[i].order = Order::Idle;
            self.agents[i].path_outside = false;
            self.agents[i].retaliate = false;
            self.clear_maneuver(i);
        }
        true
    }

    pub fn set_chrono_rules(&mut self, rules: ChronoRules) {
        self.chrono = rules;
    }

    #[inline]
    pub(in crate::battle) fn chrono_frozen(&self, i: usize) -> bool {
        self.agents[i].warp_until > self.tick || self.is_warped(self.units[i].id)
    }

    /// Source protection ends at settlement, before recovery at the destination.
    pub(in crate::battle) fn chrono_source_held(&self, i: usize) -> bool {
        self.agents[i].chrono_source && self.agents[i].warp_until > self.tick
    }

    pub fn in_chrono_transition(&self, id: u32) -> bool {
        self.index_of(id).is_some_and(|i| self.chrono_frozen(i))
    }

    /// Freeze in place until the global frame deadline. A stop order or a new
    /// navigation request cannot reset a warp that has already committed.
    pub fn hold_chrono(&mut self, id: u32, until: u32) {
        if let Some(i) = self.index_of(id) {
            if until > self.tick {
                self.release_naval_grip(id);
            }
            self.agents[i].chrono_source = until > self.tick;
            self.agents[i].warp_until = until;
        }
    }

    /// Teleport once and recover at the destination. The mission owns the
    /// destination, so an attack approach keeps its target through recovery.
    pub fn chrono_move_to(
        &mut self,
        id: u32,
        x: i32,
        y: i32,
        rules: ChronoRules,
        cancel: bool,
    ) -> LocoStep {
        if cancel {
            let _ = self.interrupt_move(id);
            return LocoStep::Done;
        }
        let Some(i) = self.index_of(id) else {
            return LocoStep::Held;
        };
        if self.winner.is_some()
            || !self.units[i].has_combat_position()
            || self.units[i].kind == KIND_BASE
            || self.agents[i].motion.kind != LocomotorKind::Chrono as u8
            || self.agents[i].mobility == MOBILITY_FLY
            || self.agents[i].motion.bridge_fall != 0
            || self.chrono_frozen(i)
            || self
                .move_surface(x, y, self.agents[i].mobility, Some(id))
                .is_none()
        {
            return LocoStep::Held;
        }
        self.ensure_occupancy();
        let Some((x, y)) = self.nearest_open_toward(x, y, id) else {
            return LocoStep::Held;
        };
        if self.units[i].x == x && self.units[i].y == y {
            if matches!(self.agents[i].order, Order::Move { .. }) {
                self.agents[i].order = Order::Idle;
                self.clear_maneuver(i);
            }
            return LocoStep::Done;
        }
        self.loco_teleport_land(i, x, y, rules)
    }

    /// Air↔ground for Jumpjet / Winged using bound FLAG_BALLOON / FLAG_LANDABLE.
    pub fn update_air_ground(&mut self, id: u32) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        let kind = LocomotorKind::from_u8(self.agents[i].motion.kind);
        if !matches!(kind, LocomotorKind::Jumpjet | LocomotorKind::Winged) {
            return false;
        }
        if self.factory_delivering(i) {
            return false;
        }
        if kind == LocomotorKind::Jumpjet && self.agents[i].motion.jet != 0 {
            let previous_height = self.agents[i].motion.air_height;
            let result = self.advance_jumpjet(i);
            self.attach_deployment(i);
            self.advance_rotor_frame(i, previous_height);
            return result;
        }
        let flags = self.agents[i].motion.flags;
        let balloon = flags & FLAG_BALLOON != 0;
        let landable = flags & FLAG_LANDABLE != 0 || kind == LocomotorKind::Jumpjet;
        let zone = MoveZone::from_u8(self.agents[i].motion.zone);
        let moving = matches!(
            self.agents[i].order,
            Order::Move { .. } | Order::Attack { .. }
        );
        match zone {
            MoveZone::Ground => {
                let stay_air = if kind == LocomotorKind::Jumpjet {
                    balloon || moving
                } else {
                    moving
                };
                if stay_air {
                    self.loco_lift_off(i);
                }
            }
            MoveZone::Air => {
                if moving {
                    return true;
                }
                if kind == LocomotorKind::Winged && !landable {
                    return true;
                }
                if balloon && kind == LocomotorKind::Jumpjet {
                    return true;
                }
                if self.loco_can_land(i) {
                    self.loco_land(i);
                }
            }
            MoveZone::Water => {}
        }
        true
    }

    /// After a successful ground cell step: crush victims and rebind infantry sub-cell.
    pub fn on_cell_entered(&mut self, ui: usize, from: (i32, i32), to: (i32, i32)) {
        if ui >= self.units.len()
            || self.units[ui].hp <= 0
            || self.agents[ui].mobility == MOBILITY_FLY
        {
            return;
        }
        // A rolling hull owns the reservation before reaching the cell.
        // Its crossing reports detector contact at the physical handoff.
        if from != to && !self.agents[ui].motion.sail.underway() {
            self.check_cloaked_entry(ui);
        }
        let id = self.units[ui].id;
        let crush = self.unit_crush_profile(ui);
        if crush.crusher || crush.omni_crusher {
            self.loco_crush_at(ui, to.0, to.1, self.unit_on_bridge(id));
        }
        if self.units[ui].kind == KIND_INFANTRY {
            if from != to {
                self.infantry_release_at(id, from.0, from.1);
            }
            // Direct entries and reserved steps must agree on the physical slot.
            let _ = self.infantry_claim_at(id, to.0, to.1, self.unit_sub_cell(id));
        }
        // A hover checks its departure cell before taking the reserved head.
        // Wheeled and tracked locomotors check the newly occupied cell.
        let cell = if self.agents[ui].motion.kind == LocomotorKind::Hover as u8 {
            from
        } else {
            to
        };
        self.check_cell_power(ui, cell);
        // Drive/Hover carry-over leptons are owned by inertia commit — do not clear here.
    }

    fn raw_tile_speed(&self, ui: usize) -> u16 {
        let u = self.units[ui];
        let Some(grid) = self.terrain_grid() else {
            return 1000;
        };
        let speed = self.loco_speed_class(ui);
        let infantry = u.kind == KIND_INFANTRY;
        let on_bridge = self.agents[ui].motion.flags & FLAG_ON_BRIDGE != 0;
        let crush = self.path_wall_pass(Some(ui));
        let surface = grid.passable_speed(u.x, u.y, speed, infantry, on_bridge, crush);
        // Ground traffic keeps its route as ore grows or disappears.
        // Overlay rates cannot open blocked cells or affect bridge decks.
        if surface == 0 || infantry || on_bridge || speed == SpeedClass::Winged {
            return surface;
        }
        if self
            .cell_index(u.x, u.y)
            .is_some_and(|i| self.mineral_present_at(i))
        {
            return grid.surface_speed(LandKind::Tiberium, speed);
        }
        grid.get(u.x, u.y)
            .and_then(|cell| cell.travel_land)
            .map_or(surface, |kind| grid.surface_speed(kind, speed))
    }

    /// A ramp center can sit half a level above its base. Include the
    /// transition from and to the flat cell at the foot of a hill.
    fn drive_grade(&self, ui: usize) -> u16 {
        let u = self.units[ui];
        let m = &self.agents[ui].motion;
        if m.flags & FLAG_STEP_PENDING != 0
            && let Some(grid) = self.terrain_grid()
            && let Some(from) = grid.get(i32::from(m.from_x), i32::from(m.from_y))
            && let Some(to) = grid.get(u.x, u.y)
        {
            return grid.drive_grade(
                self.loco_speed_class(ui),
                from.surface_z(m.from_bridge, 0, 0),
                to.surface_z(m.flags & FLAG_ON_BRIDGE != 0, 0, 0),
            );
        }
        1000
    }

    /// Both constant and variable drives retain the same land precision.
    /// Grade can offset damage or slow terrain up to the rated pace.
    pub(in crate::battle) fn drive_surface_ratio(&self, ui: usize) -> (u64, u64) {
        let u = self.units[ui];
        let land = self.raw_tile_speed(ui);
        let ground = self.is_ground_drive(ui);
        let grade = if ground { self.drive_grade(ui) } else { 1000 };
        // A zero product substitutes half speed only for an admitted leg.
        let (rate, scale) = if land == 0 || grade == 0 {
            (1, 2)
        } else if ground {
            let (rate, scale) = drive_rate(land);
            (rate * u64::from(grade), scale * 1000)
        } else {
            // Water travel keeps the authored permille limit.
            (u64::from(land), 1000)
        };
        let yellow = i64::from(self.ability_globals().condition_yellow_1000);
        let damaged = i64::from(u.hp) * 1000 <= i64::from(self.unit_max_hp(ui)) * yellow;
        let health = if damaged { 3 } else { 4 };
        let requested = rate * health;
        let full = scale * 4;
        (
            if ground {
                requested.min(full)
            } else {
                requested
            },
            full,
        )
    }

    pub(in crate::battle) fn drive_track_pace(&self, ui: usize, speed: u16) -> u16 {
        let (rate, scale) = self.drive_surface_ratio(ui);
        let pace = u64::from(speed) * rate / scale;
        pace.clamp(1, u64::from(u16::MAX)) as u16
    }

    /// Terrain speed multiplier for movers whose zero-rate fallback uses
    /// the previous nonzero tile (or full speed on their first tile).
    pub fn tile_speed_permille(&mut self, ui: usize) -> u16 {
        if ui >= self.units.len() || self.terrain_grid().is_none() {
            return 1000;
        }
        let s = self.raw_tile_speed(ui);
        if s == 0 {
            let last = self.agents[ui].motion.last_tile;
            if last == 0 { 1000 } else { last }
        } else {
            self.agents[ui].motion.last_tile = s;
            s
        }
    }

    /// Facing hold gate for Drive / Hover (Foot / Chrono never block here).
    /// Read-only probe — does not stash a pending from-cell (use
    /// [`Battle::drive_facing_blocks`] before a real commit).
    pub(in crate::battle) fn loco_facing_blocks(&self, ui: usize, dx: i32, dy: i32) -> bool {
        if dx == 0 && dy == 0 {
            return false;
        }
        let kind = LocomotorKind::from_u8(self.agents.get(ui).map(|a| a.motion.kind).unwrap_or(0));
        if matches!(
            kind,
            LocomotorKind::Foot | LocomotorKind::Chrono | LocomotorKind::Missile
        ) {
            return false;
        }
        let Some(body) = self.agents.get(ui).and_then(|a| a.body) else {
            return false;
        };
        if body.scripted && body.turning {
            return true;
        }
        // The hover drive turns its thrust vector while moving.
        if self.has_hover_travel(ui) {
            return false;
        }
        let desired = super::super::turret::yaw32_from_delta(dx, dy);
        let arc = super::yaw32_arc_abs(body.yaw32, desired);
        if arc == 0 {
            return false;
        }
        // A ground drive may steer through an admitted two-cell
        // bend. A fresh order at the end of a straight needs a new heading.
        if self.is_ship_drive(ui) || self.fixed_ground_drive(ui) {
            return !self.agents[ui].motion.track.exiting();
        }
        self.agents[ui].motion.pace == 0 || arc >= 2880
    }

    /// Desired hull facing degrees for a cell step.
    pub fn step_facing_degrees(&self, dx: i32, dy: i32) -> u16 {
        Facing::from_cell_delta(dx, dy).degrees()
    }

    /// Set both the movement layer and its stationary occupancy.
    pub fn set_loco_bridge(&mut self, id: u32, on_bridge: bool) -> bool {
        self.set_unit_on_bridge(id, on_bridge)
    }

    // ── internals ──────────────────────────────────────────────────────────

    fn loco_clear_progress(&mut self, ui: usize) {
        self.agents[ui].motion.crush_probe = None;
        self.agents[ui].motion.crush_layer = None;
        self.agents[ui].motion.carry = 0;
        self.agents[ui].motion.pace = 0;
        self.agents[ui].motion.wp = WaypointKind::None as u8;
        self.agents[ui].motion.flags &= !FLAG_STEP_PENDING;
        self.agents[ui].move_cooldown = 0;
        super::super::turret::cancel_body_turning(&mut self.agents[ui].body);
    }

    fn loco_teleport_land(&mut self, ui: usize, x: i32, y: i32, rules: ChronoRules) -> LocoStep {
        let id = self.units[ui].id;
        let mode = self.agents[ui].mobility;
        let Some((ci, deck)) = self.move_surface(x, y, mode, Some(id)) else {
            self.agents[ui].order = Order::Idle;
            self.agents[ui].motion.pace = 0;
            return LocoStep::Held;
        };
        let spot = if self.is_chrono_infantry(ui) {
            let Some(spot) = self.choose_infantry_spot(ui, (x, y), deck, 0, false) else {
                return LocoStep::Held;
            };
            Some(spot)
        } else {
            None
        };
        let distance = self.commit_warp(ui, (x, y), ci, deck, true, spot);
        self.agents[ui].warp_until = self
            .tick
            .saturating_add(u32::from(chrono_delay(distance, rules)));
        LocoStep::Teleported { x, y }
    }

    /// All three teleport owners share the same spatial commit. Capture the
    /// departing pose before retiring its track, then sample the new floor.
    pub(in crate::battle) fn commit_warp(
        &mut self,
        ui: usize,
        (x, y): (i32, i32),
        cell: usize,
        deck: bool,
        preserve_mission: bool,
        spot: Option<u8>,
    ) -> u32 {
        let origin = self.begin_warp(ui);
        let host = self.units[ui];
        if (host.x, host.y) != (x, y) {
            self.break_boarding_lock(host);
            self.leave_parasite_behind(host.id, (x, y));
        }
        // Capture the old physical position first. The destination claims
        // this new spot as part of the same occupation update.
        if let Some(spot) = spot {
            self.set_unit_sub_cell(self.units[ui].id, spot);
        }
        let position = self.finish_warp(ui, (x, y), cell, deck, preserve_mission);
        self.emit_visual(
            ui,
            CombatVisualKind::WarpArrival {
                position,
                defer_ring: false,
            },
        );
        warp_distance(origin, position)
    }

    pub(in crate::battle) fn begin_warp(&mut self, ui: usize) -> [i32; 3] {
        let (origin, _) = self.surface_position_at(ui);
        self.emit_visual(ui, CombatVisualKind::WarpOut(origin));
        origin
    }

    pub(in crate::battle) fn finish_warp(
        &mut self,
        ui: usize,
        (x, y): (i32, i32),
        cell: usize,
        deck: bool,
        preserve_mission: bool,
    ) -> [i32; 3] {
        let u = self.units[ui];
        let mode = self.agents[ui].mobility;
        self.agents[ui].chrono_source = false;
        self.leave_stance(ui);
        self.occ_clear_unit_cells(ui);
        let scale = self.agents[ui].motion.scale;
        self.configure_motion(u.id, scale);
        self.loco_clear_progress(ui);
        if !preserve_mission {
            self.clear_scenario_orders(ui);
            self.cancel_boarding(&[u.id]);
            self.cancel_capture(&[u.id]);
            self.cancel_garrison(&[u.id]);
        } else if matches!(self.agents[ui].order, Order::Move { .. }) {
            self.agents[ui].order = Order::Idle;
            self.agents[ui].path_outside = false;
            self.clear_maneuver(ui);
        }
        self.units[ui].x = x;
        self.units[ui].y = y;
        self.write_bridge_flag(ui, deck);
        if deck && self.high_deck_at(cell) {
            let deck = self.deck_traffic.entry(cell).or_default();
            if deck.id == 0 {
                deck.id = u.id;
            }
        } else if self.layer_mark(cell, mode) == 0 {
            self.set_layer_mark(cell, mode, (ui as u32).saturating_add(1));
        }
        self.on_cell_entered(ui, (u.x, u.y), (x, y));
        self.pickup_on_landing(ui);
        let (destination, _) = self.surface_position_at(ui);
        self.invalidate_targeting_index();
        destination
    }

    fn loco_lift_off(&mut self, ui: usize) {
        let id = self.units[ui].id;
        self.agents[ui].motion.zone = MoveZone::Air as u8;
        let _ = self.set_mobility(id, MOBILITY_FLY);
        let _ = self.set_loco_bridge(id, false);
    }

    fn loco_land(&mut self, ui: usize) {
        let id = self.units[ui].id;
        self.agents[ui].motion.zone = MoveZone::Ground as u8;
        let _ = self.set_mobility(id, MOBILITY_LAND);
        let (x, y) = (self.units[ui].x, self.units[ui].y);
        self.loco_crush_at(ui, x, y, self.unit_on_bridge(id));
        self.pickup_on_landing(ui);
    }

    pub(in crate::battle) fn loco_can_land(&self, ui: usize) -> bool {
        let u = self.units[ui];
        if self.cell_is_water(u.x, u.y) {
            return false;
        }
        if !self.terrain_passable(u.x, u.y, MOBILITY_LAND) {
            return false;
        }
        let Some(ci) = self.cell_index(u.x, u.y) else {
            return false;
        };
        let occ = self.layer_mark(ci, MOBILITY_LAND);
        if occ == 0 {
            return true;
        }
        let oi = (occ as usize).saturating_sub(1);
        oi < self.units.len() && self.units[oi].id == u.id
    }

    /// Bind only the bits owned by the type. Preserve drive, air and deck state.
    pub fn configure_crushing(
        &mut self,
        id: u32,
        source: CrushProfile,
        crushable: bool,
        deployed_crushable: bool,
        omni_crush_resistant: bool,
    ) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].hp <= 0 {
            return false;
        }
        self.abilities.ensure_len(self.units.len());
        let row = &mut self.abilities.rows[ui];
        row.crushable = Some(crushable);
        row.deployed_crushable = deployed_crushable;
        row.omni_crush_resistant = omni_crush_resistant;
        let flags = &mut self.agents[ui].motion.flags;
        *flags &= !(FLAG_CRUSHER | FLAG_OMNI_CRUSHER | FLAG_CRUSH_WALLS);
        if source.crusher {
            *flags |= FLAG_CRUSHER;
        }
        if source.omni_crusher {
            *flags |= FLAG_OMNI_CRUSHER;
        }
        if source.crush_walls {
            *flags |= FLAG_CRUSH_WALLS;
        }
        true
    }

    /// The solid mark and infantry slots belong to one physical layer.
    /// Check *all* occupants before admitting a vehicle. A protected or
    /// friendly infantryman must never disappear under a replaced mark.
    fn crush_occupants<'a>(
        &self,
        ui: usize,
        cell: usize,
        upper: bool,
        local: &'a mut [usize; 7],
    ) -> Option<alloc::borrow::Cow<'a, [usize]>> {
        let source = self.unit_crush_profile(ui);
        if (!source.crusher && !source.omni_crusher) || self.agents[ui].mobility == MOBILITY_FLY {
            return None;
        }
        // A worker in the door does not open the depot to vehicles.
        if !upper
            && self
                .depot_on(cell)
                .is_some_and(|depot| self.structure_size(depot).is_some())
        {
            return None;
        }
        let (x, y) = self.cell_xy(cell);
        let mark = self.deck_mark(cell, upper);
        let mark = if mark == ui as u32 + 1 {
            self.covered_crush_target(cell, upper)
        } else {
            mark.checked_sub(1).map(|i| i as usize)
        };
        if mark.is_some_and(|i| self.agents[i].motion.crush_layer.is_some()) {
            return None;
        }
        let occupants = self.crush_targets(cell, upper, [mark, None], self.units[ui].id, local);
        for &index in occupants.iter() {
            let victim = self.units.get(index)?;
            if (victim.x, victim.y) != (x, y) || !self.crush_eligible(ui, index, source) {
                return None;
            }
        }
        (!occupants.is_empty()).then_some(occupants)
    }

    fn crush_eligible(&self, ui: usize, ti: usize, source: CrushProfile) -> bool {
        self.agents[ti].mobility != MOBILITY_FLY
            && self.agents[ti].motion.bridge_fall == 0
            && (self.hostile(self.units[ui].side, self.units[ti].side)
                || self.civilian_contact(ui, ti))
            && self.can_roll_over(source, ti)
    }

    pub(in crate::battle) fn can_crush_cell(&self, ui: usize, cell: usize, upper: bool) -> bool {
        self.crush_occupants(ui, cell, upper, &mut [0; 7]).is_some()
    }

    pub(in crate::battle) fn covered_crush_target(
        &self,
        cell: usize,
        upper: bool,
    ) -> Option<usize> {
        if upper {
            self.index_of(self.deck_traffic.get(&cell)?.covered)
        } else {
            self.occ_covered
                .get(&cell)?
                .checked_sub(1)
                .map(|i| i as usize)
        }
    }

    /// An aborted stride cannot kill the unit it was approaching. Restore
    /// the source if it is still open, never overwrite a following vehicle.
    pub(in crate::battle) fn cancel_crush_stride(&mut self, ui: usize) {
        self.agents[ui].motion.crush_probe = None;
        self.agents[ui].motion.wall_crossing = false;
        let Some(upper) = self.agents[ui].motion.crush_layer else {
            return;
        };
        self.ensure_occupancy();
        self.agents[ui].motion.crush_layer = None;
        let u = self.units[ui];
        let a = &self.agents[ui];
        let (x, y) = (i32::from(a.motion.from_x), i32::from(a.motion.from_y));
        let bridge = a.motion.from_bridge;
        let mode = a.mobility;
        let (Some(cell), Some(from)) = (self.cell_index(u.x, u.y), self.cell_index(x, y)) else {
            return;
        };
        let mark = ui as u32 + 1;
        let high = bridge && self.high_deck_at(from);
        if self.deck_mark(cell, upper) != mark
            || self.deck_mark(from, high) != 0
            || (bridge
                && !self
                    .terrain_grid()
                    .and_then(|g| g.get(x, y))
                    .is_some_and(|c| c.has_bridge()))
        {
            return;
        }
        self.occ_vacate_ground(cell, mode, mark);
        self.units[ui].x = x;
        self.units[ui].y = y;
        self.write_bridge_flag(ui, bridge);
        if high {
            self.deck_traffic.entry(from).or_default().id = u.id;
        } else {
            self.set_layer_mark(from, mode, mark);
        }
        self.agents[ui].motion.track = Default::default();
        self.invalidate_targeting_index();
    }

    /// A drive path reserves the destination at the start of the leg.
    /// Resolve the actual occupants once the track ends there, before
    /// handing the vehicle off to another cell. Nothing happens on the way.
    /// A rolling turn is one track across two cells, so the hull passes over
    /// whoever stands on its corner. Escape and death during travel release
    /// the covered mark through ordinary occupancy updates. An occupant that
    /// became friendly or invulnerable on the way stays below the hull.
    pub(in crate::battle) fn arrive_crush_stride(&mut self, ui: usize) {
        let a = &self.agents[ui];
        let Some(upper) = a.motion.crush_layer.or(a.motion.crush_probe) else {
            return;
        };
        if a.move_cooldown != 0 || a.motion.track.entering() {
            return;
        }
        let u = self.units[ui];
        let Some(cell) = self.cell_index(u.x, u.y) else {
            return;
        };
        if self.deck_mark(cell, upper) == ui as u32 + 1
            && upper == (self.unit_on_bridge(u.id) && self.high_deck_at(cell))
            && u.hp > 0
            && self.agents[ui].motion.bridge_fall == 0
        {
            self.resolve_crush_contact(ui, cell, upper);
            if !upper && self.agents[ui].motion.crush_layer.is_some() {
                self.crush_wall_at_contact(ui, u.x, u.y);
            }
        }
        self.agents[ui].motion.crush_layer = None;
        self.agents[ui].motion.crush_probe = None;
    }

    /// A direct entry has no earlier reservation check.
    fn crush_at_contact(&mut self, ui: usize, cell: usize, upper: bool) -> bool {
        if !self.can_crush_cell(ui, cell, upper) {
            return false;
        }
        self.resolve_crush_contact(ui, cell, upper);
        true
    }

    /// A stride can move a reservation one cell ahead of the body. Inspect
    /// the contact cell and its immediate neighbours, including both sides
    /// of a bridge entry. Only the physical layer and positions decide hits.
    fn resolve_crush_contact(&mut self, ui: usize, cell: usize, upper: bool) {
        let source = self.unit_crush_profile(ui);
        if !source.crusher && !source.omni_crusher {
            return;
        }
        let (x, y) = self.cell_xy(cell);
        let center = (x * 256, y * 256);
        let high = self.high_deck_at(cell);
        // Snapshot only hits. A unit can own both a solid mark and a spot.
        // Reuse storage even for crowded doors and stacked convoy members.
        let mut hits = core::mem::take(&mut self.field.cell_scratch);
        hits.clear();
        let mut visit = |ti: usize| {
            if ti == ui || self.units[ti].hp <= 0 || !self.crush_eligible(ui, ti, source) {
                return;
            }
            let (point, deck) = self.surface_position_at(ti);
            if (high && deck) == upper
                && inside_crush_radius(center, point)
                && !self.parachuting_at(ti)
            {
                hits.push(self.units[ti].id);
            }
        };
        for cy in y - 1..=y + 1 {
            for cx in x - 1..=x + 1 {
                let Some(next) = self.cell_index(cx, cy) else {
                    continue;
                };
                if self.layer_mark(next, MOBILITY_LAND) != 0 {
                    self.visit_ground_marks(cx, cy, &mut visit);
                }
                if let Some(deck) = self.deck_traffic.get(&next) {
                    for id in [deck.id, deck.covered]
                        .into_iter()
                        .chain(deck.slots.slots().iter().copied())
                    {
                        if id != 0
                            && let Some(ti) = self.index_of(id)
                        {
                            visit(ti);
                        }
                    }
                }
            }
        }
        hits.sort_unstable();
        hits.dedup();
        for &id in &hits {
            if let Some(ti) = self.index_of(id) {
                self.crush_body(ui, ti);
            }
        }
        self.field.cell_scratch = hits;
    }

    fn crush_body(&mut self, ui: usize, ti: usize) {
        let (point, deck) = self.surface_position_at(ti);
        let attacker = self.units[ui];
        let victim = self.units[ti];
        self.units[ti].hp = 0;
        self.observe_hit(ti, victim.hp, 0, attacker.id);
        if victim.kind == KIND_TANK {
            self.emit_surface_loss(ti, CombatVisualKind::VehicleCrushed, point, deck);
        }
        self.record_fall(ti, 0, victim.side, crate::battle::LossCause::Crush);
        if victim.kind == KIND_INFANTRY {
            self.emit_surface_loss(ti, CombatVisualKind::Crushed, point, deck);
        }
        self.record_combat_loss(victim.id, attacker.id, Some(attacker.side));
        self.abilities_note_kill(attacker.id, victim.id, false);
        if victim.kind == KIND_TANK {
            self.agents[ui].motion.rock.crush_vehicle();
        }
        self.occ_clear_unit_cells(ti);
    }

    fn loco_crush_at(&mut self, ui: usize, x: i32, y: i32, on_bridge: bool) {
        let Some(cell) = self.cell_index(x, y) else {
            return;
        };
        let upper = on_bridge && self.high_deck_at(cell);
        self.ensure_occupancy();
        let mark = self.deck_mark(cell, upper);
        if mark != 0 && mark != ui as u32 + 1 {
            self.crush_at_contact(ui, cell, upper);
        }
        // An occupied drive leg already owns its destination, but the hull
        // is still approaching it. Direct entries have no later arrival.
        if !upper && self.agents[ui].motion.crush_layer.is_none() {
            self.crush_wall_at_contact(ui, x, y);
        }
    }

    fn crush_wall_at_contact(&mut self, ui: usize, x: i32, y: i32) {
        if !self.can_crush_wall_at(ui, x, y) {
            return;
        }
        // Damage unlinks the overlay. Only the material present at contact counts.
        let overlay = self.field_wall(x, y).map(|wall| wall.overlay_id);
        if self.damage_terrain_wall(x, y, u16::MAX) {
            self.agents[ui].motion.rock.release_wall();
            if let Some(overlay) = overlay {
                let mut contact = self.units[ui];
                contact.x = x;
                contact.y = y;
                self.emit_visual_at(contact, false, CombatVisualKind::WallCrushed { overlay });
            }
        }
    }

    pub fn can_move_over(&self, ids: &[u32], target: u32) -> bool {
        let Some(ti) = self.index_of(target) else {
            return false;
        };
        let t = self.units[ti];
        t.hp > 0
            && self.agents[ti].mobility != MOBILITY_FLY
            && self.agents[ti].motion.bridge_fall == 0
            && ids.iter().any(|&id| {
                self.index_of(id).is_some_and(|ui| {
                    (self.hostile(super::super::SIDE_PLAYER, t.side)
                        || self.civilian_contact(ui, ti))
                        && self.units[ui].side == super::super::SIDE_PLAYER
                        && self.units[ui].hp > 0
                        && self.can_roll_over(self.unit_crush_profile(ui), ti)
                })
            })
    }

    fn can_roll_over(&self, profile: CrushProfile, ti: usize) -> bool {
        let t = self.units[ti];
        let row = self.abilities.rows.get(ti);
        let target = CrushTarget {
            crushable: row
                .and_then(|r| r.crushable)
                .unwrap_or(t.kind == KIND_INFANTRY),
            wall: false,
            deployed: self.is_deployed(t.id),
            deployed_crushable: row.is_none_or(|r| r.deployed_crushable),
            omni_crush_resistant: row.is_some_and(|r| r.omni_crush_resistant),
            invulnerable: self.status_invulnerable(t.id),
            is_building: t.kind == KIND_BASE,
            is_overlay: false,
            is_techno: t.kind != KIND_BASE,
        };
        can_crush(profile, target)
    }

    pub(in crate::battle) fn unit_crush_profile(&self, ui: usize) -> CrushProfile {
        let f = self.agents.get(ui).map(|a| a.motion.flags).unwrap_or(0);
        CrushProfile {
            crusher: f & FLAG_CRUSHER != 0
                || self.abilities.rows.get(ui).is_some_and(|r| r.crusher),
            omni_crusher: f & FLAG_OMNI_CRUSHER != 0,
            crush_walls: f & FLAG_CRUSH_WALLS != 0,
        }
    }

    /// Bind the optional movement type independently of obstacle crushing.
    pub fn configure_speed_class(&mut self, id: u32, class: Option<SpeedClass>) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        self.agents[i].speed_class = class;
        true
    }

    pub(in crate::battle) fn loco_speed_class(&self, ui: usize) -> SpeedClass {
        self.agents[ui].loco_speed_class()
    }
}

impl Agent {
    /// A rider keeps its movement class while off the active roster.
    pub(in crate::battle) fn loco_speed_class(&self) -> SpeedClass {
        if let Some(class) = self.speed_class {
            return class;
        }
        if self.mobility == super::super::MOBILITY_AMPHIBIOUS {
            return SpeedClass::Amphibious;
        }
        match LocomotorKind::from_u8(self.motion.kind) {
            LocomotorKind::Foot | LocomotorKind::Chrono => SpeedClass::Foot,
            LocomotorKind::Hover => SpeedClass::Hover,
            LocomotorKind::Jumpjet | LocomotorKind::Winged | LocomotorKind::Missile => {
                SpeedClass::Winged
            }
            LocomotorKind::Drive => {
                if self.mobility == MOBILITY_WATER {
                    SpeedClass::Float
                } else {
                    SpeedClass::Track
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "locomotion/tests.rs"]
mod tests;
